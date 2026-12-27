//! The random moves: one kind drawn by its weight and made (SearchState::mutate), or whole groups of
//! the state set at random (SearchState::randomize).

use crate::annotations::GroupKind;
use crate::glsl::ast::{Id, Node};
use crate::glsl::effects::walk;
use crate::glsl::program::names_for;
use crate::rng::Rng;
use crate::search::edits::{flip_operands, move_term, order_members, relocate, swap, swap_choice, swap_members, swap_terms, toggle_comma};
use crate::search::moves::MoveKind;
use crate::search::names::single_names;
use crate::search::state::{SearchState, SoftName};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

impl SearchState {
    /// The linked groups for `randomize`: one per top-level declaration (sorted by id, so the
    /// numbering doesn't follow the declaration order), then one per page group. The parts
    /// inside one function (its statement runs, choices, term groups, operands, commas) go
    /// together.
    pub fn linked_groups(&self) -> usize {
        self.module.decls.len() + self.page_groups.len()
    }

    /// Sets every part of the chosen linked groups (`chosen[k]`, see `linked_groups`) to a
    /// random value of its own: statement runs and reorder groups shuffled, a random option of
    /// each choice, operands and commas flipped at random. Only the enabled move kinds; the
    /// names and the declaration order stay. The parts changed.
    pub fn randomize(&mut self, rand: &mut Rng, chosen: &[bool]) -> usize {
        let a = self.a.clone();
        let mut decls = self.module.decls.clone();
        decls.sort();
        let mut group: HashMap<Id, usize> = HashMap::new();
        for (k, &d) in decls.iter().enumerate() {
            for n in walk(&self.module, d) {
                group.insert(n, k);
            }
        }
        let pick = |n: Id| group.get(&n).is_some_and(|&k| chosen.get(k).copied().unwrap_or(false));
        let mut changed = 0;
        if self.shader_on(MoveKind::Statements) {
            for &(block, lo, hi) in &a.stmt_runs {
                if pick(block) {
                    let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                    for i in (lo + 1..hi).rev() {
                        stmts.swap(i, lo + rand.below(i - lo + 1));
                    }
                    changed += 1;
                }
            }
            for (block, members) in &a.forced {
                if pick(*block) && members.len() > 1 {
                    for _ in 0..2 * members.len() {
                        let (i, j) = rand.pair(0, members.len());
                        swap_members(&mut self.module, *block, members, i, j);
                    }
                    changed += 1;
                }
            }
            for g in &a.terms {
                if pick(g[0]) && g.len() > 1 {
                    for _ in 0..2 * g.len() {
                        let (i, j) = rand.pair(0, g.len());
                        swap_terms(&mut self.module, g[i], g[j]);
                    }
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Choices) {
            for &c in &a.choices {
                if pick(c) {
                    let n = match self.module.node(c) {
                        Node::Choice { options, .. } => options.len(),
                        _ => unreachable!(),
                    };
                    swap_choice(&mut self.module, c, rand.below(n));
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Operands) {
            for &e in &a.operands {
                if pick(e) && rand.below(2) == 1 {
                    flip_operands(&mut self.module, e);
                    changed += 1;
                }
            }
        }
        if self.shader_on(MoveKind::Commas) {
            for &b in &a.comma_blocks {
                if pick(b) && rand.below(2) == 1 {
                    toggle_comma(&mut self.module, b);
                    changed += 1;
                }
            }
        }
        let groups = self.page_groups.clone();
        for (g, pg) in groups.iter().enumerate() {
            if !self.group_on(g) || !chosen.get(decls.len() + g).copied().unwrap_or(false) {
                continue;
            }
            let n = pg.members;
            match pg.kind {
                GroupKind::Alternative => self.swap_page(g, 0, rand.below(n)),
                GroupKind::Reorder => {
                    for i in (1..n).rev() {
                        self.swap_page(g, i, rand.below(i + 1));
                    }
                }
            }
            changed += 1;
        }
        changed
    }

    /// Another start for the walks, the k-th: shuffled ranks (with `clones` of other clone groups),
    /// declarations and statements in another order, other choices and the k-th set of swizzle letters,
    /// which the walks seldom change, as the names around fit the set. Only what the enabled move kinds
    /// may change.
    pub fn start_over(&mut self, rand: &mut Rng, k: usize, clones: bool) {
        fn shuffle<T>(v: &mut [T], rand: &mut Rng) {
            for i in (1..v.len()).rev() {
                v.swap(i, rand.below(i + 1));
            }
        }
        if clones {
            self.local_groups = Arc::new(crate::search::clones::clone_groups(self, Some(rand)));
        }
        if self.shader_on(MoveKind::ModuleNames) {
            shuffle(&mut self.module_rank, rand);
        }
        if self.shader_on(MoveKind::LocalNames) {
            shuffle(&mut Arc::make_mut(&mut self.local_groups)[..], rand);
        }
        if self.shader_on(MoveKind::Fields) {
            shuffle(&mut self.fields, rand);
        }
        if self.js_on(MoveKind::JsNames) && self.js_names.len() > 1 {
            (0..4 * self.js_names.len()).for_each(|_| self.swap_js_names(rand));
        }
        if self.shader_on(MoveKind::Decls) {
            (0..4 * self.module.decls.len()).for_each(|_| self.swap_decls(rand));
        }
        if self.shader_on(MoveKind::FieldSet) && !self.a.swizzles.is_empty() {
            self.field_set = k % self.a.field_sets;
            self.apply_field_set();
        }
        self.randomize(rand, &vec![true; self.linked_groups()]);
    }

    /// Swap members i and j of page group g (an alternative: i = 0 picks member j).
    pub fn swap_page(&mut self, g: usize, i: usize, j: usize) {
        Arc::make_mut(&mut self.page_choices)[g].swap(i, j);
    }

    /// Whether page group g is one of the script's joins that may change, `a(),b()` or `a();b()`.
    fn is_join(&self, g: usize) -> bool {
        self.page_groups[g].site == MoveKind::Commas && self.group_on(g)
    }

    /// The ways to write all of them (join_all) that change more than one.
    pub fn join_moves(&self) -> Vec<usize> {
        let others = |k: usize| (0..self.page_groups.len()).filter(|&g| self.is_join(g) && self.page_choices[g][0] != k).count();
        (0..2).filter(|&k| others(k) > 1).collect()
    }

    /// Writes all the script's joins the k-th way: as in the script the build found them in, or the other.
    pub fn join_all(&mut self, k: usize) {
        for g in 0..self.page_groups.len() {
            if self.is_join(g)
                && let Some(at) = self.page_choices[g].iter().position(|&c| c == k)
            {
                self.swap_page(g, 0, at);
            }
        }
    }

    /// A random change to page group g: another member first (an alternative), or two members
    /// trading places or one moved to another's place (swap).
    fn move_group(&mut self, g: usize, rand: &mut Rng) {
        let pg = self.page_groups[g];
        let n = pg.members;
        if n < 2 {
            return;
        }
        match pg.kind {
            GroupKind::Alternative => self.swap_page(g, 0, rand.range(1, n)),
            GroupKind::Reorder => swap(&mut Arc::make_mut(&mut self.page_choices)[g], rand, 0, None),
        }
    }

    /// The page groups whose moves are of this kind and may change.
    fn groups_of(&self, kind: MoveKind) -> Vec<usize> {
        (0..self.page_groups.len()).filter(|&g| self.page_groups[g].site == kind && self.group_on(g)).collect()
    }

    /// How many places in the shaders moves of this kind may change (0 with the kind off there).
    fn shader_sites(&self, kind: MoveKind) -> usize {
        if !self.shader_on(kind) {
            return 0;
        }
        let a = &self.a;
        match kind {
            MoveKind::Decls | MoveKind::ModuleNames | MoveKind::LocalNames => 1,
            MoveKind::Fields => usize::from(a.field_groups.len() > 1),
            MoveKind::Statements => a.stmt_runs.len() + a.forced.len() + a.terms.len(),
            MoveKind::Choices => a.choices.len() + usize::from(a.has_conds),
            MoveKind::Operands => a.operands.len(),
            MoveKind::Commas => a.comma_blocks.len(),
            MoveKind::FieldSet => usize::from(!a.swizzles.is_empty()),
            MoveKind::Inlines => a.links.len(),
            _ => 0,
        }
    }

    /// Whether the state has anything for moves of this kind to change.
    pub(super) fn has_moves(&self, kind: MoveKind) -> bool {
        match kind {
            MoveKind::JsNames => self.js_on(kind) && self.js_names.len() > 1,
            MoveKind::LocalNames => self.shader_sites(kind) > 0 || self.js_local_moves(),
            MoveKind::Alias => self.alias_choices > 1,
            MoveKind::Release => self.release > 0.0 && !self.soft.is_empty(),
            MoveKind::Letters => self.letter_moves > 0.0 && self.rename && self.shader_on(kind),
            _ => self.shader_sites(kind) > 0 || !self.groups_of(kind).is_empty(),
        }
    }

    /// A random move, each kind by its weight; the kind made.
    pub fn mutate(&mut self, rand: &mut Rng) -> MoveKind {
        if self.polish_moves != (0.0, 0.0) {
            let x = rand.f64();
            if x < self.polish_moves.0 {
                let ms = crate::search::polish::moves(self);
                if !ms.is_empty() {
                    let mv = &ms[rand.below(ms.len())];
                    crate::search::polish::apply(self, mv);
                    return mv.kind();
                }
            } else if x < self.polish_moves.0 + self.polish_moves.1 {
                let ms = self.pair_moves();
                // some aren't valid now
                for _ in 0..8.min(ms.len()) {
                    let (kind, i, j) = ms[rand.below(ms.len())];
                    if self.swap_pair(kind, i, j) {
                        return kind.move_kind();
                    }
                }
            }
        }
        match self.pick_kind(rand) {
            Some(k) => {
                self.apply_move(k, rand);
                k
            }
            None => MoveKind::Decls,
        }
    }

    /// The kind of the next random move (mutate's draw), None when no kind has moves.
    pub fn pick_kind(&self, rand: &mut Rng) -> Option<MoveKind> {
        let mut options: Vec<(f64, MoveKind)> = MoveKind::ALL
            .into_iter()
            // (Copies and Clusters: the coded cost's own, CostFn::propose)
            .filter(|&k| !matches!(k, MoveKind::Release | MoveKind::Copies | MoveKind::Clusters))
            .map(|k| (if k == MoveKind::Letters { self.letter_moves } else { k.weight() }, k))
            .filter(|&(w, k)| self.enabled(k) && self.has_moves(k) && !(k == MoveKind::Operands && w == 0.0))
            .collect();
        if self.enabled(MoveKind::Release) && self.has_moves(MoveKind::Release) && self.release < 1.0 {
            // its share of all the moves
            let others: f64 = options.iter().map(|o| o.0).sum();
            options.push((others * self.release / (1.0 - self.release), MoveKind::Release));
        }
        if options.is_empty() {
            return None;
        }
        let mut x = rand.f64() * options.iter().map(|o| o.0).sum::<f64>();
        let mut pick = options.last().unwrap().1;
        for &(wt, k) in &options {
            x -= wt;
            if x <= 0.0 {
                pick = k;
                break;
            }
        }
        Some(pick)
    }

    /// A random move of this kind.
    pub fn apply_move(&mut self, pick: MoveKind, rand: &mut Rng) {
        // a place in the shaders or a group of the script (its own kind), each place as likely
        if !matches!(pick, MoveKind::JsNames | MoveKind::Alias | MoveKind::Release | MoveKind::Letters) {
            let groups = self.groups_of(pick);
            if !groups.is_empty() {
                let n = self.shader_sites(pick);
                let k = rand.below(n + groups.len());
                if k >= n {
                    self.move_group(groups[k - n], rand);
                    return;
                }
            }
        }
        let a = self.a.clone();
        match pick {
            MoveKind::ModuleNames | MoveKind::Fields if self.given => self.give_one(pick, rand),
            MoveKind::Decls => self.swap_decls(rand),
            MoveKind::ModuleNames => swap(&mut self.module_rank, rand, 0, None),
            MoveKind::LocalNames => {
                // the shaders' groups or the script's variables, each language as likely
                let shader = self.shader_sites(pick) > 0;
                if self.js_local_moves() && (!shader || rand.below(2) == 0) {
                    self.js_local_move(rand);
                } else if self.given {
                    self.give_one(pick, rand);
                } else {
                    self.move_locals(rand);
                }
            }
            MoveKind::Fields => swap(&mut self.fields, rand, 0, None),
            MoveKind::Statements => {
                let k = rand.below(a.stmt_runs.len() + a.forced.len() + a.terms.len());
                if k >= a.stmt_runs.len() + a.forced.len() {
                    let g = &a.terms[k - a.stmt_runs.len() - a.forced.len()];
                    let (i, j) = rand.pair(0, g.len());
                    if rand.below(2) == 0 { move_term(&mut self.module, g, i, j) } else { swap_terms(&mut self.module, g[i], g[j]) }
                } else if k < a.stmt_runs.len() {
                    let (block, lo, hi) = a.stmt_runs[k];
                    let Node::Block { stmts, .. } = self.module.node_mut(block) else { unreachable!() };
                    swap(stmts, rand, lo, Some(hi));
                } else {
                    let (block, members) = &a.forced[k - a.stmt_runs.len()];
                    order_members(&mut self.module, *block, members, |segs| swap(segs, rand, 0, None));
                }
            }
            MoveKind::Choices if a.has_conds && rand.below(a.choices.len() + 1) == 0 => self.module.cond_parens = !self.module.cond_parens,
            MoveKind::Choices => {
                // (one in a value that isn't printed changes nothing)
                let mut c = a.choices[rand.below(a.choices.len())];
                for _ in 0..8 {
                    if !self.asleep(c) {
                        break;
                    }
                    c = a.choices[rand.below(a.choices.len())];
                }
                let n = match self.module.node(c) {
                    Node::Choice { options, .. } => options.len(),
                    _ => unreachable!(),
                };
                let k = rand.range(1, n);
                swap_choice(&mut self.module, c, k);
            }
            MoveKind::Operands => flip_operands(&mut self.module, a.operands[rand.below(a.operands.len())]),
            MoveKind::Commas => toggle_comma(&mut self.module, a.comma_blocks[rand.below(a.comma_blocks.len())]),
            MoveKind::FieldSet => {
                let n = a.field_sets;
                self.field_set = (self.field_set + rand.range(1, n)) % n;
                self.apply_field_set();
            }
            MoveKind::JsNames => self.swap_js_names(rand),
            MoveKind::Alias => self.alias = (self.alias + rand.range(1, self.alias_choices)) % self.alias_choices,
            MoveKind::Page | MoveKind::Keys | MoveKind::Copies | MoveKind::Clusters => {}
            MoveKind::Inlines => {
                // (two draws in three are for all the uses at once)
                let k = rand.below(a.links.len());
                if rand.below(3) > 0 {
                    self.toggle_link(k);
                } else {
                    self.toggle_use(k, rand.below(a.links[k].uses.len()));
                }
            }
            MoveKind::Release => self.toggle_release(rand),
            MoveKind::Letters => {
                let moves = self.letter_swaps();
                if !moves.is_empty() {
                    let (p, q) = moves[rand.below(moves.len())];
                    self.swap_letters(p, q);
                }
            }
        }
    }

    /// A move of the local names: two groups trade ranks, or a local leaves its group for a new
    /// one or joins a group that has no local of its function.
    fn move_locals(&mut self, rand: &mut Rng) {
        if self.local_groups.len() < 2 {
            return;
        }
        let groups = Arc::make_mut(&mut self.local_groups);
        // (0.5 draws as before local_group_moves existed, so seeds give the same searches)
        let kind = if self.group_moves <= 0.0 {
            0
        } else if self.group_moves == 0.5 {
            rand.below(4)
        } else if rand.f64() < self.group_moves {
            2 + rand.below(2)
        } else {
            0
        };
        match kind {
            // two groups with a function in common: a swap of names somewhere
            0 | 1 => {
                let i = rand.below(groups.len());
                let funcs: Vec<usize> = groups[i].iter().map(|m| m.0).collect();
                let near: Vec<usize> = (0..groups.len()).filter(|&j| j != i && groups[j].iter().any(|m| funcs.contains(&m.0))).collect();
                if near.is_empty() {
                    return;
                }
                groups.swap(i, near[rand.below(near.len())]);
            }
            2 => {
                let from = rand.below(groups.len());
                if groups[from].len() < 2 {
                    return;
                }
                let k = rand.below(groups[from].len());
                let member = groups[from].remove(k);
                let at = rand.below(groups.len() + 1);
                groups.insert(at, vec![member]);
            }
            _ => {
                let from = rand.below(groups.len());
                let k = rand.below(groups[from].len());
                let (f, sym) = groups[from][k];
                let to = rand.below(groups.len());
                if to == from || groups[to].iter().any(|&(g, _)| g == f) {
                    return;
                }
                groups[to].push((f, sym));
                groups[from].remove(k);
                if groups[from].is_empty() {
                    groups.remove(from);
                }
            }
        }
    }

    /// The letter moves (opt.letter_moves) of this state: (p, q), the p-th and q-th one-letter names
    /// (single_names) trading letters in every scope, p one the shaders print now; with q unused that
    /// renames every name with p's letter (Pakettic's rename). The letters a fixed name keeps
    /// (source.names, keep_short_names) stay out.
    pub(crate) fn letter_swaps(&self) -> Vec<(usize, usize)> {
        self.letter_swaps_with(false)
    }

    /// `letter_swaps`; `unused`: only those with q a letter no name uses.
    pub(crate) fn letter_swaps_with(&self, unused: bool) -> Vec<(usize, usize)> {
        let names = names_for(&self.module);
        let singles = single_names(names);
        let a = &self.a;
        let mut fixed: HashSet<&str> = self.pinned.values().map(|s| s.as_str()).collect();
        if self.keep_short {
            fixed.extend(
                a.module_syms
                    .iter()
                    .chain(&a.locals)
                    .map(|s| s.name.as_str())
                    .filter(|n| n.len() == 1 && !self.released_names.contains(*n)),
            );
        }
        let mut used = vec![false; singles.len()];
        for hole in 0..a.holes.entry {
            let name = self.name_in(hole);
            if name.len() == 1
                && let Some(k) = singles.iter().position(|&x| names[x] == name)
            {
                used[k] = true;
            }
        }
        let free = |k: usize| !fixed.contains(names[singles[k]].as_str());
        let mut out = Vec::new();
        for p in (0..singles.len()).filter(|&p| used[p] && free(p)) {
            out.extend((0..singles.len()).filter(|&q| q != p && free(q) && !(used[q] && (unused || q < p))).map(|q| (p, q)));
        }
        out
    }

    /// The p-th and q-th one-letter names trade letters (letter_swaps).
    pub(crate) fn swap_letters(&mut self, p: usize, q: usize) {
        if self.given {
            return self.trade_letters(p, q);
        }
        if self.letters.is_empty() {
            self.letters = (0..single_names(names_for(&self.module)).len() as u8).collect();
        }
        let (Some(u), Some(v)) = (self.letters.iter().position(|&l| l as usize == p), self.letters.iter().position(|&l| l as usize == q))
        else {
            return;
        };
        self.letters.swap(u, v);
    }

    /// A release move: a kept name joins the search, or a released one gets its letter back
    /// (a script variable only where its letter is free in its scopes).
    pub(crate) fn toggle_release(&mut self, rand: &mut Rng) {
        if self.soft.is_empty() {
            return;
        }
        match self.soft[rand.below(self.soft.len())].clone() {
            SoftName::Shader(name) => {
                let set = Arc::make_mut(&mut self.released_names);
                let released = !set.remove(&name);
                if released {
                    set.insert(name.clone());
                } else if self.given {
                    self.give_back(&name);
                }
            }
            SoftName::Js(v) => {
                let Some(script) = self.script.clone() else { return };
                if !self.released_js[v] {
                    Arc::make_mut(&mut self.released_js)[v] = true;
                    return;
                }
                let Some(o) = crate::js::js_short_names().iter().position(|x| *x == script.names[v]) else { return };
                let mut got = self.js_names.clone();
                got[v] = usize::MAX;
                if self.js_names[v] == o || script.free(&got, v, o) {
                    self.js_names[v] = o;
                    Arc::make_mut(&mut self.released_js)[v] = false;
                }
            }
        }
    }

    /// Whether the script's variables have local name moves (js_local_move).
    pub(super) fn js_local_moves(&self) -> bool {
        self.js_on(MoveKind::LocalNames) && self.script.is_some() && self.js_names.len() > 1
    }

    /// The script's counterpart of the shaders' local group moves: a variable takes the letter of
    /// another variable (they print alike: one group), of a clone partner (clones::js_partners),
    /// or of a shader name (the same letter in both languages), or a letter no variable has (it
    /// leaves its group); always where its scopes allow it.
    pub(super) fn js_local_move(&mut self, rand: &mut Rng) {
        let Some(script) = self.script.clone() else { return };
        let all = crate::js::js_short_names();
        let n = self.js_names.len();
        let v = rand.below(n);
        if self.js_fixed(v) {
            return;
        }
        let to = match rand.below(4) {
            0 => {
                let used: HashSet<usize> = self.js_names.iter().copied().collect();
                let Some(t) = (0..all.len()).find(|&t| !used.contains(&t) && !script.reserved.contains(&all[t])) else { return };
                t
            }
            1 => self.js_names[rand.below(n)],
            2 => match self.js_partners.get(v).filter(|p| !p.is_empty()) {
                Some(p) => self.js_names[p[rand.below(p.len())]],
                None => self.js_names[rand.below(n)],
            },
            _ => {
                // a shader name as the last page costed printed it
                let syms = &self.a.module_syms;
                if syms.is_empty() {
                    return;
                }
                let name = self.name_in(rand.below(syms.len()));
                let Some(t) = all.iter().position(|x| x == name) else { return };
                t
            }
        };
        self.rename_js(v, to);
    }

    /// Script variable v takes the name `to` where its scopes allow it (a chain of names with
    /// `given`); false, and nothing changed, where it can't or has it.
    pub(super) fn rename_js(&mut self, v: usize, to: usize) -> bool {
        if self.given {
            return self.give_js(v, to);
        }
        let Some(script) = self.script.clone() else { return false };
        if self.js_fixed(v) || self.js_names[v] == to || script.reserved.contains(&crate::js::js_short_names()[to]) {
            return false;
        }
        let mut got = self.js_names.clone();
        got[v] = usize::MAX;
        if !script.free(&got, v, to) {
            return false;
        }
        self.js_names[v] = to;
        true
    }

    /// A move of the script's names: two names trade places everywhere (always safe), or two
    /// variables trade names where their scopes allow it.
    pub(super) fn swap_js_names(&mut self, rand: &mut Rng) {
        let Some(script) = self.script.clone() else { return };
        let all = crate::js::js_short_names();
        if rand.below(2) == 0 {
            // a used name and any name up to a few past the used ones
            let used = &self.js_names;
            let a = used[rand.below(used.len())];
            let top = used.iter().max().unwrap() + 8;
            let b = rand.below(top.min(all.len()));
            if a == b || script.reserved.contains(&all[b]) {
                return;
            }
            // a fixed variable keeps its name
            if (0..self.js_names.len()).any(|v| self.js_fixed(v) && (self.js_names[v] == a || self.js_names[v] == b)) {
                return;
            }
            for n in &mut self.js_names {
                if *n == a {
                    *n = b;
                } else if *n == b {
                    *n = a;
                }
            }
        } else {
            let (s, t) = rand.pair(0, self.js_names.len());
            if self.js_fixed(s) || self.js_fixed(t) {
                return;
            }
            if self.given && rand.below(2) == 0 {
                self.give_js(s, self.js_names[t]);
                return;
            }
            self.trade_js(s, t);
        }
    }

    /// Two script variables trade names where their scopes allow it; false, and nothing changed,
    /// where they can't or have one name.
    pub(super) fn trade_js(&mut self, s: usize, t: usize) -> bool {
        let Some(script) = self.script.clone() else { return false };
        let (ns, nt) = (self.js_names[s], self.js_names[t]);
        if self.js_fixed(s) || self.js_fixed(t) || ns == nt {
            return false;
        }
        let mut got = self.js_names.clone();
        got[s] = usize::MAX;
        got[t] = usize::MAX;
        if !(script.free(&got, s, nt) && script.free(&got, t, ns)) {
            return false;
        }
        self.js_names.swap(s, t);
        true
    }

    fn swap_decls(&mut self, rand: &mut Rng) {
        let movable: Vec<usize> =
            (0..self.module.decls.len()).filter(|&k| !matches!(self.module.node(self.module.decls[k]), Node::Precision { .. })).collect();
        if movable.len() < 2 {
            return;
        }
        for _ in 0..20 {
            let (x, y) = rand.pair(0, movable.len());
            let (i, j) = (movable[x.min(y)], movable[x.max(y)]);
            let decls = &self.module.decls;
            if self.module.section(decls[i]) != self.module.section(decls[j]) {
                continue;
            }
            // a swap, or half the time a relocation either way
            let (from, to) = match rand.below(4) {
                0 => (i, j),
                1 => (j, i),
                _ => (usize::MAX, 0),
            };
            if from == usize::MAX {
                self.module.decls.swap(i, j);
            } else {
                relocate(&mut self.module.decls, from, to);
            }
            if self.order_ok(i, j + 1) {
                return;
            }
            if from == usize::MAX {
                self.module.decls.swap(i, j);
            } else {
                relocate(&mut self.module.decls, to, from);
            }
        }
    }
}
