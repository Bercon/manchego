//! The export in a real browser, and the pages of other tests in one (Tab). Without Chrome or Edge
//! these tests pass without checking anything, and say so.

use super::*;
use serde_json::{Value, json};

/// A page open in a headless browser of its own.
pub(crate) struct Tab {
    page: cdp::Page,
    _browser: Browser,
    _server: Server,
}

impl Tab {
    /// None: there is no browser on this machine.
    pub(crate) fn open(html: &str) -> Option<Tab> {
        if let Err(e) = find_browser(None) {
            println!("Not tested: {e}");
            return None;
        }
        let cfg = ExportConfig { width: 1280, height: 800, ..ExportConfig::default() };
        let (server, browser, page) = open(html.into(), &cfg, &Request::default()).unwrap();
        Some(Tab { page, _browser: browser, _server: server })
    }

    /// The value of an expression, or of the promise it gives.
    pub(crate) fn eval(&mut self, js: &str) -> Value {
        self.page.eval(js).unwrap()
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.page
            .call("Emulation.setDeviceMetricsOverride", json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false}))
            .unwrap();
    }
}

/// An intro that a click starts: a tenth of a second of audio, a ramp, and a colour for every 100 ms.
const INTRO: &str = "<html><body><script>
onclick = () => {
    const a = new AudioContext(), b = a.createBuffer(1, 4800, 48000), s = a.createBufferSource();
    b.getChannelData(0).forEach((_, i, d) => d[i] = i / 4800);
    s.buffer = b; s.connect(a.destination); s.start();
    const f = t => { document.body.style.background = `rgb(${t / 10 | 0},0,0)`; requestAnimationFrame(f) };
    requestAnimationFrame(f);
}
</script>";

/// A folder for a test's files, empty.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("manchego_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

/// Frames, audio and video of one recording; the duration is the audio's.
#[test]
fn an_intro_is_recorded() {
    if find_browser(None).is_err() {
        return println!("Not tested: no browser");
    }
    let dir = folder("recorded");
    let video = check_ffmpeg().is_ok().then(|| dir.join("intro.mp4"));
    let cfg = ExportConfig { width: 320, height: 200, fps: 30.0, ..ExportConfig::default() };
    export(INTRO.as_bytes(), &cfg, &Request { dir: Some(dir.clone()), video: video.clone(), ..Request::default() }, &|| false).unwrap();
    let mut want = vec!["audio.wav", "frame_000000.png", "frame_000001.png", "frame_000002.png"];
    if let Some(v) = &video {
        want.push("intro.mp4");
        assert_eq!(&std::fs::read(v).unwrap()[4..8], b"ftyp");
    }
    assert_eq!(names(&dir), want);
    let read = |f: &str| std::fs::read(dir.join(f)).unwrap();
    let frames = ["frame_000000.png", "frame_000001.png", "frame_000002.png"].map(read);
    for f in &frames {
        // a PNG's first chunk has its size
        assert_eq!((&f[1..4], &f[16..20], &f[20..24]), (&b"PNG"[..], &320u32.to_be_bytes()[..], &200u32.to_be_bytes()[..]));
    }
    assert!(frames[0] != frames[1] && frames[1] != frames[2]);
    let wav = read("audio.wav");
    assert_eq!((wav_seconds(&wav), wav.len()), (Some(0.1), 44 + 4800 * 4));
    assert_eq!(f32::from_le_bytes(wav[44 + 2400 * 4..][..4].try_into().unwrap()), 0.5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_audio_alone() {
    if find_browser(None).is_err() {
        return println!("Not tested: no browser");
    }
    let dir = folder("audio_alone");
    let audio = Request { audio: Some(dir.join("a.wav")), ..Request::default() };
    export(INTRO.as_bytes(), &ExportConfig::default(), &audio, &|| false).unwrap();
    assert_eq!(names(&dir), ["a.wav"]);
    let silent = ExportConfig { start: ExportStart::Click, ..ExportConfig::default() };
    assert_eq!(export(b"<html>silent", &silent, &audio, &|| false), Err("--audio: the intro made no audio to write".into()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Executable graphics: the picture is of the last frame the page asked for.
#[test]
fn a_picture() {
    if find_browser(None).is_err() {
        return println!("Not tested: no browser");
    }
    let page = |last: u32| {
        format!(
            "<html><body><script>n=0;f=()=>{{document.body.style.background=`rgb(${{++n*40}},0,0)`;n<{last}&&requestAnimationFrame(f)}};requestAnimationFrame(f)</script>"
        )
    };
    let dir = folder("picture");
    let picture = |name: &str, last: u32, duration: Option<f64>| {
        let cfg =
            ExportConfig { kind: ExportType::ExecutableGraphics, width: 64, height: 64, fps: 10.0, duration, ..ExportConfig::default() };
        export(page(last).as_bytes(), &cfg, &Request { dir: Some(dir.clone()), name: name.into(), ..Request::default() }, &|| false)
            .unwrap();
        std::fs::read(dir.join(format!("{name}.png"))).unwrap()
    };
    let three = picture("three", 3, None);
    assert!(three == picture("three_again", 3, None) && three != picture("five", 5, None));
    // cut off by the duration: some of the five
    assert!(picture("cut", 5, Some(0.1)) != picture("five", 5, None));
    assert_eq!(names(&dir), ["cut.png", "five.png", "three.png", "three_again.png"]);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The shim's clock, frames, timers and random numbers.
#[test]
fn the_shim_keeps_the_time() {
    let cfg = ExportConfig { fps: 10.0, ..ExportConfig::default() };
    let page = r"<html><script>
        const seen = [], ticks = [], late = [];
        const first = [Math.random(), Math.random()];
        const f = t => { seen.push([t, performance.now()]); requestAnimationFrame(f) };
        requestAnimationFrame(f);
        cancelAnimationFrame(requestAnimationFrame(() => seen.push('cancelled')));
        const every = setInterval(x => ticks.push(x), 25, 'tick');
        setTimeout(() => late.push('150 ms'), 150);
        clearTimeout(setTimeout(() => late.push('cleared'), 10));
        const d = Date.now();
    </script>";
    let Some(mut tab) = Tab::open(&String::from_utf8(instrument(page.as_bytes(), &cfg)).unwrap()) else { return };
    // the clock stands until the start, and a page is never at 0 ms
    assert_eq!(tab.eval("__mx.preroll()"), json!(false));
    assert_eq!(
        tab.eval("__mx.preroll().then(() => [seen.splice(0), ticks.length, late.length])"),
        json!([[[1000, 1000], [1000, 1000]], 0, 0])
    );
    tab.eval("__mx.begin()");
    assert_eq!(tab.eval("__mx.preroll()"), json!(true));
    tab.eval("seen.splice(0)");
    // a frame at 10 fps: 100 ms, in which the interval of 25 ms falls due four times
    assert_eq!(
        tab.eval("__mx.frame(1).then(() => [seen, ticks.splice(0), late, Date.now() - d])"),
        json!([[[1100, 1100]], ["tick", "tick", "tick", "tick"], [], 100])
    );
    assert_eq!(tab.eval("clearInterval(every), __mx.frame(2).then(() => [seen.length, ticks, late])"), json!([2, [], ["150 ms"]]));
    // the same random numbers in every run
    assert_eq!(tab.eval("first.map(x => x.toFixed(6))"), json!(["0.627074", "0.002736"]));
    // a callback that throws is reported, and the others run
    tab.eval("requestAnimationFrame(() => { throw Error('a test') }), __mx.frame(3)");
    let errors = tab.eval("__mx.takeErrors()");
    assert!(errors.as_array().unwrap().len() == 1 && errors[0].as_str().unwrap().contains("a test"), "{errors}");
    assert_eq!(tab.eval("[seen.length, __mx.takeErrors()]"), json!([3, []]));
    assert_eq!(tab.eval("__mx.upload('/audio')"), json!("none"));
}
