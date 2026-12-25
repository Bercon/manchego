//! Moves drawn by what they cost at the start of a round. The changes that are no renames (the orders,
//! operands, choices, commas, locals given way) are a few thousand for a page, few enough to cost all of
//! them on each state a round of walks starts from. What a move costs lasts: over the walks' next few
//! thousand steps the same moves stay the cheap ones, though the page around them changes. So the walks
//! draw them by it, and seldom one that costs the page dozens of bits.

use crate::rng::Rng;
use crate::search::moves::MoveKind;
use crate::search::optimizer::{CostFn, par_map};
use crate::search::polish::{Move, apply, moves};
use crate::search::state::SearchState;
use std::sync::Arc;

/// The bits a move costs more for its odds to be a third.
const TEMPER: f64 = 8.0;
/// What a move that leaves the page as it is counts as, in bits: it may matter later.
const HIDDEN: f64 = 16.0;
/// The odds under which a move is left out.
const LEAST: f64 = 1e-6;

/// Moves with their odds.
#[derive(Debug)]
pub struct Odds {
    /// each with the sum of the odds up to it
    moves: Vec<(f64, Move)>,
}

/// Whether it is a rename: those are guessed (links::screened).
fn renames(kind: MoveKind) -> bool {
    matches!(kind, MoveKind::ModuleNames | MoveKind::LocalNames | MoveKind::Fields | MoveKind::JsNames | MoveKind::Letters)
}

impl Odds {
    /// The odds of each state's moves, by what they cost on it.
    pub fn of(states: &[SearchState], cost: &dyn CostFn, threads: usize) -> Vec<Arc<Odds>> {
        // (the state's cost, as costed here, and its page's key)
        let now = par_map(states, threads, |s| {
            let mut s = s.clone();
            (cost.cost(&mut s) as f64, s.page_key)
        });
        let all = |s: &SearchState| moves(s).into_iter().chain(s.pair_moves().into_iter().map(|(k, i, j)| Move::Pair(k, i, j)));
        let tasks: Vec<(usize, Move)> =
            states.iter().enumerate().flat_map(|(s, state)| all(state).filter(|m| !renames(m.kind())).map(move |m| (s, m))).collect();
        let odds = par_map(&tasks, threads, |(s, m)| {
            let mut child = states[*s].clone();
            if !apply(&mut child, m) {
                return 0.0;
            }
            let more = cost.cost(&mut child) as f64 - now[*s].0;
            (-if child.page_key == now[*s].1 { HIDDEN } else { more.max(0.0) } / TEMPER).exp()
        });
        let mut out: Vec<Vec<(f64, Move)>> = vec![Vec::new(); states.len()];
        for ((s, m), odds) in tasks.into_iter().zip(odds).filter(|x| x.1 > LEAST) {
            let before = out[s].last().map_or(0.0, |x| x.0);
            out[s].push((before + odds, m));
        }
        out.into_iter().map(|moves| Arc::new(Odds { moves })).collect()
    }

    /// One of the moves by the odds, made: its kind. None if there are none, or it isn't valid now.
    pub fn draw(&self, state: &mut SearchState, rand: &mut Rng) -> Option<MoveKind> {
        let x = rand.f64() * self.moves.last()?.0;
        let m = &self.moves[self.moves.partition_point(|m| m.0 <= x).min(self.moves.len() - 1)].1;
        apply(state, m).then(|| m.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{Options, prepare, setup_search};
    use crate::project::Project;
    use crate::search::coded::{CodedCost, with_coding};

    /// The moves drawn are valid, none is a rename or of a kind that is off, and they cost far less than
    /// random ones of their kinds, also on a state some moves away from the one the odds are of.
    #[test]
    fn cheap_moves_are_drawn() {
        for example in ["kornell_box", "highway_4k"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join(example).join("manchego.yaml");
            let mut o = Options { log_passes: false, ..Options::default() };
            o.search.threads = 1;
            let p = prepare(&Project::load(&path).unwrap(), &o).unwrap();
            let setup = setup_search(p.state.clone(), &p.src, p.rename, p.clone_names, &o).unwrap();
            let mut state = with_coding(setup.start, &setup.cost, crate::recode::Effort { steps: 500, ..Default::default() });
            state.configure(&["commas".to_string()], true).unwrap();
            state.give_names();
            let cost = CodedCost { page: setup.cost };
            cost.cost(&mut state);
            let odds = Odds::of(std::slice::from_ref(&state), &cost, 4).pop().unwrap();
            assert!(odds.moves.len() > 10 && odds.moves.is_sorted_by(|a, b| a.0 < b.0));
            let mut rand = Rng::new(5);
            for _ in 0..20 {
                odds.draw(&mut state, &mut rand);
            }
            let now = cost.cost(&mut state) as f64;
            let (mut drawn, mut random) = (Vec::new(), Vec::new());
            for _ in 0..150 {
                let mut child = state.clone();
                let Some(kind) = odds.draw(&mut child, &mut rand) else { continue };
                assert!(!renames(kind) && kind != MoveKind::Commas, "{example}: {kind:?}");
                child.verify().unwrap_or_else(|e| panic!("{example}: {kind:?}: {e}"));
                drawn.push(cost.cost(&mut child) as f64 - now);
                let mut child = state.clone();
                child.apply_move(kind, &mut rand);
                random.push(cost.cost(&mut child) as f64 - now);
            }
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            assert!(
                drawn.len() > 100 && 2.0 * mean(&drawn) < mean(&random),
                "{example}: {} bits drawn, {} random",
                mean(&drawn),
                mean(&random)
            );
        }
    }
}
