//! A measurement for "several moves per compression" (docs/EXPERIMENTS.md): how well a move's change in
//! the heat map of a page with several moves at once (its credit) predicts what the move costs
//! alone. Run on a checkpoint with `MANCHEGO_HEAT_CREDIT=FILE` and `--resume ... --steps 0`: rows
//! go to FILE (CSV), one per move.
//!
//! A trial draws k random moves on copies of the state, each its own candidate, and keeps those
//! whose parts don't overlap an earlier one's. Their parts are then taken over into one batch
//! state (SearchState::adopt). Per move: its real change alone (bits), its heat credit in the batch
//! (the batch page's heat bits over the move's bytes, minus the state's heat bits over them), and
//! its heat credit alone (the same in its own page). Per trial: the batch's real change, and that of
//! the moves with a negative batch credit taken over alone (one more compression).

use crate::compress::{self, Mode};
use crate::rng::Rng;
use crate::search::optimizer::par_map;
use crate::search::state::SearchState;
use crate::search::PageCost;
use std::io::Write;

/// The changed bytes of `a` against `b`: (lo, hi in a, hi in b).
fn region(a: &[u8], b: &[u8]) -> Option<(usize, usize, usize)> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if pre == a.len() && pre == b.len() {
        return None;
    }
    let max_suf = a.len().min(b.len()) - pre;
    let suf = a.iter().rev().zip(b.iter().rev()).take(max_suf).take_while(|(x, y)| x == y).count();
    Some((pre, a.len() - suf, b.len() - suf))
}

fn bits_over(bits: &[f32], lo: usize, hi: usize) -> f64 {
    let (lo, hi) = (lo.min(bits.len()), hi.min(bits.len()));
    // an empty range (a pure deletion on this side): the bytes on each side
    let (lo, hi) = if hi > lo { (lo, hi) } else { (lo.saturating_sub(2), (lo + 2).min(bits.len())) };
    bits[lo..hi].iter().map(|&b| b as f64).sum()
}

struct Row {
    k: usize,
    trial: usize,
    real: f64,
    credit_batch: f64,
    credit_alone: f64,
}

pub fn measure(state: &SearchState, cost: &PageCost, threads: usize, path: &str, label: &str) -> Result<(), String> {
    let bits_of = |p: &[u8]| compress::bits_cost(p, &[Mode::Generic]) as f64;
    let page = cost.page(&mut state.clone());
    let base = bits_of(&page);
    let heat = crate::heat::heat(&page, Mode::Generic).bits;
    let trials: Vec<(usize, usize)> = [2usize, 4, 8].iter().flat_map(|&k| (0..300).map(move |t| (k, t))).collect();
    let results = par_map(&trials, threads, |&(k, t)| {
        let mut rand = Rng::new(0x6372_6564 ^ (k as u64) << 32 ^ t as u64);
        // k moves, each on its own copy; parts overlapping an earlier move's are dropped
        let mut moved: Vec<(SearchState, Vec<String>)> = Vec::new();
        for _ in 0..k * 3 {
            if moved.len() == k {
                break;
            }
            let mut s = state.clone();
            s.mutate(&mut rand);
            let parts: Vec<String> = state.differences(&s).iter().map(|p| format!("{p:?}")).collect();
            if parts.is_empty() || moved.iter().any(|(_, q)| q.iter().any(|x| parts.contains(x))) {
                continue;
            }
            moved.push((s, parts));
        }
        let mut batch = state.clone();
        for (s, _) in &moved {
            for p in state.differences(s) {
                batch.adopt(s, &p);
            }
        }
        let bpage = cost.page(&mut batch.clone());
        let bheat = crate::heat::heat(&bpage, Mode::Generic).bits;
        let breal = bits_of(&bpage) - base;
        let mut rows = Vec::new();
        let mut infos = Vec::new();
        for (s, _) in &moved {
            let p = cost.page(&mut s.clone());
            let Some((lo, hi, hi_s)) = region(&page, &p) else { continue };
            let real = bits_of(&p) - base;
            let alone = bits_over(&crate::heat::heat(&p, Mode::Generic).bits, lo, hi_s) - bits_over(&heat, lo, hi);
            infos.push((lo, hi, p.len() as isize - page.len() as isize, real, alone));
        }
        // a move's bytes in the batch page: shifted by the length changes of the moves before it
        let mut kept = state.clone();
        let mut any = false;
        for (i, &(lo, hi, dl, real, alone)) in infos.iter().enumerate() {
            let shift: isize = infos.iter().enumerate().filter(|&(j, o)| j != i && o.1 <= lo).map(|(_, o)| o.2).sum();
            let (blo, bhi) = ((lo as isize + shift).max(0) as usize, (hi as isize + shift + dl).max(0) as usize);
            let credit = bits_over(&bheat, blo, bhi) - bits_over(&heat, lo, hi);
            rows.push(Row { k, trial: t, real, credit_batch: credit, credit_alone: alone });
            if credit < 0.0 {
                let (s, _) = &moved[i];
                for p in state.differences(s) {
                    kept.adopt(s, &p);
                }
                any = true;
            }
        }
        let kreal = if any { bits_of(&cost.page(&mut kept)) - base } else { 0.0 };
        (rows, breal, kreal)
    });
    let new = !std::path::Path::new(path).exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{path}: {e}"))?;
    if new {
        writeln!(f, "label,k,trial,real,credit_batch,credit_alone,batch_real,kept_real").map_err(|e| e.to_string())?;
    }
    for (rows, breal, kreal) in &results {
        for r in rows {
            writeln!(f, "{label},{},{},{},{:.2},{:.2},{},{}", r.k, r.trial, r.real, r.credit_batch, r.credit_alone, breal, kreal).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
