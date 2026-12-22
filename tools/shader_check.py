"""Compiles built intros' shaders in headless Chrome, and prints what it says of them.

  python tools/shader_check.py PAGE_OR_FOLDER... [--jobs N] [--seconds S] [--chrome PATH]

A page is a build's <name>_uncompressed.html; a folder stands for all of them under it (a build's
output, or an arms_bench.py --out). The page runs as it is, clicked once, with its WebGL and WebGPU
compile calls listened to. A line a page: ok, or its first errors. Exits with 1 if any page has an
error or never compiled a shader. The test suite doesn't start a browser, so run this on searched
builds after changing the passes or the search's moves.
"""

import argparse
import concurrent.futures
import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HOOK = """<script>(()=>{
const errors=[];let compiled=0,done=false;
const show=()=>navigator.sendBeacon(location.pathname,JSON.stringify([done,compiled,errors]));
addEventListener('error',e=>{errors.push('script: '+e.message);show()});
for(const C of [self.WebGLRenderingContext,self.WebGL2RenderingContext]){if(!C)continue;
  const P=C.prototype,link=P.linkProgram,compile=P.compileShader;
  P.compileShader=function(s){compile.call(this,s);compiled++;
    if(!this.getShaderParameter(s,this.COMPILE_STATUS))errors.push(this.getShaderInfoLog(s));show()};
  P.linkProgram=function(p){link.call(this,p);
    if(!this.getProgramParameter(p,this.LINK_STATUS))errors.push('link: '+this.getProgramInfoLog(p));show()}}
if(self.GPUDevice){const P=GPUDevice.prototype,make=P.createShaderModule;
  P.createShaderModule=function(d){const m=make.call(this,d);compiled++;show();
    this.addEventListener('uncapturederror',e=>{errors.push(e.error.message);show()});
    m.getCompilationInfo().then(i=>{for(const x of i.messages)if(x.type=='error')errors.push(x.message);show()});
    return m}}
setTimeout(()=>(document.querySelector('canvas')||document.body||document.documentElement).dispatchEvent(
  new MouseEvent('click',{bubbles:true})),500);
// a compile holds the page up, and this with it
setTimeout(()=>{done=true;show()},SECONDS*1000)})()</script>"""


# the most seconds a page may take
LONGEST = 60


def find_chrome():
    places = [Path(os.environ.get(v, "")) / "Google/Chrome/Application/chrome.exe" for v in ("ProgramFiles", "ProgramFiles(x86)", "LocalAppData")]
    return next((str(p) for p in places if p.is_file()), None) or shutil.which("google-chrome") or shutil.which("chromium")


class Pages(http.server.BaseHTTPRequestHandler):
    """Serves the pages by number, and takes what each says of its shaders so far."""

    pages, said, seconds = [], {}, 0

    def do_GET(self):
        name = self.path.strip("/")
        body = HOOK.replace("SECONDS", str(self.seconds)).encode() + self.pages[int(name)].read_bytes() if name.isdigit() else b""
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", "text/html;charset=utf-8")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        said = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        k = int(self.path.strip("/"))
        # (they may come out of order)
        self.said[k] = max(self.said.get(k, [False, 0, []]), said)
        self.send_response(204)
        self.end_headers()

    def log_message(self, *_):
        pass


def check(chrome, port, k):
    """(whether it got to the end, shaders compiled, errors) of page k."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        flags = ["--headless=new", f"--user-data-dir={folder}", "--no-first-run", "--autoplay-policy=no-user-gesture-required", "--mute-audio"]
        browser = subprocess.Popen([chrome, *flags, f"http://127.0.0.1:{port}/{k}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        until = time.monotonic() + LONGEST
        while not Pages.said.get(k, [False])[0] and time.monotonic() < until:
            time.sleep(0.1)
        browser.terminate()
        browser.wait()
    done, compiled, errors = Pages.said.get(k, [False, 0, []])
    return done, compiled, [" ".join(e.replace("\0", "").split()) for e in errors]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("paths", nargs="+", type=Path)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--seconds", type=float, default=4, help="how long each page runs, besides its compiling")
    ap.add_argument("--chrome", default=find_chrome())
    a = ap.parse_args()
    if not a.chrome:
        sys.exit("shader_check: no Chrome found (--chrome PATH)")
    pages = [p for x in a.paths for p in (sorted(x.rglob("*_uncompressed.html")) if x.is_dir() else [x])]
    if not pages:
        sys.exit("shader_check: no *_uncompressed.html there")
    Pages.pages, Pages.seconds = pages, a.seconds
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    bad = 0
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for page, (done, compiled, errors) in zip(pages, pool.map(lambda k: check(a.chrome, server.server_port, k), range(len(pages)))):
            fine = done and compiled and not errors
            bad += not fine
            if errors:
                says = f"{len(errors)} errors: {'; '.join(errors)[:300]}"
            else:
                says = f"ok, {compiled} shaders" if fine else "no shader compiled" if done else f"not done after {LONGEST} s"
            print(f"{page}: {says}", flush=True)
    print(f"{len(pages) - bad} of {len(pages)} pages fine")
    sys.exit(bad > 0)


if __name__ == "__main__":
    main()
