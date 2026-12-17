//! Local search over the size state with a queue of candidates costed in worker threads: DLAS
//! (diversified late acceptance search, https://arxiv.org/pdf/1806.09328.pdf). A candidate is a
//! mutation of the walk's state when it was queued; candidates are taken in queue order (not
//! completion order), and every seed comes from one generator, so a seed gives the same search
//! however the threads are scheduled. run_walks runs independent walks at once and keeps the
//! smallest. What was tried and removed is in docs/EXPERIMENTS.md.

use crate::rng::Rng;
use crate::search::profile::{time, Step};
use crate::search::state::{MoveKind, SearchState};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::sync::mpsc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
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
    /// experimental.fixed_model_passes (S2): a new cost model for the state's walk, fitted to it
    /// (at each mid-walk polish); nothing by default.
    fn refit(&self, state: &mut SearchState) {
        let _ = state;
    }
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
    /// restarts regroup the locals by clones (search::clones), each with a seed of its own:
    /// every other fresh restart, and the first strain of each round
    pub clone_names: bool,
    /// independent searches at once (run_walks): walk i on `seed + i`, each with `queue_length`
    /// candidates in flight; the smallest wins
    pub walks: usize,
    /// a walk's slot on the shared progress board (run_walks): the board, the walk, and the steps
    /// done before this run (restart episodes)
    pub board: Option<(Arc<Board>, usize, usize)>,
    /// the parts of a walk (run_walk): a quick polish between each two (experimental.walk_parts)
    pub walk_parts: usize,
    /// the mid-walk polishes' rounds (experimental.mid_polish_rounds); 0: until none helps
    pub mid_polish_rounds: usize,
    /// a mid-walk polish when the walk's best hasn't improved for this many steps (experimental.
    /// stagnation_polish; 0: off); a part still ends after its share of the steps at the latest
    pub stagnation_polish: usize,
    /// with stagnation_polish: parts end only on stagnation, and walk_parts counts them (at most
    /// walk_parts - 1 polishes), instead of capping each part's steps
    pub stagnation_count: bool,
    /// `run` ends when its best hasn't improved for this many steps (0: never; run_walk sets it)
    pub stagnant: usize,
    /// after a mid-walk polish, DLAS's history starts this many cost units (bits) above the
    /// polished cost (experimental.polish_slack; 0: at it)
    pub polish_slack: usize,
    /// the mid-walk polish polishes the walk's current state instead of its best, and the walk
    /// goes on from that (experimental.polish_current)
    pub polish_current: bool,
    /// `run`'s DLAS history starts this far above the start's cost (run_walk sets it)
    pub slack: usize,
    /// the adaptive stop (experimental.adaptive_stop): the walks end when the best of them gained
    /// under this many bytes over the last doubling of the steps; 0: off
    pub adaptive_stop: f64,
    /// the adaptive stop's first check, at this step (then at every doubling)
    pub adaptive_min: usize,
    /// speculative costing (experimental.speculative; 0: off): the walk keeps this many
    /// candidates of its current state in flight instead of `queue_length`, and after an
    /// acceptance drops those still in flight (their parent is stale), so every candidate taken
    /// is a mutation of the current state, as at queue 1
    pub speculative: usize,
    /// which mid-walk polishes are wide (experimental.mid_polish_wide)
    pub mid_polish_wide: MidWide,
    /// don't-look bits in the mid-walk polishes (experimental.dont_look; polish::polish_dont_look),
    /// with this margin in cost units (experimental.dont_look_bits)
    pub dont_look: bool,
    pub dont_look_bits: usize,
    /// after the final polish, the mildest ascent of this many of its moves (experimental.
    /// mildest_ascent; build::run_search); with mildest_keep the best of them kept when smaller
    pub mildest_ascent: usize,
    pub mildest_keep: bool,
    /// the wide polishes also rotate three names within this many places (experimental.
    /// name_cycles; polish::cycle_moves); 0: off
    pub name_cycles: usize,
}

/// Which of a walk's mid-walk polishes are the wide polish (Options::mid_polish_wide).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MidWide {
    /// none: all are the quick polish
    #[default]
    None,
    /// the first at or after half the steps
    Half,
    /// every one
    Every,
}

/// The walks' progress, for run_walks' status line: per walk its steps and best cost; and the
/// adaptive stop's marks.
#[derive(Debug, Default)]
pub struct Board {
    steps: Vec<AtomicUsize>,
    best: Vec<AtomicUsize>,
    adaptive: Option<Adaptive>,
}

impl Board {
    fn new(walks: usize, adaptive: Option<Adaptive>) -> Board {
        Board { steps: (0..walks).map(|_| AtomicUsize::new(0)).collect(), best: (0..walks).map(|_| AtomicUsize::new(usize::MAX)).collect(), adaptive }
    }
}

/// The adaptive stop (Options::adaptive_stop): at step min / 2, min, 2 min, 4 min, ... every walk
/// records its best and waits for the others; from min on, when the best of all walks gained
/// under `theta` since half the steps, every walk ends there. The walks decide on the same
/// numbers at the same step, so a build stops at the same step however the threads run.
#[derive(Debug, Default)]
pub struct Adaptive {
    /// in cost units
    theta: f64,
    min: usize,
    /// step -> each walk's best at it (usize::MAX: not there yet)
    marks: Mutex<HashMap<usize, Vec<usize>>>,
    arrived: Condvar,
    /// the step the walks stopped at (0: they didn't)
    pub halted_at: AtomicUsize,
}

impl Adaptive {
    pub fn new(o: &Options) -> Option<Adaptive> {
        (o.adaptive_stop > 0.0).then(|| Adaptive { theta: o.adaptive_stop * o.unit as f64, min: o.adaptive_min.max(2), ..Adaptive::default() })
    }

    fn is_mark(&self, step: usize) -> bool {
        step == self.min / 2 || (step >= self.min && step.is_multiple_of(self.min) && (step / self.min).is_power_of_two())
    }

    /// Walk `walk` (of `walks`) is at `step` with `best`: whether the walks stop here.
    fn mark(&self, walk: usize, walks: usize, step: usize, best: usize) -> bool {
        if !self.is_mark(step) {
            return false;
        }
        let mut marks = self.marks.lock().unwrap();
        marks.entry(step).or_insert_with(|| vec![usize::MAX; walks])[walk] = best;
        self.arrived.notify_all();
        while marks[&step].contains(&usize::MAX) {
            if stopped() {
                return false;
            }
            marks = self.arrived.wait_timeout(marks, std::time::Duration::from_millis(100)).unwrap().0;
        }
        if step < self.min {
            return false;
        }
        let best_at = |s: usize| marks.get(&s).map_or(usize::MAX, |v| *v.iter().min().unwrap());
        let gain = best_at(step / 2).saturating_sub(best_at(step));
        let halt = (gain as f64) < self.theta;
        if halt {
            self.halted_at.store(step, Ordering::Relaxed);
        }
        halt
    }
}

/// Whether the walks were ended by the adaptive stop.
fn halted(o: &Options) -> bool {
    o.board.as_ref().is_some_and(|b| b.0.adaptive.as_ref().is_some_and(|a| a.halted_at.load(Ordering::Relaxed) > 0))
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
            restart: 0,
            strains: 0,
            strain_share: 0.0,
            clone_names: false,
            walks: 1,
            board: None,
            walk_parts: 4,
            mid_polish_rounds: 0,
            stagnation_polish: 0,
            stagnation_count: false,
            stagnant: 0,
            polish_slack: 0,
            polish_current: false,
            slack: 0,
            adaptive_stop: 0.0,
            adaptive_min: 50_000,
            speculative: 0,
            mid_polish_wide: MidWide::None,
            dont_look: false,
            dont_look_bits: 16,
            mildest_ascent: 0,
            mildest_keep: false,
            name_cycles: 0,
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
        // with a slack, the history (and so the bound) starts above the start's cost
        let h = c + o.slack as f64;
        Rule { cost_max: h, history: vec![h; o.dlas_history], n: o.dlas_history, current: c }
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
                self.cost_max = self.history.iter().copied().fold(f64::MIN, f64::max);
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
    /// the cost the threads use, and how many they are (for a polish on the same threads' share)
    cost: Arc<dyn CostFn>,
    threads: usize,
    tasks: Option<mpsc::Sender<Task>>,
    done: mpsc::Receiver<Done>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    pub fn new(threads: usize, cost: Arc<dyn CostFn>, remutate: usize) -> Pool {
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
                        let draw = |rand: &mut Rng| -> (Box<SearchState>, MoveKind) {
                            let mut child = time(Step::Clone, || Box::new((*parent).clone()));
                            let k = time(Step::Mutate, || child.mutate(rand));
                            (child, k)
                        };
                        let (ch, k) = draw(&mut rand);
                        (child, kind) = (ch, Some(k));
                        c = cost.cost_if_changed(&mut child, parent.page_key);
                        // moves that change nothing visible are drawn again
                        for _ in 0..remutate {
                            if c.is_some() {
                                break;
                            }
                            let (ch, k) = draw(&mut rand);
                            (child, kind) = (ch, Some(k));
                            c = cost.cost_if_changed(&mut child, parent.page_key);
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
        Pool { cost, threads: threads.max(1), tasks: Some(task_tx), done: done_rx, handles }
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
    /// tickets dropped (speculative costing): their results are thrown away as they come
    dropped: HashSet<u64>,
}

impl Queue<'_> {
    /// Drop every candidate in flight; returns how many.
    fn drop_all(&mut self) -> usize {
        let n = self.order.len();
        for t in self.order.drain(..) {
            if self.ready.remove(&t).is_none() {
                self.dropped.insert(t);
            }
        }
        n
    }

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
            if !self.dropped.remove(&t) {
                self.ready.insert(t, (s, c, kind));
            }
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
    /// with Options::checkpoints: (step, seconds, best cost, best state, (current cost, current
    /// state)) every Options::checkpoint_every steps and at the end
    pub checkpoints: Vec<Checkpointed>,
    /// with Options::polish_current: the walk's current state at the end, and its cost
    pub current: Option<(usize, SearchState)>,
}

/// A walk at a checkpoint (Run::checkpoints): (step, seconds, best cost, best state, (current
/// cost, current state)). The current state shows the walk's drift on ties between improvements.
pub type Checkpointed = (usize, f64, usize, SearchState, (usize, SearchState));

/// One walk from `state` (see the module docs).
pub fn run(state: SearchState, pool: &Pool, o: &Options) -> Run {
    let began = Instant::now();
    let mut q = Queue { pool, order: VecDeque::new(), ready: HashMap::new(), next: 0, rand: Rng::new(o.seed), dropped: HashSet::new() };
    // speculative costing: candidates dropped after an acceptance
    let mut dropped = 0usize;
    // per move kind: (tries, accepted at <= cost (equal = 1/2), improvements, equal cost)
    let mut stats = [(0usize, 0f64, 0usize, 0usize); MoveKind::COUNT];
    // per move kind: (accepted by DLAS, of them worse than the current state)
    let mut accepted = [(0usize, 0usize); MoveKind::COUNT];
    let init = Arc::new(state);
    q.put(&init, false);
    let in_flight = if o.speculative > 0 { o.speculative } else { o.queue_length };
    for _ in 0..in_flight {
        q.put(&init, true);
    }
    let (first, cost, _) = q.get();
    let first = Arc::new(*first);
    let mut best = first.clone();
    let mut best_cost = cost;
    let mut current = first;
    let mut rule = Rule::new(o, cost);
    let mut tick = 0;
    let mut history = vec![(0, cost, cost)];
    let mut times = vec![began.elapsed().as_secs_f64()];
    let mut last_print = Instant::now();
    let mut g = 0;
    let mut last_improved = 0;
    let mut checkpoints = Vec::new();
    loop {
        if (o.steps > 0 && g >= o.steps) || stopped() || halted(o) {
            break;
        }
        let (cand, cand_cost, kind) = q.get();
        let improved = cand_cost < best_cost;
        let cand = Arc::new(*cand);
        let mut new = rule.current;
        if let Some(kind) = kind {
            let st = &mut stats[kind as usize];
            st.0 += 1;
            st.1 += if (cand_cost as f64) < new { 1.0 } else if cand_cost as f64 == new { 0.5 } else { 0.0 };
            st.2 += ((cand_cost as f64) < new) as usize;
            st.3 += (cand_cost as f64 == new) as usize;
        }
        let accepts = rule.accepts(cand_cost as f64);
        if accepts {
            if let Some(kind) = kind {
                let a = &mut accepted[kind as usize];
                a.0 += 1;
                a.1 += (cand_cost as f64 > new) as usize;
            }
            current = cand.clone();
            new = cand_cost as f64;
        }
        rule.update(tick, new);
        tick += 1;
        if improved {
            best = cand;
            best_cost = cand_cost;
            last_improved = g;
        }
        if o.speculative > 0 && accepts {
            // the candidates in flight are of the state before: stale, dropped
            dropped += q.drop_all();
            for _ in 0..o.speculative {
                q.put(&current, true);
            }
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
            checkpoints.push((g, began.elapsed().as_secs_f64(), best_cost, (*best).clone(), (rule.current as usize, (*current).clone())));
        }
        if let Some((b, i, before)) = &o.board {
            b.steps[*i].store(before + g, Ordering::Relaxed);
            b.best[*i].fetch_min(best_cost, Ordering::Relaxed);
            if let Some(a) = &b.adaptive
                && a.mark(*i, b.best.len(), before + g, b.best[*i].load(Ordering::Relaxed))
            {
                break;
            }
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
        if o.stagnant > 0 && g - last_improved >= o.stagnant {
            break;
        }
    }
    if o.progress {
        eprintln!();
    }
    if o.stats {
        eprintln!("Moves: kind, tries, accepted at <= cost (equal = 1/2), improvements, equal cost (neutral), accepted by DLAS, accepted worse");
        let mut total = (0usize, 0usize, 0usize);
        for (k, s) in stats.iter().enumerate() {
            if s.0 > 0 {
                let pct = |n: f64| 100.0 * n / s.0 as f64;
                let a = accepted[k];
                total = (total.0 + s.0, total.1 + a.0, total.2 + a.1);
                eprintln!(
                    "  {:<13} {:>7} {:>6.2}% {:>6.2}% {:>6.2}% {:>6.2}% {:>6.2}%",
                    MoveKind::ALL[k].name(),
                    s.0,
                    pct(s.1),
                    pct(s.2 as f64),
                    pct(s.3 as f64),
                    pct(a.0 as f64),
                    pct(a.1 as f64)
                );
            }
        }
        if total.0 > 0 {
            let pct = |n: usize| 100.0 * n as f64 / total.0 as f64;
            eprintln!("  {:<13} {:>7} accepted {} ({:.2}%), {} of them worse ({:.2}%)", "all", total.0, total.1, pct(total.1), total.2, pct(total.2));
        }
        if o.speculative > 0 {
            eprintln!("  speculative costing: {dropped} candidates dropped after acceptances ({:.1}% of those costed)", 100.0 * dropped as f64 / (g + dropped).max(1) as f64);
        }
    }
    history.push((g, best_cost, rule.current as usize));
    times.push(began.elapsed().as_secs_f64());
    // drain the candidates still in flight (the pool is reused by the polish)
    while !q.order.is_empty() {
        q.get();
    }
    while !q.dropped.is_empty() {
        let t = q.pool.done.recv().unwrap().0;
        q.dropped.remove(&t);
    }
    let best = Arc::try_unwrap(best).unwrap_or_else(|a| (*a).clone());
    if o.checkpoints && checkpoints.last().is_none_or(|c: &Checkpointed| c.0 != g) {
        checkpoints.push((g, began.elapsed().as_secs_f64(), best_cost, best.clone(), (rule.current as usize, (*current).clone())));
    }
    let current = o.polish_current.then(|| (rule.current as usize, Arc::try_unwrap(current).unwrap_or_else(|a| (*a).clone())));
    Run { best, best_cost, history, times, steps: g, seconds: began.elapsed().as_secs_f64(), checkpoints, current }
}

/// ", h:mm:ss left" for `steps` more at `rate` steps a second; nothing without a step count.
fn remaining(steps: usize, rate: f64) -> String {
    if steps == 0 || rate <= 0.0 {
        return String::new();
    }
    let s = (steps as f64 / rate).round() as u64;
    format!(", {}:{:02}:{:02} left", s / 3600, s / 60 % 60, s % 60)
}

/// The walks (`Options::walks`): that many searches at once, walk i a `run_walk` from
/// `starts[i % starts.len()]` (one start, or the walks of a checkpoint) on seed `seed + i` with a pool of its own (`pool_of(threads)`, the threads shared out evenly);
/// the runs, and the index of the smallest (the first on a tie). A walk gives the same result
/// alone (`walks: 1`, its seed) as among others: its own queue and seed decide it, not the threads
/// or the other walks (the cost cache they share only remembers costs).
pub fn run_walks(starts: &[SearchState], o: &Options, pool_of: &(dyn Fn(usize) -> Pool + Sync)) -> (Vec<Run>, usize) {
    let w = o.walks.max(1);
    if o.progress {
        let steps = if o.steps > 0 { format!("{} steps each", o.steps) } else { "until Ctrl+C (the build then writes the best so far)".to_string() };
        let threads = if w == 1 { o.threads } else { (o.threads / w).max(1) };
        let queue = if o.speculative > 0 { format!("{} speculative", o.speculative) } else { format!("queue {}", o.queue_length) };
        println!("Starting search: {w} walk{} at {queue} ({threads} threads each), {steps}", if w == 1 { "" } else { "s" });
    }
    if w == 1 {
        let pool = pool_of(o.threads);
        // the adaptive stop keeps its marks on a board
        let mut so = o.clone();
        if let Some(a) = Adaptive::new(o) {
            so.board = Some((Arc::new(Board::new(1, Some(a))), 0, 0));
        }
        return (vec![run_walk(starts[0].clone(), &pool, &so)], 0);
    }
    let per = (o.threads / w).max(1);
    let board = Arc::new(Board::new(w, Adaptive::new(o)));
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
                    let r = run_walk(starts[i % starts.len()].clone(), &pool, &so);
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

/// One walk: `run_restarts` for a quarter of the steps (Options::walk_parts, 4), then the quick
/// polish of its best, then the next quarter from the polished state (on a seed of its own), and
/// so on, as one Run. The polish takes the walk to the bottom of its funnel for the single
/// changes, where the walk's moves rarely get on their own; from there it goes on further than it
/// would have without (docs/EXPERIMENTS.md). Not with restarts or without a step count. The polish
/// is the same on any number of threads, so a walk gives the same alone as among others. With
/// stagnation_polish a part also ends when its best stalls (and with stagnation_count only then).
pub fn run_walk(state: SearchState, pool: &Pool, o: &Options) -> Run {
    let parts = o.walk_parts.max(1);
    let at = o.steps / parts;
    if o.restart > 0 || at == 0 {
        return run_restarts(state, pool, o);
    }
    let stagnation = o.stagnation_polish > 0;
    // with stagnation_count, a part ends only when its best stalls, and only parts - 1 do
    let stagnant = |polishes: usize| if stagnation && (!o.stagnation_count || polishes + 1 < parts) { o.stagnation_polish } else { 0 };
    let began = Instant::now();
    let mut first = o.clone();
    first.steps = if stagnation && o.stagnation_count { o.steps } else { at };
    first.stagnant = stagnant(0);
    let mut r = run_restarts(state, pool, &first);
    let mut k = 1;
    let mut wide_done = false;
    // dont_look: what the walk's last polish left
    let mut memory = None;
    loop {
        if (stagnation && r.steps >= o.steps) || (!stagnation && k >= parts) {
            break;
        }
        // a part's end is a checkpoint only where the steps make one
        if r.checkpoints.last().is_some_and(|c| c.0 == r.steps) && (o.checkpoint_every == 0 || !r.steps.is_multiple_of(o.checkpoint_every)) {
            r.checkpoints.pop();
        }
        if stopped() || halted(o) {
            return r;
        }
        // the best, or with polish_current the current state (the part's last)
        let mut s = match r.current.take() {
            Some((_, c)) if o.polish_current => c,
            _ => r.best.clone(),
        };
        let wide = match o.mid_polish_wide {
            MidWide::None => false,
            MidWide::Half => !wide_done && 2 * r.steps >= o.steps,
            MidWide::Every => true,
        };
        wide_done |= wide;
        let po = crate::search::polish::PolishOptions { wide, rounds: o.mid_polish_rounds, focus: None, cycles: o.name_cycles };
        if o.dont_look {
            let (_, m) = crate::search::polish::polish_dont_look(&mut s, pool.cost.as_ref(), pool.threads, &po, memory.as_ref(), o.dont_look_bits);
            memory = Some(m);
        } else {
            crate::search::polish::polish_with(&mut s, pool.cost.as_ref(), pool.threads, &po);
        }
        pool.cost.refit(&mut s);
        let mut next = o.clone();
        next.steps = if stagnation {
            let rest = o.steps - r.steps;
            if o.stagnation_count { rest } else { at.min(rest) }
        } else if k + 1 == parts {
            o.steps - r.steps
        } else {
            at
        };
        next.stagnant = stagnant(k);
        next.slack = o.polish_slack;
        next.seed = o.seed.wrapping_add(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(k as u64));
        if let Some((b, i, before)) = &o.board {
            next.board = Some((b.clone(), *i, before + r.steps));
        }
        let r2 = run_restarts(s, pool, &next);
        let offset = began.elapsed().as_secs_f64() - r2.seconds;
        for (&(step, best, cur), &t) in r2.history.iter().zip(&r2.times) {
            r.history.push((r.steps + step, best.min(r.best_cost), cur));
            r.times.push(offset + t);
        }
        for (step, t, c, st, cur) in r2.checkpoints {
            r.checkpoints.push((r.steps + step, offset + t, c, st, cur));
        }
        r.steps += r2.steps;
        // each part starts from the polished best, so it ends at or below the one before (from the
        // polished current state, polish_current, it may not)
        if r2.best_cost <= r.best_cost {
            r.best = r2.best;
            r.best_cost = r2.best_cost;
        }
        r.current = r2.current;
        k += 1;
    }
    r.seconds = began.elapsed().as_secs_f64();
    r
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
    let next = AtomicUsize::new(0);
    let out: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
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

