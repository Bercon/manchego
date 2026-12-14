//! Local search over the size state with a queue of candidates costed in worker threads: DLAS
//! (diversified late acceptance search, https://arxiv.org/pdf/1806.09328.pdf). A candidate is a
//! mutation of the walk's state when it was queued; candidates are taken in queue order (not
//! completion order), and every seed comes from one generator, so a seed gives the same search
//! however the threads are scheduled. run_walks runs independent walks at once and keeps the
//! smallest. What was tried and removed is in docs/EXPERIMENTS.md.

use crate::rng::Rng;
use crate::search::profile::{time, Step};
use crate::search::state::{MoveKind, SearchState};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::mpsc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Set to end the search early (Ctrl+C, main.rs): the search stops at its next step and returns
/// its best so far. `steps` 0 searches until this is set.
pub static STOP: AtomicBool = AtomicBool::new(false);

pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// The search's cost function (thread safe).
pub trait CostFn: Send + Sync {
    /// The cost of a state (may set its names).
    fn cost(&self, state: &mut SearchState) -> usize;
    /// The cost, or None when the state's page is the one with key `parent` (a move that changed
    /// nothing visible). Costs that can't tell always cost.
    fn cost_if_changed(&self, state: &mut SearchState, parent: Option<crate::search::PageKey>) -> Option<usize> {
        let _ = parent;
        Some(self.cost(state))
    }
    /// The page bytes of a state (sets its names), when the cost targets moves by heat.
    fn page_of(&self, state: &mut SearchState) -> Option<Vec<u8>> {
        let _ = state;
        None
    }
    /// cost_if_changed for a state whose page (page_of) is already made.
    fn cost_page(&self, state: &mut SearchState, page: Vec<u8>, parent: Option<crate::search::PageKey>) -> Option<usize> {
        let _ = page;
        self.cost_if_changed(state, parent)
    }
    /// A costed state's page and its heat (bits per byte in sixteenths, and the stream's copies),
    /// when the cost keeps them.
    fn heat_of(&self, state: &SearchState) -> Option<(Arc<Vec<u8>>, Arc<crate::search::HeatEntry>)> {
        let _ = state;
        None
    }
}

/// The move kinds heat-targeted moves choose among (docs/EXPERIMENTS.md, the heat study).
pub const HEAT_TARGETED: [MoveKind; 3] = [MoveKind::Statements, MoveKind::LocalNames, MoveKind::Fields];

/// The mean heat (bits per byte) of the parent's bytes that `child` changes; a pure insertion or
/// deletion takes the 8 bytes around it. None when nothing changed.
pub fn changed_heat(parent: &[u8], heat: &[u8], child: &[u8]) -> Option<f64> {
    let pre = parent.iter().zip(child).take_while(|(a, b)| a == b).count();
    if pre == parent.len() && pre == child.len() {
        return None;
    }
    let max_suf = parent.len().min(child.len()) - pre;
    let suf = parent.iter().rev().zip(child.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    let (lo, hi) = (pre, parent.len() - suf);
    let h = |i: usize| heat.get(i).copied().unwrap_or(0) as f64 / 16.0;
    let (sum, n) = if parent.len() == child.len() {
        (lo..hi).filter(|&i| parent[i] != child[i]).fold((0.0, 0), |(s, n), i| (s + h(i), n + 1))
    } else if hi > lo {
        ((lo..hi).map(h).sum(), hi - lo)
    } else {
        let (a, b) = (lo.saturating_sub(4), (lo + 4).min(parent.len()));
        ((a..b).map(h).sum(), b - a)
    };
    Some(if n == 0 { 0.0 } else { sum / n as f64 })
}

/// Copy-linked moves so far: tried (a move of a linked kind drew a link), met a copy, placed a
/// second move there.
pub static LINK_STATS: [std::sync::atomic::AtomicUsize; 3] =
    [std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0)];

/// The bytes of `parent` that `child` changes, as a range of `child` (an insertion or deletion:
/// the byte on each side). None when nothing changed.
pub fn changed_range(parent: &[u8], child: &[u8]) -> Option<(usize, usize)> {
    let pre = parent.iter().zip(child).take_while(|(a, b)| a == b).count();
    if pre == parent.len() && pre == child.len() {
        return None;
    }
    let max_suf = parent.len().min(child.len()) - pre;
    let suf = parent.iter().rev().zip(child.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    let hi = child.len() - suf;
    Some(if hi > pre { (pre, hi) } else { (pre.saturating_sub(1), (pre + 1).min(child.len())) })
}

/// For a copy-linked move: the bytes at the other end of a copy (`copies`: position, length,
/// distance in `parent`) whose source or target the move from `parent` to `child` changes, as a
/// range of `child`; one such copy at random. None when the move meets no copy.
pub fn linked_region(parent: &[u8], copies: &[(u32, u32, u32)], child: &[u8], rand: &mut Rng) -> Option<(usize, usize)> {
    let pre = parent.iter().zip(child).take_while(|(a, b)| a == b).count();
    if pre == parent.len() && pre == child.len() {
        return None;
    }
    let max_suf = parent.len().min(child.len()) - pre;
    let suf = parent.iter().rev().zip(child.iter().rev()).take(max_suf).take_while(|(a, b)| a == b).count();
    // the changed bytes in the parent, an insertion as the bytes on each side
    let (lo, hi) = if parent.len() - suf > pre { (pre, parent.len() - suf) } else { (pre.saturating_sub(1), (pre + 1).min(parent.len())) };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for &(at, len, d) in copies {
        let (at, len, d) = (at as usize, len as usize, d as usize);
        let (t, s) = (at, at - d);
        for (from, to) in [(t, s), (s, t)] {
            let (a, b) = (lo.max(from), hi.min(from + len));
            if a < b {
                let (x, y) = (to + (a - from), to + (b - from));
                // the other end, outside the change itself
                if y <= lo || x >= hi {
                    ends.push((x, y));
                }
            }
        }
    }
    if ends.is_empty() {
        return None;
    }
    let (x, y) = ends[rand.below(ends.len())];
    // in the child's positions: past the change, shifted by its length difference
    let shift = |i: usize| if i >= hi { (i + child.len()).saturating_sub(parent.len()) } else { i };
    Some((shift(x), shift(y)))
}

#[derive(Clone, Debug)]
pub struct Options {
    /// a walk's steps; 0: until STOP is set (Ctrl+C)
    pub steps: usize,
    pub queue_length: usize,
    pub threads: usize,
    pub seed: u64,
    /// the DLAS history length
    pub dlas_history: usize,
    /// the cost's units per byte, for the progress line: 1 (bytes) or 8 (bits)
    pub unit: usize,
    /// the wide polish after the walks (search.polish wide, build::run_search)
    pub wide_polish: bool,
    /// the wide polish chosen by search.polish auto (the build says so)
    pub auto_polish: bool,
    /// keep the walk's best every `checkpoint_every` steps (0: only at its end) in Run::
    /// checkpoints, for `--checkpoints` (search::checkpoint); not with restarts
    pub checkpoints: bool,
    pub checkpoint_every: usize,
    pub progress: bool,
    /// Print the move kinds' statistics at the end.
    pub stats: bool,
    /// experimental: stall-triggered kicks: a walk whose best hasn't improved for this many steps
    /// (0: never) restarts from its best after `kick_moves` random moves, its acceptance rule reset
    pub kick_after: usize,
    pub kick_moves: usize,
    /// experimental: restarts (run_restarts): a search episode ends when its best hasn't improved for this many
    /// steps (0: one episode, no restarts); the next starts afresh from the start state, or with
    /// `strains` from the best state so far
    pub restart: usize,
    /// per round after the first episode: this many strains of the best state, each with a
    /// different random `strain_share` of its linked groups randomized (SearchState::randomize),
    /// each searched as an episode (0: fresh restarts)
    pub strains: usize,
    pub strain_share: f64,
    /// a move whose page is its parent's is drawn again (from the same seeded generator), up to
    /// this many times (3: about a fifth of the moves change nothing); 0: costed as it is
    pub remutate: usize,
    /// heat-targeted moves: a statement, local name or field move is the hottest of this many
    /// (Pool::with_target; 0 or 1: off)
    pub heat_target: usize,
    /// copy-linked moves: half of the statement, local name and field moves get a second move of
    /// the same kind, the one of this many that changes the bytes at the other end of a Brotli
    /// copy from the first move's bytes (Pool::with_target, linked_region; 0 or 1: off)
    pub link_moves: usize,
    /// restarts regroup the locals by clones (search::clones), each with a seed of its own:
    /// every other fresh restart, and the first strain of each round
    pub clone_names: bool,
    /// independent searches at once (run_walks): walk i on `seed + i`, each with `queue_length`
    /// candidates in flight; the smallest wins
    pub walks: usize,
    /// a walk's slot on the shared progress board (run_walks): the board, the walk, and the steps
    /// done before this run (restart episodes)
    pub board: Option<(Arc<Board>, usize, usize)>,
}

/// The walks' progress, for run_walks' status line: per walk its steps and best cost.
#[derive(Debug, Default)]
pub struct Board {
    steps: Vec<AtomicUsize>,
    best: Vec<AtomicUsize>,
}

impl Board {
    fn new(walks: usize) -> Board {
        Board { steps: (0..walks).map(|_| AtomicUsize::new(0)).collect(), best: (0..walks).map(|_| AtomicUsize::new(usize::MAX)).collect() }
    }
}

impl Default for Options {
    fn default() -> Options {
        Options {
            steps: 0,
            queue_length: 4,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            seed: 0,
            dlas_history: 5,
            unit: 1,
            wide_polish: false,
            auto_polish: false,
            checkpoints: false,
            checkpoint_every: 0,
            progress: true,
            stats: false,
            remutate: 3,
            heat_target: 0,
            link_moves: 0,
            kick_after: 0,
            kick_moves: 20,
            restart: 0,
            strains: 0,
            strain_share: 0.0,
            clone_names: false,
            walks: 1,
            board: None,
        }
    }
}

// ---------------------------------------------------------------- acceptance rules

/// DLAS's acceptance rule.
struct Rule {
    cost_max: f64,
    history: Vec<f64>,
    n: usize,
    current: f64,
}

impl Rule {
    fn new(o: &Options, cost: usize) -> Rule {
        let c = cost as f64;
        Rule { cost_max: c, history: vec![c; o.dlas_history], n: o.dlas_history, current: c }
    }

    fn accepts(&self, cand: f64) -> bool {
        cand == self.current || cand < self.cost_max
    }

    fn update(&mut self, i: usize, new: f64) {
        let prev = self.current;
        self.current = new;
        let v = i % self.history.len();
        if new > self.history[v] {
            self.history[v] = new;
        } else if new < self.history[v] && new < prev {
            if self.history[v] == self.cost_max {
                self.n -= 1;
            }
            self.history[v] = new;
            if self.n == 0 {
                self.cost_max = self.history.iter().cloned().fold(f64::MIN, f64::max);
                self.n = self.history.iter().filter(|&&h| h == self.cost_max).count();
            }
        }
    }
}

// ---------------------------------------------------------------- worker pool

type Task = (u64, Arc<SearchState>, Option<u64>);
/// (ticket, state, cost, the move made: None for a state costed as it was)
type Done = (u64, Box<SearchState>, usize, Option<MoveKind>);

/// Threads that mutate and cost candidates: a task is (ticket, parent, seed); no seed = cost the
/// parent itself.
pub struct Pool {
    tasks: Option<mpsc::Sender<Task>>,
    done: mpsc::Receiver<Done>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    pub fn new(threads: usize, cost: Arc<dyn CostFn>, remutate: usize) -> Pool {
        Pool::with_target(threads, cost, remutate, 0, 0)
    }

    /// `target` > 1: a move of a HEAT_TARGETED kind is the hottest of `target` moves of that kind
    /// (changed_heat over the parent's heat; the cost must keep pages, CostFn::heat_of).
    ///
    /// `link` > 1: half of the moves of those kinds get a linked second move (Options::link_moves).
    pub fn with_target(threads: usize, cost: Arc<dyn CostFn>, remutate: usize, target: usize, link: usize) -> Pool {
        let (task_tx, task_rx) = mpsc::channel::<Task>();
        let (done_tx, done_rx) = mpsc::channel::<Done>();
        let task_rx = Arc::new(Mutex::new(task_rx));
        let handles = (0..threads.max(1))
            .map(|_| {
                let rx = task_rx.clone();
                let tx = done_tx.clone();
                let cost = cost.clone();
                std::thread::spawn(move || loop {
                    let task = rx.lock().unwrap().recv();
                    let Ok((ticket, parent, seed)) = task else { return };
                    let mut child = time(Step::Clone, || Box::new((*parent).clone()));
                    let mut kind = None;
                    let mut c = None;
                    if let Some(seed) = seed {
                        let mut rand = Rng::new(seed);
                        // a move, and its page when targeting made it already
                        let draw_one = |rand: &mut Rng| -> (Box<SearchState>, MoveKind, Option<Vec<u8>>) {
                            let mut child = time(Step::Clone, || Box::new((*parent).clone()));
                            if target < 2 {
                                let k = time(Step::Mutate, || child.mutate(rand));
                                return (child, k, None);
                            }
                            let Some(k) = child.pick_kind(rand) else { return (child, MoveKind::Decls, None) };
                            let heat = if HEAT_TARGETED.contains(&k) { cost.heat_of(&parent) } else { None };
                            let Some((page, heat)) = heat else {
                                time(Step::Mutate, || child.apply_move(k, rand));
                                return (child, k, None);
                            };
                            let mut best: Option<(f64, Box<SearchState>, Vec<u8>)> = None;
                            for j in 0..target {
                                let mut c = if j == 0 { std::mem::replace(&mut child, Box::new((*parent).clone())) } else { Box::new((*parent).clone()) };
                                time(Step::Mutate, || c.apply_move(k, rand));
                                let Some(p) = cost.page_of(&mut c) else { return (c, k, None) };
                                let h = changed_heat(&page, &heat.bits, &p).unwrap_or(-1.0);
                                if best.as_ref().is_none_or(|b| h > b.0) {
                                    best = Some((h, c, p));
                                }
                            }
                            let (_, c, p) = best.unwrap();
                            (c, k, Some(p))
                        };
                        // copy-linked: a second move of the kind, the one of `link` whose changed
                        // bytes meet the other end of a copy that the first move's bytes take part in
                        let draw = |rand: &mut Rng| -> (Box<SearchState>, MoveKind, Option<Vec<u8>>) {
                            let (mut c, k, p) = draw_one(rand);
                            if link < 2 || !HEAT_TARGETED.contains(&k) || rand.below(2) != 0 {
                                return (c, k, p);
                            }
                            let Some((page, heat)) = cost.heat_of(&parent) else { return (c, k, p) };
                            let Some(p) = p.or_else(|| cost.page_of(&mut c)) else { return (c, k, None) };
                            LINK_STATS[0].fetch_add(1, Ordering::Relaxed);
                            let Some(region) = linked_region(&page, &heat.copies, &p, rand) else { return (c, k, Some(p)) };
                            LINK_STATS[1].fetch_add(1, Ordering::Relaxed);
                            let mut best: Option<(usize, Box<SearchState>, Vec<u8>)> = None;
                            for _ in 0..link {
                                let mut c2 = Box::new((*c).clone());
                                time(Step::Mutate, || c2.apply_move(k, rand));
                                let Some(p2) = cost.page_of(&mut c2) else { break };
                                let Some((lo, hi)) = changed_range(&p, &p2) else { continue };
                                let meet = hi.min(region.1).saturating_sub(lo.max(region.0));
                                if meet > 0 && best.as_ref().is_none_or(|b| meet > b.0) {
                                    best = Some((meet, c2, p2));
                                }
                            }
                            match best {
                                Some((_, c2, p2)) => {
                                    LINK_STATS[2].fetch_add(1, Ordering::Relaxed);
                                    (c2, k, Some(p2))
                                }
                                None => (c, k, Some(p)),
                            }
                        };
                        let cost_drawn = |child: &mut Box<SearchState>, page: Option<Vec<u8>>| match page {
                            Some(p) => cost.cost_page(child, p, parent.page_key),
                            None => cost.cost_if_changed(child, parent.page_key),
                        };
                        let (ch, k, page) = draw(&mut rand);
                        (child, kind) = (ch, Some(k));
                        c = cost_drawn(&mut child, page);
                        // moves that change nothing visible are drawn again
                        for _ in 0..remutate {
                            if c.is_some() {
                                break;
                            }
                            let (ch, k, page) = draw(&mut rand);
                            (child, kind) = (ch, Some(k));
                            c = cost_drawn(&mut child, page);
                        }
                    }
                    drop(parent);
                    let c = c.unwrap_or_else(|| cost.cost(&mut child));
                    if tx.send((ticket, child, c, kind)).is_err() {
                        return;
                    }
                })
            })
            .collect();
        Pool { tasks: Some(task_tx), done: done_rx, handles }
    }

    fn submit(&self, task: Task) {
        self.tasks.as_ref().unwrap().send(task).unwrap();
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.tasks.take();
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

/// The candidates in flight, taken in queue order.
struct Queue<'p> {
    pool: &'p Pool,
    order: VecDeque<u64>,
    ready: HashMap<u64, (Box<SearchState>, usize, Option<MoveKind>)>,
    next: u64,
    rand: Rng,
}

impl Queue<'_> {
    fn put(&mut self, parent: &Arc<SearchState>, mutate: bool) {
        let seed = mutate.then(|| self.rand.next_u64());
        self.pool.submit((self.next, parent.clone(), seed));
        self.order.push_back(self.next);
        self.next += 1;
    }

    fn get(&mut self) -> (Box<SearchState>, usize, Option<MoveKind>) {
        let ticket = self.order.pop_front().unwrap();
        loop {
            if let Some((s, c, kind)) = self.ready.remove(&ticket) {
                return (s, c, kind);
            }
            let (t, s, c, kind) = self.pool.done.recv().unwrap();
            self.ready.insert(t, (s, c, kind));
        }
    }
}

/// The search's outcome: the best state, and (step, best, current) every 50 steps, at every new
/// best and at the end, with the seconds since the start of each in `times`.
pub struct Run {
    pub best: SearchState,
    pub best_cost: usize,
    pub history: Vec<(usize, usize, usize)>,
    pub times: Vec<f64>,
    pub steps: usize,
    pub seconds: f64,
    /// with Options::checkpoints: (step, seconds, best cost, best state) every
    /// Options::checkpoint_every steps and at the end
    pub checkpoints: Vec<(usize, f64, usize, SearchState)>,
}

/// One walk from `state` (see the module docs).
pub fn run(state: SearchState, pool: &Pool, o: &Options) -> Run {
    let began = Instant::now();
    let mut q = Queue { pool, order: VecDeque::new(), ready: HashMap::new(), next: 0, rand: Rng::new(o.seed) };
    // per move kind: (tries, accepted at <= cost (equal = 1/2), improvements, equal cost)
    let mut stats = [(0usize, 0f64, 0usize, 0usize); MoveKind::COUNT];
    let init = Arc::new(state);
    q.put(&init, false);
    for _ in 0..o.queue_length {
        q.put(&init, true);
    }
    let (first, cost, _) = q.get();
    let first = Arc::new(*first);
    let mut best = first.clone();
    let mut best_cost = cost;
    let mut current = first.clone();
    let mut rule = Rule::new(o, cost);
    let mut tick = 0;
    // kicks: the walk's best since its last kick, its cost, the step it last improved, a kick in flight
    let mut kick = (first.clone(), cost, 0, false);
    let mut history = vec![(0, cost, cost)];
    let mut times = vec![began.elapsed().as_secs_f64()];
    let mut last_print = Instant::now();
    let mut g = 0;
    let mut last_improved = 0;
    let mut checkpoints = Vec::new();
    loop {
        if (o.steps > 0 && g >= o.steps) || stopped() {
            break;
        }
        let (cand, cand_cost, kind) = q.get();
        let improved = cand_cost < best_cost;
        let cand = Arc::new(*cand);
        if kind.is_none() && kick.3 {
            // the kicked state: taken whatever its cost, the rule starts again from it
            kick.3 = false;
            kick.2 = g;
            current = cand.clone();
            rule = Rule::new(o, cand_cost);
            tick = 0;
        } else {
            let mut new = rule.current;
            if let Some(kind) = kind {
                let st = &mut stats[kind as usize];
                st.0 += 1;
                st.1 += if (cand_cost as f64) < new { 1.0 } else if cand_cost as f64 == new { 0.5 } else { 0.0 };
                st.2 += ((cand_cost as f64) < new) as usize;
                st.3 += (cand_cost as f64 == new) as usize;
            }
            if rule.accepts(cand_cost as f64) {
                current = cand.clone();
                new = cand_cost as f64;
            }
            rule.update(tick, new);
            tick += 1;
        }
        if improved {
            best = cand.clone();
            best_cost = cand_cost;
            last_improved = g;
        }
        if cand_cost < kick.1 {
            kick = (cand.clone(), cand_cost, g, kick.3);
        }
        if o.kick_after > 0 && !kick.3 && g - kick.2 >= o.kick_after {
            let mut kicked = (*kick.0).clone();
            for _ in 0..o.kick_moves {
                kicked.mutate(&mut q.rand);
            }
            kick.3 = true;
            q.put(&Arc::new(kicked), false);
        } else {
            q.put(&current, true);
        }
        let cur = rule.current as usize;
        if improved || g % 50 == 49 {
            history.push((g + 1, best_cost, cur));
            times.push(began.elapsed().as_secs_f64());
        }
        g += 1;
        if o.checkpoints && o.checkpoint_every > 0 && g % o.checkpoint_every == 0 {
            checkpoints.push((g, began.elapsed().as_secs_f64(), best_cost, (*best).clone()));
        }
        if let Some((b, i, before)) = &o.board {
            b.steps[*i].store(before + g, Ordering::Relaxed);
            b.best[*i].fetch_min(best_cost, Ordering::Relaxed);
        }
        if o.progress && last_print.elapsed().as_secs_f64() > 0.5 {
            last_print = Instant::now();
            let rate = g as f64 / began.elapsed().as_secs_f64();
            let of = if o.steps > 0 { format!("/{}", o.steps) } else { String::new() };
            let left = remaining(o.steps.saturating_sub(g), rate);
            eprint!("\r  step {g}{of} B:{} C:{} M:{} ({rate:.0} steps/s{left})   ", best_cost.div_ceil(o.unit), cur.div_ceil(o.unit), (rule.cost_max as usize).div_ceil(o.unit));
            let _ = std::io::stderr().flush();
        }
        if o.restart > 0 && g - last_improved >= o.restart {
            break;
        }
    }
    if o.progress {
        eprintln!();
    }
    if o.stats {
        eprintln!("Moves: kind, tries, accepted at <= cost (equal = 1/2), improvements, equal cost (neutral)");
        for (k, s) in stats.iter().enumerate() {
            if s.0 > 0 {
                let pct = |n: f64| 100.0 * n / s.0 as f64;
                eprintln!("  {:<13} {:>7} {:>6.2}% {:>6.2}% {:>6.2}%", MoveKind::ALL[k].name(), s.0, pct(s.1), pct(s.2 as f64), pct(s.3 as f64));
            }
        }
    }
    history.push((g, best_cost, rule.current as usize));
    times.push(began.elapsed().as_secs_f64());
    // drain the candidates still in flight (the pool is reused by the polish)
    while !q.order.is_empty() {
        q.get();
    }
    let best = Arc::try_unwrap(best).unwrap_or_else(|a| (*a).clone());
    if o.checkpoints && checkpoints.last().is_none_or(|c: &(usize, f64, usize, SearchState)| c.0 != g) {
        checkpoints.push((g, began.elapsed().as_secs_f64(), best_cost, best.clone()));
    }
    Run { best, best_cost, history, times, steps: g, seconds: began.elapsed().as_secs_f64(), checkpoints }
}

/// ", h:mm:ss left" for `steps` more at `rate` steps a second; nothing without a step count.
fn remaining(steps: usize, rate: f64) -> String {
    if steps == 0 || rate <= 0.0 {
        return String::new();
    }
    let s = (steps as f64 / rate).round() as u64;
    format!(", {}:{:02}:{:02} left", s / 3600, s / 60 % 60, s % 60)
}

/// The walks (`Options::walks`): that many searches at once, walk i a `run_restarts` from
/// `starts[i % starts.len()]` (one start, or the walks of a checkpoint) on seed `seed + i` with a pool of its own (`pool_of(threads)`, the threads shared out evenly);
/// the runs, and the index of the smallest (the first on a tie). A walk gives the same result
/// alone (`walks: 1`, its seed) as among others: its own queue and seed decide it, not the threads
/// or the other walks (the cost cache they share only remembers costs).
pub fn run_walks(starts: &[SearchState], o: &Options, pool_of: &(dyn Fn(usize) -> Pool + Sync)) -> (Vec<Run>, usize) {
    let w = o.walks.max(1);
    if o.progress {
        let steps = if o.steps > 0 { format!("{} steps each", o.steps) } else { "until Ctrl+C (the build then writes the best so far)".to_string() };
        let threads = if w == 1 { o.threads } else { (o.threads / w).max(1) };
        println!("Starting search: {w} walk{} at queue {} ({threads} threads each), {steps}", if w == 1 { "" } else { "s" }, o.queue_length);
    }
    if w == 1 {
        let pool = pool_of(o.threads);
        return (vec![run_restarts(starts[0].clone(), &pool, o)], 0);
    }
    let per = (o.threads / w).max(1);
    let board = Arc::new(Board::new(w));
    let done = AtomicUsize::new(0);
    let began = Instant::now();
    let runs: Vec<Run> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..w)
            .map(|i| {
                let (board, done) = (board.clone(), &done);
                scope.spawn(move || {
                    let mut so = o.clone();
                    so.seed = o.seed.wrapping_add(i as u64);
                    so.progress = false;
                    so.board = Some((board, i, 0));
                    let pool = pool_of(per);
                    let r = run_restarts(starts[i % starts.len()].clone(), &pool, &so);
                    done.fetch_add(1, Ordering::Relaxed);
                    r
                })
            })
            .collect();
        let mut last = Instant::now();
        let mut shown = false;
        while done.load(Ordering::Relaxed) < w {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if o.progress && last.elapsed().as_secs_f64() > 0.5 {
                last = Instant::now();
                let steps: Vec<usize> = board.steps.iter().map(|s| s.load(Ordering::Relaxed)).collect();
                let best = board.best.iter().map(|b| b.load(Ordering::Relaxed)).min().unwrap_or(usize::MAX);
                let total: usize = steps.iter().sum();
                let of = if o.steps > 0 { format!("/{}", o.steps) } else { String::new() };
                let best = if best == usize::MAX { "-".to_string() } else { best.div_ceil(o.unit).to_string() };
                let rate = total as f64 / began.elapsed().as_secs_f64();
                let left = remaining((o.steps * w).saturating_sub(total), rate);
                shown = true;
                eprint!("\r  {w} walks: step {}{of} B:{best} ({rate:.0} steps/s{left})   ", steps.iter().min().unwrap());
                let _ = std::io::stderr().flush();
            }
        }
        if shown {
            eprintln!();
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let best = (0..w).min_by_key(|&i| (runs[i].best_cost, i)).unwrap();
    (runs, best)
}

/// The search with restarts (`Options::restart`): episodes of `run`, each ending when its best
/// stalls, until the steps run out (or STOP is set); the best of them. The first starts from
/// `state`; then, without strains, each starts from `state` again; with strains, each round
/// takes the best state so far, splits its linked groups at random into shares and searches one
/// strain per share, that share randomized. Deterministic for a seed.
pub fn run_restarts(state: SearchState, pool: &Pool, o: &Options) -> Run {
    if o.restart == 0 {
        return run(state, pool, o);
    }
    let began = Instant::now();
    let mut rand = Rng::new(o.seed ^ 0x5eed_5747_a125);
    let mut total: Option<Run> = None;
    let mut episode = 0u64;
    let mut queue: VecDeque<SearchState> = VecDeque::from([state.clone()]);
    let mut log = Vec::new();
    // clone_names: a generator of its own, so the strains are the same with it as without
    let mut clone_rand = Rng::new(o.seed ^ 0xc10e_5eed_7a11);
    let regroup = |s: &mut SearchState, r: &mut Rng| {
        s.local_groups = super::clones::clone_groups(s, Some(r));
        s.page_key = None;
    };
    let mut fresh = 0usize;
    loop {
        let steps_done = total.as_ref().map_or(0, |t| t.steps);
        if (o.steps > 0 && steps_done >= o.steps) || stopped() {
            break;
        }
        let start = match queue.pop_front() {
            Some(s) => s,
            None if o.strains == 0 => {
                // every other fresh restart: the locals regrouped by another clustering
                fresh += 1;
                let mut s = state.clone();
                if o.clone_names && fresh % 2 == 1 {
                    regroup(&mut s, &mut clone_rand);
                }
                s
            }
            None => {
                let best = &total.as_ref().unwrap().best;
                let groups = best.linked_groups();
                let n = o.strains;
                let share = if o.strain_share > 0.0 { o.strain_share } else { 1.0 / n as f64 };
                let per = ((groups as f64 * share).round() as usize).clamp(1, groups);
                // a fresh random order of the groups each round; strain i takes the i-th slice
                // (wrapping around when the shares add up to more than the whole)
                let mut order: Vec<usize> = (0..groups).collect();
                for i in (1..groups).rev() {
                    order.swap(i, rand.below(i + 1));
                }
                for i in 0..n {
                    let mut chosen = vec![false; groups];
                    for j in 0..per {
                        chosen[order[(i * per + j) % groups]] = true;
                    }
                    let mut s = best.clone();
                    s.randomize(&mut rand, &chosen);
                    s.page_key = None;
                    // the first strain: also the locals regrouped, from its own statements
                    if o.clone_names && i == 0 {
                        regroup(&mut s, &mut clone_rand);
                    }
                    queue.push_back(s);
                }
                queue.pop_front().unwrap()
            }
        };
        let mut oe = o.clone();
        oe.seed = o.seed.wrapping_add(episode.wrapping_mul(0x9e37_79b9));
        oe.checkpoints = false;
        if let Some((b, i, _)) = &o.board {
            oe.board = Some((b.clone(), *i, steps_done));
        }
        if o.steps > 0 {
            oe.steps = o.steps - steps_done;
        }
        oe.progress = false;
        let r = run(start, pool, &oe);
        log.push(format!("{}->{}", r.history[0].1, r.best_cost));
        let offset = began.elapsed().as_secs_f64() - r.seconds;
        total = Some(match total {
            None => r,
            Some(mut t) => {
                for (&(step, best, cur), &time) in r.history.iter().zip(&r.times) {
                    t.history.push((t.steps + step, best.min(t.best_cost), cur));
                    t.times.push(offset + time);
                }
                t.steps += r.steps;
                if r.best_cost < t.best_cost {
                    t.best = r.best;
                    t.best_cost = r.best_cost;
                }
                t
            }
        });
        episode += 1;
        if o.progress {
            eprint!("
  episode {episode}: {} (best {})          ", log.last().unwrap(), total.as_ref().unwrap().best_cost);
            let _ = std::io::stderr().flush();
        }
    }
    let mut t = total.unwrap();
    t.seconds = began.elapsed().as_secs_f64();
    if o.progress {
        eprintln!();
    }
    if o.stats {
        eprintln!("Episodes ({}): {}", log.len(), log.join(" "));
    }
    t
}

// ---------------------------------------------------------------- parallel map

/// f(item) for every item on `threads` threads, results in order.
pub fn par_map<T: Sync, R: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= items.len() {
                    return;
                }
                let r = f(&items[i]);
                *out[i].lock().unwrap() = Some(r);
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_ranges() {
        assert_eq!(changed_range(b"abcdef", b"abcdef"), None);
        assert_eq!(changed_range(b"abcdef", b"abXdef"), Some((2, 3)));
        assert_eq!(changed_range(b"abcdef", b"abXYdef"), Some((2, 4)));
        // a deletion: the bytes on each side in the child
        assert_eq!(changed_range(b"abcdef", b"abdef"), Some((1, 3)));
    }

    #[test]
    fn linked_regions() {
        // "for(i=0;" at 0 is copied to 20 (distance 20, 8 bytes)
        let parent = b"for(i=0;i<9;i++)x+=1for(i=0;i<9;i++)y+=2".to_vec();
        let copies = [(20u32, 8u32, 20u32)];
        let mut r = Rng::new(1);
        // renaming the first i: the other end is the copy at 20.., in the child's positions
        let mut child = parent.clone();
        child[4] = b'j';
        assert_eq!(linked_region(&parent, &copies, &child, &mut r), Some((24, 25)));
        // a change in the copy's target: its source
        let mut child = parent.clone();
        child[24] = b'j';
        assert_eq!(linked_region(&parent, &copies, &child, &mut r), Some((4, 5)));
        // a longer name before the target shifts it (an insertion: the bytes on each side)
        let mut child = parent.clone();
        child.splice(4..5, b"ii".iter().copied());
        assert_eq!(linked_region(&parent, &copies, &child, &mut r), Some((25, 27)));
        // no copy there
        let mut child = parent.clone();
        child[17] = b'z';
        assert_eq!(linked_region(&parent, &copies, &child, &mut r), None);
    }
}
