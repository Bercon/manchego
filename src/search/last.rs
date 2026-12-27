//! The last polish, by the size a page would be written at. The walks and the polish cost a page by its
//! parent's coding carried over, with codes chosen in no time: some 80 to 260 bits over what is
//! written, and not the same for every page, so near the end they keep and turn down moves partly by
//! chance. Here the page they ended with gets a final stage, and then every single change is costed as
//! they do, but only to pick the likeliest. Each of those gets a short final stage and its size with codes
//! chosen closely, and the best is kept if it is smaller, until none is.

use crate::recode::{self, Coded, Coding, Effort, Follower, Known, Page};
use crate::search::optimizer::{CostFn, par_map, stopped};
use crate::search::polish::{Move, apply, group_moves_of, moves};
use crate::search::state::SearchState;
use crate::search::{PageCost, page_key};
use std::collections::HashSet;
use std::sync::Arc;

/// How many of the changes get a short final stage each round, the cheapest by the coding carried over: the
/// ones that help are spread over all of them.
const TRIED: usize = 128;
/// So many at once, on the state with the best of those before.
const BATCH: usize = 32;
/// The steps of a short final stage.
const STEPS: usize = 4_000;
/// The rounds in a row that find nothing before it ends. Each round's final stages draw anew.
const IDLE: usize = 2;

/// A state, its page's coding in it, and the bits of that with codes chosen closely.
struct Better {
    bits: u32,
    state: SearchState,
}

/// Polishes the state, which has its coding, in place. Its coding is then one that a final stage of `effort`
/// found, or the change of it for a smaller page. The same on any number of threads.
pub fn last_polish(state: &mut SearchState, page: &PageCost, cost: &dyn CostFn, threads: usize, effort: Effort) {
    let coded = state.coded.clone().expect("a coding to start from");
    let whole = Page::new(&coded.data);
    let coding = recode::improve(&whole, std::slice::from_ref(&coded.coding), effort);
    let mut bits = recode::Meter::with(recode::Care::Close).bits(&whole, &coding);
    set_coding(state, &coded.data, coding);
    let (first, mut kept, mut round, mut idle) = (bits, 0, 0, 0);
    while idle < IDLE && !stopped() {
        let before = kept;
        for ms in likeliest(state, page, cost, threads).chunks(BATCH) {
            if let Some(better) = best_of(ms, state, bits, page, threads, round) {
                (bits, *state) = (better.bits, better.state);
                kept += 1;
            }
        }
        idle = if kept == before { idle + 1 } else { 0 };
        round += 1;
    }
    crate::note!("Last polish: {first} -> {bits} bits, {kept} changes in {round} rounds");
}

fn set_coding(state: &mut SearchState, data: &[u8], coding: Coding) {
    state.coded = Some(Arc::new(Coded::new(data, coding, &mut Follower::default())));
}

/// The single changes and the group moves with the cheapest pages by the coding carried over, one for each
/// page.
fn likeliest(state: &SearchState, page: &PageCost, cost: &dyn CostFn, threads: usize) -> Vec<Move> {
    let mut ms = moves(state);
    ms.extend(state.pair_moves().into_iter().map(|(k, i, j)| Move::Pair(k, i, j)));
    ms.extend(group_moves_of(state));
    ms.extend(state.join_moves().into_iter().map(Move::Joins));
    let costs = par_map(&ms, threads, |mv| {
        let mut s = state.clone();
        if !apply(&mut s, mv) || cost.hopeless(state, &s) {
            return None;
        }
        let c = cost.cost(&mut s);
        Some((c, s.page_key?))
    });
    let mut order: Vec<_> = costs.into_iter().enumerate().filter_map(|(k, c)| c.map(|(c, key)| (c, k, key))).collect();
    order.sort_unstable();
    let mut seen = HashSet::from([page_key(&page.page(&mut state.clone()))]);
    order.into_iter().filter(|o| seen.insert(o.2)).take(TRIED).map(|o| ms[o.1].clone()).collect()
}

/// The state with the change of `ms` whose page is the smallest after a short final stage, if it is under
/// `bits`.
fn best_of(ms: &[Move], state: &SearchState, bits: u32, page: &PageCost, threads: usize, seed: u64) -> Option<Better> {
    let from = state.coded.as_ref().expect("the state's coding");
    let known = Known::of(&Page::new(&from.data), &from.coding);
    let done = par_map(ms, threads, |mv| {
        let mut s = state.clone();
        if !apply(&mut s, mv) {
            return None;
        }
        let data = page.page(&mut s);
        if data == from.data {
            return None;
        }
        let next = from.follow(data, &mut Follower::default());
        let (now, coding) = recode::touch_up(&Page::new(&next.data), &next.coding, &known, STEPS, seed);
        (now < bits).then(|| {
            set_coding(&mut s, &next.data, coding);
            Better { bits: now, state: s }
        })
    });
    // (the first of equal ones)
    done.into_iter().flatten().min_by_key(|b| b.bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Options, prepare, setup_search};
    use crate::project::Project;
    use crate::search::coded::{CodedCost, with_coding};

    fn start(example: &str) -> (Arc<PageCost>, SearchState) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
        let mut o = Options { log_passes: false, ..Options::default() };
        o.search.threads = 1;
        let p = prepare(&Project::load(&path).unwrap(), &o).unwrap();
        let setup = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap();
        let mut state = with_coding(setup.start, &setup.cost, Effort { steps: 500, ..Default::default() });
        state.give_names();
        CodedCost { page: setup.cost.clone() }.cost(&mut state);
        (setup.cost, state)
    }

    /// A smaller page that is still valid, its coding its own, the same on any number of threads.
    #[test]
    fn a_smaller_page_on_any_threads() {
        let (page, start) = start("minimal");
        let cost = CodedCost { page: page.clone() };
        let effort = Effort { chains: 2, steps: 2_000 };
        let polished = |threads: usize| {
            let mut s = start.clone();
            last_polish(&mut s, &page, &cost, threads, effort);
            s
        };
        let (mut one, many) = (polished(1), polished(7));
        let (a, b) = (one.coded.clone().unwrap(), many.coded.unwrap());
        assert!(a.data == b.data && a.coding == b.coding);
        assert!(a.data == page.page(&mut one));
        assert!(a.coding.fits(&Page::new(&a.data)));
        assert!(a.bits < start.coded.as_ref().unwrap().bits);
        one.verify().unwrap();
        crate::js::check_parses(&script(&a.data)).unwrap();
    }

    /// The text of the page's script.
    fn script(data: &[u8]) -> String {
        let text = std::str::from_utf8(data).unwrap();
        let from = text.find("<script>").unwrap() + 8;
        text[from..].split("</script>").next().unwrap().to_string()
    }

    /// All the script's joins one way and the other: a page of its own each, and back.
    #[test]
    fn joins_all_at_once() {
        let mut met = false;
        for example in ["highway_4k", "core_critical", "newton_protocol"] {
            let (page, mut state) = start(example);
            let mut pages = Vec::new();
            for k in state.join_moves() {
                met = true;
                let mut s = state.clone();
                assert!(apply(&mut s, &Move::Joins(k)));
                assert!(!s.join_moves().contains(&k));
                let data = page.page(&mut s);
                crate::js::check_parses(&script(&data)).unwrap();
                pages.push(data);
            }
            pages.push(page.page(&mut state));
            pages.sort();
            assert!(pages.windows(2).all(|w| w[0] != w[1]), "{example}");
        }
        assert!(met);
    }
}
