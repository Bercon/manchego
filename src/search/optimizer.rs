//! Local search over the size state with a queue of candidates costed in worker threads: DLAS
//! (diversified late acceptance search, <https://arxiv.org/pdf/1806.09328.pdf>). A candidate is a
//! mutation of the walk's state when it was queued; candidates are taken in queue order (not
//! completion order), and every seed comes from one generator, so a seed gives the same search
//! however the threads are scheduled. run_walks runs independent walks at once and keeps the
//! smallest.

use crate::project::MidPolishLetters;
use crate::rng::Rng;
use crate::search::profile::{Step, time};
use crate::search::state::{MoveKind, PolishLetters, SearchState};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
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
    /// A move the cost proposes from what it knows of the page the state was last costed as, made: its
    /// kind. None: a random one is to be made.
    fn propose(&self, state: &mut SearchState, rand: &mut Rng) -> Option<MoveKind> {
        let _ = (state, rand);
        None
    }
    /// Whether a move made on `parent`, the state last costed, is too bad to be worth costing.
    fn hopeless(&self, parent: &SearchState, child: &SearchState) -> bool {
        let _ = (parent, child);
        false
    }
    /// The early stop's margin in bits (search.early_stop; 0: off, as for costs without it).
    fn stop_margin(&self) -> usize {
        0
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
    /// the queue, walks and steps chosen by search.queue auto for a short build (the build says so):
    /// the steps asked
    pub auto_queue: Option<usize>,
    /// after the polish, the mildest ascent of this many of its moves (search.mildest_ascent;
    /// build::run_search); 0 off
    pub mildest_ascent: usize,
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
    /// the letter swaps the polishes between a walk's parts try (experimental.mid_polish_letters)
    pub mid_letters: MidPolishLetters,
    /// a move whose page is its parent's is drawn again (from the same seeded generator), up to
    /// this many times (3: about a fifth of the moves change nothing); 0: costed as it is
    pub remutate: usize,
    /// the early stop's margin in bits (search.early_stop; 0: off): a candidate's Brotli call
    /// stops after the optimal parse's first pass when its cost predicted from the parent's is
    /// this far above what the walk accepts
    pub early_stop: usize,
    /// restarts regroup the locals by clones (search::clones), each with a seed of its own:
    /// every other fresh restart, and the first strain of each round
    pub clone_names: bool,
    /// independent searches at once (run_walks): walk i on `seed + i`, each with `queue_length`
    /// candidates in flight; the smallest wins
    pub walks: usize,
    /// anneal instead of DLAS: the temperature (in the cost's units) at the first step and at the
    /// last, falling geometrically between
    pub heat: Option<(f64, f64)>,
    /// walks that are one of several rounds: the steps a walk made in the rounds before, and in all
    /// of them (0: no end), for the status line
    pub rounds: Option<(usize, usize)>,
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
            auto_queue: None,
            mildest_ascent: 0,
            checkpoints: false,
            checkpoint_every: 0,
            progress: true,
            stats: false,
            remutate: 3,
            early_stop: 0,
            restart: 0,
            strains: 0,
            strain_share: 0.0,
            mid_letters: MidPolishLetters::All,
            clone_names: false,
            walks: 1,
            heat: None,
            rounds: None,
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
                self.cost_max = self.history.iter().copied().fold(f64::MIN, f64::max);
                self.n = self.history.iter().filter(|&&h| h == self.cost_max).count();
            }
        }
    }
}

// ---------------------------------------------------------------- worker pool

/// (ticket, parent, seed: None to cost the parent itself, the early stop's bound: the cost above
/// which the walk would reject the candidate anyway, plus the margin)
type Task = (u64, Arc<SearchState>, Option<u64>, Option<usize>);
/// (ticket, state, cost, the move made: None for a state costed as it was)
type Done = (u64, Box<SearchState>, usize, Option<MoveKind>);

/// Threads that mutate and cost candidates: a task is (ticket, parent, seed); no seed = cost the
/// parent itself. A pool of one has no thread: the walk's own does its tasks as it asks for them,
/// which spares two switches of threads a candidate, and what one frees another allocated.
pub struct Pool {
    /// the cost the threads use, and how many they are (for a polish on the same threads' share)
    cost: Arc<dyn CostFn>,
    threads: usize,
    remutate: usize,
    waiting: RefCell<VecDeque<Task>>,
    shared: Option<Shared>,
}

/// The threads of a pool of several.
struct Shared {
    tasks: mpsc::Sender<Task>,
    done: mpsc::Receiver<Done>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl Pool {
    pub fn new(threads: usize, cost: Arc<dyn CostFn>, remutate: usize) -> Pool {
        let shared = (threads > 1).then(|| {
            let (tasks, task_rx) = mpsc::channel::<Task>();
            let (done_tx, done) = mpsc::channel::<Done>();
            let task_rx = Arc::new(Mutex::new(task_rx));
            let handles = (0..threads)
                .map(|_| {
                    let rx = task_rx.clone();
                    let tx = done_tx.clone();
                    let cost = cost.clone();
                    std::thread::spawn(move || {
                        loop {
                            let task = rx.lock().unwrap().recv();
                            let Ok(task) = task else { return };
                            if tx.send(candidate(cost.as_ref(), remutate, task)).is_err() {
                                return;
                            }
                        }
                    })
                })
                .collect();
            Shared { tasks, done, handles }
        });
        Pool { cost, threads: threads.max(1), remutate, waiting: RefCell::default(), shared }
    }

    fn submit(&self, task: Task) {
        match &self.shared {
            Some(s) => s.tasks.send(task).unwrap(),
            None => self.waiting.borrow_mut().push_back(task),
        }
    }

    /// The next one done, whichever it is.
    fn next(&self) -> Done {
        match &self.shared {
            Some(s) => s.done.recv().unwrap(),
            None => {
                let task = self.waiting.borrow_mut().pop_front().expect("a task to wait for");
                candidate(self.cost.as_ref(), self.remutate, task)
            }
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        if let Some(Shared { tasks, handles, .. }) = self.shared.take() {
            drop(tasks);
            for h in handles {
                let _ = h.join();
            }
        }
    }
}

/// One task done.
fn candidate(cost: &dyn CostFn, remutate: usize, (ticket, parent, seed, bound): Task) -> Done {
    // the early stop: predicted from the parent, the candidate's cost is the
    // parent's plus the difference of their first-pass estimates
    let stop = bound.map_or(f64::INFINITY, |b| crate::search::stop_bound(&parent, b, cost.stop_margin()));
    let (child, kind, c) = crate::search::with_stop_bound(stop, || {
        let Some(seed) = seed else {
            let mut child = Box::new((*parent).clone());
            let c = cost.cost(&mut child);
            return (child, None, c);
        };
        let mut rand = Rng::new(seed);
        crate::search::coded::set_candidate_seed(seed);
        let draw = |rand: &mut Rng| -> (Box<SearchState>, MoveKind) {
            let mut child = time(Step::Clone, || Box::new((*parent).clone()));
            let k = time(Step::Mutate, || cost.propose(&mut child, rand).unwrap_or_else(|| child.mutate(rand)));
            (child, k)
        };
        let (mut child, mut kind) = draw(&mut rand);
        let mut c = cost.cost_if_changed(&mut child, parent.page_key);
        // moves that change nothing visible are drawn again
        for _ in 0..remutate {
            if c.is_some() {
                break;
            }
            (child, kind) = draw(&mut rand);
            c = cost.cost_if_changed(&mut child, parent.page_key);
        }
        let c = c.unwrap_or_else(|| cost.cost(&mut child));
        (child, Some(kind), c)
    });
    (ticket, child, c, kind)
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
    fn put(&mut self, parent: &Arc<SearchState>, mutate: bool, bound: Option<usize>) {
        let seed = mutate.then(|| self.rand.next_u64());
        self.pool.submit((self.next, parent.clone(), seed, bound));
        self.order.push_back(self.next);
        self.next += 1;
    }

    fn get(&mut self) -> (Box<SearchState>, usize, Option<MoveKind>) {
        let ticket = self.order.pop_front().unwrap();
        loop {
            if let Some((s, c, kind)) = self.ready.remove(&ticket) {
                return (s, c, kind);
            }
            let (t, s, c, kind) = self.pool.next();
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
    /// with Options::checkpoints: (step, seconds, best cost, best state, (current cost, current
    /// state)) every Options::checkpoint_every steps and at the end
    pub checkpoints: Vec<Checkpointed>,
}

/// A walk at a checkpoint (Run::checkpoints): (step, seconds, best cost, best state, (current
/// cost, current state)). The current state shows the walk's drift on ties between improvements.
pub type Checkpointed = (usize, f64, usize, SearchState, (usize, SearchState));

impl Run {
    /// A line of the history now, `began` when the search did.
    pub fn log(&mut self, step: usize, best: usize, current: usize, began: Instant) {
        self.history.push((step, best, current));
        self.times.push(began.elapsed().as_secs_f64());
    }
}

/// One walk from `state` (see the module docs).
pub fn run(state: SearchState, pool: &Pool, o: &Options) -> Run {
    let began = Instant::now();
    let mut q = Queue { pool, order: VecDeque::new(), ready: HashMap::new(), next: 0, rand: Rng::new(o.seed) };
    // per move kind: (tries, accepted at <= cost (equal = 1/2), improvements, equal cost)
    let mut stats = [(0usize, 0f64, 0usize, 0usize); MoveKind::COUNT];
    let init = Arc::new(state);
    q.put(&init, false, None);
    // annealing: how far above the current cost each candidate may be at temperature 1, drawn as it
    // is queued, for the early stop
    let mut chance = Rng::new(o.seed ^ 0xacce97);
    let mut slack: VecDeque<f64> = VecDeque::new();
    let mut draw = |slack: &mut VecDeque<f64>| {
        if o.heat.is_some() {
            slack.push_back(-chance.f64().max(1e-300).ln());
        }
    };
    let temperature = |g: usize| o.heat.map(|(hot, cold)| hot * (cold / hot).powf(g as f64 / o.steps.max(1) as f64));
    for _ in 0..o.queue_length {
        q.put(&init, true, None);
        draw(&mut slack);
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
        if (o.steps > 0 && g >= o.steps) || stopped() {
            break;
        }
        let (cand, cand_cost, kind) = q.get();
        let improved = cand_cost < best_cost;
        let cand = Arc::new(*cand);
        let mut new = rule.current;
        if let Some(kind) = kind {
            let st = &mut stats[kind as usize];
            st.0 += 1;
            st.1 += if (cand_cost as f64) < new {
                1.0
            } else if cand_cost as f64 == new {
                0.5
            } else {
                0.0
            };
            st.2 += ((cand_cost as f64) < new) as usize;
            st.3 += (cand_cost as f64 == new) as usize;
        }
        let accepted = match temperature(g) {
            None => rule.accepts(cand_cost as f64),
            Some(t) => cand_cost as f64 <= rule.current + t * slack.pop_front().unwrap(),
        };
        if accepted {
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
        // the early stop: a candidate costing more than both DLAS's max and the current cost is
        // rejected, so its Brotli call may stop once it is predicted that far plus the margin
        draw(&mut slack);
        let most = match temperature(g) {
            None => rule.cost_max.max(rule.current),
            Some(t) => rule.current + t * slack.back().unwrap(),
        };
        q.put(&current, true, Some(most as usize));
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
        }
        if o.progress && last_print.elapsed().as_secs_f64() > 0.5 {
            last_print = Instant::now();
            let rate = g as f64 / began.elapsed().as_secs_f64();
            let of = if o.steps > 0 { format!("/{}", o.steps) } else { String::new() };
            let left = remaining(o.steps.saturating_sub(g), rate);
            eprint!(
                "\r  step {g}{of} B:{} C:{} M:{} ({rate:.0} steps/s{left})   ",
                best_cost.div_ceil(o.unit),
                cur.div_ceil(o.unit),
                (rule.cost_max as usize).div_ceil(o.unit)
            );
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
                eprintln!(
                    "  {:<13} {:>7} {:>6.2}% {:>6.2}% {:>6.2}%",
                    MoveKind::ALL[k].name(),
                    s.0,
                    pct(s.1),
                    pct(s.2 as f64),
                    pct(s.3 as f64)
                );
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
    if o.checkpoints && checkpoints.last().is_none_or(|c: &Checkpointed| c.0 != g) {
        checkpoints.push((g, began.elapsed().as_secs_f64(), best_cost, best.clone(), (rule.current as usize, (*current).clone())));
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

/// The line that says what the walks will be (Options::progress).
pub fn announce_walks(o: &Options) {
    if o.progress {
        let w = o.walks.max(1);
        let steps = if o.steps > 0 {
            format!("{} steps each", o.steps)
        } else {
            "until Ctrl+C (the build then writes the best so far)".to_string()
        };
        let threads = if w == 1 { o.threads } else { (o.threads / w).max(1) };
        println!(
            "Starting search: {w} walk{} at queue {} ({threads} thread{} each), {steps}",
            if w == 1 { "" } else { "s" },
            o.queue_length,
            if threads == 1 { "" } else { "s" }
        );
    }
}

/// The walks (`Options::walks`): that many searches at once, walk i a `run_walk` from
/// `starts[i % starts.len()]` (one start, or the walks of a checkpoint) on seed `seed + i` with a
/// pool of its own (`pool_of(threads)`, the threads shared out evenly); the runs, and the index of
/// the smallest (the first on a tie). A walk gives the same result alone (`walks: 1`, its seed) as
/// among others: its own queue and seed decide it, not the threads or the other walks (the cost
/// cache they share only remembers costs).
pub fn run_walks(starts: &[SearchState], o: &Options, pool_of: &(dyn Fn(usize) -> Pool + Sync)) -> (Vec<Run>, usize) {
    let w = o.walks.max(1);
    if w == 1 {
        let pool = pool_of(o.threads);
        return (vec![run_walk(starts[0].clone(), &pool, o)], 0);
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
                let (before, all) = o.rounds.unwrap_or((0, o.steps));
                let of = if all > 0 { format!("/{all}") } else { String::new() };
                let best = if best == usize::MAX { "-".to_string() } else { best.div_ceil(o.unit).to_string() };
                let rate = total as f64 / began.elapsed().as_secs_f64();
                let left = remaining((all.saturating_sub(before) * w).saturating_sub(total), rate);
                shown = true;
                eprint!("\r  {w} walks: step {}{of} B:{best} ({rate:.0} steps/s{left})   ", before + steps.iter().min().unwrap());
                let _ = std::io::stderr().flush();
            }
        }
        // the next round goes on in the same line
        if shown && o.rounds.is_none_or(|(before, all)| all > 0 && before + o.steps >= all) {
            eprintln!();
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let best = (0..w).min_by_key(|&i| (runs[i].best_cost, i)).unwrap();
    (runs, best)
}

/// The parts of a walk (run_walk): a quick polish between each two.
const WALK_PARTS: usize = 4;

/// One walk: `run_restarts` for a quarter of the steps (WALK_PARTS), then the quick polish of its
/// best, then the next quarter from the polished state (on a seed of its own), and so on, as one
/// Run. The polish takes the walk to the bottom of its funnel for the single changes, where the
/// walk's moves rarely get on their own; from there it goes on further than it would have without.
/// Not with restarts, annealing or without a step count. The polish is the same on any number of
/// threads, so a walk gives the same alone as among others; it runs on all the search's threads, the
/// walk's own idle meanwhile.
fn run_walk(state: SearchState, pool: &Pool, o: &Options) -> Run {
    let at = o.steps / WALK_PARTS;
    if o.restart > 0 || at == 0 || o.heat.is_some() {
        return run_restarts(state, pool, o);
    }
    let began = Instant::now();
    let mut first = o.clone();
    first.steps = at;
    let mut r = run_restarts(state, pool, &first);
    for k in 1..WALK_PARTS {
        // a part's end is a checkpoint only where the steps make one
        if r.checkpoints.last().is_some_and(|c| c.0 == r.steps) && (o.checkpoint_every == 0 || !r.steps.is_multiple_of(o.checkpoint_every))
        {
            r.checkpoints.pop();
        }
        if stopped() {
            return r;
        }
        let mut s = r.best.clone();
        // on all the search's threads, not only the walk's: a walk's polishes take from 5 to 100 s,
        // and the build waits for its slowest walk; the polish keeps the same moves on any number
        // of threads, so this changes only the time
        s.polish_letters = match o.mid_letters {
            MidPolishLetters::Unused => PolishLetters::Unused,
            MidPolishLetters::None => PolishLetters::None,
            MidPolishLetters::Last if k + 1 < WALK_PARTS => PolishLetters::None,
            _ => PolishLetters::All,
        };
        crate::search::polish::polish(&mut s, pool.cost.as_ref(), o.threads.max(pool.threads), false);
        s.polish_letters = PolishLetters::All;
        let mut next = o.clone();
        next.steps = if k + 1 == WALK_PARTS { o.steps - r.steps } else { at };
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
        // each part starts from the polished best, so it ends at or below the one before
        r.best = r2.best;
        r.best_cost = r2.best_cost;
    }
    r.seconds = began.elapsed().as_secs_f64();
    r
}

/// The search with restarts (`Options::restart`): episodes of `run`, each ending when its best
/// stalls, until the steps run out (or STOP is set); the best of them. The first starts from
/// `state`; then, without strains, each starts from `state` again; with strains, each round
/// takes the best state so far, splits its linked groups at random into shares and searches one
/// strain per share, that share randomized. Deterministic for a seed.
fn run_restarts(state: SearchState, pool: &Pool, o: &Options) -> Run {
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
        s.local_groups = Arc::new(super::clones::clone_groups(s, Some(r)));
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
            eprint!(
                "
  episode {episode}: {} (best {})          ",
                log.last().unwrap(),
                total.as_ref().unwrap().best_cost
            );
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
    // (a thread of its own would start with nothing of what this one keeps from call to call)
    if threads <= 1 || items.len() < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let out: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(items.len().max(1)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= items.len() {
                        return;
                    }
                    let r = f(&items[i]);
                    *out[i].lock().unwrap() = Some(r);
                }
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}
