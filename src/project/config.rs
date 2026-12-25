//! manchego.yaml and parameters.yaml as written: their sections, defaults and value types.

use crate::api::Api;
use crate::glsl::parse::Result;
use crate::page::{AliasConfig, AliasLetters};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    pub spare_bytes: bool,
    pub letter_moves: f64,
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
            spare_bytes: true,
            letter_moves: 0.1,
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
        let v = Value::deserialize(d)?;
        let text = match &v {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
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
    pub cost: SearchCost,
    /// per walk; 0: no search
    pub steps: Steps,
    pub seed: u64,
    /// None: threads / queue
    pub walks: Option<usize>,
    pub queue: Queue,
    /// None: all the hardware threads
    pub threads: Option<usize>,
    /// the polish after the search (--polish: wide, --no-polish: quick)
    pub polish: Polish,
    /// after the polish, its this many least-worsening single changes, each polished again, the
    /// smallest kept when it beats the polish; 0 off; None: MILDEST_ASCENT_WIDE with the wide
    /// polish, MILDEST_ASCENT otherwise
    pub mildest_ascent: Option<usize>,
    /// the early stop's margin in bits (0: off): a candidate's Brotli call stops after the
    /// optimal parse's first pass when its cost, predicted from its parent's, is this far above
    /// what the walk would accept
    pub early_stop: usize,
}

/// The mildest ascent's moves by default (search.mildest_ascent unset): 10 after the quick polish,
/// 20 after the wide one, where the ten more cost about 5 s a build and took 19 bytes off 54
/// polished 200k pages (none bigger).
pub const MILDEST_ASCENT: usize = 10;
pub const MILDEST_ASCENT_WIDE: usize = 20;
/// The early stop's margin by default (search.early_stop), in bits.
pub const EARLY_STOP: usize = 8;

impl Default for SearchConfig {
    fn default() -> SearchConfig {
        SearchConfig {
            cost: SearchCost::Coded,
            steps: Steps::Count(20_000),
            seed: 0,
            walks: None,
            queue: Queue::Auto,
            threads: None,
            polish: Polish::Auto,
            mildest_ascent: None,
            early_stop: EARLY_STOP,
        }
    }
}

impl SearchConfig {
    /// The settings given here that only the search at Brotli's cost reads, with that search off
    /// (as it is for a ZIP: build::search_cost).
    pub fn unread(&self) -> Vec<&'static str> {
        let d = SearchConfig::default();
        let given = [
            ("search.polish", self.polish != d.polish),
            ("search.mildest_ascent", self.mildest_ascent != d.mildest_ascent),
            ("search.early_stop", self.early_stop != d.early_stop),
        ];
        given.into_iter().filter(|g| g.1 && self.cost == SearchCost::Coded).map(|g| g.0).collect()
    }
}

/// `search.cost`: what a candidate page costs. Coded: the bits of its final coding, carried over from
/// the page it was made from (search::coded). Brotli: the stream of a Brotli call at quality 11.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchCost {
    Coded,
    Brotli,
}

/// `search.queue`: a walk's candidates in flight, or auto: AUTO_QUEUE_SHORT for a fresh build of
/// AUTO_QUEUE_STEPS or fewer, its walks making more steps (auto_walk_steps, about the same
/// time), else AUTO_QUEUE_LONG. Fewer, deeper walks win short builds; at 200k steps the eight
/// walks' breadth wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Queue {
    Auto,
    Count(usize),
}

/// search.queue auto: the short builds' queue up to this many steps a walk.
pub const AUTO_QUEUE_STEPS: usize = 50_000;
/// search.queue auto: the queue of a short build, and of a longer, resumed or endless one.
pub const AUTO_QUEUE_SHORT: usize = 8;
pub const AUTO_QUEUE_LONG: usize = 4;

/// search.queue auto: the steps a short build's walks make for `steps` asked, to take about the
/// time of AUTO_QUEUE_LONG's twice as many walks of `steps`. Fitted to builds of the nine examples:
/// a line, as a build also has a part that grows with the walks and not with the steps (their
/// polishes), which half as many walks spend on steps instead. At most 10 times the steps (under
/// about 2k asked), so that a build of next to no steps stays one.
pub fn auto_walk_steps(steps: usize) -> usize {
    (steps * 185 / 100 + 15_000).min(steps * 10)
}

impl Queue {
    /// The queue and a walk's steps for `steps` asked; `fresh`: not resumed from a checkpoint
    /// (whose walks keep their queue). Last, when auto chose the short builds' queue: the steps
    /// asked.
    pub fn resolve(self, steps: Steps, fresh: bool) -> (usize, Steps, Option<usize>) {
        match (self, steps) {
            (Queue::Count(q), _) => (q, steps, None),
            (Queue::Auto, Steps::Count(n)) if fresh && n > 0 && n <= AUTO_QUEUE_STEPS => {
                (AUTO_QUEUE_SHORT, Steps::Count(auto_walk_steps(n)), Some(n))
            }
            (Queue::Auto, _) => (AUTO_QUEUE_LONG, steps, None),
        }
    }
}

impl<'de> Deserialize<'de> for Queue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Queue, D::Error> {
        let v = Value::deserialize(d)?;
        match &v {
            Value::String(s) if s.trim().eq_ignore_ascii_case("auto") => Ok(Queue::Auto),
            Value::Number(n) => {
                n.as_u64().map(|q| Queue::Count(q as usize)).ok_or_else(|| serde::de::Error::custom("search.queue: auto or a whole number"))
            }
            Value::String(s) => {
                s.trim().parse().map(Queue::Count).map_err(|_| serde::de::Error::custom("search.queue: auto or a whole number"))
            }
            _ => Err(serde::de::Error::custom("search.queue: auto or a whole number")),
        }
    }
}

impl Serialize for Queue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match *self {
            Queue::Auto => s.serialize_str("auto"),
            Queue::Count(q) => s.serialize_u64(q as u64),
        }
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
/// beat more steps at every maturity tried, but a quick build stays quick.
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

/// `experimental:`: search features off by default, promising but unproven.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ExperimentalConfig {
    pub restart: usize,
    pub strains: usize,
    pub strain_share: f64,
    pub mid_polish_letters: MidPolishLetters,
}

impl Default for ExperimentalConfig {
    fn default() -> ExperimentalConfig {
        ExperimentalConfig { restart: 0, strains: 0, strain_share: 0.0, mid_polish_letters: MidPolishLetters::All }
    }
}

/// `experimental.mid_polish_letters`: the letter swaps (opt.letter_moves) the polishes between a
/// walk's parts try. The final polish tries all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MidPolishLetters {
    /// every swap, in every one
    #[default]
    All,
    /// only the swaps with a letter no name uses
    Unused,
    /// every swap, but only in the last one
    Last,
    /// none
    None,
}

/// parameters.yaml as written: the values that go into the intro, kept apart from how it is
/// built (manchego.yaml holds nothing that goes into the intro).
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Parameters {
    pub constants: Ordered<Value>,
    pub tokens: Ordered<Value>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct AliasesConfig {
    pub mode: String,
    /// 2, 3 or auto
    pub letters: Value,
    pub loop_var: String,
    pub candidates: usize,
}

impl Default for AliasesConfig {
    fn default() -> AliasesConfig {
        let d = AliasConfig::default();
        let letters = match d.letters {
            AliasLetters::Two => Value::from(2),
            AliasLetters::Three => Value::from(3),
            AliasLetters::Auto => Value::from("auto"),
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
    /// cmd: the self-extracting <name>.cmd; cmd_safe: also <name>_safe.cmd, with server: safe's
    /// header; none: the Brotli stream as <name>.html.br, for a compo that takes the compressed
    /// page as the entry
    pub bootstrap: String,
    /// how the .cmd serves itself (compress::Bootstrap): tcp (Chromium), tcp_firefox (Chromium and
    /// Firefox), http (HttpListener, the Brotli metadata block bootstrap) or safe (HttpListener,
    /// nothing undocumented) or zip (no server: tar.exe unpacks the page, packed with PPMd)
    pub server: String,
}

impl Default for OutputConfig {
    fn default() -> OutputConfig {
        OutputConfig { dir: "build".into(), name: "intro".into(), title: String::new(), bootstrap: "cmd".into(), server: "tcp".into() }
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
        ExportConfig {
            kind: ExportType::Intro,
            fps: 60.0,
            duration: None,
            width: 1920,
            height: 1080,
            start: ExportStart::Audio,
            clock: ExportClock::Chrome,
        }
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
