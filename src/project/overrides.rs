//! The command line's overrides of the project file, typed by manchego.template.yaml.

use super::yaml::from_yaml;
use crate::glsl::parse::Result;
use serde_json::Value;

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
pub(super) fn apply_overrides(doc: &mut Value, overrides: &[(String, String)]) -> Result<()> {
    let schema: Value = from_yaml(&uncomment(TEMPLATE)).map_err(|e| format!("manchego.template.yaml: {e}"))?;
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
            at = match at.and_then(|m| m.as_object()) {
                Some(_) if open && i + 1 == keys.len() => Some(&STRING),
                Some(_) if open => return Err(format!("{what}: '{}' has no settings under it", keys[..=i].join("."))),
                Some(m) => match m.get(*key) {
                    Some(v) => Some(v),
                    None => {
                        let list: Vec<&str> = m.keys().map(String::as_str).collect();
                        let under = if parent.is_empty() { String::new() } else { format!(" under {parent}") };
                        return Err(format!("{what}: no setting '{key}'{under} (there: {})", list.join(", ")));
                    }
                },
                None => return Err(format!("{what}: '{}' has no settings under it", keys[..i].join("."))),
            };
        }
        let typed = match at {
            Some(Value::Object(m)) => {
                let list: Vec<&str> = m.keys().map(String::as_str).collect();
                return Err(format!(
                    "{what}: a section; give one of its settings ({})",
                    list.iter().map(|k| format!("--{path}.{k}")).collect::<Vec<_>>().join(", ")
                ));
            }
            Some(Value::Array(_)) => {
                Value::Array(value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(|v| scalar(v, None)).collect())
            }
            node => scalar(value, node),
        };
        let mut m = &mut *doc;
        for key in &keys[..keys.len() - 1] {
            let Value::Object(map) = m else { return Err(format!("{what}: the project file's '{key}' is not a section")) };
            m = map.entry(*key).or_insert_with(|| Value::Object(Default::default()));
            if m.is_null() {
                *m = Value::Object(Default::default());
            }
        }
        let Value::Object(map) = m else { return Err(format!("{what}: the project file's '{}' is not a section", keys[keys.len() - 2])) };
        map.insert(keys.last().unwrap().to_string(), typed);
    }
    Ok(())
}

static STRING: Value = Value::String(String::new());

/// An override's value: a string as typed where the template has a string, else read as YAML.
fn scalar(value: &str, node: Option<&Value>) -> Value {
    if let Some(Value::String(_)) = node {
        return Value::String(value.to_string());
    }
    match from_yaml::<Value>(value) {
        Ok(v @ (Value::Number(_) | Value::Bool(_) | Value::String(_))) => v,
        _ => Value::String(value.to_string()),
    }
}
