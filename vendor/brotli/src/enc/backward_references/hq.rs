use crate::memory::{Allocator, SliceWrapper, SliceWrapperMut};
use core;
use core::cmp::{max, min};

use super::hash_to_binary_tree::{
    kInfinity, Allocable, BackwardMatch, BackwardMatchMut, H10Params, StoreAndFindMatchesH10,
    ZopfliNode, H10,
};
use super::{
    fix_unbroken_len, kDistanceCacheIndex, kDistanceCacheOffset, kInvalidMatch, AnyHasher,
    BrotliEncoderParams,
};
use crate::enc::command::{
    combine_length_codes, BrotliDistanceParams, Command, GetCopyLengthCode, GetInsertLengthCode,
    PrefixEncodeCopyDistance,
};
use crate::enc::constants::{kCopyBase, kCopyExtra, kInsExtra};
use crate::enc::encode;
use crate::enc::literal_cost::BrotliEstimateBitCostsForLiterals;
use crate::enc::static_dict::{
    BrotliDictionary, BrotliFindAllStaticDictionaryMatches, FindMatchLengthWithLimit,
    BROTLI_UNALIGNED_LOAD64,
};
use crate::enc::util::{floatX, FastLog2, FastLog2f64};
use crate::memory::{alloc_default, try_alloc_cell};
use crate::memory::AllocError;

const BROTLI_WINDOW_GAP: usize = 16;
const BROTLI_MAX_STATIC_DICTIONARY_MATCH_LEN: usize = 37;

/*
static kBrotliMinWindowBits: i32 = 10i32;

static kBrotliMaxWindowBits: i32 = 24i32;

static kInvalidMatch: u32 = 0xfffffffu32;

static kCutoffTransformsCount: u32 = 10u32;

static kCutoffTransforms: u64 = 0x71b520au64 << 32 | 0xda2d3200u32 as (u64);

pub static kHashMul32: u32 = 0x1e35a7bdu32;

pub static kHashMul64: u64 = 0x1e35a7bdu64 << 32 | 0x1e35a7bdu64;

pub static kHashMul64Long: u64 = 0x1fe35a7bu32 as (u64) << 32 | 0xd3579bd3u32 as (u64);

*/
pub const BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE: usize = 544;
pub const BROTLI_NUM_LITERAL_SYMBOLS: usize = 256;
pub const BROTLI_NUM_COMMAND_SYMBOLS: usize = 704;

pub const BROTLI_SIMPLE_DISTANCE_ALPHABET_SIZE: usize = encode::BROTLI_NUM_DISTANCE_SHORT_CODES
    as usize
    + (2 * encode::BROTLI_LARGE_MAX_DISTANCE_BITS as usize);

const STORE_LOOKAHEAD_H_10: usize = 128;

/// manchego: how many copy lengths are costed at once.
const LANES: usize = 8;

/// manchego: the costs of the nodes of a parse of `num_bytes` bytes, the cost of the shortest path
/// to each position, in an array of their own, all infinite: a node is reached once its cost isn't.
/// They end in LANES infinite ones past the last node, so that LANES can be read from any node.
fn InitNodeCosts(costs: &mut [floatX], num_bytes: usize) {
    let costs = &mut costs[..num_bytes + 1 + LANES];
    crate::enc::manchego::count(|f| &mut f.zopfli_nodes, core::mem::size_of_val(costs));
    costs.fill(kInfinity);
    costs[0] = 0.0;
}

impl ZopfliNode {
    #[inline(always)]
    fn copy_length(&self) -> u32 {
        self.length & 0x01ff_ffff
    }

    #[inline(always)]
    fn copy_distance(&self) -> u32 {
        self.distance
    }

    #[inline(always)]
    fn length_code(&self) -> u32 {
        self.copy_length()
            .wrapping_add(9)
            .wrapping_sub(self.length >> 25)
    }

    #[inline(always)]
    fn distance_code(&self) -> u32 {
        let short_code: u32 = self.dcode_insert_length >> 27;
        if short_code == 0u32 {
            self.copy_distance().wrapping_add(16).wrapping_sub(1)
        } else {
            short_code.wrapping_sub(1)
        }
    }
}

pub fn BrotliZopfliCreateCommands(
    num_bytes: usize,
    block_start: usize,
    max_backward_limit: usize,
    nodes: &[ZopfliNode],
    dist_cache: &mut [i32],
    last_insert_len: &mut usize,
    params: &BrotliEncoderParams,
    commands: &mut [Command],
    num_literals: &mut usize,
) {
    let mut pos: usize = 0usize;
    let mut offset: u32 = nodes[0].next;
    let mut i: usize;
    let gap: usize = 0usize;
    i = 0usize;
    while offset != !(0u32) {
        {
            let next: &ZopfliNode = &nodes[pos.wrapping_add(offset as usize)];
            let copy_length = next.copy_length() as usize;
            let mut insert_length: usize = (next.dcode_insert_length & 0x07ff_ffff) as usize;
            pos = pos.wrapping_add(insert_length);
            offset = next.next;
            if i == 0usize {
                insert_length = insert_length.wrapping_add(*last_insert_len);
                *last_insert_len = 0usize;
            }
            {
                let distance: usize = next.copy_distance() as usize;
                let len_code: usize = next.length_code() as usize;
                let max_distance: usize = min(block_start.wrapping_add(pos), max_backward_limit);
                let is_dictionary = distance > max_distance.wrapping_add(gap);
                let dist_code: usize = next.distance_code() as usize;
                commands[i].init(
                    &params.dist,
                    insert_length,
                    copy_length,
                    len_code,
                    dist_code,
                );
                if !is_dictionary && dist_code > 0 {
                    dist_cache[3] = dist_cache[2];
                    dist_cache[2] = dist_cache[1];
                    dist_cache[1] = dist_cache[0];
                    dist_cache[0] = distance as i32;
                }
            }
            *num_literals = num_literals.wrapping_add(insert_length);
            pos = pos.wrapping_add(copy_length);
        }
        i = i.wrapping_add(1);
    }
    *last_insert_len = last_insert_len.wrapping_add(num_bytes.wrapping_sub(pos));
}

/// Manchego: per-position literal costs from a pass's commands. Called with the allocator,
/// the ring buffer and its mask, the position of the first byte, the pass's commands and its
/// last insert length, and the costs to fill (one per byte); returns whether it filled them.
pub type LiteralCostHook<'a, Alloc> =
    &'a mut dyn FnMut(&mut Alloc, &[u8], usize, usize, &[Command], usize, &mut [floatX]) -> bool;

#[inline(always)]
fn MaxZopfliLen(params: &BrotliEncoderParams) -> usize {
    (if params.quality <= 10i32 {
        150i32
    } else {
        325i32
    }) as usize
}

pub struct ZopfliCostModel<AllocF: Allocator<floatX>> {
    pub cost_cmd_: [floatX; BROTLI_NUM_COMMAND_SYMBOLS],
    pub cost_dist_: AllocF::AllocatedMemory,
    pub distance_histogram_size: u32,
    pub literal_costs_: AllocF::AllocatedMemory,
    pub min_cost_cmd_: floatX,
    pub num_bytes_: usize,
}

#[derive(Copy, Clone, Debug)]
pub struct PosData {
    pub pos: usize,
    pub distance_cache: [i32; 4],
    pub costdiff: floatX,
    pub cost: floatX,
}

#[derive(Copy, Clone, Debug)]
pub struct StartPosQueue {
    pub q_: [PosData; 8],
    pub idx_: usize,
    /// manchego: for the entries from the front: the first with the same distance cache
    /// (`share_caches`)
    first_: [u8; 8],
    /// manchego: whether an entry came since `share_caches`
    pushed_: bool,
}
impl Default for StartPosQueue {
    #[inline(always)]
    fn default() -> Self {
        StartPosQueue {
            q_: [PosData {
                pos: 0,
                distance_cache: [0; 4],
                costdiff: 0.0,
                cost: 0.0,
            }; 8],
            idx_: 0,
            first_: [0; 8],
            pushed_: false,
        }
    }
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    fn try_init(
        m: &mut AllocF,
        dist: &BrotliDistanceParams,
        num_bytes: usize,
    ) -> Result<Self, AllocError> {
        let literal_count = num_bytes.checked_add(2).ok_or(AllocError)?;
        let distance_count = if dist.alphabet_size == 0 {
            0
        } else {
            num_bytes
                .checked_add(dist.alphabet_size as usize)
                .ok_or(AllocError)?
        };
        let literal_costs = try_alloc_cell(m, literal_count)?;
        let cost_dist = match try_alloc_cell(m, distance_count) {
            Ok(memory) => memory,
            Err(AllocError) => {
                m.free_cell(literal_costs);
                return Err(AllocError);
            }
        };
        Ok(Self {
            num_bytes_: num_bytes,
            cost_cmd_: [0.0; BROTLI_NUM_COMMAND_SYMBOLS],
            min_cost_cmd_: 0.0,
            literal_costs_: literal_costs,
            cost_dist_: cost_dist,
            distance_histogram_size: min(
                dist.alphabet_size,
                BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE as u32,
            ),
        })
    }

    fn set_from_literal_costs(
        &mut self,
        position: usize,
        ringbuffer: &[u8],
        ringbuffer_mask: usize,
    ) {
        let literal_costs = self.literal_costs_.slice_mut();
        let mut literal_carry: floatX = 0.0;
        let cost_dist = self.cost_dist_.slice_mut();
        let cost_cmd = &mut self.cost_cmd_[..];
        let num_bytes: usize = self.num_bytes_;
        BrotliEstimateBitCostsForLiterals(
            position,
            num_bytes,
            ringbuffer_mask,
            ringbuffer,
            &mut literal_costs[1..],
        );
        literal_costs[0] = 0.0 as (floatX);
        for i in 0usize..num_bytes {
            literal_carry = literal_carry + literal_costs[i.wrapping_add(1)];
            literal_costs[i.wrapping_add(1)] = literal_costs[i] + literal_carry;
            literal_carry -= literal_costs[i.wrapping_add(1)] - literal_costs[i];
        }
        for i in 0..BROTLI_NUM_COMMAND_SYMBOLS {
            cost_cmd[i] = FastLog2(11 + i as u64);
        }
        for i in 0usize..self.distance_histogram_size as usize {
            cost_dist[i] = FastLog2((20u64).wrapping_add(i as (u64))) as (floatX);
        }
        self.min_cost_cmd_ = FastLog2(11) as (floatX);
    }
}

pub fn StitchToPreviousBlockH10<
    AllocU32: Allocator<u32>,
    Buckets: Allocable<u32, AllocU32> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    handle: &mut H10<AllocU32, Buckets, Params>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
) where
    Buckets: PartialEq<Buckets>,
{
    if (num_bytes >= handle.HashTypeLength() - 1
        && position >= Params::max_tree_comp_length() as usize)
    {
        /* Store the last `MAX_TREE_COMP_LENGTH - 1` positions in the hasher.
        These could not be calculated before, since they require knowledge
        of both the previous and the current block. */
        let i_start = position - Params::max_tree_comp_length() as usize;
        let i_end = min(position, i_start.wrapping_add(num_bytes));
        for i in i_start..i_end {
            /* Maximum distance is window size - 16, see section 9.1. of the spec.
            Furthermore, we have to make sure that we don't look further back
            from the start of the next block than the window size, otherwise we
            could access already overwritten areas of the ring-buffer. */
            let max_backward = handle.window_mask_ - max(BROTLI_WINDOW_GAP - 1, position - i);
            let mut _best_len = 0;
            /* We know that i + MAX_TREE_COMP_LENGTH <= position + num_bytes, i.e. the
            end of the current block and that we have at least
            MAX_TREE_COMP_LENGTH tail in the ring-buffer. */
            StoreAndFindMatchesH10(
                handle,
                ringbuffer,
                i,
                ringbuffer_mask,
                ringbuffer_break,
                <Params as H10Params>::max_tree_comp_length() as usize,
                max_backward,
                &mut _best_len,
                &mut [],
            );
        }
    }
}

/// manchego: the positions up to 63 back that have a position's first two bytes, the nearest first:
/// chains over a hash of the two bytes, for FindAllMatchesH10. Made once per parse.
struct PairChains {
    /// per hash: the last position with it
    last: [u32; 1 << PAIR_HASH_BITS],
    /// per position mod 64: how far back the one before it with its hash is (64: none so near)
    back: [u8; 64],
    /// the next position to add
    next: usize,
}

const PAIR_HASH_BITS: u32 = 10;

impl PairChains {
    fn new(position: usize) -> Self {
        let next = position.saturating_sub(63);
        PairChains {
            last: [(next as u32).wrapping_sub(64); 1 << PAIR_HASH_BITS],
            back: [64; 64],
            next,
        }
    }

    /// Adds the positions up to `cur_ix` and returns how far back the one before it with its hash is
    /// (64: none so near).
    #[inline(always)]
    fn add(&mut self, data: &[u8], ring_buffer_mask: usize, cur_ix: usize) -> usize {
        // positions the parse skipped: only the last 63 matter
        let mut ix = max(self.next, cur_ix.saturating_sub(63));
        self.next = cur_ix.wrapping_add(1);
        loop {
            let at = ix & ring_buffer_mask;
            let pair = u32::from(data[at]) | u32::from(data[at + 1]) << 8;
            let key = (pair.wrapping_mul(0x9E37_79B1) >> (32 - PAIR_HASH_BITS)) as usize;
            let back = min((ix as u32).wrapping_sub(self.last[key]), 64);
            self.last[key] = ix as u32;
            self.back[ix & 63] = back as u8;
            if ix >= cur_ix {
                return back as usize;
            }
            ix += 1;
        }
    }
}

fn FindAllMatchesH10<
    AllocU32: Allocator<u32>,
    Buckets: Allocable<u32, AllocU32> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    handle: &mut H10<AllocU32, Buckets, Params>,
    dictionary: Option<&BrotliDictionary>,
    data: &[u8],
    ring_buffer_mask: usize,
    ring_buffer_break: Option<core::num::NonZeroUsize>,
    cur_ix: usize,
    max_length: usize,
    max_backward: usize,
    gap: usize,
    params: &BrotliEncoderParams,
    pairs: &mut PairChains,
    matches: &mut [u64],
) -> usize
where
    Buckets: PartialEq<Buckets>,
{
    let mut matches_offset = 0usize;
    let cur_ix_masked: usize = cur_ix & ring_buffer_mask;
    let mut best_len: usize = 1usize;
    let short_match_max_backward: usize = (if params.quality != 11i32 {
        16i32
    } else {
        64i32
    }) as usize;
    let mut dict_matches = [kInvalidMatch; BROTLI_MAX_STATIC_DICTIONARY_MATCH_LEN + 1];
    // manchego: the stock loop looked at every position back to `max_back` for these two bytes; the
    // chain has those that can have them, in the same order (never position 0, as in stock)
    let max_back = min(
        min(short_match_max_backward - 1, max_backward),
        cur_ix.saturating_sub(1),
    );
    let mut backward: usize = pairs.add(data, ring_buffer_mask, cur_ix);
    while backward <= max_back && best_len <= 2 {
        let prev_ix: usize = cur_ix.wrapping_sub(backward);
        let step = usize::from(pairs.back[prev_ix & 63]);
        let prev_ix: usize = prev_ix & ring_buffer_mask;
        if data[cur_ix_masked] == data[prev_ix]
            && data[cur_ix_masked.wrapping_add(1)] == data[prev_ix.wrapping_add(1)]
        {
            let len = fix_unbroken_len(
                FindMatchLengthWithLimit(&data[prev_ix..], &data[cur_ix_masked..], max_length),
                prev_ix,
                cur_ix_masked,
                ring_buffer_break,
            );
            if len > best_len {
                best_len = len;
                BackwardMatchMut(&mut matches[matches_offset]).init(backward, len);
                matches_offset += 1;
            }
        }
        backward += step;
    }
    if best_len < max_length {
        let loc_offset = StoreAndFindMatchesH10(
            handle,
            data,
            cur_ix,
            ring_buffer_mask,
            ring_buffer_break,
            max_length,
            max_backward,
            &mut best_len,
            matches.split_at_mut(matches_offset).1,
        );
        matches_offset += loc_offset;
    }
    {
        let minlen = max(4, best_len.wrapping_add(1));
        // manchego: no word is that long
        if minlen > min(BROTLI_MAX_STATIC_DICTIONARY_MATCH_LEN, max_length) {
            return matches_offset;
        }
        if dictionary.is_some()
            && BrotliFindAllStaticDictionaryMatches(
                dictionary.unwrap(),
                &data[cur_ix_masked..],
                minlen,
                max_length,
                &mut dict_matches[..],
            ) != 0
        {
            assert!(params.use_dictionary);
            let maxlen = min(37, max_length);
            for l in minlen..=maxlen {
                let dict_id: u32 = dict_matches[l];
                if dict_id < kInvalidMatch {
                    let distance: usize = max_backward
                        .wrapping_add(gap)
                        .wrapping_add((dict_id >> 5) as usize)
                        .wrapping_add(1);
                    if distance <= params.dist.max_distance {
                        BackwardMatchMut(&mut matches[matches_offset]).init_dictionary(
                            distance,
                            l,
                            (dict_id & 31u32) as usize,
                        );
                        matches_offset += 1;
                    }
                }
            }
        }
    }
    matches_offset
}

impl BackwardMatch {
    #[inline(always)]
    fn length(&self) -> usize {
        (self.length_and_code() >> 5) as usize
    }
}

#[inline(always)]
fn MaxZopfliCandidates(params: &BrotliEncoderParams) -> usize {
    if params.quality <= 10i32 { 1 } else { params.zopfli_candidates }
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    #[inline(always)]
    fn get_literal_costs(&self, from: usize, to: usize) -> floatX {
        self.literal_costs_.slice()[to] - self.literal_costs_.slice()[from]
    }
}

/// manchego: the last four distances of the path to the node at `pos`: its start's, with its own in
/// front if it is a new one. A command starts only at a node that EvaluateNode has put in the queue,
/// so the start's are known (stock walked back over the commands for them).
#[inline(always)]
fn DistanceCacheAt(
    block_start: usize,
    pos: usize,
    max_backward: usize,
    gap: usize,
    starting_dist_cache: &[i32],
    nodes: &[ZopfliNode],
) -> [i32; 4] {
    if pos == 0 {
        let c = &starting_dist_cache[..4];
        return [c[0], c[1], c[2], c[3]];
    }
    let node = &nodes[pos];
    let clen: usize = node.copy_length() as usize;
    let ilen: usize = node.dcode_insert_length as usize & 0x07ff_ffff;
    let dist: usize = node.copy_distance() as usize;
    let c = nodes[pos.wrapping_sub(clen).wrapping_sub(ilen)].distance_cache;
    if dist.wrapping_add(clen) <= block_start.wrapping_add(pos).wrapping_add(gap)
        && dist <= max_backward.wrapping_add(gap)
        && node.distance_code() > 0
    {
        [dist as i32, c[0], c[1], c[2]]
    } else {
        c
    }
}

impl StartPosQueue {
    #[inline(always)]
    fn size(&self) -> usize {
        min(self.idx_, 8)
    }

    /// manchego: a new entry goes in front and moves back past every entry with a smaller
    /// costdiff, as the stock bubble pass moved it: the entries behind it are always in costdiff
    /// order (each push keeps them so, and the costs are finite), so that pass swapped only the new
    /// entry. The entries it passes move forward one place, and the new one's place is returned for
    /// the caller to fill: the stock code built it on the stack, copied it in and read it straight
    /// back for the swaps, a store-forwarding stall on every push.
    fn push_slot(&mut self, costdiff: floatX) -> &mut PosData {
        self.pushed_ = true;
        let base: usize = !self.idx_ & 7usize;
        self.idx_ = self.idx_.wrapping_add(1);
        let len: usize = self.size();
        let q: &mut [PosData; 8] = &mut self.q_;
        let mut at: usize = 0;
        while at + 1 < len && costdiff > q[(base + at + 1) & 7].costdiff {
            q[(base + at) & 7] = q[(base + at + 1) & 7];
            at += 1;
        }
        &mut q[(base + at) & 7]
    }
}

#[inline(always)]
fn EvaluateNode<AllocF: Allocator<floatX>>(
    block_start: usize,
    pos: usize,
    max_backward_limit: usize,
    gap: usize,
    starting_dist_cache: &[i32],
    model: &ZopfliCostModel<AllocF>,
    queue: &mut StartPosQueue,
    costs: &[floatX],
    nodes: &mut [ZopfliNode],
) {
    let node_cost: floatX = costs[pos];
    let literal_cost = model.get_literal_costs(0, pos);
    if node_cost <= literal_cost {
        let distance_cache = DistanceCacheAt(
            block_start,
            pos,
            max_backward_limit,
            gap,
            starting_dist_cache,
            nodes,
        );
        nodes[pos].distance_cache = distance_cache;
        let costdiff = node_cost - literal_cost;
        *queue.push_slot(costdiff) = PosData {
            pos,
            distance_cache,
            costdiff,
            cost: node_cost,
        };
    }
}

impl StartPosQueue {
    #[inline(always)]
    fn at(&self, k: usize) -> &PosData {
        &self.q_[k.wrapping_sub(self.idx_) & 7usize]
    }

    /// manchego: which of the first `num` entries share a distance cache.
    #[inline(always)]
    fn share_caches(&mut self, num: usize) {
        if !self.pushed_ {
            return;
        }
        self.pushed_ = false;
        for k in 1..num {
            let cache = self.at(k).distance_cache;
            let mut first = k;
            for f in (0..k).rev() {
                first = if self.at(f).distance_cache == cache { f } else { first };
            }
            self.first_[k & 7] = first as u8;
        }
    }
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    #[inline(always)]
    fn get_min_cost_cmd(&self) -> floatX {
        self.min_cost_cmd_
    }
}

/// manchego: LANES flags as bits, from the lowest (compiled to one compare and a move).
#[inline(always)]
fn Flags(flag: impl Fn(usize) -> bool) -> u32 {
    let mut bits = 0;
    for k in 0..LANES {
        bits |= (flag(k) as u32) << k;
    }
    bits
}

/// manchego: the flags of the first `n` lanes (all of them if there are no more than that).
#[inline(always)]
fn FirstLanes(n: usize) -> u32 {
    (1 << min(n, LANES)) - 1
}

/// The first copy length whose node costs more than `start_cost`, and one bit more from each of the
/// lengths 10, 14, 22, 38... on.
#[inline(always)]
fn ComputeMinimumCopyLength(start_cost: floatX, costs: &[floatX], pos: usize) -> usize {
    let mut min_cost: floatX = start_cost;
    let mut len: usize = 2usize;
    let mut next_len_bucket: usize = 4usize;
    let mut next_len_offset: usize = 10usize;
    // manchego: LANES at a time; the infinite costs past the last node end it
    loop {
        let at = &costs[pos + len..][..LANES];
        let n = next_len_offset - len;
        let above = Flags(|k| at[k] > min_cost) & FirstLanes(n);
        if above != 0 {
            return len + above.trailing_zeros() as usize;
        }
        len += min(n, LANES);
        if len == next_len_offset {
            min_cost += 1.0;
            next_len_offset = next_len_offset.wrapping_add(next_len_bucket);
            next_len_bucket = next_len_bucket.wrapping_mul(2);
        }
    }
}
#[inline(always)]
fn GetInsertExtra(inscode: u16) -> u32 {
    kInsExtra[(inscode as usize)]
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    #[inline(always)]
    fn get_distance_cost(&self, distcode: usize) -> floatX {
        self.cost_dist_.slice()[distcode]
    }
}

#[inline(always)]
fn GetCopyExtra(copycode: u16) -> u32 {
    kCopyExtra[(copycode as usize)]
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    #[inline(always)]
    fn get_command_cost(&self, cmdcode: u16) -> floatX {
        self.cost_cmd_[cmdcode as usize]
    }
}

/// manchego: the copy lengths the cost tables have (MaxZopfliLen's and shorter), those with a copy
/// length code below 20 (kCopyBase).
const TABLE_LENS: usize = 326;

type CostsByLen = [floatX; TABLE_LENS + LANES];

/// manchego: a pass's costs by copy length, so that LANES lengths are costed at once.
struct LengthCosts {
    /// the extra bits
    extra: CostsByLen,
    /// the command's cost with each insert length code; a row is filled when its code first comes
    command: [CostsByLen; 24],
    /// the same at the last distance, for the insert length codes below 8: the lengths below
    /// LAST_LENS have commands of their own there, without a distance code
    last: [CostsByLen; 8],
    filled: [bool; 24],
}

/// The copy lengths with a copy length code below 16.
const LAST_LENS: usize = 70;

impl LengthCosts {
    /// The copy lengths with a code (below 20).
    #[inline(always)]
    fn lengths_of(copycode: usize) -> core::ops::Range<usize> {
        kCopyBase[copycode] as usize..kCopyBase[copycode + 1] as usize
    }

    fn new() -> Self {
        let mut extra = [0.0; TABLE_LENS + LANES];
        for code in 0..20 {
            extra[Self::lengths_of(code)].fill(GetCopyExtra(code as u16) as floatX);
        }
        LengthCosts {
            extra,
            command: [[0.0; TABLE_LENS + LANES]; 24],
            last: [[0.0; TABLE_LENS + LANES]; 8],
            filled: [false; 24],
        }
    }

    #[inline(never)]
    fn fill<AllocF: Allocator<floatX>>(&mut self, inscode: usize, model: &ZopfliCostModel<AllocF>) {
        self.filled[inscode] = true;
        for code in 0..20 {
            let cost = |last| {
                model.get_command_cost(combine_length_codes(inscode as u16, code as u16, last))
            };
            self.command[inscode][Self::lengths_of(code)].fill(cost(false));
            if inscode < 8 && code < 16 {
                self.last[inscode][Self::lengths_of(code)].fill(cost(true));
            }
        }
    }
}

/// manchego: a copy UpdateNodes offers to the nodes after its position: from the start position
/// `start`, at the distance `dist`, `short_code` its distance code + 1 for a distance-cache probe
/// (0 for a match).
#[derive(Clone, Copy)]
struct Offer {
    pos: usize,
    start: usize,
    dist: usize,
    short_code: usize,
}

impl Offer {
    /// The node `len` bytes on is this copy's.
    #[inline(always)]
    fn take(
        &self,
        costs: &mut [floatX],
        nodes: &mut [ZopfliNode],
        len: usize,
        len_code: usize,
        cost: floatX,
    ) {
        let next = &mut nodes[self.pos.wrapping_add(len)];
        next.length =
            (len | len.wrapping_add(9u32 as usize).wrapping_sub(len_code) << 25) as u32;
        next.distance = self.dist as u32;
        next.dcode_insert_length =
            self.pos.wrapping_sub(self.start) as u32 | (self.short_code << 27) as u32;
        costs[self.pos.wrapping_add(len)] = cost;
    }

    /// Offers one length, with the cost of `len_code`'s command; returns it if taken, or 0.
    #[inline(always)]
    fn one<AllocF: Allocator<floatX>>(
        &self,
        costs: &mut [floatX],
        nodes: &mut [ZopfliNode],
        len: usize,
        len_code: usize,
        base: floatX,
        inscode: u16,
        model: &ZopfliCostModel<AllocF>,
    ) -> usize {
        let copycode: u16 = GetCopyLengthCode(len_code);
        let cost: floatX = base
            + GetCopyExtra(copycode) as (floatX)
            + model.get_command_cost(combine_length_codes(inscode, copycode, false));
        if cost < costs[self.pos.wrapping_add(len)] {
            self.take(costs, nodes, len, len_code, cost);
            len
        } else {
            0
        }
    }

    /// Offers the lengths `from..=to` at `base` plus each length's `extra` and `command` cost;
    /// returns the longest taken, or 0. The sums are added in stock's order: they round the same.
    #[inline(always)]
    fn lengths(
        &self,
        costs: &mut [floatX],
        nodes: &mut [ZopfliNode],
        from: usize,
        to: usize,
        base: floatX,
        extra: &CostsByLen,
        command: &CostsByLen,
    ) -> usize {
        let mut result = 0;
        let mut len = from;
        while len <= to {
            let mut cost = [0.0 as floatX; LANES];
            let sums = extra[len..][..LANES].iter().zip(&command[len..][..LANES]);
            for (c, (&extra, &command)) in cost.iter_mut().zip(sums) {
                *c = base + extra + command;
            }
            let at = &costs[self.pos + len..][..LANES];
            let mut less = Flags(|k| cost[k] < at[k]) & FirstLanes(to + 1 - len);
            while less != 0 {
                let k = less.trailing_zeros() as usize;
                less &= less - 1;
                self.take(costs, nodes, len + k, len + k, cost[k & (LANES - 1)]);
                result = len + k;
            }
            len += LANES;
        }
        result
    }
}

impl BackwardMatch {
    #[inline(always)]
    fn length_code(&self) -> usize {
        let code = (self.length_and_code() & 31u32) as usize;
        if code != 0 {
            code
        } else {
            self.length()
        }
    }
}

/// manchego: a distance-cache probe that found a longer copy: the probe's index, its distance and
/// the copy's length.
#[derive(Clone, Copy, Default)]
struct ProbeHit {
    j: u8,
    backward: usize,
    len: usize,
}

/// manchego: what UpdateNodes keeps from position to position: its distance-cache probes at this
/// one, per queue entry whose distance cache is the first of its kind
/// (`hits[ranges[k].0..ranges[k].1]`), and the pass's cost tables. Made once per parse.
struct Scratch {
    ranges: [(usize, usize); 8],
    hits: [ProbeHit; 8 * 16],
    /// the codes of the short insert lengths
    insert_codes: [u8; 128],
    /// each match's distance symbol, from the first candidate for the second
    symbols: [u16; MAX_NUM_MATCHES_H10],
    by_len: LengthCosts,
}

impl Scratch {
    fn new() -> Self {
        let mut insert_codes = [0; 128];
        for (len, code) in insert_codes.iter_mut().enumerate() {
            *code = GetInsertLengthCode(len) as u8;
        }
        Scratch {
            ranges: [(0, 0); 8],
            hits: [ProbeHit::default(); 8 * 16],
            insert_codes,
            symbols: [0; MAX_NUM_MATCHES_H10],
            by_len: LengthCosts::new(),
        }
    }
}

/// manchego: the probes that try the distances d + 3 to d - 3 around the cache's first distance d
/// (kDistanceCacheIndex, kDistanceCacheOffset), as bits; entry m has those of the bits set in m,
/// bit 0 for d + 3. The second distance's are the same moved: probe 0 is its 1, probes 4 to 9 its
/// 10 to 15.
static kProbesAround: [u16; 128] = probes_around();

const fn probes_around() -> [u16; 128] {
    let probes = [9, 7, 5, 0, 4, 6, 8];
    let mut table = [0u16; 128];
    let mut m = 0;
    while m < 128 {
        let mut k = 0;
        while k < 7 {
            if m >> k & 1 == 1 {
                table[m] |= 1 << probes[k];
            }
            k += 1;
        }
        m += 1;
    }
    table
}

/// manchego: the probes of a distance cache that can find a copy longer than `best_len` (1 or
/// more), as bits: those where the two bytes that end at `end`, `best_len` past the position, are
/// also at the probe's distance back (and now and then one more, a borrow of the subtraction). The
/// seven distances around each of the first two are compared at once, in one load of eight bytes.
/// None where a load would cross the start or the end of the buffer.
#[inline(always)]
fn ProbesWithPair(ringbuffer: &[u8], end: usize, distance_cache: &[i32; 4]) -> Option<u32> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let two = |d: i32| {
        let at = end.wrapping_sub(d as usize).wrapping_sub(1);
        let b = ringbuffer.get(at..at.wrapping_add(2))?;
        Some(u16::from(b[0]) | u16::from(b[1]) << 8)
    };
    let pair = two(0)?;
    let first = u64::from(pair & 0xff) * ONES;
    let second = u64::from(pair >> 8) * ONES;
    let around = |d: i32| {
        let at = end.wrapping_sub(d as usize).wrapping_sub(4);
        let x = BROTLI_UNALIGNED_LOAD64(ringbuffer.get(at..at.wrapping_add(8))?);
        // byte k is 0 if the pair is at the bytes k and k + 1, the distance d + 3 - k
        let differ = (x ^ first) | (x ^ second) >> 8;
        // the high bit of each byte that is 0, then those bits side by side
        let zeros = differ.wrapping_sub(ONES) & !differ & (ONES << 7);
        let bits = (zeros >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        Some(u32::from(kProbesAround[bits as usize & 127]))
    };
    let p0 = around(distance_cache[0])?;
    let p1 = around(distance_cache[1])?;
    let p2 = (two(distance_cache[2])? == pair) as u32;
    let p3 = (two(distance_cache[3])? == pair) as u32;
    Some(p0 | (p1 & 1) << 1 | (p1 & 0x3f0) << 6 | p2 << 2 | p3 << 3)
}

/// manchego: UpdateNodes' 16 distance-cache probes for one distance cache, in its order: each
/// probe whose copy is longer than the longest so far (starting at `best_len`) is a hit, written to
/// `hits`; returns their count. The same checks as the loop it came from, each made only when its
/// inputs change: the continuation byte and the ring buffer's end move only with `best_len`. Only
/// the probes that can be a hit are looked at (ProbesWithPair).
// not inlined: in UpdateNodes its loop ran out of registers
#[inline(never)]
fn ProbeDistanceCache(
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    cur_ix: usize,
    max_distance: usize,
    max_len: usize,
    mut best_len: usize,
    distance_cache: &[i32; 4],
    mut probes: u32,
    hits: &mut [ProbeHit],
) -> usize {
    let cur_ix_masked: usize = cur_ix & ringbuffer_mask;
    let mut num_hits = 0;
    let mut continuation: u8 = ringbuffer[cur_ix_masked.wrapping_add(best_len)];
    if cur_ix_masked.wrapping_add(best_len) > ringbuffer_mask {
        return 0;
    }
    while probes != 0 {
        let j = probes.trailing_zeros() as usize;
        probes &= probes - 1;
        let backward: usize = (distance_cache[(kDistanceCacheIndex[j] as usize) & 3]
            + i32::from(kDistanceCacheOffset[j])) as usize;
        let mut prev_ix: usize = cur_ix.wrapping_sub(backward);
        if backward > max_distance || prev_ix >= cur_ix {
            continue;
        }
        prev_ix &= ringbuffer_mask;
        if prev_ix.wrapping_add(best_len) > ringbuffer_mask
            || continuation != ringbuffer[prev_ix.wrapping_add(best_len)]
        {
            continue;
        }
        let len = fix_unbroken_len(
            FindMatchLengthWithLimit(&ringbuffer[prev_ix..], &ringbuffer[cur_ix_masked..], max_len),
            prev_ix,
            cur_ix_masked,
            ringbuffer_break,
        );
        if len > best_len {
            hits[num_hits] = ProbeHit { j: j as u8, backward, len };
            num_hits += 1;
            best_len = len;
            if j == 15 {
                break;
            }
            // the checks at the top of the next probe, which only `best_len` changes
            if best_len >= max_len {
                break;
            }
            continuation = ringbuffer[cur_ix_masked.wrapping_add(best_len)];
            if cur_ix_masked.wrapping_add(best_len) > ringbuffer_mask {
                break;
            }
        }
    }
    num_hits
}

fn UpdateNodes<AllocF: Allocator<floatX>>(
    num_bytes: usize,
    block_start: usize,
    pos: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    max_backward_limit: usize,
    starting_dist_cache: &[i32],
    num_matches: usize,
    matches: &[u64],
    model: &ZopfliCostModel<AllocF>,
    queue: &mut StartPosQueue,
    scratch: &mut Scratch,
    costs: &mut [floatX],
    nodes: &mut [ZopfliNode],
) -> usize {
    let cur_ix: usize = block_start.wrapping_add(pos);
    let max_distance: usize = min(cur_ix, max_backward_limit);
    let max_len: usize = num_bytes.wrapping_sub(pos);
    let max_zopfli_len: usize = MaxZopfliLen(params);
    let min_len: usize;
    let mut result: usize = 0usize;
    let gap: usize = 0usize;
    EvaluateNode(
        block_start,
        pos,
        max_backward_limit,
        gap,
        starting_dist_cache,
        model,
        queue,
        costs,
        nodes,
    );
    {
        let posdata = queue.at(0);
        let min_cost =
            posdata.cost + model.get_min_cost_cmd() + model.get_literal_costs(posdata.pos, pos);
        min_len = ComputeMinimumCopyLength(min_cost, costs, pos);
    }

    // manchego: the distance-cache probes depend only on the candidate's distance cache (and on
    // this position), not on its cost, and the candidates often share one. Each distinct cache is
    // probed once; its hits are replayed with each candidate's own cost, in the same order, so the
    // nodes get the same updates as when every candidate probes (vendor/brotli/MANCHEGO.md).
    let candidates = min(MaxZopfliCandidates(params), queue.size());
    queue.share_caches(candidates);
    let mut num_hits: usize = 0;
    if min_len > max_len {
        return 0;
    }
    for k in 0..candidates {
        if usize::from(queue.first_[k & 7]) == k {
            let from = num_hits;
            let distance_cache = &queue.at(k).distance_cache;
            let best_len = min_len - 1;
            // past the ring buffer's end its positions wrap: every probe can be a hit
            let probes = if cur_ix <= ringbuffer_mask {
                ProbesWithPair(ringbuffer, cur_ix + best_len, distance_cache).unwrap_or(0xffff)
            } else {
                0xffff
            };
            if probes != 0 {
                num_hits += ProbeDistanceCache(
                    ringbuffer,
                    ringbuffer_mask,
                    ringbuffer_break,
                    cur_ix,
                    max_distance, // the stock loop's two checks, with gap and without: gap is 0
                    max_len,
                    best_len,
                    distance_cache,
                    probes,
                    &mut scratch.hits[num_hits..num_hits + 16],
                );
            }
            scratch.ranges[k & 7] = (from, num_hits);
        }
    }
    // no copy of min_len bytes or more: nothing to offer
    if num_hits == 0
        && (num_matches == 0 || BackwardMatch(matches[num_matches - 1]).length() < min_len)
    {
        return 0;
    }
    let by_len = &mut scratch.by_len;
    for k in 0..candidates {
        let (hits_from, hits_to) = scratch.ranges[usize::from(queue.first_[k & 7]) & 7];
        // only the first two candidates try the matches
        if k >= 2 && hits_from == hits_to {
            if num_hits == 0 {
                break;
            }
            continue;
        }
        let posdata = queue.at(k);
        let start: usize = posdata.pos;
        let insert_len: usize = pos.wrapping_sub(start);
        let inscode: u16 = match scratch.insert_codes.get(insert_len) {
            Some(&code) => u16::from(code),
            None => GetInsertLengthCode(insert_len),
        };
        let row = usize::from(inscode);
        let start_costdiff: floatX = posdata.costdiff;
        let base_cost: floatX =
            start_costdiff + GetInsertExtra(inscode) as (floatX) + model.get_literal_costs(0, pos);
        if !by_len.filled[row] {
            by_len.fill(row, model);
        }
        let mut best_len: usize = min_len.wrapping_sub(1);
        for hit in &scratch.hits[hits_from..hits_to] {
            let (j, backward, len) = (hit.j as usize, hit.backward, hit.len);
            let dist_cost = base_cost + model.get_distance_cost(j);
            let copy = Offer { pos, start, dist: backward, short_code: j + 1 };
            let mut from = best_len + 1;
            best_len = len;
            if j == 0 && row < 8 && from < LAST_LENS {
                // commands without a distance code
                let to = min(len, LAST_LENS - 1);
                let command = &by_len.last[row];
                let taken =
                    copy.lengths(costs, nodes, from, to, base_cost, &by_len.extra, command);
                result = max(result, taken);
                from = to + 1;
            }
            let to = min(len, TABLE_LENS - 1);
            if from <= to {
                let command = &by_len.command[row];
                let taken =
                    copy.lengths(costs, nodes, from, to, dist_cost, &by_len.extra, command);
                result = max(result, taken);
            }
            for l in max(from, TABLE_LENS)..=len {
                result = max(result, copy.one(costs, nodes, l, l, dist_cost, inscode, model));
            }
        }

        if k >= 2 {
            continue;
        }

        let mut len: usize = min_len;
        for j in 0usize..num_matches {
            let match_ = BackwardMatch(matches[j]);
            let max_match_len = match_.length();
            if len > max_match_len {
                continue;
            }
            let dist: usize = match_.distance() as usize;
            let is_dictionary_match = dist > max_distance.wrapping_add(gap);
            if k == 0 {
                PrefixEncodeCopyDistance(
                    dist.wrapping_add(16).wrapping_sub(1),
                    params.dist.num_direct_distance_codes as usize,
                    u64::from(params.dist.distance_postfix_bits),
                    &mut scratch.symbols[j],
                    &mut 0,
                );
            }
            let dist_symbol: u16 = scratch.symbols[j];
            let distnumextra: u32 = u32::from(dist_symbol) >> 10;
            let dist_cost = base_cost
                + (distnumextra as floatX)
                + model.get_distance_cost((dist_symbol as i32 & 0x03ff) as usize);
            let copy = Offer { pos, start, dist, short_code: 0 };
            let taken = if is_dictionary_match || max_match_len > max_zopfli_len {
                // its longest length alone
                let len_code = if is_dictionary_match {
                    match_.length_code()
                } else {
                    max_match_len
                };
                copy.one(costs, nodes, max_match_len, len_code, dist_cost, inscode, model)
            } else {
                let (extra, command) = (&by_len.extra, &by_len.command[row]);
                copy.lengths(costs, nodes, len, max_match_len, dist_cost, extra, command)
            };
            result = max(result, taken);
            len = max_match_len + 1;
        }
    }
    result
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    #[inline(always)]
    fn cleanup(&mut self, m: &mut AllocF) {
        m.free_cell(core::mem::take(&mut self.literal_costs_));
        m.free_cell(core::mem::take(&mut self.cost_dist_));
    }
}

impl ZopfliNode {
    #[inline(always)]
    fn command_length(&self) -> u32 {
        self.copy_length()
            .wrapping_add(self.dcode_insert_length & 0x07ff_ffff)
    }
}

/// manchego: the last node the parse reached: literals follow it.
#[inline(always)]
fn LastNode(num_bytes: usize, costs: &[floatX]) -> usize {
    let mut index: usize = num_bytes;
    while costs[index] >= kInfinity {
        index -= 1;
    }
    index
}

#[inline(always)]
fn ComputeShortestPathFromNodes(
    num_bytes: usize,
    costs: &[floatX],
    nodes: &mut [ZopfliNode],
) -> usize {
    let mut index: usize = LastNode(num_bytes, costs);
    let mut num_commands: usize = 0usize;
    nodes[index].next = !(0u32);
    while index != 0 {
        let len = nodes[index].command_length() as usize;
        index = index.wrapping_sub(len);
        nodes[index].next = len as u32;
        num_commands = num_commands.wrapping_add(1);
    }
    num_commands
}

const MAX_NUM_MATCHES_H10: usize = 128;
/// Finds the cheapest parse of `num_bytes` bytes into `nodes` and returns its command count.
///
/// `nodes` must hold at least `num_bytes + 1` entries, of any contents; a shorter slice panics. If
/// the cost model or the nodes' costs cannot be allocated, this returns 0 and marks `nodes[0]` as
/// the end of the path, so the caller emits the whole range as literals.
pub fn BrotliZopfliComputeShortestPath<
    AllocU32: Allocator<u32>,
    Buckets: Allocable<u32, AllocU32> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
    AllocF: Allocator<floatX>,
>(
    m: &mut AllocF,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    max_backward_limit: usize,
    dist_cache: &[i32],
    handle: &mut H10<AllocU32, Buckets, Params>,
    nodes: &mut [ZopfliNode],
) -> usize
where
    Buckets: PartialEq<Buckets>,
{
    try_compute_shortest_path(
        m,
        dictionary,
        num_bytes,
        position,
        ringbuffer,
        ringbuffer_mask,
        ringbuffer_break,
        params,
        max_backward_limit,
        dist_cache,
        handle,
        nodes,
    )
    .unwrap_or_else(|_| {
        if let Some(start) = nodes.first_mut() {
            start.next = u32::MAX;
        }
        0
    })
}

fn try_compute_shortest_path<
    AllocU32: Allocator<u32>,
    Buckets: Allocable<u32, AllocU32> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
    AllocF: Allocator<floatX>,
>(
    m: &mut AllocF,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    max_backward_limit: usize,
    dist_cache: &[i32],
    handle: &mut H10<AllocU32, Buckets, Params>,
    nodes: &mut [ZopfliNode],
) -> Result<usize, AllocError>
where
    Buckets: PartialEq<Buckets>,
{
    let max_zopfli_len: usize = MaxZopfliLen(params);
    let mut queue: StartPosQueue;
    let mut matches = [0; MAX_NUM_MATCHES_H10];
    let store_end: usize = if num_bytes >= STORE_LOOKAHEAD_H_10 {
        position
            .wrapping_add(num_bytes)
            .wrapping_sub(STORE_LOOKAHEAD_H_10)
            .wrapping_add(1)
    } else {
        position
    };
    let mut i: usize;
    let gap: usize = 0usize;
    let lz_matches_offset: usize = 0usize;
    (nodes[0]).length = 0u32;
    let mut model = ZopfliCostModel::try_init(m, &params.dist, num_bytes)?;
    let mut costs_mem = match try_alloc_node_costs(m, num_bytes) {
        Ok(memory) => memory,
        Err(AllocError) => {
            model.cleanup(m);
            return Err(AllocError);
        }
    };
    let costs = costs_mem.slice_mut();
    InitNodeCosts(costs, num_bytes);
    model.set_from_literal_costs(position, ringbuffer, ringbuffer_mask);
    queue = StartPosQueue::default();
    let mut scratch = Scratch::new();
    let mut pairs = PairChains::new(position);
    i = 0usize;
    while i.wrapping_add(handle.HashTypeLength()).wrapping_sub(1) < num_bytes {
        {
            let pos: usize = position.wrapping_add(i);
            let max_distance: usize = min(pos, max_backward_limit);
            let mut skip: usize;
            let mut num_matches: usize = FindAllMatchesH10(
                handle,
                dictionary,
                ringbuffer,
                ringbuffer_mask,
                ringbuffer_break,
                pos,
                num_bytes.wrapping_sub(i),
                max_distance,
                gap,
                params,
                &mut pairs,
                &mut matches[lz_matches_offset..],
            );
            if num_matches > 0
                && BackwardMatch(matches[num_matches.wrapping_sub(1)]).length() > max_zopfli_len
            {
                matches[0] = matches[num_matches.wrapping_sub(1)];
                num_matches = 1usize;
            }
            skip = UpdateNodes(
                num_bytes,
                position,
                i,
                ringbuffer,
                ringbuffer_mask,
                ringbuffer_break,
                params,
                max_backward_limit,
                dist_cache,
                num_matches,
                &matches[..],
                &mut model,
                &mut queue,
                &mut scratch,
                costs,
                nodes,
            );
            if skip < 16384usize {
                skip = 0usize;
            }
            if num_matches == 1 && BackwardMatch(matches[0]).length() > max_zopfli_len {
                skip = max(BackwardMatch(matches[0]).length(), skip);
            }
            if skip > 1usize {
                handle.StoreRange(
                    ringbuffer,
                    ringbuffer_mask,
                    pos.wrapping_add(1),
                    min(pos.wrapping_add(skip), store_end),
                );
                skip = skip.wrapping_sub(1);
                while skip != 0 {
                    i = i.wrapping_add(1);
                    if i.wrapping_add(handle.HashTypeLength()).wrapping_sub(1) >= num_bytes {
                        break;
                    }
                    EvaluateNode(
                        position,
                        i,
                        max_backward_limit,
                        gap,
                        dist_cache,
                        &mut model,
                        &mut queue,
                        costs,
                        nodes,
                    );
                    skip = skip.wrapping_sub(1);
                }
            }
        }
        i = i.wrapping_add(1);
    }

    let num_commands = ComputeShortestPathFromNodes(num_bytes, costs, nodes);
    m.free_cell(costs_mem);
    model.cleanup(m);

    Ok(num_commands)
}

pub fn BrotliCreateZopfliBackwardReferences<
    Alloc: Allocator<u32> + Allocator<floatX> + Allocator<ZopfliNode>,
    Buckets: Allocable<u32, Alloc> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    alloc: &mut Alloc,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    hasher: &mut H10<Alloc, Buckets, Params>,
    dist_cache: &mut [i32],
    last_insert_len: &mut usize,
    commands: &mut [Command],
    num_commands: &mut usize,
    num_literals: &mut usize,
) where
    Buckets: PartialEq<Buckets>,
{
    if try_create_zopfli_backward_references(
        alloc,
        dictionary,
        num_bytes,
        position,
        ringbuffer,
        ringbuffer_mask,
        ringbuffer_break,
        params,
        hasher,
        dist_cache,
        last_insert_len,
        commands,
        num_commands,
        num_literals,
        None,
    )
    .is_err()
    {
        *last_insert_len = last_insert_len.wrapping_add(num_bytes);
    }
}

pub(crate) fn try_create_zopfli_backward_references<
    Alloc: Allocator<u32> + Allocator<floatX> + Allocator<ZopfliNode>,
    Buckets: Allocable<u32, Alloc> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    alloc: &mut Alloc,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    hasher: &mut H10<Alloc, Buckets, Params>,
    dist_cache: &mut [i32],
    last_insert_len: &mut usize,
    commands: &mut [Command],
    num_commands: &mut usize,
    num_literals: &mut usize,
    literal_cost_hook: Option<LiteralCostHook<Alloc>>,
) -> Result<(), AllocError>
where
    Buckets: PartialEq<Buckets>,
{
    let _ = literal_cost_hook;
    let max_backward_limit: usize = (1usize << params.lgwin).wrapping_sub(16);
    let node_count = num_bytes.checked_add(1).ok_or(AllocError)?;
    let mut nodes = try_alloc_nodes(alloc, node_count)?;
    let path = try_compute_shortest_path(
        alloc,
        dictionary,
        num_bytes,
        position,
        ringbuffer,
        ringbuffer_mask,
        ringbuffer_break,
        params,
        max_backward_limit,
        dist_cache,
        hasher,
        nodes.slice_mut(),
    );
    if let Ok(command_count) = path {
        *num_commands = num_commands.wrapping_add(command_count);
        BrotliZopfliCreateCommands(
            num_bytes,
            position,
            max_backward_limit,
            nodes.slice(),
            dist_cache,
            last_insert_len,
            params,
            commands,
            num_literals,
        );
    }
    <Alloc as Allocator<ZopfliNode>>::free_cell(alloc, nodes);
    path.map(|_| ())
}

/// manchego: the nodes of a parse, of any contents: a node is written when a copy first reaches it,
/// and only such nodes are read (InitNodeCosts).
fn try_alloc_nodes<Alloc: Allocator<ZopfliNode>>(
    alloc: &mut Alloc,
    node_count: usize,
) -> Result<<Alloc as Allocator<ZopfliNode>>::AllocatedMemory, AllocError> {
    let garbage = ZopfliNode {
        length: 0xA5A5_A5A5,
        distance: 0xA5A5_A5A5,
        dcode_insert_length: 0xA5A5_A5A5,
        next: 0xA5A5_A5A5,
        distance_cache: [-1; 4],
    };
    crate::enc::manchego::try_alloc_any(alloc, node_count, garbage)
}

/// manchego: the array InitNodeCosts fills before each pass.
fn try_alloc_node_costs<AllocF: Allocator<floatX>>(
    m: &mut AllocF,
    num_bytes: usize,
) -> Result<AllocF::AllocatedMemory, AllocError> {
    let len = num_bytes.checked_add(1 + LANES).ok_or(AllocError)?;
    crate::enc::manchego::try_alloc_any(m, len, -1.0)
}

fn SetCost(histogram: &[u32], histogram_size: usize, literal_histogram: bool, cost: &mut [floatX]) {
    let mut sum: u64 = 0;
    for i in 0..histogram_size {
        sum = sum.wrapping_add(u64::from(histogram[i]));
    }
    let log2sum = FastLog2(sum);

    let mut missing_symbol_sum = sum;
    if !literal_histogram {
        for i in 0..histogram_size {
            if histogram[i] == 0 {
                missing_symbol_sum = missing_symbol_sum.wrapping_add(1);
            }
        }
    }

    let missing_symbol_cost = FastLog2f64(missing_symbol_sum) + 2.0;
    for i in 0..histogram_size {
        if histogram[i] == 0 {
            cost[i] = missing_symbol_cost;
        } else {
            cost[i] = log2sum - FastLog2(u64::from(histogram[i]));
            if cost[i] < 1.0 {
                cost[i] = 1.0;
            }
        }
    }
}

impl<AllocF: Allocator<floatX>> ZopfliCostModel<AllocF> {
    /// Manchego: each position's literal cost (the differences of the running sums).
    fn literal_costs_per_position(&self, out: &mut [floatX]) {
        let sums = self.literal_costs_.slice();
        for i in 0..self.num_bytes_ {
            out[i] = sums[i + 1] - sums[i];
        }
    }

    /// Manchego: the running sums of these literal costs per position, summed as
    /// set_from_commands sums its own.
    fn set_literal_costs_per_position(&mut self, costs: &[floatX]) {
        let literal_costs: &mut [floatX] = self.literal_costs_.slice_mut();
        let mut literal_carry: floatX = 0.0;
        literal_costs[0] = 0.0 as (floatX);
        for i in 0usize..self.num_bytes_ {
            literal_carry += costs[i];
            literal_costs[i.wrapping_add(1)] = literal_costs[i] + literal_carry;
            literal_carry -= literal_costs[i.wrapping_add(1)] - literal_costs[i];
        }
    }

    /// Manchego: costs (damping x old + new) / (damping + 1), the old being a copy of this
    /// model's command and distance costs and its literal costs per position.
    fn damp(
        &mut self,
        damping: usize,
        old_cmd: &[floatX],
        old_dist: &[floatX],
        old_literals: &[floatX],
        scratch: &mut [floatX],
    ) {
        let w = damping as floatX;
        let mix = |old: floatX, new: floatX| (w * old + new) / (w + 1.0);
        let mut min_cost_cmd: floatX = kInfinity;
        for i in 0..BROTLI_NUM_COMMAND_SYMBOLS {
            self.cost_cmd_[i] = mix(old_cmd[i], self.cost_cmd_[i]);
            min_cost_cmd = min_cost_cmd.min(self.cost_cmd_[i]);
        }
        self.min_cost_cmd_ = min_cost_cmd;
        let n = self.distance_histogram_size as usize;
        for (c, &o) in self.cost_dist_.slice_mut()[..n].iter_mut().zip(old_dist) {
            *c = mix(o, *c);
        }
        self.literal_costs_per_position(scratch);
        for (c, &o) in scratch[..self.num_bytes_].iter_mut().zip(old_literals) {
            *c = mix(o, *c);
        }
        self.set_literal_costs_per_position(&scratch[..self.num_bytes_]);
    }

    fn set_from_commands(
        &mut self,
        position: usize,
        ringbuffer: &[u8],
        ringbuffer_mask: usize,
        commands: &[Command],
        num_commands: usize,
        last_insert_len: usize,
    ) {
        let mut histogram_literal = [0u32; BROTLI_NUM_LITERAL_SYMBOLS];
        let mut histogram_cmd = [0u32; BROTLI_NUM_COMMAND_SYMBOLS];
        let mut histogram_dist = [0u32; BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE];
        let mut cost_literal = [0.0; BROTLI_NUM_LITERAL_SYMBOLS];
        let mut pos: usize = position.wrapping_sub(last_insert_len);
        let mut min_cost_cmd: floatX = kInfinity;
        let mut i: usize;
        let cost_cmd: &mut [floatX] = &mut self.cost_cmd_[..];
        i = 0usize;
        while i < num_commands {
            {
                let inslength: usize = (commands[i]).insert_len_ as usize;
                let copylength: usize = commands[i].copy_len() as usize;
                let distcode: usize = (commands[i].dist_prefix_ as i32 & 0x03ff) as usize;
                let cmdcode: usize = (commands[i]).cmd_prefix_ as usize;
                {
                    let _rhs = 1;
                    let _lhs = &mut histogram_cmd[cmdcode];
                    *_lhs = (*_lhs).wrapping_add(_rhs as u32);
                }
                if cmdcode >= 128usize {
                    let _rhs = 1;
                    let _lhs = &mut histogram_dist[distcode];
                    *_lhs = (*_lhs).wrapping_add(_rhs as u32);
                }
                for j in 0usize..inslength {
                    let _rhs = 1;
                    let _lhs = &mut histogram_literal
                        [(ringbuffer[(pos.wrapping_add(j) & ringbuffer_mask)] as usize)];
                    *_lhs = (*_lhs).wrapping_add(_rhs as u32);
                }
                pos = pos.wrapping_add(inslength.wrapping_add(copylength));
            }
            i = i.wrapping_add(1);
        }
        SetCost(
            &histogram_literal[..],
            BROTLI_NUM_LITERAL_SYMBOLS,
            true,
            &mut cost_literal,
        );
        SetCost(
            &histogram_cmd[..],
            BROTLI_NUM_COMMAND_SYMBOLS,
            false,
            &mut cost_cmd[..],
        );
        SetCost(
            &histogram_dist[..],
            self.distance_histogram_size as usize,
            false,
            self.cost_dist_.slice_mut(),
        );
        for i in 0usize..704usize {
            min_cost_cmd = min_cost_cmd.min(cost_cmd[i]);
        }
        self.min_cost_cmd_ = min_cost_cmd;
        {
            let literal_costs: &mut [floatX] = self.literal_costs_.slice_mut();
            let mut literal_carry: floatX = 0.0;
            let num_bytes: usize = self.num_bytes_;
            literal_costs[0] = 0.0 as (floatX);
            for i in 0usize..num_bytes {
                literal_carry +=
                    cost_literal[ringbuffer[position.wrapping_add(i) & ringbuffer_mask] as usize];
                literal_costs[i.wrapping_add(1)] = literal_costs[i] + literal_carry;
                literal_carry -= literal_costs[i.wrapping_add(1)] - literal_costs[i];
            }
        }
    }
}

fn ZopfliIterate<AllocF: Allocator<floatX>>(
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    max_backward_limit: usize,
    gap: usize,
    dist_cache: &[i32],
    model: &ZopfliCostModel<AllocF>,
    num_matches: &[u32],
    matches: &[u64],
    costs: &mut [floatX],
    nodes: &mut [ZopfliNode],
) -> (usize, floatX) {
    let max_zopfli_len: usize = MaxZopfliLen(params);
    let mut queue: StartPosQueue;
    let mut cur_match_pos: usize = 0usize;
    let mut i: usize;
    (nodes[0]).length = 0u32;
    queue = StartPosQueue::default();
    let mut scratch = Scratch::new();
    i = 0usize;
    while i.wrapping_add(3) < num_bytes {
        {
            let mut skip: usize = UpdateNodes(
                num_bytes,
                position,
                i,
                ringbuffer,
                ringbuffer_mask,
                ringbuffer_break,
                params,
                max_backward_limit,
                dist_cache,
                num_matches[i] as usize,
                &matches[cur_match_pos..],
                model,
                &mut queue,
                &mut scratch,
                costs,
                nodes,
            );
            if skip < 16384usize {
                skip = 0usize;
            }
            cur_match_pos = cur_match_pos.wrapping_add(num_matches[i] as usize);
            if num_matches[i] == 1
                && BackwardMatch(matches[cur_match_pos.wrapping_sub(1)]).length() > max_zopfli_len
            {
                skip = max(
                    BackwardMatch(matches[cur_match_pos.wrapping_sub(1)]).length(),
                    skip,
                );
            }
            if skip > 1usize {
                skip = skip.wrapping_sub(1);
                while skip != 0 {
                    i = i.wrapping_add(1);
                    if i.wrapping_add(3) >= num_bytes {
                        break;
                    }
                    EvaluateNode(
                        position,
                        i,
                        max_backward_limit,
                        gap,
                        dist_cache,
                        model,
                        &mut queue,
                        costs,
                        nodes,
                    );
                    cur_match_pos = cur_match_pos.wrapping_add(num_matches[i] as usize);
                    skip = skip.wrapping_sub(1);
                }
            }
        }
        i = i.wrapping_add(1);
    }
    // Manchego: the shortest path's cost (bits, by this pass's model), for the early stop
    // (0 when four or more literals follow the last copy, as it always was)
    let end = LastNode(num_bytes, costs);
    let cost = if end + 3 < num_bytes { 0.0 } else { costs[end] };
    (ComputeShortestPathFromNodes(num_bytes, costs, nodes), cost)
}

pub fn BrotliCreateHqZopfliBackwardReferences<
    Alloc: Allocator<u32> + Allocator<u64> + Allocator<floatX> + Allocator<ZopfliNode>,
    Buckets: Allocable<u32, Alloc> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    alloc: &mut Alloc,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    hasher: &mut H10<Alloc, Buckets, Params>,
    dist_cache: &mut [i32],
    last_insert_len: &mut usize,
    commands: &mut [Command],
    num_commands: &mut usize,
    num_literals: &mut usize,
) where
    Buckets: PartialEq<Buckets>,
{
    if try_create_hq_zopfli_backward_references(
        alloc,
        dictionary,
        num_bytes,
        position,
        ringbuffer,
        ringbuffer_mask,
        ringbuffer_break,
        params,
        hasher,
        dist_cache,
        last_insert_len,
        commands,
        num_commands,
        num_literals,
        None,
    )
    .is_err()
    {
        *last_insert_len = last_insert_len.wrapping_add(num_bytes);
    }
}

pub(crate) fn try_create_hq_zopfli_backward_references<
    Alloc: Allocator<u32> + Allocator<u64> + Allocator<floatX> + Allocator<ZopfliNode>,
    Buckets: Allocable<u32, Alloc> + SliceWrapperMut<u32> + SliceWrapper<u32>,
    Params: H10Params,
>(
    alloc: &mut Alloc,
    dictionary: Option<&BrotliDictionary>,
    num_bytes: usize,
    position: usize,
    ringbuffer: &[u8],
    ringbuffer_mask: usize,
    ringbuffer_break: Option<core::num::NonZeroUsize>,
    params: &BrotliEncoderParams,
    hasher: &mut H10<Alloc, Buckets, Params>,
    dist_cache: &mut [i32],
    last_insert_len: &mut usize,
    commands: &mut [Command],
    num_commands: &mut usize,
    num_literals: &mut usize,
    literal_cost_hook: Option<LiteralCostHook<Alloc>>,
) -> Result<(), AllocError>
where
    Buckets: PartialEq<Buckets>,
{
    let max_backward_limit: usize = (1usize << params.lgwin).wrapping_sub(16);
    let mut matches_size = num_bytes.checked_mul(4).ok_or(AllocError)?;
    let mut num_matches = try_alloc_cell::<u32, _>(alloc, num_bytes)?;
    // the matches of a position are written before they are read
    let mut matches = match crate::enc::manchego::try_alloc_any::<u64, _>(
        alloc,
        matches_size,
        0xA5A5_A5A5_A5A5_A5A5,
    ) {
        Ok(memory) => memory,
        Err(AllocError) => {
            <Alloc as Allocator<u32>>::free_cell(alloc, num_matches);
            return Err(AllocError);
        }
    };
    let result = (|| {
        let store_end: usize = if num_bytes >= STORE_LOOKAHEAD_H_10 {
            position
                .wrapping_add(num_bytes)
                .wrapping_sub(STORE_LOOKAHEAD_H_10)
                .wrapping_add(1)
        } else {
            position
        };
        let mut cur_match_pos: usize = 0usize;
        let mut i: usize;

        let mut orig_dist_cache = [0i32; 4];

        let gap: usize = 0usize;
        let shadow_matches: usize = 0usize;
        let mut pairs = PairChains::new(position);
        i = 0usize;
        while i.wrapping_add(hasher.HashTypeLength()).wrapping_sub(1) < num_bytes {
            {
                let pos: usize = position.wrapping_add(i);
                let max_distance: usize = min(pos, max_backward_limit);
                let max_length: usize = num_bytes.wrapping_sub(i);

                let mut j: usize;
                {
                    if matches_size < cur_match_pos.wrapping_add(128).wrapping_add(shadow_matches) {
                        let mut new_size: usize = if matches_size == 0usize {
                            cur_match_pos.wrapping_add(128).wrapping_add(shadow_matches)
                        } else {
                            matches_size
                        };
                        while new_size
                            < cur_match_pos.wrapping_add(128).wrapping_add(shadow_matches)
                        {
                            new_size = new_size.checked_mul(2).ok_or(AllocError)?;
                        }
                        let mut new_array = crate::enc::manchego::try_alloc_any::<u64, _>(
                            alloc,
                            new_size,
                            0xA5A5_A5A5_A5A5_A5A5,
                        )?;
                        if matches_size != 0 {
                            for (dst, src) in new_array
                                .slice_mut()
                                .split_at_mut(matches_size)
                                .0
                                .iter_mut()
                                .zip(matches.slice().split_at(matches_size).0.iter())
                            {
                                *dst = *src;
                            }
                        }
                        {
                            <Alloc as Allocator<u64>>::free_cell(
                                alloc,
                                core::mem::take(&mut matches),
                            );
                        }
                        matches = new_array;
                        matches_size = new_size;
                    }
                }
                let num_found_matches: usize = FindAllMatchesH10(
                    hasher,
                    dictionary, //&params.dictionary ,
                    ringbuffer,
                    ringbuffer_mask,
                    ringbuffer_break,
                    pos,
                    max_length,
                    max_distance,
                    gap,
                    params,
                    &mut pairs,
                    &mut matches.slice_mut()[cur_match_pos.wrapping_add(shadow_matches)..],
                );
                let cur_match_end: usize = cur_match_pos.wrapping_add(num_found_matches);
                j = cur_match_pos;
                while j.wrapping_add(1) < cur_match_end {
                    {}
                    j = j.wrapping_add(1);
                }
                num_matches.slice_mut()[i] = num_found_matches as u32;
                if num_found_matches > 0usize {
                    let match_len =
                        BackwardMatch(matches.slice()[cur_match_end.wrapping_sub(1)]).length();
                    if match_len > 325usize {
                        let skip: usize = match_len.wrapping_sub(1);
                        let tmp = matches.slice()[(cur_match_end.wrapping_sub(1) as usize)];
                        matches.slice_mut()[cur_match_pos] = tmp;
                        cur_match_pos = cur_match_pos.wrapping_add(1);
                        num_matches.slice_mut()[i] = 1u32;
                        hasher.StoreRange(
                            ringbuffer,
                            ringbuffer_mask,
                            pos.wrapping_add(1),
                            min(pos.wrapping_add(match_len), store_end),
                        );
                        for item in num_matches
                            .slice_mut()
                            .split_at_mut(i.wrapping_add(1))
                            .1
                            .split_at_mut(skip)
                            .0
                            .iter_mut()
                        {
                            *item = 0;
                        }
                        i = i.wrapping_add(skip);
                    } else {
                        cur_match_pos = cur_match_end;
                    }
                }
            }
            i = i.wrapping_add(1);
        }
        let orig_num_literals: usize = *num_literals;
        let orig_last_insert_len: usize = *last_insert_len;
        for (i, j) in orig_dist_cache
            .split_at_mut(4)
            .0
            .iter_mut()
            .zip(dist_cache.split_at(4).0)
        {
            *i = *j;
        }
        let orig_num_commands: usize = *num_commands;
        let node_count = num_bytes.checked_add(1).ok_or(AllocError)?;
        let mut nodes = try_alloc_nodes(alloc, node_count)?;
        let mut model = match ZopfliCostModel::try_init(alloc, &params.dist, num_bytes) {
            Ok(model) => model,
            Err(AllocError) => {
                <Alloc as Allocator<ZopfliNode>>::free_cell(alloc, nodes);
                return Err(AllocError);
            }
        };
        let mut node_costs = match try_alloc_node_costs(alloc, num_bytes) {
            Ok(memory) => memory,
            Err(AllocError) => {
                model.cleanup(alloc);
                <Alloc as Allocator<ZopfliNode>>::free_cell(alloc, nodes);
                return Err(AllocError);
            }
        };
        // Manchego: per-position literal costs of the previous pass, and from the hook
        let extra = params.zopfli_damping > 0 || params.context_literal_costs;
        let mut old_literals = alloc_default::<floatX, Alloc>();
        let mut scratch = alloc_default::<floatX, Alloc>();
        if extra {
            old_literals = crate::enc::manchego::try_alloc_any(alloc, num_bytes, 0.0)?;
            scratch = crate::enc::manchego::try_alloc_any(alloc, num_bytes, 0.0)?;
        }
        let mut literal_cost_hook = literal_cost_hook;
        for i in 0usize..params.zopfli_passes {
            InitNodeCosts(node_costs.slice_mut(), num_bytes);
            if i == 0usize {
                model.set_from_literal_costs(position, ringbuffer, ringbuffer_mask);
            } else {
                let old_cmd = model.cost_cmd_;
                let mut old_dist = [0.0 as floatX; BROTLI_MAX_EFFECTIVE_DISTANCE_ALPHABET_SIZE];
                if params.zopfli_damping > 0 {
                    let n = model.distance_histogram_size as usize;
                    old_dist[..n].copy_from_slice(&model.cost_dist_.slice()[..n]);
                    model.literal_costs_per_position(old_literals.slice_mut());
                }
                model.set_from_commands(
                    position,
                    ringbuffer,
                    ringbuffer_mask,
                    commands,
                    num_commands.wrapping_sub(orig_num_commands),
                    orig_last_insert_len,
                );
                if params.context_literal_costs && orig_num_commands == 0 && orig_last_insert_len == 0 {
                    if let Some(hook) = literal_cost_hook.as_mut() {
                        if hook(
                            alloc,
                            ringbuffer,
                            ringbuffer_mask,
                            position,
                            &commands[..num_commands.wrapping_sub(orig_num_commands)],
                            *last_insert_len,
                            &mut scratch.slice_mut()[..num_bytes],
                        ) {
                            model.set_literal_costs_per_position(&scratch.slice()[..num_bytes]);
                        }
                    }
                }
                if params.zopfli_damping > 0 {
                    model.damp(
                        params.zopfli_damping,
                        &old_cmd,
                        &old_dist,
                        old_literals.slice(),
                        scratch.slice_mut(),
                    );
                }
            }
            *num_commands = orig_num_commands;
            *num_literals = orig_num_literals;
            *last_insert_len = orig_last_insert_len;
            for (i, j) in dist_cache
                .split_at_mut(4)
                .0
                .iter_mut()
                .zip(orig_dist_cache.split_at(4).0)
            {
                *i = *j;
            }
            let (iterated, path_cost) = ZopfliIterate(
                num_bytes,
                position,
                ringbuffer,
                ringbuffer_mask,
                ringbuffer_break,
                params,
                max_backward_limit,
                gap,
                dist_cache,
                &mut model,
                num_matches.slice(),
                matches.slice(),
                node_costs.slice_mut(),
                nodes.slice_mut(),
            );
            *num_commands = num_commands.wrapping_add(iterated);
            BrotliZopfliCreateCommands(
                num_bytes,
                position,
                max_backward_limit,
                nodes.slice(),
                dist_cache,
                last_insert_len,
                params,
                commands,
                num_literals,
            );
            // Manchego: past the caller's bound after the first pass, the other passes are skipped
            if i == 0 && crate::enc::manchego::first_pass(path_cost as f64) {
                break;
            }
        }
        model.cleanup(alloc);
        <Alloc as Allocator<floatX>>::free_cell(alloc, old_literals);
        <Alloc as Allocator<floatX>>::free_cell(alloc, scratch);
        <Alloc as Allocator<floatX>>::free_cell(alloc, node_costs);
        <Alloc as Allocator<ZopfliNode>>::free_cell(alloc, nodes);
        Ok(())
    })();
    <Alloc as Allocator<u64>>::free_cell(alloc, matches);
    <Alloc as Allocator<u32>>::free_cell(alloc, num_matches);
    result
}
