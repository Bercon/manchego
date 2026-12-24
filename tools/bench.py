"""What the benchmarks share (arms_bench, polish_bench, prune_bench, search_bench, encoder_probe): the
examples, step counts, a timed build and a results file that a rerun goes on from. Not a script.

Only the standard library; Python 3.9+.
"""

import csv
import re
import subprocess
import sys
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
    cmd = [str(exe), str(ROOT / "examples" / example), "--quiet", "--output.dir", str(out_dir)] + args
    began = time.perf_counter()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, env=env)
    wall = time.perf_counter() - began
    out = p.stdout + p.stderr
    m = re.search(r"final size (\d+) bytes", out)
    if p.returncode != 0 or not m:
        sys.exit(f"failed: {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return int(m.group(1)), wall, out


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
        self.writer.writerow(row)
        self.file.flush()
        self.rows.append({k: str(v) for k, v in row.items()})
