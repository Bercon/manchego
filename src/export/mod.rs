//! `--export` / `--video`: the built page recorded at a fixed frame rate, deterministically.
//!
//! The page gets the shim (shim.js) in front: a virtual clock that only moves when we say, and
//! the intro's audio caught as a WAV file. Manchego serves the page on localhost, starts Chrome
//! (headless unless `headed`) with its DevTools port, and drives it over the DevTools Protocol
//! (cdp.rs): a click to start, rounds of frame callbacks until the intro starts its audio, then
//! per frame one round at the frame's time and a screenshot of the page as Chrome draws it (the
//! canvas and the HTML over it). The screenshots become PNG files or go to ffmpeg (from PATH)
//! with the audio. The audio is kept whole; the video ends at `duration`.
//!
//! Executable graphics: rounds until the page stops asking for frames (or `duration` is up),
//! then one picture.

#[cfg(test)]
mod browser_tests;
mod cdp;

#[cfg(test)]
pub(crate) use browser_tests::Tab;

use crate::project::{ExportConfig, ExportStart, ExportType};
use base64::Engine;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

const SHIM: &str = include_str!("shim.js");

/// What to record and where.
#[derive(Clone, Debug, Default)]
pub struct Request {
    /// PNG frames and the audio (intro), or the picture (executable graphics), in this folder
    pub dir: Option<PathBuf>,
    /// the video file (.mp4, .mkv or .mov), made by ffmpeg
    pub video: Option<PathBuf>,
    /// a visible browser window instead of a headless one
    pub headed: bool,
    /// the browser (default: Chrome or Edge where they usually are, or on PATH)
    pub chrome: Option<PathBuf>,
    /// the file name for the picture of executable graphics (without .png)
    pub name: String,
    /// the audio as a WAV here (instead of dir/audio.wav or beside the video); alone (no dir, no
    /// video) the export ends once the intro has made its audio, without running any frame
    pub audio: Option<PathBuf>,
    /// no audio: none written, none in the video
    pub no_audio: bool,
    /// only these frames, as PNGs into dir (sorted, no repeats): the intro still runs every
    /// frame up to the last, but nothing else is captured or written (no audio, no video)
    pub frames: Option<Vec<u64>>,
}

/// --export-frames: frame numbers (30) or times in seconds (2.5s, the frame shown then),
/// separated by commas; sorted, without repeats.
pub fn parse_frames(list: &str, fps: f64) -> Result<Vec<u64>> {
    let mut frames = Vec::new();
    for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let k = match item.strip_suffix('s') {
            Some(secs) => match secs.parse::<f64>() {
                Ok(s) if s >= 0.0 && s.is_finite() => (s * fps + 1e-9).floor() as u64,
                _ => return Err(format!("--export-frames: {item} is not a time (2.5s)")),
            },
            None => item.parse::<u64>().map_err(|_| format!("--export-frames: {item} is not a frame number (or a time: 2.5s)"))?,
        };
        frames.push(k);
    }
    if frames.is_empty() {
        return Err("--export-frames: no frames given (30,60,2.5s)".into());
    }
    frames.sort_unstable();
    frames.dedup();
    Ok(frames)
}

/// The page with the shim in front.
fn instrument(page: &[u8], cfg: &ExportConfig) -> Vec<u8> {
    let clock = serde_json::to_value(cfg.clock).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let config = format!("{{fps:{},clock:'{clock}'}}", cfg.fps);
    let shim = SHIM.replace("__MX_CONFIG__", &config);
    let mut out = format!("<script>{shim}</script>").into_bytes();
    out.extend_from_slice(page);
    out
}

/// Records the page as cfg and req say; prints its progress.
pub fn export(page: &[u8], cfg: &ExportConfig, req: &Request, stop: &dyn Fn() -> bool) -> Result<()> {
    check(cfg, req)?;
    let video_args = req.video.as_deref().map(video_args).transpose()?;
    if video_args.is_some() {
        check_ffmpeg()?;
    }
    if let Some(d) = &req.dir {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let (server, _browser, mut page) = open(instrument(page, cfg), cfg, req)?;
    wait_for(&mut page, "!!window.__mx", 30)?;
    start_intro(&mut page, cfg, stop)?;
    if cfg.kind == ExportType::ExecutableGraphics {
        return export_picture(&mut page, cfg, req, stop);
    }
    let audio = export_audio(&mut page, &server, cfg, req)?;
    if let Some(frames) = &req.frames {
        return export_frames(&mut page, cfg, req.dir.as_ref().unwrap(), frames, stop);
    }
    if req.dir.is_none() && req.video.is_none() {
        // --audio alone: no frame to run
        return if audio.made { Ok(()) } else { Err("--audio: the intro made no audio to write".into()) };
    }
    let seconds =
        cfg.duration.or(audio.seconds).ok_or("export: no duration (export.duration or --export.duration) and no audio to take it from")?;
    export_all_frames(&mut page, cfg, req, video_args.as_deref(), audio.path.as_deref(), seconds, stop)
}

/// Refuses a request whose parts don't go together.
fn check(cfg: &ExportConfig, req: &Request) -> Result<()> {
    if cfg.kind == ExportType::ExecutableGraphics && (req.video.is_some() || req.audio.is_some() || req.no_audio) {
        return Err("--video, --audio, --no-audio: executable graphics give one picture (--export DIR)".into());
    }
    if req.dir.is_none() && req.video.is_none() && req.audio.is_none() {
        return Err("export: nothing to write (--export DIR, --video FILE and/or --audio FILE)".into());
    }
    if req.no_audio && (req.audio.is_some() || req.frames.is_some()) {
        return Err("--no-audio with --audio or --export-frames (which writes no audio)".into());
    }
    if let Some(a) = &req.audio
        && !a.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"))
    {
        return Err(format!("--audio {}: the audio is written as a .wav", a.display()));
    }
    if req.frames.is_some() && (req.dir.is_none() || req.video.is_some() || cfg.kind == ExportType::ExecutableGraphics) {
        return Err("--export-frames: an intro's frames as PNGs into --export DIR (no --video, not executable graphics)".into());
    }
    Ok(())
}

/// The page served, and opened in a browser of its own; it stays open as long as both are kept.
fn open(html: Vec<u8>, cfg: &ExportConfig, req: &Request) -> Result<(Server, Browser, cdp::Page)> {
    let server = Server::start(html)?;
    let browser = Browser::launch(req, cfg)?;
    let mut page = browser.page()?;
    page.call("Runtime.enable", serde_json::json!({}))?;
    page.call("Page.enable", serde_json::json!({}))?;
    page.call(
        "Emulation.setDeviceMetricsOverride",
        serde_json::json!({"width": cfg.width, "height": cfg.height, "deviceScaleFactor": 1, "mobile": false}),
    )?;
    page.call("Page.navigate", serde_json::json!({"url": server.url("/")}))?;
    wait_for(&mut page, "document.readyState == 'complete' && location.href != 'about:blank'", 30)?;
    // a software renderer (SwiftShader) would be slow and may draw differently
    let gpu = page.eval(
        "(()=>{const g=document.createElement('canvas').getContext('webgl'),e=g&&g.getExtension('WEBGL_debug_renderer_info');return e?g.getParameter(e.UNMASKED_RENDERER_WEBGL):'no WebGL'})()",
    )?;
    println!("Export: GPU {}", gpu.as_str().unwrap_or("?"));
    Ok((server, browser, page))
}

/// Clicks, and runs the page until the intro starts.
fn start_intro(page: &mut cdp::Page, cfg: &ExportConfig, stop: &dyn Fn() -> bool) -> Result<()> {
    // the click that starts most intros, in the middle of the viewport
    for kind in ["mousePressed", "mouseReleased"] {
        page.call(
            "Input.dispatchMouseEvent",
            serde_json::json!({"type": kind, "x": cfg.width / 2, "y": cfg.height / 2, "button": "left", "clickCount": 1}),
        )?;
    }
    if cfg.kind == ExportType::ExecutableGraphics || cfg.start == ExportStart::Click {
        page.eval("__mx.begin()")?;
    }
    // before the start: rounds at a standing clock until the intro starts its audio
    let began = Instant::now();
    while !page.eval("__mx.preroll()")?.as_bool().unwrap_or(false) {
        report_errors(page)?;
        if stop() {
            return Err("export: stopped before the intro started".into());
        }
        if began.elapsed() > Duration::from_secs(300) {
            return Err("export: the intro didn't start its audio in 300 s (no audio? set export.start: click)".into());
        }
    }
    report_errors(page)?;
    println!("Export: started after {:.1} s of preparation", began.elapsed().as_secs_f64());
    Ok(())
}

/// Executable graphics: frames until the page asks for no more, then its picture.
fn export_picture(page: &mut cdp::Page, cfg: &ExportConfig, req: &Request, stop: &dyn Fn() -> bool) -> Result<()> {
    let most = cfg.duration.map_or(u64::MAX, |d| (d * cfg.fps).ceil() as u64);
    let mut k = 0;
    loop {
        let left = page.eval(&format!("__mx.frame({k})"))?.as_u64().unwrap_or(0);
        report_errors(page)?;
        k += 1;
        if left == 0 || k >= most || stop() {
            break;
        }
        if k % 600 == 0 {
            println!("Export: {k} frames rendered");
        }
    }
    let png = page.screenshot()?;
    let path = req.dir.as_ref().unwrap().join(format!("{}.png", req.name));
    write(&path, &png)?;
    let why = if k >= most {
        "duration up"
    } else if stop() {
        "stopped"
    } else {
        "it stopped asking for frames"
    };
    println!("Export: wrote {} after {k} frames ({why})", path.display());
    Ok(())
}

/// What there is of the intro's audio.
struct Audio {
    made: bool,
    seconds: Option<f64>,
    /// the file, if one is written
    path: Option<PathBuf>,
}

/// Takes the intro's audio from the page and writes it where the request has it.
fn export_audio(page: &mut cdp::Page, server: &Server, cfg: &ExportConfig, req: &Request) -> Result<Audio> {
    // the audio: taken unless nothing needs it (--export-frames without --audio; --no-audio
    // with a duration: with none, its length is the duration)
    let take = if req.frames.is_some() { req.audio.is_some() } else { !req.no_audio || cfg.duration.is_none() };
    let (kind, audio) = if take {
        let kind = page.eval(&format!("__mx.upload({:?})", server.url("/audio")))?;
        (kind, server.audio.lock().unwrap().take())
    } else {
        (serde_json::Value::Null, None)
    };
    let seconds = audio.as_deref().and_then(wav_seconds);
    let path = match &audio {
        Some(_) if req.no_audio => {
            println!("Export: the audio left out (--no-audio)");
            None
        }
        Some(bytes) => {
            let path = match (&req.audio, &req.dir, &req.video) {
                (Some(a), _, _) => a.clone(),
                (None, Some(d), _) => d.join("audio.wav"),
                (None, None, Some(v)) => v.with_extension("wav"),
                _ => unreachable!(),
            };
            write(&path, bytes)?;
            println!(
                "Export: wrote {} ({}, {})",
                path.display(),
                kind.as_str().unwrap_or("?"),
                seconds.map_or("length unknown".to_string(), |s| format!("{s:.2} s"))
            );
            Some(path)
        }
        None if take => {
            println!("Export: the intro has no audio");
            None
        }
        None => None,
    };
    Ok(Audio { made: audio.is_some(), seconds, path })
}

/// Every frame of `seconds`: as PNGs, to ffmpeg, or both.
fn export_all_frames(
    page: &mut cdp::Page,
    cfg: &ExportConfig,
    req: &Request,
    video_args: Option<&[&str]>,
    audio: Option<&Path>,
    seconds: f64,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    let frames = (seconds * cfg.fps - 1e-9).ceil().max(1.0) as u64;
    println!("Export: {frames} frames, {seconds} s at {} fps, {}x{}", cfg.fps, cfg.width, cfg.height);

    let mut ffmpeg = match (&req.video, video_args) {
        (Some(v), Some(args)) => Some(start_ffmpeg(v, args, cfg.fps, audio)?),
        _ => None,
    };
    let t = Instant::now();
    let mut last = Instant::now();
    let mut done = 0;
    for k in 0..frames {
        if stop() {
            println!("Export: stopped at frame {k}");
            break;
        }
        page.eval(&format!("__mx.frame({k})"))?;
        report_errors(page)?;
        let png = page.screenshot()?;
        if let Some(d) = &req.dir {
            write(&d.join(format!("frame_{k:06}.png")), &png)?;
        }
        if let Some(f) = &mut ffmpeg {
            let stdin = f.stdin.as_mut().unwrap();
            stdin.write_all(&png).map_err(|e| format!("ffmpeg stopped taking frames: {e}"))?;
        }
        done = k + 1;
        if last.elapsed() > Duration::from_secs(2) {
            last = Instant::now();
            let rate = done as f64 / t.elapsed().as_secs_f64();
            println!("Export: frame {done}/{frames} ({rate:.1} frames/s, {:.0} s left)", (frames - done) as f64 / rate);
        }
    }
    if let Some(mut f) = ffmpeg {
        drop(f.stdin.take());
        let status = f.wait().map_err(|e| format!("ffmpeg: {e}"))?;
        if !status.success() {
            return Err(format!("ffmpeg failed ({status})"));
        }
        println!("Export: wrote {}", req.video.as_ref().unwrap().display());
    }
    if let Some(d) = &req.dir {
        println!("Export: wrote {done} frames to {}", d.display());
    }
    println!("Export took {:.0} s ({:.1} frames/s)", t.elapsed().as_secs_f64(), done as f64 / t.elapsed().as_secs_f64().max(1e-9));
    Ok(())
}

/// --export-frames: every frame run up to the last one asked for, only those captured.
fn export_frames(page: &mut cdp::Page, cfg: &ExportConfig, dir: &Path, frames: &[u64], stop: &dyn Fn() -> bool) -> Result<()> {
    let last_frame = *frames.last().unwrap();
    println!(
        "Export: {} frames of the first {} ({:.2} s at {} fps), {}x{}",
        frames.len(),
        last_frame + 1,
        (last_frame + 1) as f64 / cfg.fps,
        cfg.fps,
        cfg.width,
        cfg.height
    );
    let t = Instant::now();
    let mut last = Instant::now();
    let mut wanted = frames.iter().peekable();
    for k in 0..=last_frame {
        if stop() {
            println!("Export: stopped at frame {k}");
            break;
        }
        page.eval(&format!("__mx.frame({k})"))?;
        report_errors(page)?;
        if wanted.peek() == Some(&&k) {
            wanted.next();
            let path = dir.join(format!("frame_{k:06}.png"));
            write(&path, &page.screenshot()?)?;
            println!("Export: wrote {} ({:.3} s)", path.display(), k as f64 / cfg.fps);
        } else if last.elapsed() > Duration::from_secs(2) {
            last = Instant::now();
            println!("Export: frame {k}/{last_frame}");
        }
    }
    println!("Export took {:.1} s", t.elapsed().as_secs_f64());
    Ok(())
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn wait_for(page: &mut cdp::Page, cond: &str, secs: u64) -> Result<()> {
    let began = Instant::now();
    while !page.eval(cond)?.as_bool().unwrap_or(false) {
        if began.elapsed() > Duration::from_secs(secs) {
            return Err(format!("export: the page didn't load in {secs} s"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// The page's errors so far, printed (and the console's errors, which cdp prints as they come).
fn report_errors(page: &mut cdp::Page) -> Result<()> {
    if let Some(errors) = page.eval("__mx.takeErrors()")?.as_array() {
        for e in errors {
            eprintln!("Export: page error: {}", e.as_str().unwrap_or("?"));
        }
    }
    Ok(())
}

/// A WAV file's length in seconds (its data chunk over its byte rate).
fn wav_seconds(b: &[u8]) -> Option<f64> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let u32_at = |k: usize| b.get(k..k + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let (mut k, mut rate) = (12, None);
    while k + 8 <= b.len() {
        let size = u32_at(k + 4)? as usize;
        match &b[k..k + 4] {
            b"fmt " => rate = u32_at(k + 16),
            b"data" => {
                // a streamed WAV may leave the size unset: the rest of the file
                let size = if size == 0 || size == u32::MAX as usize { b.len() - k - 8 } else { size.min(b.len() - k - 8) };
                return rate.filter(|&r| r > 0).map(|r| size as f64 / r as f64);
            }
            _ => {}
        }
        k += 8 + size + size % 2;
    }
    None
}

// ---- ffmpeg

/// The encoding arguments for the video file's kind.
fn video_args(path: &Path) -> Result<Vec<&'static str>> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let video = ["-c:v", "libx264", "-preset", "slow", "-crf", "16", "-pix_fmt", "yuv420p"];
    let audio: &[&str] = match ext.as_str() {
        "mp4" | "mov" => &["-c:a", "aac", "-b:a", "320k"],
        "mkv" => &["-c:a", "flac"],
        _ => return Err(format!("--video {}: a .mp4, .mkv or .mov file", path.display())),
    };
    Ok(video.iter().chain(audio).copied().collect())
}

fn check_ffmpeg() -> Result<()> {
    match Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err("--video needs ffmpeg on the PATH (https://ffmpeg.org); --export DIR writes PNG frames without it".into()),
    }
}

/// ffmpeg reading PNG frames from its stdin; the audio, whole, from its file.
fn start_ffmpeg(out: &Path, args: &[&str], fps: f64, audio: Option<&Path>) -> Result<Child> {
    let mut c = Command::new("ffmpeg");
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "image2pipe", "-framerate", &fps.to_string(), "-c:v", "png", "-i", "-"]);
    if let Some(a) = audio {
        c.arg("-i").arg(a);
    }
    c.args(args);
    if audio.is_none() {
        c.arg("-an");
    }
    c.arg(out);
    c.stdin(Stdio::piped()).spawn().map_err(|e| format!("ffmpeg: {e}"))
}

// ---- the page's server

/// Serves the page at / and takes the audio at /audio, on localhost.
struct Server {
    port: u16,
    audio: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Server {
    fn start(page: Vec<u8>) -> Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("export server: {e}"))?;
        let port = listener.local_addr().unwrap().port();
        let audio = Arc::new(Mutex::new(None));
        let (page, audio2) = (Arc::new(page), audio.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (page, audio) = (page.clone(), audio2.clone());
                std::thread::spawn(move || {
                    let _ = serve(stream, &page, &audio);
                });
            }
        });
        Ok(Server { port, audio })
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

/// Reads HTTP headers to their end (an empty line, or the connection's end): the Content-Length, 0
/// without one.
fn content_length(r: &mut impl BufRead) -> std::io::Result<usize> {
    let mut length = 0;
    loop {
        let mut h = String::new();
        r.read_line(&mut h)?;
        if h.trim().is_empty() {
            return Ok(length);
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
}

fn serve(stream: TcpStream, page: &[u8], audio: &Mutex<Option<Vec<u8>>>) -> std::io::Result<()> {
    let mut r = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let length = content_length(&mut r)?;
    let mut w = stream;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (status, kind, body): (&str, &str, &[u8]) = match (method, path) {
        ("GET", "/") => ("200 OK", "text/html; charset=utf-8", page),
        ("POST", "/audio") => {
            let mut b = vec![0; length];
            r.read_exact(&mut b)?;
            *audio.lock().unwrap() = Some(b);
            ("200 OK", "text/plain", b"ok")
        }
        _ => ("404 Not Found", "text/plain", b"not found"),
    };
    write!(
        w,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    w.write_all(body)?;
    w.flush()
}

// ---- the browser

struct Browser {
    child: Child,
    port: u16,
    profile: PathBuf,
}

/// A folder for a browser's profile, another for each. (By the clock alone two launched in one tick of
/// it had one profile, which made them one browser: each waited for the page of the other.)
fn new_profile() -> PathBuf {
    static LAUNCHED: AtomicU32 = AtomicU32::new(0);
    let k = LAUNCHED.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("manchego-export-{}-{nanos}-{k}", std::process::id()))
}

impl Browser {
    fn launch(req: &Request, cfg: &ExportConfig) -> Result<Browser> {
        let exe = find_browser(req.chrome.as_deref())?;
        let profile = new_profile();
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile).map_err(|e| format!("{}: {e}", profile.display()))?;
        let mut c = Command::new(&exe);
        c.arg("--remote-debugging-port=0").arg(format!("--user-data-dir={}", profile.display())).args([
            "--no-first-run", "--no-default-browser-check", "--disable-background-timer-throttling",
            "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--hide-scrollbars", "--mute-audio",
            "--autoplay-policy=no-user-gesture-required", "--force-device-scale-factor=1", "--enable-unsafe-webgpu",
        ]);
        c.arg(format!("--window-size={},{}", cfg.width, cfg.height));
        if !req.headed {
            c.arg("--headless=new");
        }
        c.arg("about:blank").stdout(Stdio::null()).stderr(Stdio::null());
        let child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let mut b = Browser { child, port: 0, profile };
        // Chrome writes its DevTools port to the profile
        let file = b.profile.join("DevToolsActivePort");
        let began = Instant::now();
        loop {
            if let Some(p) = std::fs::read_to_string(&file).ok().and_then(|t| t.lines().next()?.trim().parse().ok()) {
                b.port = p;
                break;
            }
            if began.elapsed() > Duration::from_secs(30) {
                return Err(format!("{}: no DevTools port after 30 s", exe.display()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("Export: {} ({})", exe.display(), if req.headed { "headed" } else { "headless" });
        Ok(b)
    }

    /// The first page target.
    fn page(&self) -> Result<cdp::Page> {
        let list = http_get(self.port, "/json/list")?;
        let targets: serde_json::Value = serde_json::from_str(&list).map_err(|e| format!("DevTools /json/list: {e}"))?;
        let url = targets
            .as_array()
            .and_then(|a| a.iter().find(|t| t["type"] == "page"))
            .and_then(|t| t["webSocketDebuggerUrl"].as_str())
            .ok_or("DevTools: no page")?;
        cdp::Page::connect(url)
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Chrome may hold the profile a moment longer
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn http_get(port: u16, path: &str) -> Result<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("DevTools: {e}"))?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    // Chrome keeps the connection open: the body by its Content-Length
    let mut r = BufReader::new(s);
    let length = content_length(&mut r).map_err(|e| e.to_string())?;
    let mut body = vec![0; length];
    r.read_exact(&mut body).map_err(|e| format!("DevTools {path}: {e}"))?;
    String::from_utf8(body).map_err(|e| e.to_string())
}

/// The browser: the given one, else Chrome or Edge where they are installed, else on PATH.
fn find_browser(given: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = given {
        return if p.exists() { Ok(p.to_path_buf()) } else { Err(format!("--chrome {}: no such file", p.display())) };
    }
    if let Some(p) = std::env::var_os("CHROME").map(PathBuf::from).filter(|p| p.exists()) {
        return Ok(p);
    }
    let mut places: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            places.push(PathBuf::from(&base).join("Google/Chrome/Application/chrome.exe"));
            places.push(PathBuf::from(&base).join("Microsoft/Edge/Application/msedge.exe"));
        }
    }
    places.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
    if let Some(p) = places.into_iter().find(|p| p.exists()) {
        return Ok(p);
    }
    for name in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome"] {
        if Command::new(name).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
            return Ok(name.into());
        }
    }
    Err("export: no Chrome found (--chrome PATH or the CHROME environment variable)".into())
}

/// The screenshot's PNG bytes from DevTools' base64.
fn decode_png(data: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| format!("DevTools screenshot: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_lengths() {
        let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&[1, 0, 2, 0]);
        b.extend_from_slice(&48000u32.to_le_bytes());
        b.extend_from_slice(&(48000u32 * 4).to_le_bytes());
        b.extend_from_slice(&[4, 0, 16, 0]);
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(48000u32 * 4 * 3).to_le_bytes());
        b.resize(b.len() + 48000 * 4 * 3, 0);
        assert_eq!(wav_seconds(&b), Some(3.0));
        assert_eq!(wav_seconds(b"nope"), None);
    }

    #[test]
    fn the_shim_goes_first() {
        let page = instrument(b"<html>x", &ExportConfig::default());
        let text = String::from_utf8(page).unwrap();
        assert_eq!(parse_frames("300, 30,60,30,0.5s,1s", 60.0), Ok(vec![30, 60, 300]));
        assert_eq!(parse_frames("2.5s,1", 30.0), Ok(vec![1, 75]));
        assert!(parse_frames("", 60.0).is_err() && parse_frames("x", 60.0).is_err() && parse_frames("-1s", 60.0).is_err());
        assert!(text.starts_with("<script>") && text.ends_with("</script><html>x") && text.contains("{fps:60,clock:'chrome'}"));
    }

    #[test]
    fn a_profile_for_each_browser() {
        // (many in one tick)
        let made: std::collections::HashSet<_> = (0..1000).map(|_| new_profile()).collect();
        assert_eq!(made.len(), 1000);
    }

    #[test]
    fn video_kinds() {
        assert!(video_args(Path::new("a.mp4")).unwrap().contains(&"aac"));
        assert!(video_args(Path::new("a.MKV")).unwrap().contains(&"flac"));
        assert!(video_args(Path::new("a.avi")).is_err());
    }

    /// Requests that don't go together are refused before anything is written or started.
    #[test]
    fn refused_requests() {
        let folder = std::env::temp_dir().join(format!("manchego_export_refused_{}", std::process::id()));
        let intro = ExportConfig::default();
        let picture = ExportConfig { kind: ExportType::ExecutableGraphics, ..ExportConfig::default() };
        let dir = Request { dir: Some(folder.clone()), ..Request::default() };
        let audio = |file: &str| Request { audio: Some(file.into()), ..Request::default() };
        let video = |file: &str| Request { video: Some(file.into()), ..Request::default() };
        let frames = Some(vec![1]);
        for (cfg, req, message) in [
            (&intro, Request::default(), "nothing to write"),
            (&picture, Request { video: Some("a.mp4".into()), ..dir.clone() }, "executable graphics give one picture"),
            (&picture, Request { no_audio: true, ..dir.clone() }, "executable graphics give one picture"),
            (&picture, Request { frames: frames.clone(), ..dir.clone() }, "--export-frames: an intro's frames"),
            (&intro, Request { no_audio: true, ..audio("a.wav") }, "--no-audio with --audio"),
            (&intro, Request { no_audio: true, frames: frames.clone(), ..dir.clone() }, "--no-audio with --audio"),
            (&intro, audio("a.mp3"), "the audio is written as a .wav"),
            (&intro, Request { frames: frames.clone(), ..audio("a.wav") }, "--export-frames: an intro's frames"),
            (&intro, Request { frames, dir: dir.dir.clone(), ..video("a.mp4") }, "--export-frames: an intro's frames"),
            (&intro, Request { dir: dir.dir, ..video("a.avi") }, "a .mp4, .mkv or .mov file"),
        ] {
            let e = export(b"<html>", cfg, &req, &|| false).unwrap_err();
            assert!(e.contains(message), "{req:?}: {e}");
        }
        assert!(!folder.exists());
    }

    #[test]
    fn a_given_browser_has_to_exist() {
        let here = std::env::current_exe().unwrap();
        assert_eq!(find_browser(Some(&here)), Ok(here.clone()));
        assert!(find_browser(Some(&here.join("nothing"))).unwrap_err().ends_with("no such file"));
    }

    /// The page's server: the page, the audio it takes, and nothing else.
    #[test]
    fn the_server() {
        let server = Server::start(b"<html>page".to_vec()).unwrap();
        assert_eq!(http_get(server.port, "/"), Ok("<html>page".into()));
        assert_eq!(http_get(server.port, "/favicon.ico"), Ok("not found".into()));
        assert!(server.audio.lock().unwrap().is_none());
        let mut s = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        s.write_all(b"POST /audio HTTP/1.1\r\ncontent-length: 4\r\n\r\nRIFF").unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n") && answer.ends_with("\r\n\r\nok"), "{answer}");
        assert_eq!(server.audio.lock().unwrap().take().unwrap(), b"RIFF");
    }

    /// A page of a DevTools that isn't a browser: `answer` gives the result (or the whole message,
    /// with "error" in it) for each method and expression. Events come before every answer.
    fn fake_page(answer: impl Fn(&str, &str) -> serde_json::Value + Send + 'static) -> cdp::Page {
        use serde_json::{Value, json};
        use tungstenite::Message;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut ws = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            while let Ok(Message::Text(t)) = ws.read() {
                let asked: Value = serde_json::from_str(t.as_str()).unwrap();
                let mut said = answer(asked["method"].as_str().unwrap(), asked["params"]["expression"].as_str().unwrap_or(""));
                if said.get("error").is_none() {
                    said = json!({ "result": said });
                }
                said["id"] = asked["id"].clone();
                for m in [
                    json!({"method": "Runtime.exceptionThrown", "params": {"exceptionDetails": {"text": "a test's exception"}}}),
                    json!({"method": "Runtime.consoleAPICalled", "params": {"type": "error", "args": [{"value": "a test's error"}, {"description": "x"}]}}),
                    said,
                ] {
                    if ws.send(Message::text(m.to_string())).is_err() {
                        return;
                    }
                }
            }
        });
        cdp::Page::connect(&format!("ws://127.0.0.1:{port}/devtools/page/1")).unwrap()
    }

    #[test]
    fn devtools_answers() {
        use serde_json::json;
        let mut page = fake_page(|method, expression| match (method, expression) {
            ("Runtime.evaluate", "1+1") => json!({"result": {"value": 2}}),
            ("Runtime.evaluate", "x") => {
                json!({"exceptionDetails": {"text": "Uncaught", "exception": {"description": "ReferenceError: x"}}})
            }
            ("Page.captureScreenshot", _) => json!({"data": "UE5H"}),
            _ => json!({"error": {"message": "no such method"}}),
        });
        assert_eq!(page.eval("1+1"), Ok(json!(2)));
        assert_eq!(page.eval("x"), Err("export: x: ReferenceError: x".into()));
        assert_eq!(page.screenshot(), Ok(b"PNG".to_vec()));
        assert_eq!(page.call("Nothing.here", json!({})), Err("DevTools Nothing.here: no such method".into()));
        assert!(decode_png("*").is_err());
        assert!(cdp::Page::connect("http://127.0.0.1").is_err_and(|e| e.contains("not a ws:// URL")));
    }

    /// --export-frames runs every frame up to the last asked for, and writes only those.
    #[test]
    fn only_the_frames_asked_for() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("manchego_export_frames_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let seen = ran.clone();
        let mut page = fake_page(move |method, expression| {
            if expression.starts_with("__mx.frame") {
                seen.lock().unwrap().push(expression.to_string());
            }
            match (method, expression) {
                ("Page.captureScreenshot", _) => json!({"data": "UE5H"}),
                (_, "__mx.takeErrors()") => json!({"result": {"value": ["a test's page error"]}}),
                _ => json!({"result": {"value": true}}),
            }
        });
        wait_for(&mut page, "ready", 1).unwrap();
        export_frames(&mut page, &ExportConfig::default(), &dir, &[1, 3], &|| false).unwrap();
        assert_eq!(*ran.lock().unwrap(), ["__mx.frame(0)", "__mx.frame(1)", "__mx.frame(2)", "__mx.frame(3)"]);
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        files.sort();
        assert_eq!(files, ["frame_000001.png", "frame_000003.png"]);
        // stopped at once: no frame runs
        export_frames(&mut page, &ExportConfig::default(), &dir, &[5], &|| true).unwrap();
        assert_eq!(ran.lock().unwrap().len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
