//! The build's outputs from the found state: the pages, the packed entry and the report.

use super::{Options, Output, Prepared, Searched, finish};
use crate::compress;
use crate::glsl::ast::Lang;
use crate::glsl::minify::minify_program;
use crate::glsl::parse::Result;
use crate::glsl::program::PrintMode;
use crate::page::{self, AliasMode, Aliases, JsNames, alias_key, alias_loop, best_aliases, build_page, build_page_with};
use crate::plot::search_plot;
use crate::project::Project;
use crate::report::bootstrap::bootstrap_info;
use crate::report::intro::{Intro, Packed as PackedPage, SourceFile, intro_report, shader_spans};
use crate::report::{ProjectInfo, Report, StatItem};
use crate::search::state::SearchState;
use std::path::Path;

/// The build's outputs from the searched (or unsearched) state.
pub(super) fn finish_build(project: &Project, o: &Options, p: Prepared, searched: Option<Searched>) -> Result<Output> {
    let Prepared { src, sources, program, rename, mut state, aliases, .. } = p;
    // data/, the pages
    let (pretty, code, uniforms) = finish(&mut state, rename)?;
    let ext = if program.lang == Lang::Wgsl { "wgsl" } else { "glsl" };
    let mut templated = Vec::new();
    for (k, part) in project.parts.iter().enumerate() {
        if part.file.is_none() {
            continue;
        }
        templated.push((format!("{}.{ext}", part.name), sources[k].1.clone().into_bytes()));
        templated.push((format!("{}.pretty.{ext}", part.name), pretty[k].clone().into_bytes()));
        templated.push((format!("{}.min.{ext}", part.name), code[k].clone().into_bytes()));
    }
    let (aliases, names) = match &searched {
        Some(s) => (s.aliases.clone(), s.names.clone()),
        None => (aliases.map_or_else(|| best_aliases(&src, &code, &uniforms), Ok)?, Vec::new()),
    };
    let how = if names.is_empty() { JsNames::AsWritten } else { JsNames::Given(&names) };
    let make = |code: &[String]| build_page_with(&src, code, false, &aliases, how, &uniforms, Some(&state.page_choices));
    let (scripts, page) = make(&code)?;
    let parts = scripts.len();
    for (js, (part, file)) in scripts.into_iter().zip(&project.js) {
        if parts > 1 || !src.annotations.is_empty() {
            crate::js::check_parses(&js).map_err(|e| format!("the script with the annotation groups as chosen: {e}"))?;
        }
        // (the files of two parts may have one name)
        let name = file.file_name().filter(|_| parts == 1).map_or(format!("{part}.js"), |n| n.to_string_lossy().into_owned());
        templated.push((name, js.into_bytes()));
    }
    let debug_page = build_page_with(&src, &code, true, &aliases, JsNames::AsWritten, &uniforms, Some(&state.page_choices))?.1;
    let raw = minify_program(&program, &sources, &[], None, 1, false)?;
    let ref_code = finish(&mut SearchState::new(raw, false, false)?, false)?.1;
    let ref_debug_page = build_page(&src, &ref_code, true, &Aliases::default(), JsNames::AsWritten, &[])?.1;

    let sizes: Vec<String> = sources
        .iter()
        .enumerate()
        .filter(|(_, (_, text))| !text.is_empty())
        .map(|(k, (name, text))| format!("{name} {} -> {}", text.len(), code[k].len()))
        .collect();
    let mut report = vec![format!("Shaders minified: {} bytes", sizes.join(", "))];
    report.extend(alias_report(&src, &aliases));

    let mut effort = crate::recode::Effort::after(searched.as_ref().map_or(0, |s| s.history.last().unwrap().0));
    if searched.as_ref().is_some_and(|s| s.coding.is_some()) {
        // (the search's last polish took the first part)
        effort = effort.parts().1;
    }
    let zip = project.server == compress::Bootstrap::Zip;
    let text = |page: &str| String::from_utf8(compress::page_bytes(page)).map_err(|e| e.to_string());
    let mut spans = shader_spans(&text(&page)?, &code, |c| make(c).map(|p| p.1))?;
    let (mut page, mut coding) = (page, searched.as_ref().and_then(|s| s.coding.clone()));
    if project.spare_bytes
        && let (Some(at), Some(from)) = (&spans, &coding)
    {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        if let Some(more) = crate::spare::put_in(&text(&page)?, at, program.lang, from, threads) {
            crate::note!("Spare bytes: {} put in, {} -> {} bits", more.bytes, more.before, more.bits);
            // (without the line break page_bytes puts there)
            page = more.page.replace("<html>\n", "<html>");
            (spans, coding) = (Some(more.spans), Some(more.coding));
        }
        if !zip
            && let (Some(at), Some(from)) = (&spans, &coding)
            && let Some(ended) = crate::ending::shorter(&text(&page)?, at.iter().map(|s| s.1).max().unwrap_or(0), from, threads)
        {
            crate::note!("The page's end: {:?}, {} bits smaller", ended.end, ended.saved);
            page = ended.page.replace("<html>\n", "<html>");
            coding = Some(ended.coding);
        }
        if !zip
            && let (Some(at), Some(from)) = (&spans, &coding)
            && let Some(new) = crate::markup::rewritten(&text(&page)?, at, from, threads)
        {
            crate::note!("The markup: {:?} for {:?}, {} bits smaller", new.to, new.from, new.saved);
            page = new.page.replace("<html>\n", "<html>");
            (spans, coding) = (Some(new.spans), Some(new.coding));
        }
    }
    let packed = pack(project, &page, coding.as_ref(), effort, &mut report)?;

    // <name>_report.html
    let readable = if rename {
        let mut named = state.clone();
        named.restore_names();
        Some(crate::glsl::program::split_program_entry(&mut named.module, PrintMode::Fast, None, Some("main"))?)
    } else {
        None
    };
    let part_names: Vec<String> = project.parts.iter().map(|p| p.name.clone()).collect();
    let payload = text(&page)?;
    let heat = if zip { None } else { crate::heat::heat(payload.as_bytes(), &packed.stream) };
    let trace = zip.then(|| crate::heat::trace(payload.as_bytes(), &packed.cmd[packed.header..]));
    let shader_lang = if program.lang == Lang::Wgsl { crate::report::Lang::Wgsl } else { crate::report::Lang::Glsl };
    let files = report_files(project, shader_lang)?;
    let intro = Intro {
        title: &project.title,
        src: &src,
        page: &payload,
        parts: &part_names,
        code: &code,
        readable: readable.as_deref(),
        shader_lang,
        choices: &state.page_choices,
        spans: spans.as_deref(),
        files: &files,
        packed: trace.as_ref().map_or(PackedPage::Brotli(heat.as_ref()), PackedPage::Ppmd),
    };
    let mut rep = intro_report(&intro)?;
    rep.project = Some(project_info(project, &files, rebuild_command(&o.command, searched.as_ref().and_then(|s| s.walk))));
    add_stats(&mut rep, project, &packed, payload.len(), trace.as_ref().map(|t| t.order));
    let report_page = rep.to_html();
    let data = crate::report::data::files(&rep);
    let coverage = rep.coverage.clone();
    let csv = searched.as_ref().map(history_csv);
    let plot = searched.map(|s| {
        let (first, last) = (s.history[0], *s.history.last().unwrap());
        let title = format!(
            "Size search (queue {}, seed {}): {} -> {} bytes in {} steps, {:.0} s",
            o.search.queue_length,
            s.walk.unwrap_or(o.search.seed),
            first.1,
            last.1,
            last.0,
            s.seconds
        );
        // the search's sizes are the .cmd's (output.server's), with or without a bootstrap
        let label = if project.bootstrap { format!("{}.cmd", project.name) } else { format!("{}.cmd (as costed)", project.name) };
        search_plot(&s.history, s.polished, packed.cmd.len(), &label, &title)
    });
    let Packed { entry, entry_ext, safe_cmd, .. } = packed;
    Ok(Output {
        templated,
        data,
        page: compress::page_bytes(&page),
        debug_page,
        ref_debug_page,
        entry,
        entry_ext,
        safe_cmd,
        plot,
        history_csv: csv,
        report,
        report_page,
        coverage,
    })
}

/// The page packed: the entry and what the report says of it.
struct Packed {
    /// the self-extracting .cmd, and how many of its bytes are the header
    cmd: Vec<u8>,
    header: usize,
    /// the Brotli stream; empty for a ZIP without the backup beside it
    stream: Vec<u8>,
    entry: Vec<u8>,
    entry_ext: &'static str,
    safe_cmd: Option<Vec<u8>>,
}

/// The entry: the .cmd files, or the plain .html.br.
fn pack(
    project: &Project,
    page: &str,
    coding: Option<&crate::recode::Coding>,
    effort: crate::recode::Effort,
    report: &mut Vec<String>,
) -> Result<Packed> {
    let (bootstrapped, server) = (project.bootstrap, project.server);
    let zip = server == compress::Bootstrap::Zip;
    // the page's Brotli stream: a ZIP has none, but for the backup beside it
    let stream = if zip && !project.safe {
        Vec::new()
    } else {
        compress::compress_page(page, (bootstrapped && !zip).then_some(server), coding, effort)?
    };
    let (cmd, header) = if zip { crate::zip::cmd(&compress::page_bytes(page))? } else { server.write(&stream)? };
    if zip && header != crate::zip::HEADER {
        report.push(format!(
            "ZIP: a {header}-byte header instead of {}, as the page or its CRC doesn't suit the short one",
            crate::zip::HEADER
        ));
    }
    let safe_cmd = if project.safe { Some(compress::Bootstrap::Safe.write(&stream)?.0) } else { None };
    let (entry, entry_ext) = if bootstrapped { (cmd.clone(), ".cmd") } else { (compress::plain_stream(&stream), ".html.br") };
    Ok(Packed { cmd, header, stream, entry, entry_ext, safe_cmd })
}

/// What a rebuild needs besides the files (which are in the report): the command, whose options are
/// `rebuild`, and the commit.
fn project_info(project: &Project, files: &[SourceFile], rebuild: Vec<String>) -> ProjectInfo {
    let config = files.iter().find(|f| f.role.split(", ").any(|r| r == "project file")).map(|f| f.label.clone());
    let mut command = vec!["manchego".to_string()];
    if let Some(c) = config.as_deref().filter(|c| *c != "manchego.yaml") {
        command.push(c.to_string());
    }
    command.extend(rebuild);
    ProjectInfo {
        config,
        command: command.join(" "),
        commit: project
            .config
            .as_deref()
            .and_then(|c| c.parent())
            .and_then(|d| git_commit(if d.as_os_str().is_empty() { Path::new(".") } else { d })),
        packer: format!("manchego {}", env!("CARGO_PKG_VERSION")),
    }
}

/// The report's header boxes: the entry against the budget, its parts, the page. `order`: PPMd's.
fn add_stats(rep: &mut Report, project: &Project, packed: &Packed, page_bytes: usize, order: Option<usize>) {
    let Packed { cmd, header, stream, entry, entry_ext, .. } = packed;
    let header = *header;
    let zip = project.server == compress::Bootstrap::Zip;
    let size = if zip { cmd.len() - header } else { stream.len() };
    let left = project.budget as i64 - entry.len() as i64;
    let budget = StatItem::new(format!("{} B", left.abs()), if left >= 0 { "under budget" } else { "over budget" }).tone(if left >= 0 {
        "good"
    } else {
        "bad"
    });
    let entry_name = format!("{}{entry_ext}", project.name);
    rep.packed_bytes = if project.bootstrap { cmd.len() - header } else { entry.len() };
    if project.bootstrap {
        let what = if zip { "PPMd data" } else { "Brotli stream" };
        rep.stat_box(
            vec![StatItem::new(format!("{} B", cmd.len()), ".cmd"), budget],
            &format!("{entry_name}, the intro: the {what} behind the bootstrap; budget {} B", project.budget),
        );
        let info = bootstrap_info(project.server, cmd, header);
        rep.stat_box(
            vec![StatItem::new(format!("{} B", rep.packed_bytes), rep.packer.name()), StatItem::new(format!("{header} B"), "bootstrap").info(info)],
            &match order {
                Some(order) => format!("the .cmd's two parts: the page packed with PPMd, which predicts each byte from the up to {order} before it (order {order}, the best of 2 to 16), and the command line with the ZIP's header"),
                None => "the .cmd's two parts: the compressed page and the command line that serves it to the browser".to_string(),
            },
        );
    } else {
        rep.stat_box(
            vec![StatItem::new(format!("{} B", entry.len()), ".br"), budget],
            &format!("{entry_name}, the intro: the Brotli stream alone, no bootstrap; budget {} B", project.budget),
        );
    }
    rep.stat_box(
        vec![
            StatItem::new(format!("{} B", page_bytes), "uncompressed"),
            StatItem::new(format!("{:.2}", page_bytes as f64 / size.max(1) as f64), "ratio"),
        ],
        &format!(
            "{}_uncompressed.html: what {} compresses and the browser runs; the ratio: its bytes per byte packed",
            project.name,
            rep.packer.name()
        ),
    );
}

/// The search's history as CSV.
fn history_csv(s: &Searched) -> String {
    let mut csv = String::from("step,seconds,best,current\n");
    for (&(step, best, cur), t) in s.history.iter().zip(&s.times) {
        csv.push_str(&format!("{step},{t:.3},{best},{cur}\n"));
    }
    csv
}

/// The project's files for the report, each with its path from the folder they all share
/// (manchego.yaml's folder, or one above it): every file the build reads, which with the packer
/// is what a rebuild needs.
fn report_files(project: &Project, shader_lang: crate::report::Lang) -> Result<Vec<SourceFile>> {
    use crate::report::Lang as L;
    let files = project.files()?;
    let dirs: Vec<Vec<std::path::Component>> = files.iter().map(|f| f.0.parent().map_or(vec![], |p| p.components().collect())).collect();
    let common = (0..).take_while(|&k| dirs.iter().all(|d| d.len() > k && d[k] == dirs[0][k])).count();
    files
        .into_iter()
        .map(|(path, role)| {
            let label: std::path::PathBuf = path.components().skip(common).collect();
            let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
            let lang = match ext.as_str() {
                "html" | "htm" => L::Html,
                "js" | "mjs" | "json" => L::Js,
                "yaml" | "yml" => L::Yaml,
                "wgsl" => L::Wgsl,
                "glsl" | "frag" | "vert" => L::Glsl,
                _ if role.contains("shader") || role == "constants" => shader_lang,
                _ => L::Js,
            };
            Ok(SourceFile { label: label.display().to_string().replace('\\', "/"), role, lang, text: crate::project::read_text(&path)? })
        })
        .collect()
}

/// The commit the project's folder is at, `<hash>-dirty` with changes not committed (as `git
/// describe --dirty` counts them: tracked files only). None outside a git repository.
fn git_commit(dir: &Path) -> Option<String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let hash = git(&["rev-parse", "HEAD"])?;
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    Some(if dirty { format!("{hash}-dirty") } else { hash })
}

/// The command a rebuild runs: the build's own, or with several walks the winning walk alone
/// (`--seed` its seed, `--walks 1`), which gives the same page at a fraction of the cost.
fn rebuild_command(command: &[String], walk: Option<u64>) -> Vec<String> {
    let Some(seed) = walk else { return command.to_vec() };
    let mut out = Vec::new();
    let mut it = command.iter();
    while let Some(a) = it.next() {
        if a == "--seed" || a == "--walks" {
            it.next();
        } else {
            out.push(a.clone());
        }
    }
    out.extend(["--seed".to_string(), seed.to_string(), "--walks".to_string(), "1".to_string()]);
    out
}

/// The WebGL aliases line of the report.
fn alias_report(src: &page::PageSources, aliases: &Aliases) -> Option<String> {
    let mode = src.aliases.mode.name();
    if !src.js.contains(page::ALIAS_MARKER) {
        return (src.aliases.mode != AliasMode::Off).then(|| format!("WebGL aliases: none (the script has no {})", page::ALIAS_MARKER));
    }
    if aliases.at.is_empty() {
        return Some(format!("WebGL aliases ({mode}): none (no letter choice made the .cmd smaller)"));
    }
    let mut ms = aliases.methods.clone();
    ms.sort();
    let list: Vec<String> = ms.iter().map(|m| format!("{m}->{}", alias_key(m, &aliases.at))).collect();
    Some(format!("WebGL aliases ({mode}) {}: {}", alias_loop(&src.context, &src.aliases.loop_var, &aliases.at), list.join(", ")))
}
