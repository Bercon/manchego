//! Manchego's encoder experiments that need the metablock (context literal costs, the context
//! map search). Both are off by
//! default (`BrotliEncoderParams::context_literal_costs`, `context_map_search`); off, nothing here
//! runs and the streams are stock's.

use super::brotli_bit_stream::{try_store_meta_block, MetaBlockSplit, RecoderState};
use super::combined_alloc::BrotliAlloc;
use super::command::Command;
use super::histogram::{Context, ContextType, CostAccessors, HistogramCommand, HistogramDistance, HistogramLiteral};
use super::interface;
use super::metablock::{try_build_meta_block, BrotliOptimizeHistograms};
use super::static_dict::kNumDistanceCacheEntries;
use super::util::{floatX, FastLog2, FastLog2f64};
use super::BrotliEncoderParams;
use crate::enc::input_pair::InputReferenceMut;
use crate::memory::{alloc_default, try_alloc_cell, Allocator, SliceWrapper, SliceWrapperMut};

/// −log2 of each byte's share of a histogram, as Zopfli's SetCost costs literals (a missing
/// symbol costs log2(total) + 2, nothing under 1 bit).
fn literal_costs(h: &[u32; 256], out: &mut [floatX]) {
    let sum: u64 = h.iter().map(|&c| u64::from(c)).sum();
    let log2sum = FastLog2(sum);
    let missing = FastLog2f64(sum) + 2.0;
    for (o, &c) in out.iter_mut().zip(h.iter()) {
        *o = if c == 0 {
            missing
        } else {
            (log2sum - FastLog2(u64::from(c))).max(1.0)
        };
    }
}

/// For each byte of the metablock that `commands` and a trailing insert of `last_insert` bytes
/// cover, the literal block type the stream would code it in (the block of the next literal) and
/// its literal context, calling `f(offset, block_type, context, byte)`.
fn for_each_byte(
    rb: &[u8],
    mask: usize,
    pos: usize,
    commands: &[Command],
    last_insert: usize,
    types: &[u8],
    lengths: &[u32],
    prev_byte: u8,
    prev_byte2: u8,
    mode: ContextType,
    mut f: impl FnMut(usize, usize, usize, u8),
) -> usize {
    let (mut block, mut left) = (0usize, lengths.first().map_or(0, |&l| l as usize));
    let mut off = 0usize;
    let byte = |o: usize| rb[(pos + o) & mask];
    let mut visit = |off: usize, literal: bool, block: &mut usize, left: &mut usize| {
        while *left == 0 && *block + 1 < lengths.len() {
            *block += 1;
            *left = lengths[*block] as usize;
        }
        let (p1, p2) = match off {
            0 => (prev_byte, prev_byte2),
            1 => (byte(0), prev_byte),
            _ => (byte(off - 1), byte(off - 2)),
        };
        let t = types.get(*block).map_or(0, |&t| t as usize);
        f(off, t, Context(p1, p2, mode) as usize, byte(off));
        if literal && *left > 0 {
            *left -= 1;
        }
    };
    for cmd in commands {
        for _ in 0..cmd.insert_len_ as usize {
            visit(off, true, &mut block, &mut left);
            off += 1;
        }
        for _ in 0..cmd.copy_len() as usize {
            visit(off, false, &mut block, &mut left);
            off += 1;
        }
    }
    for _ in 0..last_insert {
        visit(off, true, &mut block, &mut left);
        off += 1;
    }
    off
}

/// Cluster numbers renumbered in order of first use (all under 256).
fn renumber(map: &mut [u32]) {
    let mut renum = [u32::MAX; 256];
    let mut next = 0u32;
    for c in map.iter_mut() {
        if renum[*c as usize] == u32::MAX {
            renum[*c as usize] = next;
            next += 1;
        }
        *c = renum[*c as usize];
    }
}

/// Per-position literal costs from the metablock a pass's commands give: each byte costed by
/// the clustered histogram of its block type and context. False (nothing filled) if the commands
/// don't cover exactly `out`.
pub(crate) fn context_literal_costs<Alloc: BrotliAlloc>(
    m: &mut Alloc,
    rb: &[u8],
    mask: usize,
    pos: usize,
    commands: &[Command],
    last_insert: usize,
    out: &mut [floatX],
    params: &BrotliEncoderParams,
    prev_byte: u8,
    prev_byte2: u8,
    mode: ContextType,
    lit_scratch: &mut <HistogramLiteral as CostAccessors>::i32vec,
    cmd_scratch: &mut <HistogramCommand as CostAccessors>::i32vec,
    dst_scratch: &mut <HistogramDistance as CostAccessors>::i32vec,
) -> bool {
    let n = commands.len() + usize::from(last_insert > 0);
    let mut cmds = match try_alloc_cell::<Command, _>(m, n) {
        Ok(c) => c,
        Err(_) => return false,
    };
    cmds.slice_mut()[..commands.len()].copy_from_slice(commands);
    if last_insert > 0 {
        cmds.slice_mut()[n - 1].init_insert(last_insert);
    }
    let mut p = params.clone();
    let mut mb = MetaBlockSplit::<Alloc>::new();
    let built = try_build_meta_block(
        m,
        rb,
        pos,
        mask,
        &mut p,
        prev_byte,
        prev_byte2,
        cmds.slice_mut(),
        n,
        mode,
        lit_scratch,
        cmd_scratch,
        dst_scratch,
        &mut mb,
    );
    let mut ok = built.is_ok();
    if ok {
        let clusters = mb.literal_histograms_size;
        let mut table = alloc_default::<floatX, Alloc>();
        if let Ok(t) = try_alloc_cell::<floatX, _>(m, clusters * 256) {
            table = t;
            for c in 0..clusters {
                literal_costs(&mb.literal_histograms.slice()[c].data_, &mut table.slice_mut()[c * 256..(c + 1) * 256]);
            }
            let map = mb.literal_context_map.slice();
            let t = table.slice();
            let covered = for_each_byte(
                rb,
                mask,
                pos,
                commands,
                last_insert,
                &mb.literal_split.types.slice()[..mb.literal_split.num_blocks],
                &mb.literal_split.lengths.slice()[..mb.literal_split.num_blocks],
                prev_byte,
                prev_byte2,
                mode,
                |off, ty, ctx, b| {
                    if off < out.len() {
                        out[off] = t[map[(ty << 6) + ctx] as usize * 256 + b as usize];
                    }
                },
            );
            ok = covered == out.len();
        } else {
            ok = false;
        }
        <Alloc as Allocator<floatX>>::free_cell(m, table);
    }
    mb.destroy(m);
    <Alloc as Allocator<Command>>::free_cell(m, cmds);
    ok
}

/// An exact local search of the literal context map. From the clustering's map, single
/// (block type, context) entries move to another cluster or a new one while the metablock as
/// written gets smaller, for up to `params.context_map_search` rounds over every entry. Leaves
/// `mb` with the best map and its histograms (before BrotliOptimizeHistograms).
pub(crate) fn search_context_map<Alloc: BrotliAlloc>(
    m: &mut Alloc,
    mb: &mut MetaBlockSplit<Alloc>,
    data: &[u8],
    start: usize,
    bytes: usize,
    mask: usize,
    prev_byte: u8,
    prev_byte2: u8,
    is_last: bool,
    params: &BrotliEncoderParams,
    mode: ContextType,
    num_effective_dist_codes: usize,
    saved_dist_cache: &[i32; kNumDistanceCacheEntries],
    commands: &[Command],
    num_commands: usize,
) {
    let entries = mb.literal_context_map_size;
    if entries == 0 || params.context_map_search == 0 || mb.literal_histograms.slice().len() < entries {
        return;
    }
    // the histogram of every (block type, context)
    let mut raw = match try_alloc_cell::<HistogramLiteral, _>(m, entries) {
        Ok(r) => r,
        Err(_) => return,
    };
    {
        let raw = raw.slice_mut();
        // literals only: walk the commands' inserts
        let types = &mb.literal_split.types.slice()[..mb.literal_split.num_blocks];
        let lengths = &mb.literal_split.lengths.slice()[..mb.literal_split.num_blocks];
        let (mut block, mut left) = (0usize, lengths.first().map_or(0, |&l| l as usize));
        let (mut p1, mut p2) = (prev_byte, prev_byte2);
        let mut pos = start;
        for cmd in &commands[..num_commands] {
            for _ in 0..cmd.insert_len_ as usize {
                while left == 0 && block + 1 < lengths.len() {
                    block += 1;
                    left = lengths[block] as usize;
                }
                let t = types.get(block).map_or(0, |&t| t as usize);
                let b = data[pos & mask];
                let h = &mut raw[(t << 6) + Context(p1, p2, mode) as usize];
                h.data_[b as usize] += 1;
                h.total_count_ += 1;
                left = left.saturating_sub(1);
                p2 = p1;
                p1 = b;
                pos += 1;
            }
            pos += cmd.copy_len() as usize;
            if cmd.copy_len() != 0 {
                p2 = data[(pos - 2) & mask];
                p1 = data[(pos - 1) & mask];
            }
        }
    }
    // the command and distance histograms as built, for each try's BrotliOptimizeHistograms
    let mut cmd_h = alloc_default::<HistogramCommand, Alloc>();
    let mut dist_h = alloc_default::<HistogramDistance, Alloc>();
    let mut storage = alloc_default::<u8, Alloc>();
    let mut map = alloc_default::<u32, Alloc>();
    let mut best_map = alloc_default::<u32, Alloc>();
    let mut orig_map = alloc_default::<u32, Alloc>();
    let mut lit_h = alloc_default::<HistogramLiteral, Alloc>();
    let prepared = (|| -> Result<(), crate::memory::AllocError> {
        cmd_h = try_alloc_cell::<HistogramCommand, _>(m, mb.command_histograms_size)?;
        cmd_h.slice_mut().clone_from_slice(&mb.command_histograms.slice()[..mb.command_histograms_size]);
        dist_h = try_alloc_cell::<HistogramDistance, _>(m, mb.distance_histograms_size)?;
        dist_h.slice_mut().clone_from_slice(&mb.distance_histograms.slice()[..mb.distance_histograms_size]);
        storage = try_alloc_cell::<u8, _>(m, 2 * bytes + 503)?;
        map = try_alloc_cell::<u32, _>(m, entries)?;
        best_map = try_alloc_cell::<u32, _>(m, entries)?;
        orig_map = try_alloc_cell::<u32, _>(m, entries)?;
        lit_h = try_alloc_cell::<HistogramLiteral, _>(m, mb.literal_histograms_size)?;
        lit_h.slice_mut().clone_from_slice(&mb.literal_histograms.slice()[..mb.literal_histograms_size]);
        Ok(())
    })();
    if prepared.is_ok() {
        let orig_clusters = mb.literal_histograms_size;
        map.slice_mut().copy_from_slice(&mb.literal_context_map.slice()[..entries]);
        orig_map.slice_mut().copy_from_slice(map.slice());
        // the size of the metablock with mb's literal map and histograms as they are
        let size_of = |m: &mut Alloc, mb: &mut MetaBlockSplit<Alloc>, storage: &mut [u8]| -> usize {
            mb.command_histograms.slice_mut()[..mb.command_histograms_size].clone_from_slice(cmd_h.slice());
            mb.distance_histograms.slice_mut()[..mb.distance_histograms_size].clone_from_slice(dist_h.slice());
            BrotliOptimizeHistograms(num_effective_dist_codes, mb);
            let mut p = params.clone();
            p.log_meta_block = false;
            let mut ix = 0usize;
            storage[0] = 0;
            storage[1] = 0;
            let mut recoder = RecoderState::new();
            let mut nop = |_: &mut interface::PredictionModeContextMap<InputReferenceMut>,
                           _: &mut [interface::StaticCommand],
                           _: interface::InputPair,
                           _: &mut Alloc| ();
            let r = try_store_meta_block(
                m,
                data,
                start,
                bytes,
                mask,
                prev_byte,
                prev_byte2,
                is_last,
                &p,
                mode,
                saved_dist_cache,
                commands,
                num_commands,
                mb,
                &mut recoder,
                &mut ix,
                storage,
                &mut nop,
            );
            if r.is_err() {
                usize::MAX
            } else {
                ix
            }
        };
        // mb's literal map and histograms from `map` (its clusters renumbered in order of first
        // use, as the clustering numbers them)
        let set_map = |mb: &mut MetaBlockSplit<Alloc>, map: &[u32], raw: &[HistogramLiteral]| {
            let lm = &mut mb.literal_context_map.slice_mut()[..map.len()];
            lm.copy_from_slice(map);
            renumber(lm);
            let next = lm.iter().max().map_or(0, |&c| c as usize + 1);
            let hs = mb.literal_histograms.slice_mut();
            for h in hs[..next].iter_mut() {
                h.data_ = [0; 256];
                h.total_count_ = 0;
                h.bit_cost_ = HistogramLiteral::default().bit_cost_;
            }
            for (&c, r) in lm.iter().zip(raw) {
                let h = &mut hs[c as usize];
                for (a, b) in h.data_.iter_mut().zip(r.data_.iter()) {
                    *a += *b;
                }
                h.total_count_ += r.total_count_;
            }
            mb.literal_histograms_size = next;
        };
        // the clustering's own result, exactly
        let orig_size = size_of(m, mb, storage.slice_mut());
        let mut best = usize::MAX;
        if map.slice().iter().all(|&c| c < 256) {
            set_map(mb, map.slice(), raw.slice());
            best = size_of(m, mb, storage.slice_mut());
            best_map.slice_mut().copy_from_slice(map.slice());
            for _ in 0..params.context_map_search {
                let mut improved = false;
                for e in 0..entries {
                    // the clusters in use, renumbered in order of first use, and one new one
                    renumber(best_map.slice_mut());
                    map.slice_mut().copy_from_slice(best_map.slice());
                    let clusters = map.slice().iter().max().map_or(0, |&c| c as usize + 1);
                    let was = map.slice()[e];
                    for k in 0..=clusters.min(255) as u32 {
                        if k == was {
                            continue;
                        }
                        map.slice_mut()[e] = k;
                        set_map(mb, map.slice(), raw.slice());
                        let size = size_of(m, mb, storage.slice_mut());
                        if size < best {
                            best = size;
                            best_map.slice_mut().copy_from_slice(map.slice());
                            improved = true;
                            break;
                        }
                    }
                }
                if !improved {
                    break;
                }
            }
        }
        if best < orig_size {
            set_map(mb, best_map.slice(), raw.slice());
        } else {
            // the clustering's map and histograms back
            mb.literal_context_map.slice_mut()[..entries].copy_from_slice(orig_map.slice());
            mb.literal_histograms.slice_mut()[..orig_clusters].clone_from_slice(lit_h.slice());
            mb.literal_histograms_size = orig_clusters;
        }
        mb.command_histograms.slice_mut()[..mb.command_histograms_size].clone_from_slice(cmd_h.slice());
        mb.distance_histograms.slice_mut()[..mb.distance_histograms_size].clone_from_slice(dist_h.slice());
    }
    <Alloc as Allocator<u32>>::free_cell(m, orig_map);
    <Alloc as Allocator<HistogramCommand>>::free_cell(m, cmd_h);
    <Alloc as Allocator<HistogramDistance>>::free_cell(m, dist_h);
    <Alloc as Allocator<u8>>::free_cell(m, storage);
    <Alloc as Allocator<u32>>::free_cell(m, map);
    <Alloc as Allocator<u32>>::free_cell(m, best_map);
    <Alloc as Allocator<HistogramLiteral>>::free_cell(m, lit_h);
    <Alloc as Allocator<HistogramLiteral>>::free_cell(m, raw);
}
