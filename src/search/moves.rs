//! The kinds of moves the search and the polish make, and their keys in manchego.yaml (opt.skip_moves).

use crate::glsl::parse::Result;

/// The kinds of moves the search makes, in the order mutate weighs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveKind {
    Decls,
    ModuleNames,
    LocalNames,
    Fields,
    Statements,
    Choices,
    Operands,
    Commas,
    FieldSet,
    JsNames,
    Alias,
    Page,
    Keys,
    Release,
    /// two of the shaders' one-letter names trade letters everywhere (opt.letter_moves)
    Letters,
    /// a name that takes one of the page's copies further (links::past_a_copy)
    Copies,
    /// the names one copies from the other get another name together (links::a_cluster)
    Clusters,
    /// a local gives way to its value (search::inlines)
    Inlines,
}

impl MoveKind {
    /// The move kind of a group the build found in the script.
    pub fn of_site(k: crate::annotations::SiteKind) -> MoveKind {
        use crate::annotations::SiteKind as S;
        match k {
            S::Statements => MoveKind::Statements,
            S::Decls => MoveKind::Decls,
            S::Operands => MoveKind::Operands,
            S::Commas => MoveKind::Commas,
            S::Choices => MoveKind::Choices,
            S::Keys => MoveKind::Keys,
        }
    }

    pub const COUNT: usize = 18;
    pub const ALL: [MoveKind; MoveKind::COUNT] = [
        MoveKind::Decls,
        MoveKind::ModuleNames,
        MoveKind::LocalNames,
        MoveKind::Fields,
        MoveKind::Statements,
        MoveKind::Choices,
        MoveKind::Operands,
        MoveKind::Commas,
        MoveKind::FieldSet,
        MoveKind::JsNames,
        MoveKind::Alias,
        MoveKind::Page,
        MoveKind::Keys,
        MoveKind::Release,
        MoveKind::Letters,
        MoveKind::Copies,
        MoveKind::Clusters,
        MoveKind::Inlines,
    ];

    /// The name in the move statistics.
    pub fn name(self) -> &'static str {
        [
            "decls", "module names", "local names", "fields", "statements", "choices", "operands", "commas", "field set", "js names",
            "alias key", "page groups", "object keys", "short names", "letters", "copies", "clusters", "inlines",
        ][self as usize]
    }

    /// The manchego.yaml "opt.skip_moves" key.
    pub fn key(self) -> &'static str {
        [
            "decls", "module_names", "local_names", "fields", "statements", "choices", "operands", "commas", "swizzles", "js_names",
            "aliases", "page", "keys", "short_names", "letters", "copies", "clusters", "inlines",
        ][self as usize]
    }

    pub fn from_key(key: &str) -> Result<MoveKind> {
        MoveKind::ALL.into_iter().find(|k| k.key() == key).ok_or_else(|| {
            let keys: Vec<&str> = MoveKind::ALL.iter().map(|k| k.key()).collect();
            format!("opt.skip_moves: '{key}' is none of {}", keys.join(", "))
        })
    }

    /// An "opt.skip_moves" entry: `kind` (every language) or `glsl.kind`, `wgsl.kind`, `js.kind`
    /// (that language only, which must have such moves). The language as written.
    pub fn from_off_key(key: &str) -> Result<(Option<&str>, MoveKind)> {
        let Some((lang, kind)) = key.split_once('.') else { return Ok((None, MoveKind::from_key(key)?)) };
        let k = MoveKind::from_key(kind).map_err(|e| e.replace(&format!("'{kind}'"), &format!("'{key}'")))?;
        let l = match lang {
            "glsl" | "wgsl" => SiteLang::Shader,
            "js" => SiteLang::Js,
            _ => return Err(format!("opt.skip_moves: '{key}': the language is glsl, wgsl or js")),
        };
        if !k.in_lang(l, lang == "wgsl") {
            return Err(format!("opt.skip_moves: '{key}': {lang} has no {} moves", k.key()));
        }
        Ok((Some(lang), k))
    }

    /// Whether the language has moves of this kind (wgsl: the shaders are WGSL).
    pub fn in_lang(self, lang: SiteLang, wgsl: bool) -> bool {
        use MoveKind::*;
        match lang {
            SiteLang::Shader => match self {
                Decls | ModuleNames | LocalNames | Fields | Statements | Choices | Operands | FieldSet | Release | Letters | Copies
                | Clusters | Inlines => true,
                Commas => !wgsl,
                JsNames | Alias | Page | Keys => false,
            },
            SiteLang::Js => {
                matches!(self, Decls | LocalNames | Statements | Choices | Operands | Commas | Keys | JsNames | Release | Copies | Clusters)
            }
        }
    }

    /// The default weight of the kind in mutate.
    pub(super) fn weight(self) -> f64 {
        // operands: 0 (the random search did worse with them); the polish flips them
        // release: none here; its share of the moves is SearchState::release (pick_kind)
        // letters: SearchState::letter_moves (pick_kind)
        [0.15, 0.35, 0.25, 0.05, 0.2, 0.1, 0.0, 0.03, 0.01, 0.25, 0.02, 0.15, 0.1, 0.0, 0.0, 0.0, 0.0, 0.1][self as usize]
    }
}

/// The letter swaps (SearchState::letter_swaps) a polish tries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolishLetters {
    All,
    /// only those with a letter no name uses
    Unused,
    None,
}

/// The polish's wide moves (SearchState::pair_moves): the rankings and orders it swaps pairs
/// of, and its relocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairKind {
    ModuleRank,
    LocalGroups,
    Fields,
    /// a statement run (Analysis::stmt_runs)
    Stmt(usize),
    /// two members of an annotated group of statements, or of terms (Analysis::forced, terms)
    Forced(usize),
    Terms(usize),
    /// relocations in these two: the member at place i moves to place j
    ForcedMove(usize),
    TermsMove(usize),
    Decls,
    Js,
    /// relocations (the polish undoes them by restoring the state): a decl moves from place i
    /// to place j, the ones between shift
    DeclMove,
    /// the k-th member of local group g (i = g * 64 + k) joins group j, or a group of its own
    /// right after g (j = usize::MAX)
    LocalMove,
    /// script variable i takes name j (an index into js::js_short_names()) where its scopes allow
    JsRename,
    /// the shaders' hole i gets the short name j by a chain (given.rs), in place of the rankings' moves
    Give(MoveKind),
}

impl PairKind {
    /// The kind of the random moves it is closest to.
    pub fn move_kind(self) -> MoveKind {
        match self {
            PairKind::ModuleRank => MoveKind::ModuleNames,
            PairKind::LocalGroups | PairKind::LocalMove => MoveKind::LocalNames,
            PairKind::Fields => MoveKind::Fields,
            PairKind::Stmt(_) | PairKind::Forced(_) | PairKind::Terms(_) | PairKind::ForcedMove(_) | PairKind::TermsMove(_) => {
                MoveKind::Statements
            }
            PairKind::Decls | PairKind::DeclMove => MoveKind::Decls,
            PairKind::Js | PairKind::JsRename => MoveKind::JsNames,
            PairKind::Give(kind) => kind,
        }
    }
}

/// Where a move kind's sites are: the shaders (GLSL or WGSL, one tree) or the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteLang {
    Shader,
    Js,
}
