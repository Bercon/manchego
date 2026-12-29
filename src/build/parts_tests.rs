//! A page of several script parts, built and run in a real browser. Without Chrome or Edge the runs are
//! skipped, and the test says so.

use super::{Options, Output, build};
use crate::export::Tab;
use crate::project::Project;
use serde_json::{Value, json};

const HTML: &str = "<html><body><script>CODE_START</script>
<canvas id=c width=8 height=8></canvas>
<script>
CODE_DRAW
</script>
<pre id=out></pre><script>CODE_END</script>";

/// No canvas yet; what it gives to `then` runs before the next part.
const START: &str = "
var log = [], total = 1, seen;
const STEP = 3;
let early = document.getElementById(`c`);
function note(name, value) { log.push(name + `=` + value) }
note(`canvas`, early !== null);
note(`scripts`, document.scripts.length);
Promise.resolve().then(() => {
    seen = total * 2;
    note(`between`, seen);
    total += STEP
});
total = 10;
total += STEP
";

/// The names, the constant and the function of the part before; a shader.
const DRAW: &str = "
let canvas = document.getElementById(`c`), width = canvas.width, pixel = new Uint8Array(4);
note(`canvas`, canvas !== null);
note(`total`, total + STEP);
function shader(type, source) {
    const s = g.createShader(type);
    g.shaderSource(s, source);
    g.compileShader(s);
    g.attachShader(program, s)
}
g = canvas.getContext(`webgl`);
CODE_WEBGL_ALIASES;
program = g.createProgram();
shader(35633, `attribute vec4 p;void main(){gl_Position=p;}`);
shader(35632, `CODE_SCENE`);
g.linkProgram(program);
g.useProgram(program);
g.bindBuffer(34962, g.createBuffer());
/*@WEBGL_BUFFER_DATA*/
/*@WEBGL_VERTEX_ATTRIB_POINTER*/
g.enableVertexAttribArray(0);
g.uniform1f(g.getUniformLocation(program, `u_size`), width);
g.drawArrays(4, 0, 3);
g.readPixels(5, 2, 1, 1, 6408, 5121, pixel);
for (let i = 0; i < 9; i++);
";

const END: &str = "
var left = total - STEP, sum = 0;
for (const value of [left, width, STEP]) sum += value;
note(`sum`, sum);
document.getElementById(`out`).textContent = log.join(` `) + ` pixel=` + pixel
";

const SCENE: &str = "precision highp float;
uniform float u_size;
void main() {
    vec2 uv = gl_FragCoord.xy / u_size;
    gl_FragColor = vec4(uv, .25, 1.);
}";

/// What the first three notes and the sums are, before the shader's pixel.
const WANT: &str = "canvas=false scripts=1 between=26 canvas=true total=19 sum=24 pixel=";

fn project(settings: &str) -> Project {
    let dir = std::env::temp_dir().join(format!("manchego_script_parts_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let yaml = format!(
        "html: i.html\njs: {{start: start.js, draw: draw.js, end: end.js}}\nshaders: {{scene: s.glsl}}\noutput: {{title: Parts}}\n{settings}\n"
    );
    let files =
        [("i.html", HTML), ("start.js", START), ("draw.js", DRAW), ("end.js", END), ("s.glsl", SCENE), ("manchego.yaml", yaml.as_str())];
    files.iter().for_each(|(name, text)| std::fs::write(dir.join(name), text).unwrap());
    Project::load(&dir.join("manchego.yaml")).unwrap()
}

/// What the page writes; None without a browser.
fn run(page: &str) -> Option<String> {
    let mut tab = Tab::open(page)?;
    let ready = "new Promise(r => document.readyState == 'complete' ? r() : addEventListener('load', r))";
    match tab.eval(&format!("{ready}.then(() => document.getElementById('out').textContent)")) {
        Value::String(s) => Some(s),
        other => panic!("{other}: {page}"),
    }
}

/// Built with these settings, unsearched and searched.
fn builds(settings: &str) -> Vec<Output> {
    let project = project(settings);
    let of = |no_search| {
        let mut o = Options { no_search, log_passes: false, ..Options::default() };
        (o.search.steps, o.search.threads, o.search.progress) = (100, 4, false);
        build(&project, &o).unwrap_or_else(|e| panic!("{settings}: {e}"))
    };
    vec![of(true), of(false)]
}

#[test]
fn script_parts_run_the_same() {
    let written = HTML
        .replace("CODE_START", START)
        .replace("CODE_DRAW", &DRAW.replace("CODE_SCENE", SCENE).replace("CODE_WEBGL_ALIASES;", ""))
        .replace("/*@WEBGL_BUFFER_DATA*/", "g.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044);")
        .replace("/*@WEBGL_VERTEX_ATTRIB_POINTER*/", "g.vertexAttribPointer(0, 2, 5126, 0, 0, 0);")
        .replace("CODE_END", END);
    let want = run(&written);
    if let Some(w) = &want {
        assert!(w.starts_with(WANT), "{w}");
    }
    for settings in [
        "",
        "opt: {js: {minify: false}}",
        "opt: {js: {drop_top_level_vars: false, compress_variants: false}, webgl_aliases: {mode: 'off'}}",
    ] {
        for out in builds(settings) {
            let page = String::from_utf8(out.page).unwrap();
            assert!(!page.contains("/*@") && !page.contains("debugger"), "{page}");
            // the loop's empty body, and no other semicolon at a part's end
            assert!(page.matches(";</script>").count() == 1 && page.contains("++);</script>"), "{page}");
            assert_eq!(page.matches("<script>").count(), 3, "{page}");
            assert_eq!(run(&page), want, "{settings}: {page}");
            assert_eq!(run(&out.debug_page), want, "{settings}: {}", out.debug_page);
        }
    }
}

/// Each part's code links to its own file, and the lines' costs add up to the packed page.
#[test]
fn script_parts_in_the_report() {
    for out in builds("") {
        let scripts: Vec<_> = out.coverage.iter().filter(|c| c.0.ends_with("script")).collect();
        assert_eq!(scripts.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["start script", "draw script", "end script"]);
        assert!(scripts.iter().all(|c| c.2 * 10 >= c.1 * 8), "{scripts:?}");
        let names: Vec<&str> = out.templated.iter().map(|f| f.0.as_str()).filter(|n| n.ends_with(".js")).collect();
        assert_eq!(names, ["start.js", "draw.js", "end.js"]);
        let lines = out.data.iter().find(|f| f.0 == "lines.tsv").map(|f| String::from_utf8_lossy(f.1.as_ref()).into_owned()).unwrap();
        for file in ["start.js", "draw.js", "end.js", "s.glsl", "i.html"] {
            assert!(lines.lines().any(|l| l.starts_with(file)), "{file}: {lines}");
        }
        let Some(mut tab) = Tab::open(&out.report_page) else { return };
        let sum = tab.eval(
            "(() => {
                const d = JSON.parse(document.getElementById('data').textContent), sum = (list, n, k) => list.filter((_, i) => i % n === k).reduce((a, b) => a + b, 0);
                return sum(d.lines.lines, 5, 4) + sum(d.lines.rest, 4, 3) - new TextEncoder().encode(d.page).length;
            })()",
        );
        assert_eq!(sum, json!(0));
    }
}
