"""Search benchmark: K seeds per configuration, one run after another, at equal steps.

    python tools/search_bench.py --project examples/incendium/manchego.yaml \
        --steps 300000 --seeds 1-10 --target 4020 --csv bench.csv \
        -c default: -c "restart:--experimental.restart 20000"

Each -c is NAME:ARGS (ARGS: extra manchego options, may be empty; a -e there overrides
the common --steps: to compare configs of different speed at equal wall time, give the slower one
fewer steps, from the steps/s the runs print). Every run uses all threads;
runs never overlap, so don't build or benchmark anything else meanwhile.

Per run (one CSV row): the config, the seed, the .cmd size, the search's best and its steps and
seconds, distinct pages/s, and the seconds until the search's best first reached --target (empty:
never; the polish may still reach it, then the run counts as a hit at its full time).

Per config it prints: n, mean, sd, min, max of the .cmd size, mean steps, the hit rate for
--target, and ERT, the expected search seconds to reach it (the time spent over all runs, the
hits up to their hit, divided by the hits). Configs after the first also get the paired
difference to the first (same seeds): mean, sd and how many seeds were smaller / equal / bigger.

Only the standard library; Python 3.9+.
"""

import argparse
import csv
import math
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIELDS = ["config", "args", "seed", "cmd", "search_best", "steps", "search_seconds", "wall_seconds", "distinct_per_s", "hit_seconds"]


def seeds(text):
    out = []
    for part in text.split(","):
        a, _, b = part.partition("-")
        out += list(range(int(a), int(b or a) + 1))
    return out


def binary():
    for name in ("manchego.exe", "manchego"):
        p = ROOT / "target" / "release" / name
        if p.exists():
            return p
    sys.exit("search_bench: build it first: cargo build --release")


def run(exe, project, steps, seed, extra, target, keep=None):
    """One run; keep: a path to copy its history CSV to."""
    with tempfile.TemporaryDirectory() as tmp:
        hist = Path(tmp) / "data" / "history.csv"
        # a config may set its own steps (e.g. to match another's wall time) or walks
        budget = [] if "--steps" in extra else ["--steps", str(steps)]
        if "--walks" not in extra:
            budget += ["--walks", "1"]
        cmd = [str(exe), project] + budget + ["--seed", str(seed), "--quiet", "--verbose",
               "--output.dir", tmp, "--debug", "history"] + extra
        began = time.perf_counter()
        p = subprocess.run(cmd, capture_output=True, text=True)
        wall = time.perf_counter() - began
        if p.returncode != 0:
            sys.exit(f"search_bench: {' '.join(cmd)}\n{p.stdout}{p.stderr}")
        out = p.stdout
        search = re.search(r"^Search: \d+ -> (\d+) bytes \((\d+) steps", out, re.M)
        size = re.search(r"\.cmd \((\d+) bytes", out)
        distinct = re.search(r"([\d.]+) distinct pages/s", out)
        rows = list(csv.DictReader(hist.open()))
        if keep:
            Path(keep).parent.mkdir(parents=True, exist_ok=True)
            Path(keep).write_bytes(hist.read_bytes())
    hit = None
    if target is not None:
        hit = next((float(r["seconds"]) for r in rows if int(r["best"]) <= target), None)
    return {
        "cmd": int(size.group(1)),
        "search_best": int(search.group(1)),
        "steps": int(search.group(2)),
        "search_seconds": float(rows[-1]["seconds"]),
        "wall_seconds": round(wall, 2),
        "distinct_per_s": float(distinct.group(1)) if distinct else "",
        "hit_seconds": "" if hit is None else hit,
    }


def summary(name, rows, target):
    sizes = [r["cmd"] for r in rows]
    sd = statistics.stdev(sizes) if len(sizes) > 1 else 0.0
    line = (f"{name:<16} n {len(sizes):>2}  mean {statistics.mean(sizes):7.1f} +- {sd:4.1f}  min {min(sizes)}  max {max(sizes)}"
            f"  steps {statistics.mean(r['steps'] for r in rows):7.0f}  wall {statistics.mean(r['wall_seconds'] for r in rows):5.1f} s"
            f"  {statistics.mean(r['steps'] / max(r['search_seconds'], 1e-9) for r in rows):6.0f} steps/s")
    if target is not None:
        hits, spent = 0, 0.0
        for r in rows:
            hit = r["hit_seconds"]
            if hit != "":
                hits, spent = hits + 1, spent + float(hit)
            elif r["cmd"] <= target:  # reached by the polish
                hits, spent = hits + 1, spent + r["search_seconds"]
            else:
                spent += r["search_seconds"]
        ert = f"{spent / hits:.0f} s" if hits else "inf"
        line += f"  <={target}: {hits}/{len(rows)}, ERT {ert}"
    return line


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--project", required=True)
    ap.add_argument("--steps", type=int, default=15000, help="steps (manchego -e STEPS/1000, one walk) for every config without its own -e")
    ap.add_argument("--seeds", default="1-5", help="e.g. 1-10 or 1,3,5-7")
    ap.add_argument("--target", type=int, help="a .cmd size for the hit rate and ERT")
    ap.add_argument("--csv", help="append every run here")
    ap.add_argument("-c", "--config", action="append", required=True, help="NAME:ARGS")
    a = ap.parse_args()
    exe = binary()
    configs = []
    for c in a.config:
        name, _, extra = c.partition(":")
        configs.append((name, extra.split()))
    results = {name: [] for name, _ in configs}
    writer = None
    if a.csv:
        new = not os.path.exists(a.csv)
        f = open(a.csv, "a", newline="")
        writer = csv.DictWriter(f, FIELDS)
        if new:
            writer.writeheader()
    # seed by seed, so an interrupted benchmark still has every config at the seeds done
    for seed in seeds(a.seeds):
        for name, extra in configs:
            r = run(exe, a.project, a.steps, seed, extra, a.target)
            r.update(config=name, args=" ".join(extra), seed=seed)
            results[name].append(r)
            print(f"{name:<16} seed {seed:>3}: {r['cmd']} (search {r['search_best']}, {r['steps']} steps)", flush=True)
            if writer:
                writer.writerow(r)
                f.flush()
    print()
    first = configs[0][0]
    for name, _ in configs:
        print(summary(name, results[name], a.target))
        if name != first:
            base = {r["seed"]: r["cmd"] for r in results[first]}
            d = [r["cmd"] - base[r["seed"]] for r in results[name]]
            sd = statistics.stdev(d) if len(d) > 1 else 0.0
            sem = sd / math.sqrt(len(d)) if d else 0.0
            print(f"{'':<16} vs {first}: {statistics.mean(d):+.1f} +- {sd:.1f} (sem {sem:.1f}); "
                  f"smaller {sum(x < 0 for x in d)}, equal {sum(x == 0 for x in d)}, bigger {sum(x > 0 for x in d)}")


if __name__ == "__main__":
    main()
