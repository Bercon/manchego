//! The project file (manchego.yaml): where an intro's sources are, how its shader parts are put
//! together, the tokens to fill in and where the output goes. Everything intro-specific is here;
//! the rest of the packer only sees the page sources and the shader parts.
//!
//! manchego.template.yaml lists every key with its default and what it does (a test checks it
//! against [`Config`]). The file is strict: an unknown key, a key twice, a setting the build would
//! not use, a constant nothing uses or a token the sources don't have is an error.

use crate::api::Api;
use crate::glsl::minify::PASSES;
use crate::glsl::parse::Result;
use crate::page::{shader_define, js_number, resolve_blocks, AliasConfig, AliasLetters, AliasMode, PageSources};
use crate::search::state::MoveKind;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value as Yaml;
use std::path::{Path, PathBuf};

const CR: char = 13 as char;
/// A text file with universal newlines (CRLF and CR become LF).
pub fn read_text(path: &Path) -> Result<String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !text.contains(CR) { return Ok(text); }
    let lf = (10u8 as char).to_string();
    let crlf: String = [CR, 10u8 as char].iter().collect();
    Ok(text.replace(&crlf, &lf).replace(CR, &lf))
}

/// A float as the shortest text that reads back to it, in exponent form below 1e-4 and from 1e16
/// (`1.0`, `0.5`, `1e-05`, `1e+16`).
pub fn float_repr(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let sci = format!("{v:e}"); // d.ddde[-]x, shortest digits
    let (mant, exp) = sci.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let m = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        return format!("{sign}{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let n = digits.len() as i32;
    let body = if exp < 0 {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    } else if exp + 1 >= n {
        format!("{digits}{}.0", "0".repeat((exp + 1 - n) as usize))
    } else {
        format!("{}.{}", &digits[..(exp + 1) as usize], &digits[(exp + 1) as usize..])
    };
    format!("{sign}{body}")
}

/// Shortest spelling of a GLSL number literal with the same type (2.0 -> 2., 0.5 -> .5).
pub fn short_number(text: &str) -> String {
    if !text.contains('.') || text.to_lowercase().contains('e') {
        return text.to_string();
    }
    let (whole, frac) = text.split_once('.').unwrap();
    let (whole, frac) = (whole.trim_start_matches('0'), frac.trim_end_matches('0'));
    let w = if !whole.is_empty() { whole } else if !frac.is_empty() { "" } else { "0" };
    format!("{w}.{frac}")
}

pub fn glsl_float(v: f64) -> String {
    let s = float_repr(v.abs());
    let s = if s.contains('e') { s } else { short_number(&s) };
    if v < 0.0 { format!("(-{s})") } else { s }
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

// ---------------------------------------------------------------- expressions

/// A number from a token expression: numbers, constants, + - * / and parentheses.
pub fn eval(expr: &str, constants: &[(String, f64)]) -> Result<f64> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
        c: &'a [(String, f64)],
        text: &'a str,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn err(&self) -> String {
            format!("bad expression '{}' at {}", self.text, self.i)
        }
        fn sum(&mut self) -> Result<f64> {
            let mut v = self.product()?;
            loop {
                self.ws();
                match self.s.get(self.i) {
                    Some(b'+') => { self.i += 1; v += self.product()?; }
                    Some(b'-') => { self.i += 1; v -= self.product()?; }
                    _ => return Ok(v),
                }
            }
        }
        fn product(&mut self) -> Result<f64> {
            let mut v = self.atom()?;
            loop {
                self.ws();
                match self.s.get(self.i) {
                    Some(b'*') => { self.i += 1; v *= self.atom()?; }
                    Some(b'/') => { self.i += 1; v /= self.atom()?; }
                    _ => return Ok(v),
                }
            }
        }
        fn atom(&mut self) -> Result<f64> {
            self.ws();
            let start = self.i;
            match self.s.get(self.i) {
                Some(b'(') => {
                    self.i += 1;
                    let v = self.sum()?;
                    self.ws();
                    if self.s.get(self.i) != Some(&b')') {
                        return Err(self.err());
                    }
                    self.i += 1;
                    Ok(v)
                }
                Some(b'-') => { self.i += 1; Ok(-self.atom()?) }
                Some(c) if c.is_ascii_digit() || *c == b'.' => {
                    while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || matches!(self.s[self.i], b'.' | b'e' | b'E')) {
                        self.i += 1;
                    }
                    self.text[start..self.i].parse().map_err(|_| self.err())
                }
                Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {
                    while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
                        self.i += 1;
                    }
                    let name = &self.text[start..self.i];
                    self.c.iter().find(|(k, _)| k == name).map(|x| x.1).ok_or(format!("unknown constant '{name}' in '{}'", self.text))
                }
                _ => Err(self.err()),
            }
        }
    }
    let mut p = P { s: expr.as_bytes(), i: 0, c: constants, text: expr };
    let v = p.sum()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err());
    }
    Ok(v)
}


// ---------------------------------------------------------------- the project file

/// A YAML mapping, in file order.
#[derive(Clone, Debug, PartialEq)]
pub struct Ordered<T>(pub Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visit<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visit<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a mapping")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> std::result::Result<Ordered<T>, A::Error> {
                let mut out: Vec<(String, T)> = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, T>()? {
                    if out.iter().any(|(x, _)| *x == k) {
                        return Err(serde::de::Error::custom(format!("'{k}' twice")));
                    }
                    out.push((k, v));
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(Visit(std::marker::PhantomData))
    }
}

impl<T: Serialize> Serialize for Ordered<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

/// manchego.yaml as written. Its serde defaults are the only defaults of the project file.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "Config::api")]
    pub api: String,
    #[serde(default = "Config::budget")]
    pub budget: usize,
    /// the file with constants and tokens (the values that go into the intro)
    #[serde(default)]
    pub parameters: Option<String>,
    pub html: String,
    /// part name -> its script file
    pub js: Ordered<String>,
    /// part name -> its shader file
    pub shaders: Ordered<String>,
    #[serde(default)]
    pub output: OutputConfig,
    #[serde(default)]
    pub source: SourceConfig,
    #[serde(default)]
    pub opt: OptConfig,
    #[serde(default)]
    pub brotli: crate::compress::Encoder,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default)]
    pub experimental: ExperimentalConfig,
    #[serde(default)]
    pub export: ExportConfig,
}

impl Config {
    fn api() -> String {
        Api::default().name().to_string()
    }
    fn budget() -> usize {
        4096
    }
}

/// `source:`: what the build may assume about the intro's code. Getting one wrong breaks the
/// intro, unlike `opt:`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct SourceConfig {
    pub substituted_letters: String,
    pub names: Ordered<String>,
    pub webgl_context: String,
    pub js_pure_calls: Vec<String>,
}

impl Default for SourceConfig {
    fn default() -> SourceConfig {
        SourceConfig { substituted_letters: String::new(), names: Ordered::default(), webgl_context: "g".into(), js_pure_calls: Vec::new() }
    }
}

/// opt.name_alphabet's values: the shader names' letters a–z A–Z (default); ordered by their count
/// on the page (frequency); lower-case two-letter names before upper-case letters (lower_first);
/// both.
pub const NAME_ALPHABETS: &[&str] = &["default", "frequency", "lower_first", "frequency_lower_first"];

/// opt.rewrites' items: the shaders' exact rewrites the search may choose. arg_flips: `min`,
/// `max`, `dot` and `distance` with their arguments either way round; halves: `x*.5` / `x/2.` (any
/// power of two).
pub const REWRITES: &[&str] = &["arg_flips", "halves"];

/// opt.start_rules' items: the consistent start's further group moves. shared_first: statement
/// runs sorted with the statements most repeated elsewhere first; decl_order: every shader's
/// declarations in one order, by kind and then text.
pub const START_RULES: &[&str] = &["shared_first", "decl_order"];

/// `opt:`: what the build may change to make the intro smaller; none of it can break the intro.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct OptConfig {
    pub js: JsOpt,
    pub html: HtmlOpt,
    pub skip_passes: Vec<String>,
    pub skip_moves: Vec<String>,
    pub keep_short_names: bool,
    pub short_name_release: f64,
    pub group_local_names: bool,
    pub local_group_moves: Option<f64>,
    pub clone_names: bool,
    pub literal_spellings: bool,
    pub name_alphabet: String,
    pub letter_moves: f64,
    pub rewrites: Vec<String>,
    pub start_rules: Vec<String>,
    pub webgl_aliases: AliasesConfig,
}

impl Default for OptConfig {
    fn default() -> OptConfig {
        OptConfig {
            js: JsOpt::default(),
            html: HtmlOpt::default(),
            skip_passes: Vec::new(),
            skip_moves: Vec::new(),
            keep_short_names: false,
            short_name_release: 0.0,
            group_local_names: false,
            local_group_moves: None,
            clone_names: true,
            literal_spellings: true,
            name_alphabet: "default".into(),
            letter_moves: 0.0,
            rewrites: Vec::new(),
            start_rules: Vec::new(),
            webgl_aliases: AliasesConfig::default(),
        }
    }
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct JsOpt {
    pub minify: bool,
    pub compress_variants: bool,
    pub rename_globals: bool,
    pub drop_top_level_vars: bool,
}

impl Default for JsOpt {
    fn default() -> JsOpt {
        JsOpt { minify: false, compress_variants: true, rename_globals: true, drop_top_level_vars: true }
    }
}

#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct HtmlOpt {
    pub minify: bool,
}

/// A step count as written: a number, with k (thousand) or m (million), or inf (until Ctrl+C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Steps {
    Count(usize),
    Inf,
}

impl Steps {
    pub fn parse(text: &str) -> Result<Steps> {
        let t = text.trim().to_ascii_lowercase();
        if t == "inf" {
            return Ok(Steps::Inf);
        }
        let (num, mul) = match t.strip_suffix('k') {
            Some(n) => (n, 1e3),
            None => match t.strip_suffix('m') {
                Some(n) => (n, 1e6),
                None => (t.as_str(), 1.0),
            },
        };
        let x: f64 = num.replace('_', "").parse().map_err(|_| format!("'{text}': a step count (20000, 20k, 1.5m) or inf"))?;
        let n = x * mul;
        if !(n >= 0.0 && n.fract() == 0.0 && n.is_finite()) {
            return Err(format!("'{text}': a whole number of steps"));
        }
        Ok(Steps::Count(n as usize))
    }
    /// Options::steps: 0 searches until Ctrl+C (callers handle Count(0), no search, first).
    pub fn per_walk(self) -> usize {
        match self {
            Steps::Count(n) => n,
            Steps::Inf => 0,
        }
    }
}

impl std::fmt::Display for Steps {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match *self {
            Steps::Inf => write!(f, "inf"),
            Steps::Count(n) if n >= 1_000_000 && n % 1_000_000 == 0 => write!(f, "{}m", n / 1_000_000),
            Steps::Count(n) if n >= 1000 && n % 1000 == 0 => write!(f, "{}k", n / 1000),
            Steps::Count(n) => write!(f, "{n}"),
        }
    }
}

impl<'de> Deserialize<'de> for Steps {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Steps, D::Error> {
        let v = Yaml::deserialize(d)?;
        let text = match &v {
            Yaml::Number(n) => n.to_string(),
            Yaml::String(s) => s.clone(),
            _ => return Err(serde::de::Error::custom("a step count (20000, 20k, 1.5m) or inf")),
        };
        Steps::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl Serialize for Steps {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// `search:`: how long and how wide the search runs; the command line's --steps, --seed,
/// --walks, --queue and --threads override it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct SearchConfig {
    /// per walk; 0: no search
    pub steps: Steps,
    pub seed: u64,
    /// None: threads / queue
    pub walks: Option<usize>,
    pub queue: usize,
    /// None: all the hardware threads
    pub threads: Option<usize>,
    /// the polish after the search (--polish: wide, --no-polish: quick)
    pub polish: Polish,
}

impl Default for SearchConfig {
    fn default() -> SearchConfig {
        SearchConfig { steps: Steps::Count(20_000), seed: 0, walks: None, queue: 4, threads: None, polish: Polish::Auto }
    }
}

/// `search.polish`: quick polishes the best walk with single changes; wide polishes the best
/// three walks with the pair swaps and relocations too, and keeps the smallest. Wide's time
/// doesn't shrink with the steps, so auto makes it wide only for long builds (AUTO_WIDE_STEPS).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Polish {
    Auto,
    Quick,
    Wide,
}

/// search.polish auto: wide from this many steps a walk (and with steps inf); at equal time it
/// beat more steps at every maturity tried (docs/EXPERIMENTS.md), but a quick build stays quick.
pub const AUTO_WIDE_STEPS: usize = 100_000;

impl Polish {
    /// Whether the polish is wide for walks of `steps`.
    pub fn wide(self, steps: Steps) -> bool {
        match self {
            Polish::Auto => match steps {
                Steps::Count(n) => n >= AUTO_WIDE_STEPS,
                Steps::Inf => true,
            },
            Polish::Quick => false,
            Polish::Wide => true,
        }
    }
}

/// `experimental:`: search features off by default, promising but unproven (docs/EXPERIMENTS.md,
/// "Kept, as experimental options").
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExperimentalConfig {
    pub restart: usize,
    pub strains: usize,
    pub strain_share: f64,
    /// S2: the walks cost candidates with this many Zopfli passes from a cost model fitted to the
    /// walk's best at each mid-walk polish; 0 off
    pub fixed_model_passes: usize,
    /// the parts of a walk, a quick polish between each two (P1; docs/TODO.md)
    pub walk_parts: usize,
    /// the mid-walk polishes' rounds; 0: until none helps (P1)
    pub mid_polish_rounds: usize,
    /// a mid-walk polish when a walk's best hasn't improved for this many steps; 0: off (P1)
    pub stagnation_polish: usize,
    /// with stagnation_polish: walk_parts counts the polishes rather than capping a part (P1)
    pub stagnation_count: bool,
    /// after a mid-walk polish, DLAS's history starts this many bits above the polished cost (P1s)
    pub polish_slack: usize,
    /// the mid-walk polish polishes the walk's current state instead of its best (P1s)
    pub polish_current: bool,
    /// the walks end when the best of them gained under this many bytes over the last doubling
    /// of the steps; 0: off (S7)
    pub adaptive_stop: f64,
    /// the adaptive stop's first check, at this step, then at every doubling (S7)
    pub adaptive_min: usize,
    /// a walk keeps this many candidates of its current state in flight, those in flight dropped
    /// after an acceptance (queue 1 on several threads); 0: off, `search.queue` (S6)
    pub speculative: usize,
    /// which mid-walk polishes are wide: none, half (the first at or after half the steps) or
    /// every (P3)
    pub mid_polish_wide: String,
    /// don't-look bits in the mid-walk polishes (S5), and their margin in bits
    pub dont_look: bool,
    pub dont_look_bits: usize,
    /// after the final polish, its K least-worsening moves, each quick-polished (P2); and the
    /// best kept when smaller
    pub mildest_ascent: usize,
    pub mildest_keep: bool,
    /// the wide polish also rotates three names within this many places of a ranking (L1); 0: off
    pub name_cycles: usize,
}

impl Default for ExperimentalConfig {
    fn default() -> ExperimentalConfig {
        ExperimentalConfig { restart: 0, strains: 0, strain_share: 0.0, fixed_model_passes: 0, walk_parts: 4, mid_polish_rounds: 0, stagnation_polish: 0, stagnation_count: false, polish_slack: 0, polish_current: false, adaptive_stop: 0.0, adaptive_min: 50_000, speculative: 0, mid_polish_wide: "none".into(), dont_look: false, dont_look_bits: 16, mildest_ascent: 0, mildest_keep: false, name_cycles: 0 }
    }
}

impl ExperimentalConfig {
    /// Whether the walks polish part way (run_walk): not with restarts, and only with more than
    /// one part or with a polish on stagnation that a part's length caps.
    pub fn mid_polishes(&self) -> bool {
        self.restart == 0 && (self.walk_parts > 1 || (self.stagnation_polish > 0 && !self.stagnation_count))
    }
}

/// manchego.template.yaml: every key of the project file with its default.
pub const TEMPLATE: &str = include_str!("../manchego.template.yaml");

/// The mappings whose keys the project names (part names, source names), not the template.
const OPEN_MAPS: [&str; 3] = ["js", "shaders", "source.names"];

/// A template's text with its keys commented out uncommented: a `#` right before a key (no
/// space after it, `#parameters: ...` or `  #duration: 180`) comes off; `# ` comments stay.
pub fn uncomment(text: &str) -> String {
    text.lines()
        .map(|l| {
            let body = l.trim_start();
            let indent = &l[..l.len() - body.len()];
            match body.strip_prefix('#') {
                Some(rest) if rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => format!("{indent}{rest}\n"),
                _ => format!("{l}\n"),
            }
        })
        .collect()
}

/// The command line's overrides of the project file, each a dotted path and its value as
/// typed: `--opt.js.minify false`, `--output.dir build2`, `--opt.skip_passes rename,dce`. The
/// template (with its examples) says what each key holds: a list takes comma-separated items and
/// replaces the file's list, a string takes the text as it is, anything else is read as YAML (a
/// number, true or false). A key the template doesn't have is an error, but in the mappings whose
/// keys the project names (js, shaders, source.names); so is a section without a key, and a path
/// given twice.
pub fn apply_overrides(doc: &mut Yaml, overrides: &[(String, String)]) -> Result<()> {
    let schema: Yaml = serde_yaml_ng::from_str(&uncomment(TEMPLATE)).map_err(|e| format!("manchego.template.yaml: {e}"))?;
    for (k, (path, value)) in overrides.iter().enumerate() {
        let what = format!("--{path}");
        if overrides[..k].iter().any(|(p, _)| p == path) {
            return Err(format!("{what}: given twice"));
        }
        let keys: Vec<&str> = path.split('.').collect();
        if keys.iter().any(|k| k.is_empty()) {
            return Err(format!("{what}: not a setting"));
        }
        // the template's node for the path, None inside a mapping the project names the keys of
        let mut at = Some(&schema);
        for (i, key) in keys.iter().enumerate() {
            let parent = keys[..i].join(".");
            let open = OPEN_MAPS.contains(&parent.as_str());
            at = match at.and_then(|m| m.as_mapping()) {
                Some(_) if open && i + 1 == keys.len() => Some(&STRING),
                Some(_) if open => return Err(format!("{what}: '{}' has no settings under it", keys[..=i].join("."))),
                Some(m) => match m.get(*key) {
                    Some(v) => Some(v),
                    None => {
                        let list: Vec<&str> = m.keys().filter_map(|k| k.as_str()).collect();
                        let under = if parent.is_empty() { String::new() } else { format!(" under {parent}") };
                        return Err(format!("{what}: no setting '{key}'{under} (there: {})", list.join(", ")));
                    }
                },
                None => return Err(format!("{what}: '{}' has no settings under it", keys[..i].join("."))),
            };
        }
        let typed = match at {
            Some(Yaml::Mapping(m)) => {
                let list: Vec<&str> = m.keys().filter_map(|k| k.as_str()).collect();
                return Err(format!("{what}: a section; give one of its settings ({})", list.iter().map(|k| format!("--{path}.{k}")).collect::<Vec<_>>().join(", ")));
            }
            Some(Yaml::Sequence(_)) => {
                Yaml::Sequence(value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(|v| scalar(v, None)).collect())
            }
            node => scalar(value, node),
        };
        let mut m = &mut *doc;
        for key in &keys[..keys.len() - 1] {
            let Yaml::Mapping(map) = m else { return Err(format!("{what}: the project file's '{key}' is not a section")) };
            m = map.entry(Yaml::from(*key)).or_insert_with(|| Yaml::Mapping(Default::default()));
            if m.is_null() {
                *m = Yaml::Mapping(Default::default());
            }
        }
        let Yaml::Mapping(map) = m else { return Err(format!("{what}: the project file's '{}' is not a section", keys[keys.len() - 2])) };
        map.insert(Yaml::from(*keys.last().unwrap()), typed);
    }
    Ok(())
}

static STRING: Yaml = Yaml::String(String::new());

/// An override's value: a string as typed where the template has a string, else read as YAML.
fn scalar(value: &str, node: Option<&Yaml>) -> Yaml {
    if let Some(Yaml::String(_)) = node {
        return Yaml::String(value.to_string());
    }
    match serde_yaml_ng::from_str::<Yaml>(value) {
        Ok(v @ (Yaml::Number(_) | Yaml::Bool(_) | Yaml::String(_))) => v,
        _ => Yaml::String(value.to_string()),
    }
}

/// parameters.yaml as written: the values that go into the intro, kept apart from how it is
/// built (manchego.yaml holds nothing that goes into the intro).
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Parameters {
    pub constants: Ordered<Yaml>,
    pub tokens: Ordered<Yaml>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct AliasesConfig {
    pub mode: String,
    /// 2, 3 or auto
    pub letters: Yaml,
    pub loop_var: String,
    pub candidates: usize,
}

impl Default for AliasesConfig {
    fn default() -> AliasesConfig {
        let d = AliasConfig::default();
        let letters = match d.letters {
            AliasLetters::Two => Yaml::from(2),
            AliasLetters::Three => Yaml::from(3),
            AliasLetters::Auto => Yaml::from("auto"),
        };
        AliasesConfig { mode: d.mode.name().into(), letters, loop_var: d.loop_var, candidates: d.candidates }
    }
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct OutputConfig {
    pub dir: String,
    pub name: String,
    /// the intro's name as people read it, for the report (empty: the name)
    pub title: String,
    /// cmd: the self-extracting <name>.cmd; cmd_safe / cmd_safe_if: also <name>_safe.cmd, which
    /// returns to the console it was started from; none: the Brotli stream as <name>.html.br, for
    /// a compo that takes the compressed page as the entry
    pub bootstrap: String,
}

impl Default for OutputConfig {
    fn default() -> OutputConfig {
        OutputConfig { dir: "build".into(), name: "intro".into(), title: String::new(), bootstrap: "cmd".into() }
    }
}

/// What `--export` records (src/export): an intro (frames, its audio) or executable graphics
/// (the last frame only).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportType {
    Intro,
    ExecutableGraphics,
}

/// When an intro's recording starts: when it starts its audio, or right after the click.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportStart {
    Audio,
    Click,
}

/// `export:` in manchego.yaml; the command line overrides each value.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExportConfig {
    #[serde(rename = "type")]
    pub kind: ExportType,
    /// frames per second of the recording
    pub fps: f64,
    /// seconds recorded (intro: the default is the audio's length; executable graphics: the
    /// longest it renders before its picture is taken)
    pub duration: Option<f64>,
    /// the viewport, in CSS pixels at a device pixel ratio of 1
    pub width: u32,
    pub height: u32,
    pub start: ExportStart,
    pub clock: ExportClock,
}

/// The precision of the clocks the intro reads during an export: as a browser gives them (as
/// measured on Windows), or exact.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportClock {
    Chrome,
    Firefox,
    Exact,
}

impl Default for ExportConfig {
    fn default() -> ExportConfig {
        ExportConfig { kind: ExportType::Intro, fps: 60.0, duration: None, width: 1920, height: 1080, start: ExportStart::Audio, clock: ExportClock::Chrome }
    }
}

impl ExportConfig {
    pub fn check(&self) -> Result<()> {
        if !(self.fps > 0.0 && self.fps <= 1000.0) {
            return Err(format!("export.fps {}: above 0, at most 1000", self.fps));
        }
        if let Some(d) = self.duration
            && !(d > 0.0 && d.is_finite())
        {
            return Err(format!("export.duration {d}: seconds, above 0"));
        }
        if self.width == 0 || self.height == 0 || self.width > 16384 || self.height > 16384 {
            return Err(format!("export: a {}x{} viewport", self.width, self.height));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- the project

/// A shader part: its file, with the files it includes (`/*@INCLUDE "file"*/`) put in place
/// (None: a common part the project doesn't have).
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    pub file: Option<PathBuf>,
}

const INCLUDE: &str = "/*@INCLUDE";

/// A source file's text with each `/*@INCLUDE "file"*/` replaced by that file's text, done the
/// same way (the path relative to the including file). `blocks`: drop the DEBUG and DROP blocks
/// first (a shader's; the script resolves its own later, kept in the debug page). `read`: every file
/// read, in order; `stack`: the files being included (a cycle is an error).
pub fn include_file(path: &Path, blocks: bool, read: &mut Vec<PathBuf>, stack: &mut Vec<PathBuf>) -> Result<String> {
    if stack.contains(&path.to_path_buf()) {
        return Err(format!("{}: includes itself", path.display()));
    }
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let text = read_text(path)?;
    let text = if blocks { resolve_blocks(&text, false, &name)? } else { text };
    if !read.contains(&path.to_path_buf()) {
        read.push(path.to_path_buf());
    }
    stack.push(path.to_path_buf());
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(k) = rest.find(INCLUDE) {
        out.push_str(&rest[..k]);
        let after = &rest[k + INCLUDE.len()..];
        let file = after
            .strip_prefix(" \"")
            .and_then(|a| a.split_once('"'))
            .filter(|(f, tail)| !f.is_empty() && tail.starts_with("*/"))
            .ok_or(format!("{}: write an include as /*@INCLUDE \"file\"*/", path.display()))?
            .0;
        out.push_str(&include_file(&path.parent().unwrap_or(Path::new(".")).join(file), blocks, read, stack)?);
        rest = &after[" \"".len() + file.len() + "\"*/".len()..];
    }
    out.push_str(rest);
    stack.pop();
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Project {
    pub api: Api,
    pub html: PathBuf,
    /// the script part: its name (CODE_<NAME> in the page marks where it goes) and file
    pub js_part: String,
    pub js: PathBuf,
    /// manchego.yaml itself (None: made from a Config in memory)
    pub config: Option<PathBuf>,
    /// parameters.yaml
    pub parameters: Option<PathBuf>,
    /// the files constants read a #define from
    pub constant_files: Vec<PathBuf>,
    pub constants: Vec<(String, f64)>,
    /// common (in front of every program; may be empty), then the programs (fragment shaders)
    pub parts: Vec<Part>,
    /// the tokens as the shader parts get them (GLSL floats; WGSL as JavaScript writes numbers),
    /// longest first
    pub shader_tokens: Vec<(String, String)>,
    /// letters the script replaces in the shader text at run time (Module::substituted_letters)
    pub substituted_letters: String,
    /// shader passes not run ("rename" keeps the names)
    pub skip: Vec<String>,
    /// search moves not made (search::state::MoveKind::key)
    pub search_off: Vec<String>,
    /// squeeze the markup's spaces (page::squeeze_html)
    pub html_minify: bool,
    /// shader and script names one letter long as written keep it
    pub keep_short_names: bool,
    /// with keep_short_names: the share of the search's moves that release one of those names
    /// to the search or give it back (0: they stay)
    pub short_name_release: f64,
    /// the search renames the undeclared globals the script assigns
    pub js_rename_globals: bool,
    /// the script's top-level var, let and const lose their keyword
    pub js_drop_top_level_vars: bool,
    /// local names grouped by source name across functions
    pub group_local_names: bool,
    /// the share of the local name moves that split or join groups (None: 0.5 with
    /// group_local_names, else 0)
    pub local_group_moves: Option<f64>,
    /// local names grouped by where the code repeats (search::clones)
    pub clone_names: bool,
    /// literal spellings as search choices
    pub literal_spellings: bool,
    /// the order of the shader names' letters (NAME_ALPHABETS)
    pub name_alphabet: String,
    /// the weight of the moves that trade two one-letter shader names' letters, and whether the
    /// polish makes them (0: off)
    pub letter_moves: f64,
    /// the shaders' rewrites offered to the search as choices (REWRITES)
    pub rewrites: Vec<String>,
    /// the consistent start's further sort rules (START_RULES)
    pub start_rules: Vec<String>,
    /// shader names picked by hand (source name -> name)
    pub names: Vec<(String, String)>,
    /// the same tokens as the script gets them (JavaScript numbers), longest first
    pub js_tokens: Vec<(String, String)>,
    pub webgl_context: String,
    pub js_minify: bool,
    /// functions and methods the script's statement runs take as only reading (js_sites)
    pub js_pure_calls: Vec<String>,
    /// try Oxc's option sets (js::VARIANTS) and keep the one whose script compresses smallest
    pub js_compress_variants: bool,
    pub aliases: AliasConfig,
    pub out_dir: PathBuf,
    /// the output files' name: <name>.cmd, <name>_report.html, ...
    pub name: String,
    /// the intro's name as the report shows it (output.title, else the name)
    pub title: String,
    /// the entry: <name>.cmd behind the bootstrap (true), or the bare stream as <name>.html.br
    pub bootstrap: bool,
    /// also <name>_safe.cmd, with this header (compress::META or META_IF)
    pub safe: Option<&'static str>,
    pub search: SearchConfig,
    pub experimental: ExperimentalConfig,
    pub budget: usize,
    /// Brotli's quality-11 effort (compress::Encoder), before the command line's overrides
    pub brotli: crate::compress::Encoder,
    pub export: ExportConfig,
}

/// The keys of a mapping, each one of `allowed`.
fn keys<'a>(m: &'a serde_yaml_ng::Mapping, what: &str, allowed: &[&str]) -> Result<Vec<&'a str>> {
    m.keys()
        .map(|k| match k.as_str() {
            Some(k) if allowed.contains(&k) => Ok(k),
            _ => Err(format!("{what}: unknown key {} ({})", serde_yaml_ng::to_string(k).unwrap_or_default().trim(), allowed.join(", "))),
        })
        .collect()
}

/// A token's expression (and whether it must be a whole number), or its text.
enum TokenValue {
    Expr(String, bool),
    Text(String),
}

fn token_value(what: &str, v: &Yaml) -> Result<TokenValue> {
    let form = || format!("{what}: an expression, {{expr, integer}} or {{text}}");
    Ok(match v {
        Yaml::Number(n) => TokenValue::Expr(n.to_string(), false),
        Yaml::String(s) => TokenValue::Expr(s.clone(), false),
        Yaml::Mapping(m) => match keys(m, what, &["expr", "integer", "text"])?.as_slice() {
            ["text"] => TokenValue::Text(m["text"].as_str().ok_or(format!("{what}.text: a string"))?.to_string()),
            ["expr"] | ["expr", "integer"] | ["integer", "expr"] => TokenValue::Expr(
                m["expr"].as_str().ok_or(format!("{what}.expr: a string"))?.to_string(),
                m.get("integer").map_or(Ok(false), |b| b.as_bool().ok_or(format!("{what}.integer: true or false")))?,
            ),
            _ => return Err(form()),
        },
        _ => return Err(form()),
    })
}

/// The constants an expression names.
fn names_in(expr: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = expr.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < b.len() && word(b[i]) {
                i += 1;
            }
            out.push(&expr[s..i]);
        } else if b[i].is_ascii_digit() || b[i] == b'.' {
            // a number, its exponent included
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

/// No item twice, and `check` passes each.
fn unique_list(key: &str, items: &[String], check: impl Fn(&str) -> Result<()>) -> Result<()> {
    for (k, item) in items.iter().enumerate() {
        check(item)?;
        if items[..k].contains(item) {
            return Err(format!("{key}: '{item}' twice"));
        }
    }
    Ok(())
}

fn js_ident(s: &str) -> bool {
    s.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'$') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

impl Project {
    /// Read a project file; paths in it are relative to its folder.
    pub fn load(path: &Path) -> Result<Project> {
        Project::load_with(path, &[])
    }

    /// A project file with the command line's overrides (`--opt.js.minify false`: path, value)
    /// put in before it is read (apply_overrides).
    pub fn load_with(path: &Path, overrides: &[(String, String)]) -> Result<Project> {
        let mut doc: Yaml = serde_yaml_ng::from_str(&read_text(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
        if doc.is_null() {
            doc = Yaml::Mapping(Default::default());
        }
        apply_overrides(&mut doc, overrides)?;
        let cfg: Config = serde_yaml_ng::from_value(doc).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut p = Project::from_config(cfg, path.parent().unwrap_or(Path::new("."))).map_err(|e| format!("{}: {e}", path.display()))?;
        p.config = Some(path.to_path_buf());
        Ok(p)
    }

    pub fn from_config(cfg: Config, root: &Path) -> Result<Project> {
        let api = Api::parse(&cfg.api)?;
        // parameters.yaml: the constants and tokens; its {file} paths are relative to it
        let parameters = cfg.parameters.as_ref().map(|p| root.join(p));
        let mut constants_root = root.to_path_buf();
        let mut values = Parameters::default();
        if let Some(path) = &parameters {
            let text = read_text(path)?;
            if !text.trim().is_empty() {
                values = serde_yaml_ng::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            constants_root = path.parent().unwrap_or(root).to_path_buf();
        }
        let mut constant_files = Vec::new();
        let mut constants: Vec<(String, f64)> = Vec::new();
        // the constants the token and constant expressions name
        let mut named: Vec<String> = Vec::new();
        for (name, v) in &values.constants.0 {
            let what = format!("constants.{name}");
            let x = match v {
                Yaml::Number(n) => n.as_f64().ok_or(format!("{what}: not a number"))?,
                Yaml::String(e) => {
                    named.extend(names_in(e).into_iter().map(String::from));
                    eval(e, &constants).map_err(|e| format!("{what}: {e}"))?
                }
                Yaml::Mapping(m) => {
                    keys(m, &what, &["file", "define"])?;
                    let f = m.get("file").and_then(|f| f.as_str()).ok_or(format!("{what}.file: a path"))?;
                    let d = match m.get("define") {
                        Some(d) => d.as_str().ok_or(format!("{what}.define: a name"))?,
                        None => name,
                    };
                    let path = constants_root.join(f);
                    let text = shader_define(&read_text(&path)?, d)?;
                    if !constant_files.contains(&path) {
                        constant_files.push(path);
                    }
                    text.parse().map_err(|_| format!("{what}: #define {d} {text}: not a number"))?
                }
                _ => return Err(format!("{what}: a number, an expression or {{file, define}}")),
            };
            constants.push((name.clone(), x));
        }
        let mut tokens = |key: &str, items: &Ordered<Yaml>, glsl: bool| -> Result<Vec<(String, String)>> {
            let mut out: Vec<(String, String)> = Vec::new();
            for (name, v) in &items.0 {
                let what = format!("{key}.{name}");
                let value = match token_value(&what, v)? {
                    TokenValue::Text(t) => t,
                    TokenValue::Expr(expr, integer) => {
                        named.extend(names_in(&expr).into_iter().map(String::from));
                        let x = eval(&expr, &constants).map_err(|e| format!("{what}: {e}"))?;
                        if integer && x.fract() != 0.0 {
                            return Err(format!("{what}: '{expr}' = {x} is not a whole number"));
                        }
                        if glsl { glsl_float(x) } else { js_number(x) }
                    }
                };
                out.push((name.clone(), value));
            }
            // longest first, so a token that starts another doesn't break it
            out.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
            Ok(out)
        };
        // WGSL numbers as written in JS (1920, .5): an abstract int or float, as the source had
        // one set of tokens, each written as its language writes the value
        let shader_tokens = tokens("tokens", &values.tokens, api != Api::WebGpu)?;
        let js_tokens = tokens("tokens", &values.tokens, false)?;
        if let Some((name, _)) = constants.iter().find(|(c, _)| !named.contains(c)) {
            return Err(format!("constants.{name}: no token or constant uses it"));
        }

        let part = |name: &str, file: &str| -> Result<Part> {
            if file.is_empty() {
                return Err(format!("shaders.{name}: no file"));
            }
            Ok(Part { name: name.into(), file: Some(root.join(file)) })
        };
        let mut parts = vec![match cfg.shaders.0.iter().find(|(n, _)| n == "common") {
            Some((_, s)) => part("common", s)?,
            None => Part { name: "common".into(), file: None },
        }];
        for (name, s) in cfg.shaders.0.iter().filter(|(n, _)| n != "common") {
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
                return Err(format!("shaders.{name}: part names are lowercase letters, digits and _"));
            }
            parts.push(part(name, s)?);
        }
        if parts.len() < 2 {
            return Err("shaders: no program (a part other than common)".into());
        }

        let (src, opt) = (&cfg.source, &cfg.opt);
        let [(js_part, js_file)] = &cfg.js.0[..] else {
            return Err("js: one script part (part name: its file); its file takes others with /*@INCLUDE \"file\"*/".into());
        };
        if js_part.is_empty() || !js_part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            return Err(format!("js.{js_part}: part names are lowercase letters, digits and _"));
        }
        if !src.substituted_letters.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(format!("source.substituted_letters '{}': letters", src.substituted_letters));
        }
        let mut aliases = alias_config(&opt.webgl_aliases)?;
        if api == Api::WebGpu {
            if opt.webgl_aliases != AliasesConfig::default() {
                return Err("opt.webgl_aliases: not for api: webgpu".into());
            }
            aliases.mode = AliasMode::Off;
        }
        if !js_ident(&src.webgl_context) {
            return Err(format!("source.webgl_context: '{}' is not a JavaScript name", src.webgl_context));
        }
        unique_list("opt.skip_passes", &opt.skip_passes, |s| match PASSES.contains(&s) {
            true => Ok(()),
            false => Err(format!("opt.skip_passes: '{s}' is none of {}", PASSES.join(", "))),
        })?;
        if !NAME_ALPHABETS.contains(&opt.name_alphabet.as_str()) {
            return Err(format!("opt.name_alphabet '{}': {}", opt.name_alphabet, NAME_ALPHABETS.join(", ")));
        }
        unique_list("opt.rewrites", &opt.rewrites, |s| match REWRITES.contains(&s) {
            true => Ok(()),
            false => Err(format!("opt.rewrites: '{s}' is none of {}", REWRITES.join(", "))),
        })?;
        unique_list("opt.start_rules", &opt.start_rules, |s| match START_RULES.contains(&s) {
            true => Ok(()),
            false => Err(format!("opt.start_rules: '{s}' is none of {}", START_RULES.join(", "))),
        })?;
        unique_list("opt.skip_moves", &opt.skip_moves, |s| MoveKind::from_off_key(s).map(|_| ()))?;
        if let Some((from, to)) = src.names.0.iter().find(|(f, t)| !word_name(f) || !word_name(t)) {
            return Err(format!("source.names: '{from}': '{to}': names are letters, digits and _"));
        }
        if cfg.output.name.is_empty() || cfg.output.name.contains(['/', '\\']) {
            return Err(format!("output.name '{}': a file name", cfg.output.name));
        }
        let (bootstrap, safe) = match cfg.output.bootstrap.as_str() {
            "cmd" => (true, None),
            "cmd_safe" => (true, Some(crate::compress::META)),
            "cmd_safe_if" => (true, Some(crate::compress::META_IF)),
            "none" => (false, None),
            x => return Err(format!("output.bootstrap '{x}': cmd, cmd_safe, cmd_safe_if or none")),
        };
        if cfg.budget == 0 {
            return Err("budget: more than 0 bytes".into());
        }
        let search = &cfg.search;
        if search.queue == 0 || search.walks == Some(0) || search.threads == Some(0) {
            return Err("search: queue, walks and threads are at least 1".into());
        }
        let x = &cfg.experimental;
        if x.strains > 0 && x.restart == 0 {
            return Err("experimental.strains: only with experimental.restart".into());
        }
        if !(0.0..=1.0).contains(&x.strain_share) {
            return Err(format!("experimental.strain_share {}: 0 (1 / strains) up to 1", x.strain_share));
        }
        let d = ExperimentalConfig::default();
        if x.walk_parts == 0 {
            return Err("experimental.walk_parts: at least 1".into());
        }
        if x.restart > 0 && (x.walk_parts != d.walk_parts || x.stagnation_polish > 0) {
            return Err("experimental.walk_parts, stagnation_polish: the walks' parts, and experimental.restart has none".into());
        }
        if x.stagnation_count && x.stagnation_polish == 0 {
            return Err("experimental.stagnation_count: only with experimental.stagnation_polish".into());
        }
        if x.stagnation_count && x.walk_parts == 1 {
            return Err("experimental.stagnation_count with walk_parts 1: no polishes to count".into());
        }
        if !x.mid_polishes() && x.mid_polish_rounds != d.mid_polish_rounds {
            return Err("experimental.mid_polish_rounds: the walks have no mid-walk polishes (walk_parts 1)".into());
        }
        if x.adaptive_stop.is_nan() || x.adaptive_stop < 0.0 {
            return Err(format!("experimental.adaptive_stop {}: bytes, 0 (off) or more", x.adaptive_stop));
        }
        if x.adaptive_min != d.adaptive_min && x.adaptive_stop == 0.0 {
            return Err("experimental.adaptive_min: only with experimental.adaptive_stop".into());
        }
        if x.speculative > 0 && search.queue != SearchConfig::default().queue {
            return Err("search.queue with experimental.speculative: the walks keep experimental.speculative candidates in flight".into());
        }
        if x.adaptive_min < 2 {
            return Err("experimental.adaptive_min: at least 2 steps".into());
        }
        if !["none", "half", "every"].contains(&x.mid_polish_wide.as_str()) {
            return Err(format!("experimental.mid_polish_wide '{}': none, half or every", x.mid_polish_wide));
        }
        if x.name_cycles == 1 || x.name_cycles == 2 {
            return Err(format!("experimental.name_cycles {}: 0 (off), or the window, at least 3 places", x.name_cycles));
        }
        if x.name_cycles > 0 && !search.polish.wide(search.steps) && x.mid_polish_wide == "none" {
            return Err("experimental.name_cycles: in the wide polish, and there is none (search.polish, experimental.mid_polish_wide)".into());
        }
        if x.mildest_keep && x.mildest_ascent == 0 {
            return Err("experimental.mildest_keep: only with experimental.mildest_ascent".into());
        }
        if x.dont_look_bits != d.dont_look_bits && !x.dont_look {
            return Err("experimental.dont_look_bits: only with experimental.dont_look".into());
        }
        if !x.mid_polishes() && x.dont_look {
            return Err("experimental.dont_look: the walks have no mid-walk polishes (walk_parts 1)".into());
        }
        if !x.mid_polishes() && x.mid_polish_wide != "none" {
            return Err("experimental.mid_polish_wide: the walks have no mid-walk polishes (walk_parts 1)".into());
        }
        if !x.mid_polishes() && (x.polish_slack > 0 || x.polish_current) {
            return Err("experimental.polish_slack, polish_current: the walks have no mid-walk polishes (walk_parts 1)".into());
        }
        cfg.export.check()?;
        cfg.brotli.check()?;
        let (js_part, js) = (js_part.clone(), root.join(js_file));
        let (src, opt) = (cfg.source, cfg.opt);
        Ok(Project {
            api,
            html: root.join(&cfg.html),
            js_part,
            js,
            config: None,
            parameters,
            constant_files,
            constants,
            parts,
            shader_tokens,
            substituted_letters: src.substituted_letters,
            skip: opt.skip_passes,
            search_off: opt.skip_moves,
            html_minify: opt.html.minify,
            keep_short_names: opt.keep_short_names,
            js_rename_globals: opt.js.rename_globals,
            js_drop_top_level_vars: opt.js.drop_top_level_vars,
            short_name_release: check_release(opt.short_name_release, opt.keep_short_names, "opt.short_name_release")?,
            group_local_names: opt.group_local_names,
            local_group_moves: opt.local_group_moves.map(|x| check_share(x, "opt.local_group_moves")).transpose()?,
            clone_names: opt.clone_names,
            literal_spellings: opt.literal_spellings,
            name_alphabet: opt.name_alphabet,
            letter_moves: check_weight(opt.letter_moves, "opt.letter_moves")?,
            rewrites: opt.rewrites,
            start_rules: opt.start_rules,
            names: src.names.0,
            js_tokens,
            webgl_context: src.webgl_context,
            js_minify: opt.js.minify,
            js_pure_calls: src.js_pure_calls,
            js_compress_variants: opt.js.compress_variants,
            aliases,
            out_dir: root.join(&cfg.output.dir),
            title: if cfg.output.title.is_empty() { cfg.output.name.clone() } else { cfg.output.title },
            name: cfg.output.name,
            bootstrap,
            safe,
            search: cfg.search,
            experimental: cfg.experimental,
            budget: cfg.budget,
            brotli: cfg.brotli,
            export: cfg.export,
        })
    }

    pub fn page_sources(&self) -> Result<PageSources> {
        // the annotations: page groups first (they come first in the page), then the script's
        let mut annotations = crate::annotations::Annotations::default();
        // name annotations: in the script, not in the markup (it has no variables)
        let block = |path: &Path, script: bool| -> Result<(String, Vec<crate::annotations::Pin>)> {
            let file = path.display().to_string();
            // the script's includes put in place (the markup has none)
            let text = if script { include_file(path, false, &mut Vec::new(), &mut Vec::new())? } else { read_text(path)? };
            if !script && crate::page::has_blocks(&text) {
                return Err(format!("{file}: /*@DEBUG*/ and /*@DROP*/ blocks go in the script and the shader files, not the markup"));
            }
            let (text, pins) = crate::annotations::block_annotations(&text, &file)?;
            if let (Some(p), false) = (pins.first(), script) {
                return Err(format!("{file}: /*@keep*/ and /*@name*/ on '{}': the markup has no variables to name", p.name));
            }
            Ok((text, pins))
        };
        let html = annotations.mark(&block(&self.html, false)?.0, false, &self.html.display().to_string())?;
        let html_names = crate::page::handler_names(&html);
        let (js, pins) = block(&self.js, true)?;
        let mut js_kept: Vec<String> = Vec::new();
        let mut js_named: Vec<(String, String)> = Vec::new();
        for p in pins {
            match p.to {
                None => js_kept.push(p.name),
                Some(to) => {
                    if let Some((_, other)) = js_named.iter().find(|(f, t)| *f == p.name && *t != to) {
                        return Err(format!("{}: '{}' is named both '{other}' and '{to}'", self.js.display(), p.name));
                    }
                    js_kept.push(to.clone());
                    js_named.push((p.name, to));
                }
            }
        }
        js_kept.sort();
        js_kept.dedup();
        js_named.sort();
        js_named.dedup();
        let js = annotations.mark(&js, true, &self.js.display().to_string())?;
        // every token must be somewhere: in the script or a shader part (the markup gets none)
        let mut texts = vec![js.clone()];
        texts.extend(self.shader_texts()?);
        unused_token("tokens", &self.js_tokens, &mut texts)?;
        let mut src = PageSources {
            js,
            html,
            annotations,
            html_minify: self.html_minify,
            tokens: self.js_tokens.clone(),
            context: self.webgl_context.clone(),
            markers: self.parts.iter().map(|p| format!("CODE_{}", p.name.to_uppercase())).collect(),
            js_marker: format!("CODE_{}", self.js_part.to_uppercase()),
            minify: self.js_minify,
            aliases: self.aliases.clone(),
            api: self.api,
            js_kept,
            js_named,
            html_names,
            rename_globals: self.js_rename_globals,
            drop_vars: self.js_drop_top_level_vars,
            js_short: Vec::new(),
            site_opts: Default::default(),
            js_variant: 0,
            auto_base: 0,
        };
        // names: entries the script has a variable for name it too
        if !self.names.is_empty() {
            let vars = crate::page::script_variables(&src)?;
            for (from, to) in &self.names {
                if !vars.contains(from) {
                    continue;
                }
                if src.js_named.iter().any(|(f, _)| f == from) {
                    return Err(format!("names: '{from}' -> '{to}' in the project file, and /*@NAME*/ in the script: pick it in one place"));
                }
                src.js_named.push((from.clone(), to.clone()));
                src.js_kept.push(to.clone());
            }
            src.js_named.sort();
            src.js_kept.sort();
            src.js_kept.dedup();
        }
        if self.keep_short_names {
            src.js_short = crate::page::short_script_names(&src)?;
        }
        Ok(src)
    }

    /// The shader names the script refers to as `$name` inside its template literals.
    pub fn script_names(&self) -> Result<Vec<String>> {
        Ok(dollar_names(&include_file(&self.js, false, &mut Vec::new(), &mut Vec::new())?))
    }

    /// Every file the build reads, each once, with what it is to the build: manchego.yaml,
    /// parameters.yaml, the markup, the script, the shader parts' files and the files they
    /// include, the files constants read. What a rebuild needs besides the packer.
    pub fn files(&self) -> Result<Vec<(PathBuf, String)>> {
        let mut list: Vec<(PathBuf, String)> = Vec::new();
        list.extend(self.config.iter().map(|p| (p.clone(), "project file".to_string())));
        list.extend(self.parameters.iter().map(|p| (p.clone(), "parameters".to_string())));
        list.push((self.html.clone(), "page markup".into()));
        let mut read = Vec::new();
        include_file(&self.js, false, &mut read, &mut Vec::new())?;
        list.extend(read.into_iter().map(|f| (f, "script".to_string())));
        for part in &self.parts {
            let mut read = Vec::new();
            if let Some(f) = &part.file {
                include_file(f, true, &mut read, &mut Vec::new())?;
            }
            list.extend(read.into_iter().map(|f| (f, format!("{} shader", part.name))));
        }
        list.extend(self.constant_files.iter().map(|p| (p.clone(), "constants".to_string())));
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        for (path, role) in list {
            match files.iter_mut().find(|f| f.0 == path) {
                Some(f) if !f.1.split(", ").any(|r| r == role) => f.1 = format!("{}, {role}", f.1),
                Some(_) => {}
                None => files.push((path, role)),
            }
        }
        Ok(files)
    }

    /// The shader parts' texts, includes resolved, tokens not filled in.
    fn shader_texts(&self) -> Result<Vec<String>> {
        self.parts
            .iter()
            .map(|part| match &part.file {
                Some(f) => include_file(f, true, &mut Vec::new(), &mut Vec::new()),
                None => Ok(String::new()),
            })
            .collect()
    }

    /// The shader parts (name, source), readable, tokens filled in.
    pub fn sources(&self) -> Result<Vec<(String, String)>> {
        Ok(self
            .parts
            .iter()
            .map(|p| p.name.clone())
            .zip(self.shader_texts()?)
            .map(|(name, mut text)| {
                for (token, value) in &self.shader_tokens {
                    text = text.replace(token.as_str(), value);
                }
                (name, text)
            })
            .collect())
    }
}

/// The `$name`s (a letter or _ after the $) inside a script's template literals, in
/// order of first use.
pub fn dollar_names(js: &str) -> Vec<String> {
    let b = js.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut in_template = false;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => in_template = !in_template,
            b'$' if in_template && b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') => {
                let s = i + 1;
                let mut e = s;
                while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                    e += 1;
                }
                let name = js[s..e].to_string();
                if !out.contains(&name) {
                    out.push(name);
                }
                i = e;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// The first of `tokens` (longest first, as they are replaced) none of `texts` has.
fn unused_token(key: &str, tokens: &[(String, String)], texts: &mut [String]) -> Result<()> {
    for (token, _) in tokens {
        let mut found = false;
        for t in texts.iter_mut() {
            found |= t.contains(token.as_str());
            *t = t.replace(token.as_str(), " ");
        }
        if !found {
            return Err(format!("{key}.{token}: not in the sources"));
        }
    }
    Ok(())
}

fn word_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(word)
}

/// webgl_aliases: the mode, the letters (2, 3 or auto) and the loop variable.
fn alias_config(c: &AliasesConfig) -> Result<AliasConfig> {
    let letters = match &c.letters {
        Yaml::Number(n) => n.to_string(),
        Yaml::String(s) if s == "auto" => s.clone(),
        _ => return Err("webgl_aliases.letters: 2, 3 or auto".into()),
    };
    if !js_ident(&c.loop_var) {
        return Err(format!("webgl_aliases.loop_var: '{}' is not a JavaScript name", c.loop_var));
    }
    if c.candidates == 0 {
        return Err("webgl_aliases.candidates: at least 1".into());
    }
    Ok(AliasConfig { mode: AliasMode::parse(&c.mode)?, letters: AliasLetters::parse(&letters)?, loop_var: c.loop_var.clone(), candidates: c.candidates })
}

/// A short_name_release value: a share of the moves, under 1, and only with keep_short_names.
pub fn check_release(x: f64, keep_short: bool, what: &str) -> Result<f64> {
    if !(0.0..1.0).contains(&x) {
        return Err(format!("{what}: {x} is not a share of the moves (0 up to, not including, 1)"));
    }
    if x > 0.0 && !keep_short {
        return Err(format!("{what}: {x} without keep_short_names: true releases nothing"));
    }
    Ok(x)
}

/// A share of moves: 0 to 1.
/// A move kind's weight: 0 (off) or more.
pub fn check_weight(x: f64, what: &str) -> Result<f64> {
    if !(x.is_finite() && x >= 0.0) {
        return Err(format!("{what}: {x}: a move weight, 0 (off) or more"));
    }
    Ok(x)
}

pub fn check_share(x: f64, what: &str) -> Result<f64> {
    if !(0.0..=1.0).contains(&x) {
        return Err(format!("{what}: {x}: a share of the moves, 0 to 1"));
    }
    Ok(x)
}

#[cfg(test)]
mod tests {

    #[test]
    fn polish_auto_is_wide_from_100k_steps() {
        assert!(!Polish::Auto.wide(Steps::Count(99_999)));
        assert!(Polish::Auto.wide(Steps::Count(100_000)));
        assert!(Polish::Auto.wide(Steps::Inf));
        assert!(!Polish::Quick.wide(Steps::Count(1_000_000)));
        assert!(Polish::Wide.wide(Steps::Count(1_000)));
        assert_eq!(SearchConfig::default().polish, Polish::Auto);
    }
    use super::*;

    #[test]
    fn dollar_name_strings() {
        // a string of capitals is one name each, as the shaders declare them
        assert_eq!(dollar_names("u(`$A$B$x`[i]); s = '$q'; `$tmp_1$C`"), ["A", "B", "x", "tmp_1", "C"]);
        let renamed = crate::page::rename_uniforms("`$A$B$x`[i]", &[("$A".into(), "c".into()), ("$B".into(), "a".into()), ("$x".into(), "b".into())]);
        assert_eq!(renamed, "`cab`[i]");
    }

    #[test]
    fn numbers() {
        for (v, want) in [(0.0, "0.0"), (-0.0, "-0.0"), (1.0, "1.0"), (0.5, "0.5"), (1e-5, "1e-05"), (1.5e16, "1.5e+16"), (0.00012, "0.00012"), (123.25, "123.25"), (-2e3, "-2000.0")] {
            assert_eq!(float_repr(v), want, "{v}");
        }
        for (t, want) in [("2.0", "2."), ("0.50", ".5"), ("0.0", "0."), ("1e3", "1e3"), ("7", "7")] {
            assert_eq!(short_number(t), want);
        }
        assert_eq!(glsl_float(-0.25), "(-.25)");
        assert_eq!(glsl_float(1e-7), "1e-07");
    }

    #[test]
    fn expressions() {
        let c = vec![("W".to_string(), 1280.0)];
        for (e, want) in [("W/2", 640.0), ("(W - 80) * 2", 2400.0), ("-W+1", -1279.0), ("1.5e1", 15.0)] {
            assert_eq!(eval(e, &c).unwrap(), want, "{e}");
        }
        for bad in ["(1", "1 +", "H", "1 2", "*"] {
            assert!(eval(bad, &c).is_err(), "{bad}");
        }
        assert_eq!(names_in("W*2.5e3/(H_2-x1)"), vec!["W", "H_2", "x1"]);
    }

    /// A fresh folder with the files the cases name.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("manchego_project_{}_{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("defs.glsl"), "#define N 7\n#define BAD x y\n").unwrap();
        dir
    }

    /// Loads the manchego.yaml text in a fresh folder.
    fn load(name: &str, yaml: &str) -> std::result::Result<Project, String> {
        let dir = folder(name);
        std::fs::write(dir.join("manchego.yaml"), yaml).unwrap();
        Project::load(&dir.join("manchego.yaml"))
    }

    /// Loads the manchego.yaml text with the parameters.yaml text next to it.
    fn load_with(name: &str, yaml: &str, parameters: &str) -> std::result::Result<Project, String> {
        std::fs::write(folder(name).join("parameters.yaml"), parameters).unwrap();
        load(name, &format!("{yaml}parameters: parameters.yaml\n"))
    }

    const BASE: &str = "html: i.html\njs: {main: i.js}\nshaders:\n  scene: s.glsl\n";

    /// parameters.yaml: the constants and tokens, its {file} paths relative to it. In
    /// manchego.yaml they are unknown keys: it holds nothing that goes into the intro.
    #[test]
    fn parameters_file() {
        let dir = folder("parameters");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/defs.glsl"), "#define N 3\n").unwrap();
        std::fs::write(dir.join("s.glsl"), "void main(){}").unwrap();
        std::fs::write(dir.join("i.js"), "").unwrap();
        std::fs::write(dir.join("src/parameters.yaml"), "constants: {W: 4, N: {file: defs.glsl}}\ntokens: {P_W: W*N, P_X: 1}\n").unwrap();
        let p = load("parameters", &format!("{BASE}parameters: src/parameters.yaml\n")).unwrap();
        // one set of tokens: GLSL floats for the shaders, JavaScript numbers for the script
        assert_eq!(p.shader_tokens, vec![("P_W".to_string(), "12.".to_string()), ("P_X".to_string(), "1.".to_string())]);
        assert_eq!(p.js_tokens, vec![("P_W".to_string(), "12".to_string()), ("P_X".to_string(), "1".to_string())]);
        let roles: Vec<String> = p.files().unwrap().into_iter().map(|(f, r)| format!("{}: {r}", f.file_name().unwrap().to_string_lossy())).collect();
        assert_eq!(roles, ["manchego.yaml: project file", "parameters.yaml: parameters", "i.html: page markup", "i.js: script", "s.glsl: scene shader", "defs.glsl: constants"]);
        for key in ["constants", "tokens"] {
            let e = load("parameters", &format!("{BASE}{key}: {{P_W: 1}}\n")).unwrap_err();
            assert!(e.contains(&format!("unknown field `{key}`")), "{e}");
        }
        let e = load_with("parameters", BASE, "names: {a: b}\n").unwrap_err();
        assert!(e.contains("unknown field `names`"), "{e}");
    }

    /// constants' {file, define} reads a WGSL `const` as it reads a GLSL `#define`.
    #[test]
    fn constants_from_wgsl() {
        let dir = folder("wgsl_constants");
        std::fs::write(dir.join("defs.wgsl"), "const LEN: f32 = 349.5;\nconst ROWS = 48u;\n").unwrap();
        let yaml = "api: webgpu\nhtml: i.html\njs: {main: i.js}\nshaders:\n  scene: s.glsl\n";
        let parameters = "constants: {LEN: {file: defs.wgsl}, R: {file: defs.wgsl, define: ROWS}}\ntokens: {P_N: LEN * R}\n";
        let p = load_with("wgsl_constants", yaml, parameters).unwrap();
        assert_eq!(p.constants, vec![("LEN".to_string(), 349.5), ("R".to_string(), 48.0)]);
        assert_eq!(p.shader_tokens, vec![("P_N".to_string(), "16776".to_string())]);
    }

    #[test]
    fn loads() {
        let p = load_with(
            "ok",
            "html: i.html\njs: {main: i.js}\n\
             shaders:\n  common: \"c.glsl\"\n  scene: s.glsl\n\
             opt: {webgl_aliases: {mode: unique, letters: 3, loop_var: $k}, skip_passes: [reuse], skip_moves: [commas]}\nsource: {names: {a: b}}\n",
            "constants:\n  W: 4\n  N: {file: defs.glsl}\n  H: W*N\n\
             tokens:\n  P_H: H\n  P_W: {expr: W/2, integer: true}\n  P_X: 1.5\n  P_T: {text: abc}\n",
        )
        .unwrap();
        assert_eq!(p.constants, vec![("W".to_string(), 4.0), ("N".to_string(), 7.0), ("H".to_string(), 28.0)]);
        let t = |v: &[(&str, &str)]| -> Vec<(String, String)> { v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        assert_eq!(p.shader_tokens, t(&[("P_H", "28."), ("P_W", "2."), ("P_X", "1.5"), ("P_T", "abc")]));
        assert_eq!(p.js_tokens, t(&[("P_H", "28"), ("P_W", "2"), ("P_X", "1.5"), ("P_T", "abc")]));
        assert_eq!((p.aliases.mode, p.aliases.letters, p.aliases.loop_var.as_str()), (AliasMode::Unique, AliasLetters::Three, "$k"));
        assert_eq!((p.names.clone(), p.skip.clone()), (vec![("a".to_string(), "b".to_string())], vec!["reuse".to_string()]));
        let file = |k: usize| p.parts[k].file.as_ref().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!((file(0), file(1), p.parts.len()), ("c.glsl".to_string(), "s.glsl".to_string(), 2));
        // (lines added to BASE, the error's start)
        let cases = [
            ("bogus: 1", "unknown field `bogus`"),
            ("glsl_tokens: {}", "unknown field `glsl_tokens`"),
            ("html: j.html", "duplicate entry with key \"html\""),
            ("api: webgl3", "api 'webgl3'"),
            ("constants: {N: {file: defs.glsl, define: BAD}}", "neither #define BAD nor const BAD found"),
            ("constants: {N: {file: defs.glsl, def: N}}", "constants.N: unknown key def"),
            ("constants: {N: [1]}", "constants.N: a number"),
            ("constants: {N: 1}", "constants.N: no token or constant uses it"),
            ("constants: {N: M+1}", "constants.N: unknown constant 'M'"),
            ("constants: {N: 1, N: 2}", "constants: 'N' twice"),
            ("tokens: {P: {integer: true}}", "tokens.P: an expression"),
            ("tokens: {P: {expr: '1', text: a}}", "tokens.P: an expression"),
            ("tokens: {P: {expr: '1', integer: 1}}", "tokens.P.integer: true or false"),
            ("tokens: {P: {expr: '1/2', integer: true}}", "tokens.P: '1/2' = 0.5 is not a whole number"),
            ("tokens: {P: [1]}", "tokens.P: an expression"),
            ("tokens: {P: {colour: 1}}", "tokens.P: unknown key colour"),
            ("source: {substituted_letters: '1'}", "source.substituted_letters '1': letters"),
            ("api: webgpu\nopt: {webgl_aliases: {mode: off}}", "opt.webgl_aliases: not for api: webgpu"),
            ("opt: {skip_passes: reuse}", "invalid type: string \"reuse\", expected a sequence"),
            ("opt: {skip_passes: [reuse, reuse]}", "opt.skip_passes: 'reuse' twice"),
            ("opt: {skip_passes: [nope]}", "opt.skip_passes: 'nope' is none of"),
            ("opt: {skip_moves: [nope]}", "opt.skip_moves: 'nope' is none of"),
            ("source: {names: []}", "invalid type: sequence, expected a mapping"),
            ("source: {names: {a: 'b c'}}", "source.names: 'a': 'b c'"),
            ("opt: {webgl_aliases: chrome}", "invalid type: string \"chrome\""),
            ("opt: {webgl_aliases: {bad: 1}}", "unknown field `bad`"),
            ("opt: {webgl_aliases: {mode: nope}}", "WebGL aliases 'nope'"),
            ("opt: {webgl_aliases: {letters: true}}", "webgl_aliases.letters: 2, 3 or auto"),
            ("opt: {webgl_aliases: {letters: '3'}}", "webgl_aliases.letters: 2, 3 or auto"),
            ("opt: {webgl_aliases: {letters: 4}}", "WebGL alias letters '4'"),
            ("opt: {webgl_aliases: {loop_var: 1x}}", "webgl_aliases.loop_var: '1x'"),
            ("source: {webgl_context: a.b}", "source.webgl_context: 'a.b'"),
            ("opt: {js: {minify: yes}}", "invalid type: string \"yes\", expected a boolean"),
            ("opt: {short_name_release: 0.1}", "opt.short_name_release: 0.1 without keep_short_names"),
            ("output: {name: a/b}", "output.name 'a/b'"),
            ("output: {folder: x}", "unknown field `folder`"),
            ("output: {bootstrap: zip}", "output.bootstrap 'zip'"),
            ("search: {steps: 10x}", "'10x': a step count"),
            ("search: {steps: 1.5}", "'1.5': a whole number of steps"),
            ("search: {queue: 0}", "search: queue, walks and threads are at least 1"),
            ("experimental: {strains: 3}", "experimental.strains: only with experimental.restart"),
            ("experimental: {strain_share: 2}", "experimental.strain_share 2"),
            ("experimental: {walk_parts: 0}", "experimental.walk_parts: at least 1"),
            ("experimental: {stagnation_count: true}", "experimental.stagnation_count: only with"),
            ("experimental: {walk_parts: 1, mid_polish_rounds: 1}", "experimental.mid_polish_rounds: the walks have no"),
            ("experimental: {name_cycles: 2}", "experimental.name_cycles 2"),
            ("experimental: {name_cycles: 8}", "experimental.name_cycles: in the wide polish"),
            ("experimental: {mildest_keep: true}", "experimental.mildest_keep: only with"),
            ("experimental: {dont_look_bits: 8}", "experimental.dont_look_bits: only with"),
            ("experimental: {mid_polish_wide: some}", "experimental.mid_polish_wide 'some'"),
            ("experimental: {adaptive_min: 1000}", "experimental.adaptive_min: only with"),
            ("experimental: {adaptive_stop: -1}", "experimental.adaptive_stop -1"),
            ("experimental: {walk_parts: 1, polish_slack: 8}", "experimental.polish_slack, polish_current: the walks have no"),
            ("js: {main: i.js, music: m.js}", "js: one script part"),
            ("js: {Main: i.js}", "js.Main: part names"),
            ("budget: 0", "budget: more than 0"),
            ("shaders:\n  Scene: s.glsl", "shaders.Scene: part names"),
            ("shaders:\n  scene: ''", "shaders.scene: no file"),
            ("shaders:\n  scene: {files: [s.glsl]}", "invalid type: map, expected a string"),
            ("shaders:\n  common: c.glsl", "shaders: no program"),
            ("shaders:\n  common: ''\n  scene: s.glsl", "shaders.common: no file"),
        ];
        for (k, (change, want)) in cases.iter().enumerate() {
            // a replaced key: BASE without it
            let key = &change[..change.find(':').unwrap() + 1];
            let base: String = if key == "js:" {
                BASE.lines().filter(|l| !l.starts_with("js:")).map(|l| format!("{l}\n")).collect()
            } else if key == "shaders:" { BASE.lines().take(2).map(|l| format!("{l}\n")).collect() } else { BASE.into() };
            // the constants and tokens: in parameters.yaml
            let res = match ["constants:", "tokens:", "shader_tokens:", "js_tokens:"].contains(&key) {
                true => load_with(&format!("bad{k}"), &base, &format!("{change}\n")),
                false => load(&format!("bad{k}"), &format!("{base}{change}\n")),
            };
            let err = res.err().unwrap_or_else(|| format!("no error: {change}"));
            assert!(err.contains(want), "{change}: {err}");
        }
    }

    /// One set of tokens: each must be in the script or a shader part, not necessarily both.
    #[test]
    fn tokens_in_any_source() {
        let dir = folder("any_source");
        std::fs::write(dir.join("i.html"), "<html><script>CODE_MAIN</script>").unwrap();
        std::fs::write(dir.join("i.js"), "w=P_JS;`CODE_SCENE`").unwrap();
        std::fs::write(dir.join("s.glsl"), "void main(){gl_FragColor=vec4(P_SH);}").unwrap();
        let p = load_with("any_source", BASE, "tokens: {P_JS: 1, P_SH: 2}\n").unwrap();
        p.page_sources().unwrap();
        assert!(p.sources().unwrap().last().unwrap().1.contains("vec4(2.)"));
        let p = load_with("any_source", BASE, "tokens: {P_JS: 1, P_SH: 2, P_NONE: 3}\n").unwrap();
        assert_eq!(p.page_sources().err().unwrap(), "tokens.P_NONE: not in the sources");
    }

    /// Tokens the sources don't have.
    #[test]
    fn unused_tokens() {
        let tokens = |names: &[&str]| -> Vec<(String, String)> {
            let mut t: Vec<(String, String)> = names.iter().map(|n| (n.to_string(), "1".to_string())).collect();
            t.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
            t
        };
        assert!(unused_token("t", &tokens(&["P_A", "P_AB"]), &mut ["P_AB+P_A".into()]).is_ok());
        // P_A only inside P_AB
        assert_eq!(unused_token("t", &tokens(&["P_A", "P_AB"]), &mut ["P_AB".into()]).unwrap_err(), "t.P_A: not in the sources");
        assert!(unused_token("t", &tokens(&["P_A"]), &mut ["x".into(), "P_A".into()]).is_ok());
    }

    /// The templates' format: the description (`# ` lines), the key, an empty line. A key's line
    /// follows its description, or its mapping's line (an indented key: `shaders:` and its
    /// parts); a description follows an empty line, or the line opening its mapping.
    fn check_format(file: &str, text: &str) {
        let lines: Vec<&str> = text.lines().collect();
        let comment = |l: &str| l.trim_start().starts_with("# ");
        for k in 1..lines.len() {
            let (above, l) = (lines[k - 1], lines[k]);
            let at = format!("{file}:{}: '{l}'", k + 1);
            if comment(l) {
                assert!(above.trim().is_empty() || comment(above) || above.ends_with(':'), "{at}: no empty line above the description");
            } else if !l.trim().is_empty() {
                assert!(comment(above) || (l.starts_with(' ') && !above.trim().is_empty()), "{at}: no description above the key");
            }
        }
    }

    /// manchego.template.yaml: it loads, every value in it is the default, and it has every key.
    /// Its keys commented out, uncommented, are examples of the other forms: they load too.
    #[test]
    fn template() {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("manchego.template.yaml")).unwrap();
        check_format("manchego.template.yaml", &text);
        let dir = folder("template");
        std::fs::write(dir.join("manchego.yaml"), &text).unwrap();
        Project::load(&dir.join("manchego.yaml")).unwrap();
        let cfg: Config = serde_yaml_ng::from_str(&text).unwrap();
        // the defaults: the required keys only
        let raw: Yaml = serde_yaml_ng::from_str(&text).unwrap();
        let mut required = serde_yaml_ng::Mapping::new();
        for k in ["html", "js", "shaders"] {
            required.insert(k.into(), raw[k].clone());
        }
        let defaults: Config = serde_yaml_ng::from_value(Yaml::Mapping(required)).unwrap();
        assert_eq!(cfg, defaults, "a value in manchego.template.yaml is not the default");

        let examples = uncomment(&text);
        assert_ne!(examples, text);
        std::fs::write(dir.join("examples.yaml"), &examples).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/parameters.yaml"), "").unwrap();
        Project::load(&dir.join("examples.yaml")).unwrap();
        // every key: in the template or its examples
        let ex: Yaml = serde_yaml_ng::from_str(&examples).unwrap();
        let has = |path: &[&str], key: &str| {
            [&raw, &ex].iter().any(|doc| path.iter().try_fold(*doc, |d, p| d.get(*p)).is_some_and(|m| m.get(key).is_some()))
        };
        // every key of the defaults, at every depth (but in the maps the project names the keys of)
        fn walk(v: &Yaml, path: &mut Vec<String>, has: &dyn Fn(&[&str], &str) -> bool) {
            let Some(m) = v.as_mapping() else { return };
            if OPEN_MAPS.contains(&path.join(".").as_str()) {
                return;
            }
            for (k, sub) in m {
                let k = k.as_str().unwrap();
                let at: Vec<&str> = path.iter().map(String::as_str).collect();
                assert!(has(&at, k), "manchego.template.yaml has no {}", [&at[..], &[k]].concat().join("."));
                path.push(k.to_string());
                walk(sub, path, has);
                path.pop();
            }
        }
        walk(&serde_yaml_ng::to_value(&defaults).unwrap(), &mut Vec::new(), &has);
    }

    /// `/*@INCLUDE "file"*/`: the file's text in its place (its own includes too, the path
    /// relative to the including file, `/*@DROP*/` blocks dropped first), and the included
    /// files listed with the part's role. A cycle and a malformed include are errors.
    #[test]
    fn includes() {
        let dir = folder("includes");
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("s.glsl"), "uniform float T;\n/*@INCLUDE \"lib/a.glsl\"*/\nvoid main(){}\n").unwrap();
        std::fs::write(dir.join("i.js"), "").unwrap();
        std::fs::write(dir.join("lib/a.glsl"), "float a(){return b();}\n/*@DROP*/\n/*@INCLUDE \"gone.glsl\"*/\n/*@END_DROP*/\n/*@INCLUDE \"b.glsl\"*/").unwrap();
        std::fs::write(dir.join("lib/b.glsl"), "float b(){return T;}").unwrap();
        let p = load("includes", BASE).unwrap();
        assert_eq!(p.sources().unwrap()[1].1, "uniform float T;\nfloat a(){return b();}\nfloat b(){return T;}\nvoid main(){}\n");
        let roles: Vec<String> = p.files().unwrap().into_iter().map(|(f, r)| format!("{}: {r}", f.file_name().unwrap().to_string_lossy())).collect();
        assert_eq!(roles[1..], ["i.html: page markup", "i.js: script", "s.glsl: scene shader", "a.glsl: scene shader", "b.glsl: scene shader"]);
        std::fs::write(dir.join("lib/b.glsl"), "/*@INCLUDE \"a.glsl\"*/").unwrap();
        assert!(p.sources().unwrap_err().contains("includes itself"));
        std::fs::write(dir.join("lib/b.glsl"), "/*@INCLUDE b.glsl*/").unwrap();
        assert!(p.sources().unwrap_err().contains("write an include as /*@INCLUDE \"file\"*/"));
    }

    /// The command line's overrides: typed by the template, lists from comma-separated items,
    /// the project's own keys under js, shaders and source.names, and clear errors.
    #[test]
    fn overrides() {
        let dir = folder("overrides");
        std::fs::write(dir.join("manchego.yaml"), format!("{BASE}opt: {{skip_passes: [dce]}}\n")).unwrap();
        let o = |list: &[(&str, &str)]| -> Vec<(String, String)> { list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let load = |list: &[(&str, &str)]| Project::load_with(&dir.join("manchego.yaml"), &o(list));
        let p = load(&[
            ("opt.js.minify", "true"),
            ("opt.skip_passes", "rename,reuse"),
            ("output.name", "4k"),
            ("search.steps", "1.5m"),
            ("search.walks", "3"),
            ("source.names.foo", "x"),
            ("shaders.extra", "e.glsl"),
        ])
        .unwrap();
        assert!(p.js_minify);
        assert_eq!(p.skip, ["rename", "reuse"]);
        assert_eq!(p.name, "4k");
        assert_eq!((p.search.steps, p.search.walks), (Steps::Count(1_500_000), Some(3)));
        assert_eq!(p.names, [("foo".to_string(), "x".to_string())]);
        assert_eq!(p.parts.last().unwrap().name, "extra");
        assert!(load(&[("opt.skip_passes", "")]).unwrap().skip.is_empty());
        assert_eq!(load(&[("search.steps", "inf")]).unwrap().search.steps, Steps::Inf);
        for (list, want) in [
            (&[("opt.nope", "1")][..], "--opt.nope: no setting 'nope' under opt (there: js, html,"),
            (&[("nope", "1")], "--nope: no setting 'nope' (there: api,"),
            (&[("opt.js", "1")], "--opt.js: a section; give one of its settings (--opt.js.minify,"),
            (&[("budget.x", "1")], "--budget.x: 'budget' has no settings under it"),
            (&[("source.names.a.b", "1")], "--source.names.a.b: 'source.names.a' has no settings under it"),
            (&[("budget", "1"), ("budget", "2")], "--budget: given twice"),
            (&[("opt.js.minify", "maybe")], "invalid type: string \"maybe\", expected a boolean"),
        ] {
            let e = load(list).unwrap_err();
            assert!(e.contains(want), "{list:?}: {e}");
        }
    }

    #[test]
    fn steps() {
        for (text, want) in [("20000", Steps::Count(20000)), ("20k", Steps::Count(20000)), ("1.5M", Steps::Count(1_500_000)), ("0", Steps::Count(0)), ("inf", Steps::Inf), ("10_000", Steps::Count(10000))] {
            assert_eq!(Steps::parse(text).unwrap(), want, "{text}");
        }
        for bad in ["", "k", "-1", "1.5", "2x"] {
            assert!(Steps::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Steps::Count(200_000).to_string(), "200k");
        assert_eq!(Steps::Count(2_000_000).to_string(), "2m");
        assert_eq!(Steps::Count(1500).to_string(), "1500");
    }

    /// parameters.template.yaml: it loads (all commented out: no values), and uncommented, with
    /// every section, it loads too.
    #[test]
    fn parameters_template() {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("parameters.template.yaml")).unwrap();
        check_format("parameters.template.yaml", &text);
        // the format check catches a key without its description and a description without its
        // empty line
        for bad in ["# A.\na: 1\nb: 2\n", "# A.\na: 1\n# B.\nb: 2\n", "# A.\na: 1\n\n#b: 2\n"] {
            assert!(std::panic::catch_unwind(|| check_format("bad", bad)).is_err(), "{bad}");
        }
        check_format("ok", "# A.\na: 1\n\n# B.\nb:\n  # C.\n  c: 1\n\n  # D.\n  #d: 2\n\n# E.\n#e:\n  #f: 3\n");
        let p = load_with("parameters_template", BASE, &text).unwrap();
        assert!(p.constants.is_empty() && p.shader_tokens.is_empty() && p.js_tokens.is_empty());
        let examples = uncomment(&text);
        std::fs::write(folder("parameters_template").join("intro.glsl"), "#define INTRO_LEN 60.\n").unwrap();
        let p = load_with("parameters_template", BASE, &examples).unwrap();
        assert_eq!((p.constants.len(), p.shader_tokens.len(), p.js_tokens.len()), (3, 4, 4));
    }
}
