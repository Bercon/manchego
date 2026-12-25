//! The command line's overrides of the project file, typed by manchego.template.yaml.

use crate::glsl::parse::Result;
use serde_yaml_ng::Value as Yaml;

/// manchego.template.yaml: every key of the project file with its default.
const TEMPLATE: &str = include_str!("../../manchego.template.yaml");

/// The mappings whose keys the project names (part names, source names), not the template.
pub(super) const OPEN_MAPS: [&str; 3] = ["js", "shaders", "source.names"];

/// A template's text with its keys commented out uncommented: a `#` right before a key (no
/// space after it, `#parameters: ...` or `  #duration: 180`) comes off; `# ` comments stay.
pub(super) fn uncomment(text: &str) -> String {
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
pub(super) fn apply_overrides(doc: &mut Yaml, overrides: &[(String, String)]) -> Result<()> {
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
                return Err(format!(
                    "{what}: a section; give one of its settings ({})",
                    list.iter().map(|k| format!("--{path}.{k}")).collect::<Vec<_>>().join(", ")
                ));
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
