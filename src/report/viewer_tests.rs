//! The report's viewer (viewer.js) in a real browser, on reports of `minimal`. Without Chrome or Edge
//! these tests pass without checking anything, and say so.

use super::{Packer, Report, layers};
use crate::build::{Options, build};
use crate::export::Tab;
use crate::project::Project;
use serde_json::{Value, json};

/// What the tests do in the page. `pane(k)` is the k-th pane, `type` waits until what it typed is
/// searched, `errors` has what the viewer threw.
const TOOLS: &str = "
var errors = [];
addEventListener('error', e => errors.push(e.message));
var id = x => document.getElementById(x), data = JSON.parse(id('data').textContent);
var pane = k => document.querySelectorAll('.pane')[k];
var bare = s => s.replace(/[\\s↵→]/g, '');
var token = (k, text) => [...pane(k).querySelectorAll('.code [data-i]')].find(x => x.textContent === text);
var mouse = (el, kind) => el.dispatchEvent(new MouseEvent(kind, {bubbles: true, clientX: 50, clientY: 50}));
var key = k => document.body.dispatchEvent(new KeyboardEvent('keydown', {key: k, bubbles: true}));
var marked = k => [...pane(k).querySelectorAll('.sel')].map(x => x.textContent);
var type = (box, text) => { id(box).value = text; id(box).dispatchEvent(new Event('input')); return new Promise(r => setTimeout(r, 400)) };
var panes = () => document.querySelectorAll('#panes .pane').length;
0";

/// `minimal` built without a search.
fn minimal() -> crate::build::Output {
    let project = Project::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/minimal/manchego.yaml")).unwrap();
    build(&project, &Options { no_search: true, log_passes: false, ..Options::default() }).unwrap()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("{v}"))
}

#[test]
fn a_brotli_report() {
    let out = minimal();
    let Some(mut tab) = Tab::open(&out.report_page) else { return };
    tab.eval(TOOLS);
    assert_eq!(tab.eval("id('title').textContent"), json!("Minimal"));
    // the page is all there, pretty and raw, and its files are listed
    assert_eq!(
        tab.eval("[panes(), data.page.length > 0, bare(pane(0).querySelector('.code').textContent) === bare(data.page)]"),
        json!([3, true, true])
    );
    assert_eq!(tab.eval("bare(pane(1).querySelector('.code').textContent) === bare(data.page)"), json!(true));
    let files = tab.eval("id('files').textContent");
    assert!(["intro.html", "intro.js", "scene.glsl", "parameters.yaml"].iter().all(|f| text(&files).contains(f)), "{files}");

    // a token of the page: its tooltip, its selection in every pane, and the file it comes from
    tab.eval("mouse(token(0, 'fract'), 'mousemove')");
    let tip = tab.eval("id('tip').hidden ? '' : id('tip').textContent");
    assert!(text(&tip).contains("scene.glsl:"), "{tip}");
    tab.eval("mouse(token(0, 'fract'), 'mouseup')");
    assert!(text(&tab.eval("id('sel').textContent")).starts_with("selected: 5 page bytes"));
    assert_eq!(tab.eval("[marked(1).join(''), marked(2)]"), json!(["fract", ["fract"]]));
    assert!(text(&tab.eval("pane(2).querySelector('.pane-role').textContent")).contains("scene.glsl"));
    // Escape clears it, and the file's one `fract` leads to both in the page (its variable is inlined twice)
    assert_eq!(tab.eval("key('Escape'), [id('sel').textContent, marked(0), marked(2)]"), json!(["", [], []]));
    assert_eq!(tab.eval("mouse(token(2, 'fract'), 'mouseup'), marked(0)"), json!(["fract", "fract"]));

    // Find counts what the page has, and steps through it
    let n = String::from_utf8_lossy(&out.page).matches("vec2").count();
    assert!(n > 1);
    assert_eq!(tab.eval("type('find', 'vec2').then(() => id('find-count').textContent)"), json!(format!("{n} matches")));
    assert_eq!(tab.eval("id('find-prev').click(), id('find-count').textContent"), json!(format!("{n} of {n}")));
    assert_eq!(tab.eval("id('find-next').click(), id('find-count').textContent"), json!(format!("1 of {n}")));
    assert_eq!(tab.eval("type('find', 'not in it').then(() => id('find-count').textContent)"), json!("no matches"));
    tab.eval("type('find', '')");

    // the names: short, both, original
    assert_eq!(tab.eval("bare(pane(0).textContent).includes('u_time')"), json!(false));
    assert_eq!(
        tab.eval("id('names').querySelector('[data-v=orig]').click(), bare(pane(0).textContent).includes('uniformfloatu_time;')"),
        json!(true)
    );
    tab.eval("id('names').querySelector('[data-v=short]').click()");

    // Brotli's dictionary
    let found = tab.eval("type('dict', 'time').then(() => id('dict-out').textContent)");
    assert!(text(&found).contains("One reference codes it") && text(&found).contains("words contain it"), "{found}");

    // the keys: one pane, the heat in it
    assert_eq!(tab.eval("key('1'), key('h'), [panes(), pane(0).querySelector('[data-name=colour] .on').textContent]"), json!([1, "Heat"]));
    assert_eq!(tab.eval("key('3'), panes()"), json!(3));

    // the project as a ZIP file: its first entry is whole
    let zip = tab.eval(
        "(() => {
            let blob;
            URL.createObjectURL = b => (blob = b, '#');
            HTMLAnchorElement.prototype.click = () => {};
            id('export').click();
            return blob.arrayBuffer().then(b => [...new Uint8Array(b)]);
        })()",
    );
    let zip: Vec<u8> = zip.as_array().unwrap().iter().map(|b| b.as_u64().unwrap() as u8).collect();
    let word = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap());
    let (size, name) = (word(18) as usize, usize::from(zip[26]));
    assert!(zip.starts_with(b"PK\x03\x04") && zip[30..30 + name].starts_with(b"Minimal/"));
    assert_eq!(crate::zip::crc32(&zip[30 + name..][..size]), word(14));
    assert!(zip.windows(19).any(|w| w == b"Minimal/REBUILD.txt"));

    // a phone: one pane, and the side panel a drawer
    tab.resize(400, 800);
    assert_eq!(tab.eval("new Promise(r => setTimeout(r, 200)).then(() => [panes(), id('build-box').hidden])"), json!([1, false]));
    assert_eq!(tab.eval("id('menu').click(), document.querySelector('.app').classList.contains('drawer')"), json!(true));
    assert_eq!(tab.eval("errors"), json!([]));
}

/// PPMd's report: how each byte was predicted, and what followed a text.
#[test]
fn a_ppmd_report() {
    let page = String::from_utf8(minimal().page).unwrap();
    let mut report = Report::new("ppmd", &page, &[]);
    report.packer = Packer::Ppmd;
    let order = crate::ppmd::best_order(page.as_bytes());
    layers::trace_layers(&mut report, &crate::heat::trace(page.as_bytes(), &crate::ppmd::encode(page.as_bytes(), order, |_| true)));
    let Some(mut tab) = Tab::open(&report.to_html()) else { return };
    tab.eval(TOOLS);
    assert_eq!(tab.eval("bare(pane(0).querySelector('.code').textContent) === bare(data.page)"), json!(true));
    // per context length, all the page's bytes
    let bytes = tab
        .eval("[...document.querySelectorAll('.ctx tr')].slice(1).reduce((n, r) => n + +r.children[2].textContent.replace(/\\D/g, ''), 0)");
    assert_eq!(bytes, json!(page.len()));
    let tip = tab.eval("mouse(token(0, 'fract') || pane(0).querySelector('.k-id'), 'mousemove'), id('tip').textContent");
    assert!(text(&tip).contains("guessed"), "{tip}");
    let followed = tab.eval("type('dict', 'vec').then(() => id('dict-out').textContent)");
    assert!(text(&followed).starts_with(&format!("{} times in the page", page.matches("vec").count())), "{followed}");
    assert_eq!(tab.eval("errors"), json!([]));
}
