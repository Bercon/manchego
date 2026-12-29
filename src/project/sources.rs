//! The project's source files read and put together: the includes, the tokens, the page's sources
//! (page::PageSources) and the shader parts.

use super::Project;
use crate::api::Api;
use crate::glsl::parse::Result;
use crate::page::{PageSources, resolve_blocks};
use std::path::{Path, PathBuf};

/// A text file with universal newlines (CRLF and CR become LF).
pub fn read_text(path: &Path) -> Result<String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !text.contains('\r') {
        return Ok(text);
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

const INCLUDE: &str = "/*@INCLUDE";

/// A source file's text with each `/*@INCLUDE "file"*/` replaced by that file's text, done the
/// same way (the path relative to the including file). `blocks`: drop the DEBUG and DROP blocks
/// first (a shader's; the script resolves its own later, kept in the debug page). `read`: every file
/// read, in order; `stack`: the files being included (a cycle is an error).
fn include_file(path: &Path, blocks: bool, read: &mut Vec<PathBuf>, stack: &mut Vec<PathBuf>) -> Result<String> {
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

impl Project {
    /// What the page is built from: the markup and the script, their annotations as markers and the
    /// names they pick.
    pub fn page_sources(&self) -> Result<PageSources> {
        // the annotations: page groups first (they come first in the page), then the script's
        let mut annotations = crate::annotations::Annotations::default();
        // name annotations: in the script, not in the markup (it has no variables)
        let block = |path: &Path, script: bool| -> Result<(String, Vec<crate::annotations::Pin>)> {
            let file = path.display().to_string();
            // the script's includes put in place (the markup has none)
            let text = if script { self.script(path)? } else { read_text(path)? };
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
        let mut js_kept: Vec<String> = Vec::new();
        let mut js_named: Vec<(String, String)> = Vec::new();
        let mut scripts = Vec::new();
        for (_, file) in &self.js {
            let (js, pins) = block(file, true)?;
            for p in pins {
                match p.to {
                    None => js_kept.push(p.name),
                    Some(to) => {
                        if let Some((_, other)) = js_named.iter().find(|(f, t)| *f == p.name && *t != to) {
                            return Err(format!("{}: '{}' is named both '{other}' and '{to}'", file.display(), p.name));
                        }
                        js_kept.push(to.clone());
                        js_named.push((p.name, to));
                    }
                }
            }
            scripts.push(annotations.mark(&js, true, &file.display().to_string())?);
        }
        js_kept.sort();
        js_kept.dedup();
        js_named.sort();
        js_named.dedup();
        let js = crate::page::join_parts(&scripts);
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
            js_markers: self.js.iter().map(|(name, _)| format!("CODE_{}", name.to_uppercase())).collect(),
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
        crate::page::check_parts(&src)?;
        // names: entries the script has a variable for name it too
        if !self.names.is_empty() {
            let vars = crate::page::script_variables(&src)?;
            for (from, to) in &self.names {
                if !vars.contains(from) {
                    continue;
                }
                if src.js_named.iter().any(|(f, _)| f == from) {
                    return Err(format!(
                        "names: '{from}' -> '{to}' in the project file, and /*@NAME*/ in the script: pick it in one place"
                    ));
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
        let scripts: Vec<String> = self.js.iter().map(|(_, file)| self.script(file)).collect::<Result<_>>()?;
        let js = scripts.join("\n");
        let mut names = dollar_names(&js);
        if self.api == Api::WebGpu {
            let more = crate::page::dollar_words(&js, &self.wgsl_names(crate::wgsl::parse::overrides)?);
            for n in more {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        Ok(names)
    }

    /// What `find` finds in the shader parts, each once.
    fn wgsl_names(&self, find: fn(&str) -> Vec<String>) -> Result<Vec<String>> {
        let mut out: Vec<String> = self.shader_texts()?.iter().flat_map(|t| find(t)).collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// A script part, its includes put in place, the shaders' entry points and overrides named as `$name`.
    fn script(&self, file: &Path) -> Result<String> {
        let js = include_file(file, false, &mut Vec::new(), &mut Vec::new())?;
        if self.api != Api::WebGpu {
            return Ok(js);
        }
        let js = crate::page::name_entry_points(&js, &self.wgsl_names(crate::wgsl::parse::entry_points)?);
        Ok(crate::page::name_overrides(&js, &self.wgsl_names(crate::wgsl::parse::overrides)?))
    }

    /// Every file the build reads, each once, with what it is to the build: manchego.yaml,
    /// parameters.yaml, the markup, the script parts, the shader parts' files and the files they
    /// include, the files constants read. What a rebuild needs besides the packer.
    pub fn files(&self) -> Result<Vec<(PathBuf, String)>> {
        let mut list: Vec<(PathBuf, String)> = Vec::new();
        list.extend(self.config.iter().map(|p| (p.clone(), "project file".to_string())));
        list.extend(self.parameters.iter().map(|p| (p.clone(), "parameters".to_string())));
        list.push((self.html.clone(), "page markup".into()));
        let mut read = Vec::new();
        for (_, file) in &self.js {
            include_file(file, false, &mut read, &mut Vec::new())?;
        }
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
pub(super) fn dollar_names(js: &str) -> Vec<String> {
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
pub(super) fn unused_token(key: &str, tokens: &[(String, String)], texts: &mut [String]) -> Result<()> {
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
