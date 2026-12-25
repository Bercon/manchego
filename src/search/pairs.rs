//! The polish's wide moves: every pair swap and relocation of the names and orders.

use crate::glsl::ast::Node;
use crate::search::edits::{move_term, order_members, relocate, swap_terms};
use crate::search::moves::{MoveKind, PairKind};
use crate::search::state::SearchState;
use std::sync::Arc;

impl SearchState {
    /// The polish's wide moves (polish::polish): every pair swap of the rankings and orders the
    /// random search swaps two places of at random, of the kinds on; and the relocations: every
    /// decl moved to another place, every script variable given another name, and (with group
    /// moves) every local moved to another group or to a group of its own. Some become invalid
    /// as other moves are made: swap_pair checks.
    pub(crate) fn pair_moves(&self) -> Vec<(PairKind, usize, usize)> {
        let pairs = |n: usize, lo: usize| -> Vec<(usize, usize)> { (lo..n).flat_map(|i| (i + 1..n).map(move |j| (i, j))).collect() };
        let mut out = Vec::new();
        if self.given {
            let kinds = [MoveKind::ModuleNames, MoveKind::LocalNames, MoveKind::Fields].into_iter().filter(|&k| self.shader_on(k));
            out.extend(kinds.flat_map(|k| self.given_moves(k).into_iter().map(move |(hole, n)| (PairKind::Give(k), hole, n as usize))));
        }
        let ranked = self.rename && !self.given;
        if ranked && self.shader_on(MoveKind::ModuleNames) {
            out.extend(pairs(self.module_rank.len(), 0).into_iter().map(|(i, j)| (PairKind::ModuleRank, i, j)));
        }
        if ranked && self.shader_on(MoveKind::LocalNames) {
            let g = &self.local_groups;
            for (i, j) in pairs(g.len(), 0) {
                if g[i].iter().any(|a| g[j].iter().any(|b| a.0 == b.0)) {
                    out.push((PairKind::LocalGroups, i, j));
                }
            }
        }
        if ranked && self.shader_on(MoveKind::Fields) && self.a.field_groups.len() > 1 {
            out.extend(pairs(self.fields.len(), 0).into_iter().map(|(i, j)| (PairKind::Fields, i, j)));
        }
        if self.shader_on(MoveKind::Statements) {
            for (k, &(_, lo, hi)) in self.a.stmt_runs.iter().enumerate() {
                out.extend(pairs(hi, lo).into_iter().map(|(i, j)| (PairKind::Stmt(k), i, j)));
            }
            // (a move to the next place is a swap)
            let moves = |n: usize| (0..n).flat_map(move |i| (0..n).filter(move |&j| i.abs_diff(j) > 1).map(move |j| (i, j)));
            let mut group = |swap: PairKind, relocate: PairKind, n: usize| {
                out.extend(pairs(n, 0).into_iter().map(|(i, j)| (swap, i, j)));
                out.extend(moves(n).map(|(i, j)| (relocate, i, j)));
            };
            for (k, (_, members)) in self.a.forced.iter().enumerate() {
                group(PairKind::Forced(k), PairKind::ForcedMove(k), members.len());
            }
            for (k, g) in self.a.terms.iter().enumerate() {
                group(PairKind::Terms(k), PairKind::TermsMove(k), g.len());
            }
        }
        if self.shader_on(MoveKind::Decls) {
            let n = self.module.decls.len();
            out.extend(pairs(n, 0).into_iter().map(|(i, j)| (PairKind::Decls, i, j)));
        }
        if self.js_on(MoveKind::JsNames) && self.script.is_some() {
            out.extend(pairs(self.js_names.len(), 0).into_iter().map(|(i, j)| (PairKind::Js, i, j)));
        }
        // the relocations
        if self.shader_on(MoveKind::Decls) {
            let n = self.module.decls.len();
            for i in 0..n {
                for j in 0..n {
                    if i.abs_diff(j) > 1 {
                        out.push((PairKind::DeclMove, i, j));
                    }
                }
            }
        }
        if self.js_local_moves() {
            let all = crate::js::js_short_names();
            let top = (self.js_names.iter().max().unwrap() + 8).min(all.len());
            for (v, &cur) in self.js_names.iter().enumerate() {
                out.extend((0..top).filter(|&t| t != cur).map(|t| (PairKind::JsRename, v, t)));
            }
        }
        if ranked && self.shader_on(MoveKind::LocalNames) && self.group_moves > 0.0 {
            let g = &self.local_groups;
            for (from, group) in g.iter().enumerate() {
                for (k, &(f, _)) in group.iter().enumerate().take(64) {
                    if group.len() > 1 {
                        out.push((PairKind::LocalMove, from * 64 + k, usize::MAX));
                    }
                    for (to, other) in g.iter().enumerate() {
                        if to != from && !other.iter().any(|m| m.0 == f) {
                            out.push((PairKind::LocalMove, from * 64 + k, to));
                        }
                    }
                }
            }
        }
        out
    }

    /// Make a wide move (pair_moves); false (and nothing changed) when it isn't valid now. The
    /// swaps are their own inverses, the relocations aren't.
    pub(crate) fn swap_pair(&mut self, kind: PairKind, i: usize, j: usize) -> bool {
        match kind {
            PairKind::ModuleRank => self.module_rank.swap(i, j),
            PairKind::LocalGroups => {
                // (a move of a group's last local took the group with it)
                if i.max(j) >= self.local_groups.len() {
                    return false;
                }
                Arc::make_mut(&mut self.local_groups).swap(i, j);
            }
            PairKind::Fields => self.fields.swap(i, j),
            PairKind::Give(_) => return self.give(i, j as u32),
            PairKind::Stmt(k) => {
                let block = self.a.stmt_runs[k].0;
                let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                stmts.swap(i, j);
            }
            PairKind::Forced(k) | PairKind::ForcedMove(k) => {
                let a = self.a.clone();
                let (block, members) = &a.forced[k];
                order_members(&mut self.module, *block, members, |segs| {
                    if matches!(kind, PairKind::Forced(_)) { segs.swap(i, j) } else { relocate(segs, i, j) }
                });
            }
            PairKind::Terms(k) => swap_terms(&mut self.module, self.a.terms[k][i], self.a.terms[k][j]),
            PairKind::TermsMove(k) => move_term(&mut self.module, &self.a.terms[k], i, j),
            PairKind::Decls => {
                let decls = &self.module.decls;
                if matches!(self.module.node(decls[i]), Node::Precision { .. })
                    || matches!(self.module.node(decls[j]), Node::Precision { .. })
                    || self.module.section(decls[i]) != self.module.section(decls[j])
                {
                    return false;
                }
                self.module.decls.swap(i, j);
                if !self.order_ok(i, j + 1) {
                    self.module.decls.swap(i, j);
                    return false;
                }
            }
            PairKind::Js => return self.trade_js(i, j),
            PairKind::JsRename => return self.rename_js(i, j),
            PairKind::DeclMove => {
                let d = self.module.decls.remove(i);
                self.module.decls.insert(j, d);
                if !self.order_ok(i.min(j), i.max(j) + 1) {
                    let d = self.module.decls.remove(j);
                    self.module.decls.insert(i, d);
                    return false;
                }
            }
            PairKind::LocalMove => {
                let (from, k) = (i / 64, i % 64);
                let groups = Arc::make_mut(&mut self.local_groups);
                if from >= groups.len() || k >= groups[from].len() {
                    return false;
                }
                let member = groups[from][k];
                if j == usize::MAX {
                    if groups[from].len() < 2 {
                        return false;
                    }
                    groups[from].remove(k);
                    groups.insert(from + 1, vec![member]);
                } else {
                    if j >= groups.len() || groups[j].iter().any(|m| m.0 == member.0) {
                        return false;
                    }
                    groups[j].push(member);
                    groups[from].remove(k);
                    if groups[from].is_empty() {
                        groups.remove(from);
                    }
                }
            }
        }
        true
    }
}
