//! Names the page's own copies ask for. Where a copy ends because the bytes that follow it and those that
//! follow what it copies are two names, the one name in place of the other would take it further, and the
//! same in front of it. The parent's coding says where its copies are (SearchState::coded), so such a
//! rename costs next to nothing to find.

use crate::js::js_short_names;
use crate::ppmd::{self, Packed};
use crate::recode::{Coded, Copy};
use crate::rng::Rng;
use crate::search::PageCost;
use crate::search::names::AS_WRITTEN;
use crate::search::state::{MoveKind, SearchState};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

/// Whose name it is: a hole of the shaders, or a variable of the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Named {
    Hole(usize),
    Var(usize),
}

impl Named {
    /// Its place among all the names: the holes, then the variables.
    fn index(self, holes: usize) -> usize {
        match self {
            Named::Hole(h) => h,
            Named::Var(v) => holes + v,
        }
    }
}

/// The names in a page that the search gives, in page order: where each starts, its bytes, whose it is.
#[derive(Debug)]
pub struct Spots {
    pub at: Vec<(u32, u32, Named)>,
}

/// The most names of a kind the spots are found for.
const MOST: usize = 10_000;
/// Names no page has, in the names' place to find them by.
static MARKS: LazyLock<[Vec<String>; 2]> =
    LazyLock::new(|| ["Zqh", "Zqv"].map(|kind| (0..MOST).map(|k| format!("{kind}{k:04}")).collect()));
const MARK: usize = 7;

impl Spots {
    /// Of the page `data` that `state` was costed as.
    fn new(cost: &PageCost, state: &SearchState, data: &[u8]) -> Option<Spots> {
        let [holes, vars] = &*MARKS;
        let names = state.hole_names();
        if names.len() > MOST || state.js_names.len() > MOST {
            return None;
        }
        // (the entry points' names are nobody's to give)
        let mut marks: Vec<&str> = holes[..names.len()].iter().map(|s| s.as_str()).collect();
        let entry = state.a.holes.entry;
        marks[entry..].copy_from_slice(&names[entry..]);
        let page = String::from_utf8(cost.write_page(state, &marks, |v| &vars[v])).ok()?;
        let mut at = Vec::with_capacity(4096);
        let mut from = 0;
        let mut made: Vec<u8> = Vec::with_capacity(data.len());
        for (p, _) in page.match_indices("Zq") {
            let k: usize = page.get(p + 3..p + MARK)?.parse().ok()?;
            let (who, name) = if page.as_bytes()[p + 2] == b'h' {
                (Named::Hole(k), names[k])
            } else {
                (Named::Var(k), js_short_names()[state.js_names[k]].as_str())
            };
            made.extend_from_slice(&page.as_bytes()[from..p]);
            at.push((made.len() as u32, name.len() as u32, who));
            made.extend_from_slice(name.as_bytes());
            from = p + MARK;
        }
        made.extend_from_slice(&page.as_bytes()[from..]);
        (made == data).then_some(Spots { at })
    }

    /// The name that starts at a place of the page.
    fn starting(&self, p: usize) -> Option<(u32, u32, Named)> {
        self.at.binary_search_by_key(&(p as u32), |s| s.0).ok().map(|k| self.at[k])
    }

    /// The name that ends there.
    fn ending(&self, p: usize) -> Option<(u32, u32, Named)> {
        let k = self.at.partition_point(|s| s.0 + s.1 < p as u32);
        self.at.get(k).copied().filter(|s| s.0 + s.1 == p as u32)
    }
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The word that starts at `p`, or ends there.
fn word(data: &[u8], p: usize, ends: bool) -> Option<&str> {
    let (mut lo, mut hi) = (p, p);
    if ends {
        while lo > 0 && is_name(data[lo - 1]) {
            lo -= 1;
        }
    } else if p == 0 || !is_name(data[p - 1]) {
        while hi < data.len() && is_name(data[hi]) {
            hi += 1;
        }
    }
    let whole = lo < hi && data[lo].is_ascii_alphabetic() && data.get(hi).is_none_or(|&b| !is_name(b));
    whole.then(|| std::str::from_utf8(&data[lo..hi]).ok()).flatten()
}

/// The places among the script's short names.
static JS_PLACES: LazyLock<HashMap<&'static str, usize>> =
    LazyLock::new(|| js_short_names().iter().enumerate().map(|(k, n)| (n.as_str(), k)).collect());

impl SearchState {
    fn text_of(&self, who: Named) -> &str {
        match who {
            Named::Hole(h) => self.name_in(h),
            Named::Var(v) => &js_short_names()[self.js_names[v]],
        }
    }

    /// Whether moves of this kind may rename it: they are made in its language, and so are its own kind's.
    fn renames(&self, kind: MoveKind, who: Named) -> bool {
        match who {
            Named::Hole(h) => self.shader_on(kind) && self.shader_on(self.kind_of(h)),
            Named::Var(_) => self.js_on(kind) && self.js_on(MoveKind::JsNames),
        }
    }

    /// Gives a name by its text.
    fn give_text(&mut self, who: Named, name: &str) -> bool {
        match who {
            Named::Hole(h) => self.a.holes.place_of(name).is_some_and(|n| self.give(h, n)),
            Named::Var(v) => JS_PLACES.get(name).is_some_and(|&n| self.give_js(v, n)),
        }
    }
}

std::thread_local! {
    /// the last spots this thread found, and their page: a walk's next candidate is often made from the same one
    static LAST: RefCell<Option<(Costed, Arc<Spots>)>> = const { RefCell::new(None) };
}

/// The page a state was last costed as, with what its cost knows of it.
#[derive(Clone)]
pub enum Costed {
    Coded(Arc<Coded>),
    Packed(Arc<Packed>),
}

impl Costed {
    pub fn of(state: &SearchState) -> Option<Costed> {
        let coded = state.coded.clone().map(Costed::Coded);
        coded.or_else(|| state.packed.clone().map(Costed::Packed))
    }

    fn data(&self) -> &[u8] {
        match self {
            Costed::Coded(c) => &c.data,
            Costed::Packed(p) => p.data(),
        }
    }

    /// Its coding's copies, or for PPMd what is alike in it.
    fn copies(&self) -> &[Copy] {
        match self {
            Costed::Coded(c) => &c.coding.copies,
            Costed::Packed(p) => p.copies(),
        }
    }

    /// Whether it is the same one, not only an equal one.
    fn is(&self, state: &SearchState) -> bool {
        match (self, &state.coded, &state.packed) {
            (Costed::Coded(c), Some(now), _) => Arc::ptr_eq(c, now),
            (Costed::Packed(p), None, Some(now)) => Arc::ptr_eq(p, now),
            _ => false,
        }
    }
}

/// The spots of the page the state was last costed as.
pub fn spots(cost: &PageCost, state: &SearchState) -> Option<Arc<Spots>> {
    LAST.with_borrow_mut(|last| {
        // (the page kept here is no other's)
        if last.as_ref().is_none_or(|l| !l.0.is(state)) {
            let page = Costed::of(state)?;
            let spots = Arc::new(Spots::new(cost, state, page.data())?);
            *last = Some((page, spots));
        }
        last.as_ref().map(|l| l.1.clone())
    })
}

/// Which two names a rename could make one: whose, and the name to give.
type Pair = (Named, String);

/// The page is alike up to `p` and `q` (from them on, with `ends`): where the two words there differ, one of
/// them as the other.
fn pair(data: &[u8], spots: &Spots, (p, q): (usize, usize), ends: bool, rand: &mut Rng) -> Option<Pair> {
    let (x, y) = (word(data, p, ends)?, word(data, q, ends)?);
    if x == y {
        return None;
    }
    let of = |p: usize| if ends { spots.ending(p) } else { spots.starting(p) }.map(|s| s.2);
    match (of(p), of(q)) {
        (Some(a), Some(b)) if a != b => Some(if rand.below(2) == 0 { (a, y.to_string()) } else { (b, x.to_string()) }),
        (Some(a), None) => Some((a, y.to_string())),
        (None, Some(b)) => Some((b, x.to_string())),
        _ => None,
    }
}

/// The names that are one because copies of at least `least` bytes have them: `who` and those it is copied
/// from or to, and so on.
fn cluster(page: &Costed, spots: &Spots, who: Named, least: u32) -> Vec<Named> {
    let mut links: HashMap<Named, Vec<Named>> = HashMap::new();
    for c in page.copies().iter().filter(|c| c.distance != 0 && c.len >= least) {
        let from = spots.at.partition_point(|s| s.0 < c.at);
        for &(at, len, x) in spots.at[from..].iter().take_while(|s| s.0 + s.1 <= c.end()) {
            if let Some((_, l, y)) = spots.starting((at - c.distance) as usize)
                && l == len
                && x != y
            {
                links.entry(x).or_default().push(y);
                links.entry(y).or_default().push(x);
            }
        }
    }
    let mut out = vec![who];
    let mut k = 0;
    while let Some(x) = out.get(k) {
        for y in links.get(x).into_iter().flatten() {
            if !out.contains(y) {
                out.push(*y);
            }
        }
        k += 1;
    }
    out
}

impl SearchState {
    /// Gives a name to all of a cluster, as far as they can have it; whether the first can.
    fn give_all(&mut self, cluster: &[Named], name: &str) -> bool {
        let Some((&first, rest)) = cluster.split_first() else { return false };
        if !self.give_text(first, name) {
            return false;
        }
        for &x in rest {
            if self.text_of(x) != name {
                self.give_text(x, name);
            }
        }
        true
    }
}

/// The lengths of the copies that make a cluster, at random: the shorter, the more names it has.
fn least_copy(rand: &mut Rng) -> u32 {
    [4, 6, 9, 13, 20, 40][rand.below(6)]
}

/// A random name and those it is linked with by copies get another name: another one's of the same page.
pub fn a_cluster(state: &mut SearchState, spots: &Spots, rand: &mut Rng) -> bool {
    let Some(page) = Costed::of(state) else { return false };
    let any = |rand: &mut Rng| spots.at[rand.below(spots.at.len())];
    for _ in 0..8 {
        let who = any(rand).2;
        let name = if rand.below(3) == 0 { js_short_names()[rand.below(52)].clone() } else { state.text_of(any(rand).2).to_string() };
        if state.text_of(who) == name || !state.renames(MoveKind::Clusters, who) {
            continue;
        }
        let mut c = cluster(&page, spots, who, least_copy(rand));
        c.retain(|&x| state.renames(MoveKind::Clusters, x));
        if c.len() > 1 && state.give_all(&c, &name) {
            return true;
        }
    }
    false
}

/// A rename that takes a random copy of the page's coding further, at its end or its start.
pub fn past_a_copy(state: &mut SearchState, spots: &Spots, rand: &mut Rng) -> bool {
    let Some(page) = Costed::of(state) else { return false };
    let (data, copies) = (page.data(), page.copies());
    for _ in 0..32.min(copies.len()) {
        let c = copies[rand.below(copies.len())];
        if let Some((who, name)) = broken(data, spots, &c, rand.below(2) == 0, rand)
            && state.renames(MoveKind::Copies, who)
            && state.give_text(who, &name)
        {
            return true;
        }
    }
    false
}

/// The rename that takes a copy further at its start or its end.
fn broken(data: &[u8], spots: &Spots, c: &Copy, start: bool, rand: &mut Rng) -> Option<Pair> {
    if c.distance == 0 {
        return None;
    }
    let p = if start { c.at } else { c.end() } as usize;
    let q = p - c.distance as usize;
    (p < data.len() && q > 0).then(|| pair(data, spots, (p, q), start, rand)).flatten()
}

/// The most bytes looked at past a name that would take a copy further.
const MOST_ALIKE: usize = 48;

/// What it saves when a copy goes on past a name: `more` bytes are alike after it, and the next copy is that
/// far off (None: this side of the name's end) and ends that far.
fn saved(more: u32, next: Option<(Option<u32>, u32)>) -> i32 {
    let literals = |n: u32| LITERAL + (n as i32) * LITERAL;
    let all = LITERAL + COMMAND;
    match next {
        Some((None, _)) => 0,
        Some((_, end)) if end <= more => all,
        Some((Some(gap), _)) => literals(gap.min(more)).min(all),
        None => literals(more).min(all),
    }
}

/// The names of a state: the holes', the script's.
pub type Names<'n> = (&'n [u32], &'n [usize]);

/// What a page's cost says of its names, to guess what a rename would cost by.
pub trait Guess {
    fn spots(&self) -> &Spots;
    /// What the page is guessed to cost more with the names of `child` in place of `parent`'s, in bits.
    /// None where nothing it goes by changes.
    fn guess(&self, parent: Names, child: &SearchState) -> Option<f64>;
}

/// The text of a name among these (the holes', the variables').
fn text_in<'a>(state: &'a SearchState, who: Named, (names, js): Names) -> &'a str {
    let h = &state.a.holes;
    match who {
        Named::Hole(i) if names[i] == AS_WRITTEN => h.written[i].as_str(),
        Named::Hole(i) => h.short_name(names[i]),
        Named::Var(v) => js_short_names()[js[v]].as_str(),
    }
}

/// Of a page's names and what PPMd's counts say of them.
pub struct Follows {
    page: Arc<Packed>,
    spots: Arc<Spots>,
    /// per name (holes, then variables) its spots
    uses: Lists,
}

impl Follows {
    pub fn new(cost: &PageCost, state: &SearchState) -> Option<Follows> {
        let page = state.packed.clone()?;
        let spots = spots(cost, state)?;
        let holes = state.names.len();
        let uses = Lists::new(holes + state.js_names.len(), spots.at.iter().enumerate().map(|(k, s)| (s.2.index(holes), k as u32)));
        Some(Follows { page, spots, uses })
    }
}

impl Guess for Follows {
    fn spots(&self) -> &Spots {
        &self.spots
    }

    fn guess(&self, parent: Names, child: &SearchState) -> Option<f64> {
        let of_holes = parent.0.iter().zip(&child.names).map(|(a, b)| a != b);
        let changed = of_holes.chain(parent.1.iter().zip(&child.js_names).map(|(a, b)| a != b));
        let mut at: Vec<u32> = changed.enumerate().filter(|c| c.1).flat_map(|(i, _)| self.uses.of(i).iter().copied()).collect();
        at.sort_unstable();
        let changes: Vec<(usize, usize, &[u8])> = at
            .into_iter()
            .map(|k| {
                let (at, len, who) = self.spots.at[k as usize];
                (at as usize, len as usize, text_in(child, who, (&child.names, &child.js_names)).as_bytes())
            })
            .filter(|&(at, len, new)| self.page.data()[at..at + len] != *new)
            .collect();
        if changes.is_empty() { None } else { ppmd::guess(&self.page, &changes) }
    }
}

/// What a page's coding says of its names.
pub struct Ties {
    spots: Arc<Spots>,
    /// per name (holes, then variables) its spots
    uses: Lists,
    holes: usize,
    /// per spot the tree it is said with if it is a literal
    trees: Vec<Option<u8>>,
    /// per tree what its bytes cost (Coded::literal_costs)
    costs: Vec<[u32; 256]>,
    /// pairs of spots, and what it costs when a copy of one from the other breaks, or saves when it no
    /// longer does, in 1/16 bit
    pairs: Vec<(u32, u32, i32)>,
    /// per spot its pairs
    of: Lists,
}

/// Lists of numbers, one after another.
struct Lists {
    from: Vec<u32>,
    all: Vec<u32>,
}

impl Lists {
    /// `n` lists of these: (list, number), in their order.
    fn new(n: usize, of: impl Iterator<Item = (usize, u32)> + Clone) -> Lists {
        let mut from = vec![0u32; n + 1];
        of.clone().for_each(|(k, _)| from[k + 1] += 1);
        (1..=n).for_each(|k| from[k] += from[k - 1]);
        let mut next = from.clone();
        let mut all = vec![0; from[n] as usize];
        for (k, x) in of {
            all[next[k] as usize] = x;
            next[k] += 1;
        }
        Lists { from, all }
    }
    fn of(&self, k: usize) -> &[u32] {
        &self.all[self.from[k] as usize..self.from[k + 1] as usize]
    }
}

/// What a copy more costs, and a literal, in 1/16 bit: about what they are in the examples.
const COMMAND: i32 = 10 * 16;
const LITERAL: i32 = 5 * 16;

impl Ties {
    pub fn new(cost: &PageCost, state: &SearchState, costs: Vec<[u32; 256]>) -> Option<Ties> {
        let coded = state.coded.clone()?;
        let spots = spots(cost, state)?;
        let holes = state.names.len();
        let (at, n) = (&spots.at[..], spots.at.len());
        let data = &coded.data[..];
        let copies = &coded.coding.copies;
        // per place of the page the spot that starts there, and the one that ends there
        const NONE: u32 = u32::MAX;
        let (mut starts, mut ends) = (vec![NONE; data.len() + 1], vec![NONE; data.len() + 1]);
        for (k, s) in at.iter().enumerate() {
            starts[s.0 as usize] = k as u32;
            ends[(s.0 + s.1) as usize] = k as u32;
        }
        let of = |places: &[u32], p: u32| places.get(p as usize).copied().filter(|&k| k != NONE);
        let mut trees = vec![None; n];
        let mut pairs: Vec<(u32, u32, i32)> = Vec::with_capacity(n);
        let mut k = 0;
        for (i, c) in copies.iter().enumerate() {
            // the literals in front of it
            while k < n && at[k].0 < c.at {
                trees[k] = Some(k);
                k += 1;
            }
            // inside: a break leaves two copies with a literal between them, or literals for a short part
            while k < n && at[k].0 < c.end() {
                let s = at[k];
                if c.distance != 0
                    && s.0 + s.1 <= c.end()
                    && let Some(y) = of(&starts, s.0 - c.distance)
                {
                    let short = (s.0 - c.at).min(c.end() - s.0 - s.1) as i32;
                    pairs.push((k as u32, y, LITERAL + COMMAND.min(short * LITERAL)));
                }
                k += 1;
            }
            if c.distance == 0 {
                continue;
            }
            // past it: the literals after the name up to where they differ again, or the next copy whole
            if let Some(x) = of(&starts, c.end())
                && let Some(y) = of(&starts, c.end() - c.distance)
            {
                let end = |k: u32| (at[k as usize].0 + at[k as usize].1) as usize;
                let from = end(x) as u32;
                let more = data[end(x)..].iter().zip(&data[end(y)..]).take(MOST_ALIKE).take_while(|(x, y)| x == y).count() as u32;
                pairs.push((x, y, saved(more, copies.get(i + 1).map(|n| (n.at.checked_sub(from), n.end() - from.min(n.end()))))));
            }
            // and in front of it
            if let Some(x) = of(&ends, c.at)
                && c.at > c.distance
                && let Some(y) = of(&ends, c.at - c.distance)
            {
                let (to, other) = (at[x as usize].0, at[y as usize].0);
                let more = data[..to as usize]
                    .iter()
                    .rev()
                    .zip(data[..other as usize].iter().rev())
                    .take(MOST_ALIKE)
                    .take_while(|(x, y)| x == y)
                    .count() as u32;
                pairs.push((x, y, saved(more, i.checked_sub(1).map(|k| (to.checked_sub(copies[k].end()), to - copies[k].at.min(to))))));
            }
        }
        (k..n).for_each(|k| trees[k] = Some(k));
        let tree = |k: usize| {
            let p = at[k].0;
            (at[k].1 == 1 && p >= 2).then(|| coded.literal_tree(p, [data[p as usize - 2], data[p as usize - 1]]))
        };
        let trees = trees.into_iter().map(|k| k.and_then(tree)).collect();
        let uses = Lists::new(holes + state.js_names.len(), at.iter().enumerate().map(|(k, s)| (s.2.index(holes), k as u32)));
        let of = Lists::new(n, pairs.iter().enumerate().flat_map(|(k, p)| [(p.0 as usize, k as u32), (p.1 as usize, k as u32)]));
        Some(Ties { spots, uses, holes, trees, costs, pairs, of })
    }
}

impl Guess for Ties {
    fn spots(&self) -> &Spots {
        &self.spots
    }

    /// Its literals', and the copies' that break or no longer do.
    fn guess(&self, parent: Names, child: &SearchState) -> Option<f64> {
        // (apart, as they may cancel out)
        let mut out = [0; 3];
        let changed = |i: usize| {
            if i < self.holes { parent.0[i] != child.names[i] } else { parent.1[i - self.holes] != child.js_names[i - self.holes] }
        };
        let before = |who: Named| text_in(child, who, parent);
        let after = |who: Named| text_in(child, who, (&child.names, &child.js_names));
        for i in (0..self.uses.from.len() - 1).filter(|&i| changed(i)) {
            let me = if i < self.holes { Named::Hole(i) } else { Named::Var(i - self.holes) };
            let (was, is) = (before(me), after(me));
            for &x in self.uses.of(i) {
                if let Some(tree) = self.trees[x as usize] {
                    let costs = &self.costs[tree as usize];
                    let of = |t: &str| t.bytes().map(|b| costs[b as usize] as i32).sum::<i32>();
                    out[0] += of(is) - of(was);
                }
                for &p in self.of.of(x as usize) {
                    let (a, b, by) = self.pairs[p as usize];
                    let y = if a == x { b } else { a };
                    let other = self.spots.at[y as usize].2;
                    // (a pair of two changed names once)
                    if y < x && changed(other.index(self.holes)) {
                        continue;
                    }
                    match (was == before(other), is == after(other)) {
                        (true, false) => out[1] += by,
                        (false, true) => out[2] -= by,
                        _ => {}
                    }
                }
            }
        }
        (out != [0; 3]).then(|| f64::from(out.iter().sum::<i32>()) / 16.0)
    }
}

std::thread_local! {
    /// the guess of the last page this thread made a rename for
    static GUESS: RefCell<Option<(Costed, Rc<dyn Guess>)>> = const { RefCell::new(None) };
}

/// The guess for the page the state was last costed as.
pub fn guess(cost: &PageCost, state: &SearchState) -> Option<Rc<dyn Guess>> {
    GUESS.with_borrow_mut(|last| {
        // (the page held here is no other's)
        if last.as_ref().is_none_or(|t| !t.0.is(state)) {
            let page = Costed::of(state)?;
            let guess: Rc<dyn Guess> = match &page {
                Costed::Coded(c) => Rc::new(Ties::new(cost, state, crate::search::coded::literal_costs(c))?),
                Costed::Packed(_) => Rc::new(Follows::new(cost, state)?),
            };
            *last = Some((page, guess));
        }
        last.as_ref().map(|l| l.1.clone())
    })
}

/// The renames drawn for one to be costed.
const DRAWS: usize = 32;
/// How much the draw of the best one is by chance, in bits: the temperature their guesses are drawn at.
const CHANCE: f64 = 2.0;
/// What a rename that nothing is known of is taken to cost, in bits: most of them trade two names that cost
/// the same, and half of the walks' steps would go into those.
const UNKNOWN: f64 = 4.0;

/// One of a few random renames, by their guesses most likely one of the cheapest, made: its kind.
pub fn screened(state: &mut SearchState, by: &dyn Guess, rand: &mut Rng) -> Option<MoveKind> {
    let was = (state.names.clone(), state.js_names.clone());
    let parent = (&was.0[..], &was.1[..]);
    let mut best: Option<(f64, MoveKind, Vec<u32>, Vec<usize>)> = None;
    for _ in 0..DRAWS {
        let kind = state.a_rename(by.spots(), rand);
        if state.names != was.0 || state.js_names != was.1 {
            let guess = by.guess(parent, state).unwrap_or(UNKNOWN);
            let cost = guess + CHANCE * (-rand.f64().max(1e-300).ln()).max(1e-300).ln();
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, kind, state.names.clone(), state.js_names.clone()));
            }
            state.names.copy_from_slice(&was.0);
            state.js_names.copy_from_slice(&was.1);
        }
    }
    let (_, kind, names, js_names) = best?;
    (state.names, state.js_names) = (names, js_names);
    Some(kind)
}

impl SearchState {
    /// A random rename, for `screened`: its kind.
    fn a_rename(&mut self, spots: &Spots, rand: &mut Rng) -> MoveKind {
        match rand.below(8) {
            0..=2 if self.enabled(MoveKind::Copies) => {
                past_a_copy(self, spots, rand);
                MoveKind::Copies
            }
            3 if self.letter_moves > 0.0 && self.shader_on(MoveKind::Letters) => {
                let n = self.a.holes.singles.len();
                self.trade_letters(rand.below(n), rand.below(n));
                MoveKind::Letters
            }
            _ => {
                let k = rand.below(self.names.len() + self.js_names.len());
                let kind = if k < self.names.len() { self.kind_of(k) } else { MoveKind::JsNames };
                // (one that is off changes nothing: free_names leaves its names out)
                match kind {
                    MoveKind::JsNames if self.js_on(kind) => self.apply_move(kind, rand),
                    MoveKind::JsNames => {}
                    _ if self.shader_on(kind) => self.give_one(kind, rand),
                    _ => {}
                }
                kind
            }
        }
    }
}

/// Of the copies' ends, those at a name: (copies, their ends and starts at two words that differ, those
/// of these the search can make one word).
pub fn at_names(page: &Costed, spots: &Spots) -> (usize, usize, usize) {
    let mut rand = Rng::new(0);
    let data = page.data();
    let copies: Vec<_> = page.copies().iter().filter(|c| c.distance != 0).collect();
    let mut out = (copies.len(), 0, 0);
    for c in &copies {
        for start in [false, true] {
            let p = if start { c.at } else { c.end() } as usize;
            let q = p - c.distance as usize;
            if p < data.len() && q > 0 {
                out.1 += usize::from(matches!((word(data, p, start), word(data, q, start)), (Some(x), Some(y)) if x != y));
                out.2 += usize::from(broken(data, spots, c, start, &mut rand).is_some());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Options, prepare, setup_search};
    use crate::project::Project;
    use crate::search::coded::{CodedCost, with_coding};
    use crate::search::optimizer::CostFn;

    fn start(example: &str) -> (Arc<PageCost>, SearchState) {
        start_with(example, &[])
    }

    /// An example's start, with settings of its project file changed.
    fn start_with(example: &str, overrides: &[(String, String)]) -> (Arc<PageCost>, SearchState) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
        let mut o = Options { log_passes: false, ..Options::default() };
        o.search.threads = 1;
        let p = prepare(&Project::load_with(&path, overrides).unwrap(), &o).unwrap();
        let setup = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap();
        let mut state = with_coding(setup.start, &setup.cost, crate::recode::Effort { steps: 500, ..Default::default() });
        state.give_names();
        CodedCost { page: setup.cost.clone() }.cost(&mut state);
        (setup.cost, state)
    }

    /// The names are found where the page has them; a rename for a copy makes the two words after it, or in
    /// front of it, one, and leaves the shaders and the script what they were.
    #[test]
    fn renames_where_copies_break() {
        for example in ["kornell_box", "fluid_dynamics_101", "highway_4k"] {
            let (page, mut state) = start(example);
            let cost = CodedCost { page: page.clone() };
            let mut rand = Rng::new(5);
            let mut made = 0;
            for step in 0..150 {
                let now = cost.cost(&mut state);
                let spots = spots(&page, &state).unwrap();
                let coded = state.coded.clone().unwrap();
                assert!(spots.at.len() > 50);
                assert!(
                    spots.at.iter().all(|&(at, len, who)| coded.data[at as usize..(at + len) as usize] == *state.text_of(who).as_bytes())
                );
                let (copies, ends, renames) = at_names(&Costed::of(&state).unwrap(), &spots);
                assert!(renames <= ends && ends <= 2 * copies);
                let mut child = state.clone();
                if !past_a_copy(&mut child, &spots, &mut rand) {
                    continue;
                }
                made += 1;
                child.verify().unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                crate::js::check_names(child.script.as_ref().unwrap(), &child.js_names)
                    .unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                // (some renames change nothing else, and some make worse pages: both are gone on from)
                if cost.cost(&mut child) < now + 8 {
                    state = child;
                }
            }
            assert!(made > 100, "{example}: {made}");
        }
    }

    /// Of random renames those guessed the cheapest quarter cost less than half of what the dearest do; the one
    /// drawn is valid.
    #[test]
    fn renames_cost_about_what_is_guessed() {
        for example in ["kornell_box", "fluid_dynamics_101", "highway_4k"] {
            let (page, state) = start(example);
            let cost = CodedCost { page: page.clone() };
            let by = guess(&page, &state).unwrap();
            let was = (&state.names[..], &state.js_names[..]);
            let now = cost.cost(&mut state.clone()) as isize;
            let mut rand = Rng::new(5);
            let mut tried: Vec<(f64, isize)> = Vec::new();
            // (on a small page many letters cost the same, and most renames nothing)
            for step in 0..1_500 {
                if tried.len() == 240 {
                    break;
                }
                let mut child = state.clone();
                if step % 10 == 0 {
                    assert!(screened(&mut child, by.as_ref(), &mut rand).is_some());
                    child.verify().unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                    crate::js::check_names(child.script.as_ref().unwrap(), &child.js_names)
                        .unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                    continue;
                }
                child.apply_move([MoveKind::ModuleNames, MoveKind::LocalNames, MoveKind::JsNames][rand.below(3)], &mut rand);
                if let Some(guess) = by.guess(was, &child) {
                    tried.push((guess, cost.cost(&mut child) as isize - now));
                }
            }
            tried.sort_by(|a, b| a.0.total_cmp(&b.0));
            let quarter = tried.len() / 4;
            let sum = |t: &[(f64, isize)]| t.iter().map(|t| t.1).sum::<isize>();
            let (low, high) = (sum(&tried[..quarter]), sum(&tried[tried.len() - quarter..]));
            assert!(quarter > 20 && 2 * low < high, "{example}: {low} bits and {high} of {quarter} renames each");
        }
    }

    /// opt.skip_moves: copies and clusters off in a language leave its names as they are, off in both they
    /// aren't drawn.
    #[test]
    fn skipped_renames_are_not_made() {
        let (page, state) = start("highway_4k");
        let spots = spots(&page, &state).unwrap();
        let skipping = |keys: &[&str]| {
            let mut s = state.clone();
            s.configure(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>(), true).unwrap();
            s
        };
        for (lang, shaders, script) in [("glsl", false, true), ("js", true, false)] {
            let s = skipping(&[&format!("{lang}.copies"), &format!("{lang}.clusters")]);
            let mut rand = Rng::new(5);
            for renamed in [past_a_copy, a_cluster] {
                let (mut holes, mut vars) = (false, false);
                for _ in 0..200 {
                    let mut child = s.clone();
                    renamed(&mut child, &spots, &mut rand);
                    holes |= child.names != s.names;
                    vars |= child.js_names != s.js_names;
                }
                assert_eq!((holes, vars), (shaders, script), "{lang} off");
            }
        }
        let cost = CodedCost { page };
        let kinds = |s: &SearchState| -> Vec<MoveKind> {
            let mut rand = Rng::new(5);
            (0..200).filter_map(|_| cost.propose(&mut s.clone(), &mut rand)).collect()
        };
        let (all, some) = (kinds(&state), kinds(&skipping(&["copies", "clusters"])));
        for k in [MoveKind::Copies, MoveKind::Clusters] {
            assert!(all.contains(&k) && !some.contains(&k), "{k:?}");
        }
    }

    /// opt.skip_moves: no rename drawn changes a name whose kind is off, but to make room for another's.
    #[test]
    fn skipped_names_are_not_renamed() {
        // (INCENDIUM has fields; its project file skips them and keeps its letters)
        let free = [("opt.skip_moves", "letters"), ("opt.keep_short_names", "false"), ("opt.short_name_release", "0")]
            .map(|(k, v)| (k.to_string(), v.to_string()));
        let (page, state) = start_with("incendium", &free);
        let spots = spots(&page, &state).unwrap();
        for (key, kind) in [
            ("js_names", MoveKind::JsNames),
            ("fields", MoveKind::Fields),
            ("local_names", MoveKind::LocalNames),
            ("module_names", MoveKind::ModuleNames),
        ] {
            // how many of the renames change names of the kind
            let changes = |mut s: SearchState| -> usize {
                let was = (s.names.clone(), s.js_names.clone());
                let mut rand = Rng::new(5);
                let mut n = 0;
                for k in 0..4_000 {
                    if k % 8 == 0 {
                        a_cluster(&mut s, &spots, &mut rand);
                    } else {
                        s.a_rename(&spots, &mut rand);
                    }
                    let of_kind = |h: usize| s.kind_of(h) == kind && s.names[h] != was.0[h];
                    n += usize::from(if kind == MoveKind::JsNames { s.js_names != was.1 } else { (0..s.names.len()).any(of_kind) });
                    s.names.copy_from_slice(&was.0);
                    s.js_names.copy_from_slice(&was.1);
                }
                n
            };
            let mut skipped = state.clone();
            skipped.configure(&[key.to_string()], true).unwrap();
            let (on, off) = (changes(state.clone()), changes(skipped));
            // (a module name and a local can be in each other's way)
            let most = if matches!(kind, MoveKind::JsNames | MoveKind::Fields) { 0 } else { on / 2 };
            assert!(on > 20 && off <= most, "{key}: {on} on, {off} off");
        }
    }

    /// A cluster gets one name, and the page stays valid.
    #[test]
    fn clusters_are_renamed_together() {
        let (page, state) = start("highway_4k");
        let spots = spots(&page, &state).unwrap();
        let costed = Costed::of(&state).unwrap();
        let mut rand = Rng::new(5);
        for _ in 0..100 {
            let who = spots.at[rand.below(spots.at.len())].2;
            let all = cluster(&costed, &spots, who, 6);
            assert!(all[0] == who && (1..all.len()).all(|k| !all[..k].contains(&all[k])));
            let mut child = state.clone();
            if a_cluster(&mut child, &spots, &mut rand) {
                child.verify().unwrap();
                crate::js::check_names(child.script.as_ref().unwrap(), &child.js_names).unwrap();
            }
        }
    }

    /// With PPMd's cost the walks' renames are valid, clusters and what is alike in the page included, and what a
    /// rename is guessed to cost goes with what it does.
    #[test]
    fn packed_pages_are_renamed() {
        for example in ["kornell_box", "highway_4k"] {
            let (page, mut state) = start(example);
            state.coded = None;
            page.tune_order(&state);
            let now = page.cost(&mut state) as f64;
            assert!(state.packed.as_ref().unwrap().copies().iter().all(|c| {
                let (data, at) = (state.packed.as_ref().unwrap().data(), c.at as usize);
                let from = at - c.distance as usize;
                data[at..c.end() as usize] == data[from..from + c.len as usize]
            }));
            let mut rand = Rng::new(5);
            let mut kinds = Vec::new();
            for step in 0..300 {
                let mut child = state.clone();
                let Some(kind) = page.propose(&mut child, &mut rand) else { continue };
                kinds.push(kind);
                child.verify().unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                crate::js::check_names(child.script.as_ref().unwrap(), &child.js_names)
                    .unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
            }
            // (few names of a small page are linked)
            let clusters = example == "kornell_box" || kinds.contains(&MoveKind::Clusters);
            assert!(kinds.contains(&MoveKind::Copies) && clusters, "{example}: {kinds:?}");
            let by = guess(&page, &state).unwrap();
            let mut tried: Vec<(f64, f64)> = Vec::new();
            for _ in 0..400 {
                let mut child = state.clone();
                child.a_rename(by.spots(), &mut rand);
                if let Some(guess) = by.guess((&state.names, &state.js_names), &child) {
                    tried.push((guess, page.cost(&mut child) as f64 - now));
                }
            }
            tried.sort_by(|a, b| a.0.total_cmp(&b.0));
            let quarter = tried.len() / 4;
            let sum = |t: &[(f64, f64)]| t.iter().map(|t| t.1).sum::<f64>();
            let (low, high) = (sum(&tried[..quarter]), sum(&tried[tried.len() - quarter..]));
            assert!(quarter > 20 && 4.0 * low < high, "{example}: {low} bits and {high} of {quarter} renames each");
        }
    }
}
