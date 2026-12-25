"""What the benchmarks share (arms_bench, polish_bench, prune_bench, search_bench, encoder_probe): the
examples, step counts, a timed build and a results file that a rerun goes on from. Not a script.

Only the standard library; Python 3.9+.
"""

import contextlib
import csv
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANCHEGO = ROOT / "target" / "release" / "manchego.exe"
EXAMPLES = ["kornell_box", "fluid_dynamics_101", "highway_4k", "core_critical", "newton_protocol",
            "virgo_1302", "knits_n_sips", "feenikslintu", "incendium"]
# the 4K intros: search experiments on resumed builds leave the two 1K intros out
EXAMPLES_4K = EXAMPLES[2:]


def count(text):
    """A step count as manchego takes it: 20000, 20k, 1.5m."""
    t = text.strip().lower()
    mult = 1
    if t.endswith("k"):
        t, mult = t[:-1], 1000
    elif t.endswith("m"):
        t, mult = t[:-1], 1000000
    return int(float(t) * mult)


def executable(path):
    """The path, or without its .exe where there is no such file (not Windows)."""
    p = Path(path)
    return p if p.exists() else p.with_suffix("")


def build(exe, example, out_dir, args, env=None):
    """One build of an example: (final size in bytes, wall seconds, its output). Exits if it fails."""
    return build_timed(exe, example, out_dir, args, env)[:3]


def build_timed(exe, example, out_dir, args, env=None):
    """`build`, and the build's processor seconds."""
    cmd = [str(exe), str(ROOT / "examples" / example), "--quiet", "--output.dir", str(out_dir)] + args
    began = time.perf_counter()
    p = subprocess.Popen(cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
    stdout, stderr = p.communicate()
    wall = time.perf_counter() - began
    out = stdout + stderr
    m = re.search(r"final size (\d+) bytes", out)
    if p.returncode != 0 or not m:
        sys.exit(f"failed: {' '.join(cmd)}\n{stdout}\n{stderr}")
    return int(m.group(1)), wall, out, cpu_seconds(p)


def cpu_seconds(process):
    """The processor time of a finished process in seconds, 0 where it isn't known (not Windows)."""
    if os.name != "nt":
        return 0.0
    import ctypes
    from ctypes import wintypes
    times = [wintypes.FILETIME() for _ in range(4)]
    handle = wintypes.HANDLE(int(process._handle))
    if not ctypes.windll.kernel32.GetProcessTimes(handle, *(ctypes.byref(t) for t in times)):
        return 0.0
    return sum((t.dwHighDateTime << 32) + t.dwLowDateTime for t in times[2:]) / 1e7


def locked(path):
    """The file at `path` opened and held by a system lock, or None where another holds it."""
    import msvcrt
    try:
        f = open(path, "a+b")
    except OSError:
        return None
    try:
        f.seek(0)
        msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
        return f
    except OSError:
        f.close()
        return None


def first_in_line(folder, ticket):
    """Whether no build came before the one of `ticket`. Tickets nobody holds any more are removed."""
    for other in sorted(folder.iterdir()):
        if other.name >= ticket.name:
            break
        f = locked(other)
        if f is None and other.exists():
            return False
        if f is not None:
            f.close()
            # (another build may be looking at it)
            with contextlib.suppress(OSError):
                other.unlink(missing_ok=True)
    return True


@contextlib.contextmanager
def machine_slot(slots=4):
    """Held while a build runs: at most `slots` builds at once on the machine, over every benchmark that
    asks, first come first served. The locks are the system's, so a benchmark that is stopped lets go of
    its own."""
    if os.name != "nt":
        yield
        return
    folder = Path(tempfile.gettempdir()) / "manchego_bench_slots"
    line = folder / "line"
    line.mkdir(parents=True, exist_ok=True)
    held = None
    while held is None:
        ticket = line / f"{time.time_ns():020}-{os.getpid()}-{threading.get_ident()}"
        held = locked(ticket)
    slot = None
    try:
        while slot is None:
            if first_in_line(line, ticket):
                slot = next((f for f in (locked(folder / str(i)) for i in range(slots)) if f), None)
            if slot is None:
                time.sleep(0.1)
    finally:
        held.close()
        with contextlib.suppress(OSError):
            ticket.unlink(missing_ok=True)
    try:
        yield
    finally:
        slot.close()


def stopwatch():
    """A function that gives the time since now, as `[ 1.25 h]`."""
    began = time.perf_counter()
    return lambda: f"[{(time.perf_counter() - began) / 3600:5.2f} h]"


class Results:
    """A benchmark's results.csv. `rows` holds the file's rows, every value as text; `open` and then
    `add` write each new one as it finishes, so a rerun can skip what is there."""

    def __init__(self, path, fields):
        self.path, self.fields = path, fields
        self.rows = []
        self.lock = threading.Lock()
        if path.exists():
            with path.open() as f:
                self.rows = list(csv.DictReader(f))

    def open(self):
        new = not self.path.exists()
        self.file = self.path.open("a", newline="")
        self.writer = csv.DictWriter(self.file, fieldnames=self.fields)
        if new:
            self.writer.writeheader()
            self.file.flush()

    def add(self, row):
        with self.lock:
            self.writer.writerow(row)
            self.file.flush()
            self.rows.append({k: str(v) for k, v in row.items()})
