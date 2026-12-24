//! Names the page's own copies ask for. Where a copy ends because the bytes that follow it and those that
//! follow what it copies are two names, the one name in place of the other would take it further, and the
//! same in front of it. The parent's coding says where its copies are (SearchState::coded), so such a
//! rename costs next to nothing to find.

use crate::js::js_short_names;
use crate::recode::Coded;
use crate::rng::Rng;
use crate::search::state::SearchState;
use crate::search::PageCost;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// Whose name it is: a hole of the shaders, or a variable of the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Named {
    Hole(usize),
    Var(usize),
}

/// The names in a page that the search gives, in page order: where each starts, its bytes, whose it is.
#[derive(Debug)]
pub struct Spots {
    pub at: Vec<(u32, u32, Named)>,
}

/// The most names of a kind the spots are found for.
const MOST: usize = 10_000;
/// Names no page has, in the names' place to find them by.
static MARKS: LazyLock<[Vec<String>; 2]> = LazyLock::new(|| ["Zqh", "Zqv"].map(|kind| (0..MOST).map(|k| format!("{kind}{k:04}")).collect()));
const MARK: usize = 7;

impl Spots {
    /// Of the page `data` that `state` was costed as.
    fn new(cost: &PageCost, state: &SearchState, data: &[u8]) -> Option<Spots> {
        let [holes, vars] = &*MARKS;
        let names = state.hole_names();
        if names.len() > MOST || state.js_names.len() > MOST {
            return None;
        }
        // (the entry points' name is nobody's to give)
        let mut marks: Vec<&str> = holes[..names.len()].iter().map(|s| s.as_str()).collect();
        *marks.last_mut()? = names.last()?;
        let page = String::from_utf8(cost.write_page(state, &marks, |v| &vars[v])).ok()?;
        let mut at = Vec::with_capacity(4096);
        let mut from = 0;
        let mut made: Vec<u8> = Vec::with_capacity(data.len());
        for (p, _) in page.match_indices("Zq") {
            let k: usize = page.get(p + 3..p + MARK)?.parse().ok()?;
            let (who, name) = if page.as_bytes()[p + 2] == b'h' { (Named::Hole(k), names[k]) } else { (Named::Var(k), js_short_names()[state.js_names[k]].as_str()) };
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
static JS_PLACES: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| js_short_names().iter().enumerate().map(|(k, n)| (n.as_str(), k)).collect());

impl SearchState {
    /// Gives a name by its text.
    fn give_text(&mut self, who: Named, name: &str) -> bool {
        match who {
            Named::Hole(h) => self.a.holes.place_of(name).is_some_and(|n| self.give(h, n)),
            Named::Var(v) => JS_PLACES.get(name).is_some_and(|&n| self.give_js(v, n)),
        }
    }
}

std::thread_local! {
    /// the last spots this thread found, and the coding of their page: a walk's next candidate is often made
    /// from the same one
    static LAST: RefCell<Option<(Arc<Coded>, Arc<Spots>)>> = const { RefCell::new(None) };
}

/// The spots of the page the state was last costed as.
pub fn spots(cost: &PageCost, state: &SearchState) -> Option<Arc<Spots>> {
    let coded = state.coded.as_ref()?;
    LAST.with_borrow_mut(|last| {
        // (the coding kept here is no other's)
        if last.as_ref().is_none_or(|l| !Arc::ptr_eq(&l.0, coded)) {
            *last = Some((coded.clone(), Arc::new(Spots::new(cost, state, &coded.data)?)));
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

#[cfg(test)]
impl SearchState {
    fn text_of(&self, who: Named) -> &str {
        match who {
            Named::Hole(h) => self.name_in(h),
            Named::Var(v) => &js_short_names()[self.js_names[v]],
        }
    }

}

/// A rename that takes a random copy of the page's coding further, at its end or its start.
pub fn past_a_copy(state: &mut SearchState, spots: &Spots, rand: &mut Rng) -> bool {
    let Some(coded) = state.coded.clone() else { return false };
    let (data, copies) = (&coded.data[..], &coded.coding.copies);
    for _ in 0..32.min(copies.len()) {
        let c = copies[rand.below(copies.len())];
        if let Some((who, name)) = broken(data, spots, &c, rand.below(2) == 0, rand)
            && state.give_text(who, &name)
        {
            return true;
        }
    }
    false
}

/// The rename that takes a copy further at its start or its end.
fn broken(data: &[u8], spots: &Spots, c: &crate::recode::Copy, start: bool, rand: &mut Rng) -> Option<Pair> {
    if c.distance == 0 {
        return None;
    }
    let p = if start { c.at } else { c.end() } as usize;
    let q = p - c.distance as usize;
    (p < data.len() && q > 0).then(|| pair(data, spots, (p, q), start, rand)).flatten()
}

/// Of the copies' ends, those at a name: (copies, their ends and starts at two words that differ, those
/// of these the search can make one word).
pub fn at_names(coded: &Coded, spots: &Spots) -> (usize, usize, usize) {
    let mut rand = Rng::new(0);
    let data = &coded.data[..];
    let copies: Vec<_> = coded.coding.copies.iter().filter(|c| c.distance != 0).collect();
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
    use crate::build::{prepare, setup_search, Options};
    use crate::project::Project;
    use crate::search::coded::{with_coding, CodedCost};
    use crate::search::optimizer::CostFn;

    fn start(example: &str) -> (Arc<PageCost>, SearchState) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
        let mut o = Options { log_passes: false, ..Options::default() };
        o.search.threads = 1;
        let p = prepare(&Project::load(&path).unwrap(), &o).unwrap();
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
                assert!(spots.at.iter().all(|&(at, len, who)| coded.data[at as usize..(at + len) as usize] == *state.text_of(who).as_bytes()));
                let (copies, ends, renames) = at_names(&coded, &spots);
                assert!(renames <= ends && ends <= 2 * copies);
                let mut child = state.clone();
                if !past_a_copy(&mut child, &spots, &mut rand) {
                    continue;
                }
                made += 1;
                child.verify().unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                crate::js::check_names(child.script.as_ref().unwrap(), &child.js_names).unwrap_or_else(|e| panic!("{example}: step {step}: {e}"));
                // (some renames change nothing else, and some make worse pages: both are gone on from)
                if cost.cost(&mut child) < now + 8 {
                    state = child;
                }
            }
            assert!(made > 100, "{example}: {made}");
        }
    }
}
