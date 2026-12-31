//! The search at the final coding. The written file isn't the stream of Brotli's own encoder but a
//! smaller coding of the same page, looked for at the end (crate::recode). Here a page and its
//! coding are searched together: a candidate costs the bits of its parent's coding carried over to
//! it (`Coded::follow`), several times faster than a Brotli call at quality 11, and closer to what
//! the written file will be.
//!
//! The walks anneal: many short ones at once, in rounds, each round from the best few ends of the
//! one before and cooler. The polish, with the same cost, comes before the first round and after
//! the last.

use crate::compress;
use crate::js::ScriptNames;
use crate::recode::{self, Coded, Coding, Effort, Follower};
use crate::rng::Rng;
use crate::search::last::last_polish;
use crate::search::links;
use crate::search::odds::Odds;
use crate::search::optimizer::{Checkpointed, CostFn, Options, Pool, Run, announce_walks, par_map, run_walks, stopped};
use crate::search::polish::{consistent_start, polish};
use crate::search::profile::{Step, time};
use crate::search::state::{MoveKind, SearchState};
use crate::search::{PageCost, PageKey, page_key};
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Instant;

/// The rounds of walks, and how many of the best ends the next round goes on from.
const ROUNDS: usize = 4;
const KEPT: usize = 8;
/// From this many steps a walk, the best ends of each round get a short final stage, and the next round
/// starts from the best by that: the walks' own cost tells close ends apart badly. The work is the same
/// for any number of steps; a shorter search gains more from as much time in steps.
const RECODED_FROM: usize = 200_000;
/// How many of the ends, and the effort for each: between the rounds, and after the last.
const RECODED: usize = 32;
const RECODE_BETWEEN: Effort = Effort { chains: 4, steps: 96_000 };
const RECODE_LAST: Effort = Effort { chains: 8, steps: 192_000 };
/// The starts of a small page's first round, the consistent one with them, and the size in bits up to which
/// a page is small. On a 4 KB page the others are still hundreds of bits behind after the first round, so the
/// walks they took are lost.
const STARTS: usize = 8;
const SMALL: usize = 2048 * 8;
/// The steps of a round when there is no end to them.
const ENDLESS_STEPS: usize = 5_000;
/// The temperature in bits at the start and the end of the first round's walks; each round's is
/// half the one's before.
const HEAT: (f64, f64) = (8.0, 0.5);
/// The same with PPMd's cost.
const HEAT_ZIP: (f64, f64) = (12.0, 0.5);
/// The share of the walks' moves drawn from the polish's: its single changes, its wide moves.
const POLISH_MOVES: (f64, f64) = (0.15, 0.15);
/// The share of the walks' moves that are the best of a few renames by a guess (links::screened), where the
/// search can change all the names.
const SCREENED: f64 = 0.5;
/// The same with PPMd's cost.
const SCREENED_ZIP: f64 = 0.25;
/// The share of them that rename a cluster of names (links::a_cluster).
const CLUSTERS: f64 = 0.15;
/// The share of the other moves that are drawn by what they cost at the start of the round (search::odds).
const BY_ODDS: f64 = 0.5;
/// The guess, in bits, above which the polish leaves a rename out.
const HOPELESS: f64 = 32.0;
/// The windows of the page parsed again by a move that left the page as it was.
const REFINE: usize = 10;

/// The bits of the page as its parent's coding carried over says it. The state a search with it
/// starts from needs its coding set (`with_coding`).
pub struct CodedCost {
    pub page: Arc<PageCost>,
}

std::thread_local! {
    /// the seed of the candidate this thread costs, for the changes of its coding
    static CANDIDATE_SEED: Cell<u64> = const { Cell::new(0) };
    static FOLLOWER: RefCell<Follower> = RefCell::default();
}

/// Sets the seed of the candidate this thread costs next.
pub fn set_candidate_seed(seed: u64) {
    CANDIDATE_SEED.with(|s| s.set(seed));
}

/// What the literals of a coding cost (Coded::literal_costs).
pub fn literal_costs(coded: &Coded) -> Vec<[u32; 256]> {
    FOLLOWER.with_borrow_mut(|f| coded.literal_costs(f).to_vec())
}

/// The cost of `state` whose page is `data`, by its parent's coding (the state's) carried over.
fn follow_cost(state: &mut SearchState, data: Vec<u8>, key: PageKey) -> usize {
    state.page_key = Some(key);
    let mut coded = state.coded.take().expect("a coding to start from");
    if coded.data != data {
        coded = Arc::new(time(Step::Follow, || FOLLOWER.with_borrow_mut(|f| coded.follow(data, f))));
    }
    let bits = coded.bits;
    state.coded = Some(coded);
    compress::cost_of_bits(bits as usize)
}

/// A move by what is known of the page the state was last costed as (CostFn::propose).
pub fn propose(page: &PageCost, state: &mut SearchState, rand: &mut Rng) -> Option<MoveKind> {
    if state.given && state.enabled(MoveKind::Clusters) && rand.f64() < CLUSTERS {
        let spots = links::spots(page, state)?;
        return links::a_cluster(state, &spots, rand).then_some(MoveKind::Clusters);
    }
    let share = if state.packed.is_some() { SCREENED_ZIP } else { SCREENED };
    if !state.given || rand.f64() >= share * state.free_names() {
        let odds = state.odds.clone().filter(|_| rand.f64() < BY_ODDS)?;
        return odds.draw(state, rand);
    }
    let by = links::guess(page, state)?;
    links::screened(state, by.as_ref(), rand)
}

/// Whether a move is a rename guessed to cost too much (CostFn::hopeless).
pub fn hopeless(page: &PageCost, parent: &SearchState, child: &SearchState) -> bool {
    (parent.names != child.names || parent.js_names != child.js_names)
        && links::guess(page, parent).and_then(|by| by.guess((&parent.names, &parent.js_names), child)).is_some_and(|g| g > HOPELESS)
}

impl CostFn for CodedCost {
    fn propose(&self, state: &mut SearchState, rand: &mut Rng) -> Option<MoveKind> {
        propose(&self.page, state, rand)
    }
    fn hopeless(&self, parent: &SearchState, child: &SearchState) -> bool {
        hopeless(&self.page, parent, child)
    }
    fn cost(&self, state: &mut SearchState) -> usize {
        let data = self.page.page(state);
        let key = time(Step::Key, || page_key(&data));
        follow_cost(state, data, key)
    }
    /// A move that leaves the page as it was makes a change of the coding alone.
    fn cost_if_changed(&self, state: &mut SearchState, parent: Option<PageKey>) -> Option<usize> {
        let data = self.page.page(state);
        let key = time(Step::Key, || page_key(&data));
        if Some(key) != parent {
            return Some(follow_cost(state, data, key));
        }
        let coded = state.coded.take().expect("a coding to start from");
        let seed = CANDIDATE_SEED.with(Cell::get);
        let next = time(Step::Refine, || FOLLOWER.with_borrow_mut(|f| coded.refine(seed, REFINE, f)));
        let bits = next.bits;
        state.page_key = Some(key);
        state.coded = Some(Arc::new(next));
        Some(compress::cost_of_bits(bits as usize))
    }
}

/// The state with a coding of its page: the encoder's own, improved.
pub(crate) fn with_coding(mut state: SearchState, page: &PageCost, effort: Effort) -> SearchState {
    let data = page.page(&mut state);
    let first = recode::read(&compress::smallest_stream(&data), &data).unwrap_or_else(Coding::plain);
    let coding = recode::improve(&recode::Page::new(&data), &[first], effort);
    state.coded = Some(Arc::new(Coded::new(&data, coding, &mut Follower::default())));
    state
}

/// The search from `start`, in bits (compress::cost_of_bits): `o.steps` a walk in all, over the
/// rounds; 0: the rounds over and over until Ctrl+C. With `polish_only` there are no walks. The
/// best state has its coding. A seed gives the same search on any number of threads, for the same
/// number of walks. A `fresh` start isn't a checkpoint's: a small page's search takes others beside it.
pub fn search(start: SearchState, page: Arc<PageCost>, o: &Options, polish_only: bool, fresh: bool) -> (Run, Option<Coding>) {
    let began = Instant::now();
    // a ZIP .cmd's page has one coding, of the size PageCost counts itself
    let zip = compress::bootstrap_in_use() == compress::Bootstrap::Zip;
    let cost: Arc<dyn CostFn> = if zip { page.clone() } else { Arc::new(CodedCost { page: page.clone() }) };
    // the walks go on improving the first coding
    let effort = Effort { chains: 8, steps: (24 * o.steps).clamp(24_000, 240_000) };
    let plain = start.clone();
    let mut state = if zip { start } else { with_coding(start, &page, effort) };
    if zip {
        page.tune_order(&state);
    }
    state.polish_moves = POLISH_MOVES;
    // (from here on any valid names: given.rs)
    state.give_names();
    let first = cost.cost(&mut state);
    // the greedy polish without the names that script variables may share as they are never live together
    // (js_live), and the walks with and without: a name shared too early stands in the way of better ones
    let sharing = state.script.clone();
    let strict = sharing.as_ref().filter(|s| s.apart.iter().any(|a| !a.is_empty())).map(|s| Arc::new(s.strict()));
    if strict.is_some() {
        state.script.clone_from(&strict);
    }
    let mut best = polish(&mut state, cost.as_ref(), o.threads, true);
    state.script.clone_from(&sharing);
    crate::note!("Coded search: {} bits at its first coding, {} polished", first, best);
    let mut found = Run {
        best: state.clone(),
        best_cost: best,
        history: vec![(0, first, first)],
        times: vec![0.0],
        steps: 0,
        seconds: 0.0,
        checkpoints: vec![],
    };
    found.log(0, best, best, began);
    let mut starts = vec![state];
    if fresh && !zip && !polish_only && first <= SMALL {
        starts.extend(other_starts(&plain, &page, o, Effort { chains: 1, steps: effort.steps / 4 }));
        crate::note!("Starts: {}, as the page is small", starts.len());
    }
    let endless = o.steps == 0;
    let per_round = if endless { ENDLESS_STEPS } else { o.steps.div_ceil(ROUNDS) };
    if !polish_only {
        announce_walks(o);
    }
    for round in 0.. {
        if stopped() || polish_only || (!endless && round == ROUNDS) {
            break;
        }
        if zip {
            page.tune_order(&starts[0]);
        }
        let cooler = 0.5f64.powi((round % ROUNDS) as i32);
        let (hot, cold) = if zip { HEAT_ZIP } else { HEAT };
        let so = Options {
            steps: per_round,
            seed: o.seed.wrapping_add((round as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            heat: Some((hot * cooler, cold * cooler)),
            // a page left as it was is a change of the coding
            remutate: if zip { o.remutate } else { 0 },
            early_stop: 0,
            restart: 0,
            checkpoints: false,
            rounds: Some((found.steps, o.steps)),
            ..o.clone()
        };
        let odds = Odds::of(&starts, cost.as_ref(), o.threads);
        starts.iter_mut().zip(odds).for_each(|(s, odds)| s.odds = Some(odds));
        // (all of them share in the last round)
        if strict.is_some() && (endless || round + 1 < ROUNDS) {
            starts = starts.iter().flat_map(|s| [s.clone(), with_script(s, &strict)]).collect();
        }
        let pool_of = |threads: usize| Pool::new(threads, cost.clone(), so.remutate);
        let (runs, winner) = run_walks(&starts, &so, &pool_of);
        let at = began.elapsed().as_secs_f64() - runs[winner].seconds;
        for (&(step, b, now), t) in runs[winner].history.iter().zip(&runs[winner].times).skip(1) {
            found.history.push((found.steps + step, b.min(best), now));
            found.times.push(at + t);
        }
        found.steps += runs[winner].steps;
        let mut order: Vec<usize> = (0..runs.len()).collect();
        order.sort_by_key(|&i| (runs[i].best_cost, i));
        crate::note!(
            "Round {}: {} to {} bits, {} the median",
            round + 1,
            runs[order[0]].best_cost,
            runs.iter().map(|r| r.best_cost).max().unwrap(),
            median(&runs)
        );
        // (an endless search has 0 steps; one stopped goes straight to the end)
        let recoded = !zip && o.steps >= RECODED_FROM && !stopped();
        order.truncate(if recoded { RECODED } else { KEPT });
        starts = order.iter().map(|&i| with_script(&runs[i].best, &sharing)).collect();
        if recoded {
            starts = recode_ends(&starts, if round + 1 == ROUNDS { RECODE_LAST } else { RECODE_BETWEEN }, o.threads);
        }
        best = best.min(runs[winner].best_cost);
        if o.checkpoints {
            found.checkpoints.push(checkpoint(&found, &starts[0], &page, began));
        }
    }
    let mut state = starts.swap_remove(0);
    if zip {
        page.tune_order(&state);
    }
    best = polish(&mut state, cost.as_ref(), o.threads, true);
    if zip {
        (state, best) = end_line(state, best, &page, o);
    } else {
        last_polish(&mut state, &page, cost.as_ref(), o.threads, Effort::after(found.steps).parts().0);
        best = cost.cost(&mut state);
    }
    found.log(found.steps, best, best, began);
    found.seconds = began.elapsed().as_secs_f64();
    if o.checkpoints {
        found.checkpoints.push(checkpoint(&found, &state, &page, began));
    }
    if o.stats
        && let (Some(costed), Some(spots)) = (links::Costed::of(&state), links::spots(&page, &state))
    {
        let (copies, ends, renames) = links::at_names(&costed, &spots);
        eprintln!(
            "Copies: {copies} from the page; {ends} of their {} ends are at two words that differ, {renames} at a name to give",
            2 * copies
        );
    }
    (found.best, found.best_cost) = (state, best);
    let coding = found.best.coded.as_ref().map(|c| c.coding.clone());
    (found, coding)
}

/// The state with its script's variables under these conflicts.
fn with_script(state: &SearchState, script: &Option<Arc<ScriptNames>>) -> SearchState {
    let mut s = state.clone();
    s.script.clone_from(script);
    s
}

/// Starts unlike the consistent one, `start` (SearchState::start_over), each made consistent and given a
/// coding. The walks polish them well enough themselves.
fn other_starts(start: &SearchState, page: &PageCost, o: &Options, effort: Effort) -> Vec<SearchState> {
    let numbers: Vec<usize> = (1..STARTS.min(o.walks)).collect();
    let each = o.threads.div_ceil(numbers.len().max(1));
    par_map(&numbers, o.threads, |&k| {
        let mut rand = Rng::new(o.seed ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x57a7);
        let mut s = start.clone();
        s.start_over(&mut rand, k, o.clone_names);
        consistent_start(&mut s, page, each);
        let mut s = with_coding(s, page, effort);
        s.polish_moves = POLISH_MOVES;
        s.give_names();
        s
    })
}

/// The page near `state`'s with the smallest ZIP .cmd (zip::cmd): 1 page in 256 has the CRC for the
/// short header, so a move or a few are tried until some do. `state` itself if its .cmd is as small as
/// its cost says, or none is smaller.
fn end_line(state: SearchState, cost: usize, page: &PageCost, o: &Options) -> (SearchState, usize) {
    const TRIES: u64 = 1 << 16;
    let size = crate::zip::cmd(&page.page(&mut state.clone())).map_or(usize::MAX, |c| c.0.len());
    if crate::zip::fits_cost(size, cost) {
        return (state, cost);
    }
    let seeds: Vec<u64> = (0..TRIES).collect();
    let tried = par_map(&seeds, o.threads, |&i| {
        let mut rand = Rng::new(o.seed ^ (i + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut s = state.clone();
        for _ in 0..=i % 4 {
            s.mutate(&mut rand);
        }
        let data = page.page(&mut s);
        crate::zip::ends_line(&data).then(|| (page.cost(&mut s), s, data))
    });
    let mut tried: Vec<(usize, SearchState, Vec<u8>)> = tried.into_iter().flatten().collect();
    tried.sort_by_key(|t| t.0);
    let n = tried.len();
    let pages: Vec<(usize, &[u8])> = tried.iter().map(|t| (t.0, &t.2[..])).collect();
    let found = crate::zip::smallest(&pages, size, o.threads).map(|(i, _)| tried.swap_remove(i));
    crate::note!(
        "ZIP: {n} pages near the best end cmd's line, {}",
        found.as_ref().map_or("none fit".into(), |f| format!("the smallest {:+} bits", f.0 as isize - cost as isize))
    );
    found.map_or((state, cost), |(c, s, _)| (s, c))
}

fn median(runs: &[Run]) -> usize {
    let mut costs: Vec<usize> = runs.iter().map(|r| r.best_cost).collect();
    costs.sort_unstable();
    costs[costs.len() / 2]
}

/// The state for a checkpoint, with its cost at Brotli's own coding: a checkpoint has no coding, and
/// its reader checks that cost.
fn checkpoint(found: &Run, state: &SearchState, page: &PageCost, began: Instant) -> Checkpointed {
    let mut state = state.clone();
    let cost = page.cost(&mut state);
    (found.steps, began.elapsed().as_secs_f64(), cost, state.clone(), (cost, state))
}

/// The best KEPT of the ends by a short final stage each, with the codings it found.
fn recode_ends(ends: &[SearchState], effort: Effort, threads: usize) -> Vec<SearchState> {
    let mut done = par_map(ends, (threads / effort.chains).max(1), |s| {
        let coded = s.coded.as_ref().expect("a walk's coding");
        let page = recode::Page::new(&coded.data);
        let coding = recode::improve(&page, std::slice::from_ref(&coded.coding), effort);
        let bits = recode::Meter::best().bits(&page, &coding);
        let coded = Coded::new(&coded.data, coding, &mut Follower::default());
        let mut s = s.clone();
        s.coded = Some(Arc::new(coded));
        (bits, s)
    });
    // (stable: equal ones in the walks' order)
    done.sort_by_key(|d| d.0);
    done.truncate(KEPT);
    done.into_iter().map(|d| d.1).collect()
}
