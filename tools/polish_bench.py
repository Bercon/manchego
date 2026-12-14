"""Polish benchmark: the wide polish (--polish) against the same time spent on more steps,
on states of different maturity.

    python tools/polish_bench.py --out build/polish_bench --seeds 0,100,200 \
        --steps 200k --every 25k --at 25k,50k,100k,150k,200k

Phase 1, per seed and example: one build of --steps that writes checkpoints every --every steps
(--checkpoints). Phase 2, per checkpoint step in --at, per example, three builds resumed from that
checkpoint (--resume):
  quick  --steps 0: the default polish of the checkpoint's walks
  wide   --steps 0 --polish: the wide polish of them
  extra  --steps E: E more steps of every walk, then the default polish, where E is the steps the
         walks make in the wide polish's extra time (its wall time minus quick's, at the walks'
         own rate up to that checkpoint). So wide and extra take about the same time.
A resumed walk starts its acceptance history afresh, and its moves come from its seed again.

Rows go to OUT/results.csv as they finish; a rerun skips the rows already there, so the benchmark
can be stopped and continued. The checkpoints stay in OUT/checkpoints. At the end (or with
--summary alone) it prints per checkpoint step the totals over the examples, the mean E and how
many examples the wide polish beat the extra steps on, and the same per example.

Runs never overlap and each uses every thread: don't build or benchmark anything else meanwhile.
Only the standard library; Python 3.9+.
"""

import argparse
import csv
import json
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ["kornell_box", "fluid_dynamics_101", "highway_4k", "core_critical", "newton_protocol",
            "virgo_1302", "knits_n_sips", "feenikslintu", "incendium"]
FIELDS = ["seed", "example", "step", "mode", "extra_steps", "size", "wall"]


def count(text):
    t = text.strip().lower()
    mult = 1
    if t.endswith("k"):
        t, mult = t[:-1], 1000
    elif t.endswith("m"):
        t, mult = t[:-1], 1000000
    return int(float(t) * mult)


def build(exe, example, out_dir, args):
    """One build: (final .cmd size, wall seconds)."""
    cmd = [str(exe), str(ROOT / "examples" / example), "--quiet", "--output.dir", str(out_dir)] + args
    began = time.perf_counter()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    wall = time.perf_counter() - began
    m = re.search(r"final size (\d+) bytes", p.stdout + p.stderr)
    if p.returncode != 0 or not m:
        sys.exit(f"failed: {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return int(m.group(1)), wall


def walk_rate(checkpoint):
    """Steps per second of a walk up to the checkpoint (the walks run at once)."""
    c = json.loads(checkpoint.read_text())
    secs = sum(w["seconds"] for w in c["walks"]) / len(c["walks"])
    return c["step"] / secs


def summary(rows):
    by = {}
    for r in rows:
        by[(int(r["seed"]), r["example"], int(r["step"]), r["mode"])] = r
    steps = sorted({k[2] for k in by if k[3] != "full"})
    seeds = sorted({k[0] for k in by})
    print("\nPer checkpoint step, over the seeds and examples with all three modes:")
    print(f"{'step':>8} {'n':>3} {'quick':>8} {'wide':>8} {'extra':>8} {'wide-extra':>10} {'wide<extra':>10} {'=':>3} {'>':>3} {'mean E':>8} {'wide s':>7}")
    for s in steps:
        tot = {"quick": 0, "wide": 0, "extra": 0}
        n = win = tie = lose = 0
        es, ws = [], []
        for seed in seeds:
            for ex in EXAMPLES:
                keys = [(seed, ex, s, m) for m in ("quick", "wide", "extra")]
                if not all(k in by for k in keys):
                    continue
                q, w, e = (int(by[k]["size"]) for k in keys)
                n += 1
                tot["quick"] += q
                tot["wide"] += w
                tot["extra"] += e
                win += w < e
                tie += w == e
                lose += w > e
                es.append(int(by[keys[2]]["extra_steps"]))
                ws.append(float(by[keys[1]]["wall"]) - float(by[keys[0]]["wall"]))
        if n:
            print(f"{s:>8} {n:>3} {tot['quick']:>8} {tot['wide']:>8} {tot['extra']:>8} {tot['wide'] - tot['extra']:>+10} {win:>10} {tie:>3} {lose:>3} {sum(es) / n:>8.0f} {sum(ws) / n:>7.0f}")
    print("\nPer example and step (sizes summed over the seeds): quick / wide / extra, E (mean extra steps)")
    for ex in EXAMPLES:
        parts = []
        for s in steps:
            got = [(int(by[(seed, ex, s, "quick")]["size"]), int(by[(seed, ex, s, "wide")]["size"]), int(by[(seed, ex, s, "extra")]["size"]), int(by[(seed, ex, s, "extra")]["extra_steps"]))
                   for seed in seeds if all((seed, ex, s, m) in by for m in ("quick", "wide", "extra"))]
            if got:
                q, w, e = (sum(g[i] for g in got) for i in range(3))
                parts.append(f"{s // 1000}k {q}/{w}/{e} E{sum(g[3] for g in got) // len(got)}")
        if parts:
            print(f"  {ex:<20} " + "   ".join(parts))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", default="build/polish_bench")
    ap.add_argument("--exe", default=str(ROOT / "target" / "release" / "manchego.exe"))
    ap.add_argument("--seeds", default="0,100,200")
    ap.add_argument("--steps", default="200k")
    ap.add_argument("--every", default="25k")
    ap.add_argument("--at", default="25k,50k,100k,150k,200k")
    ap.add_argument("--examples", default=",".join(EXAMPLES))
    ap.add_argument("--summary", action="store_true", help="only print the summary of OUT/results.csv")
    a = ap.parse_args()
    out = (ROOT / a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = out / "results.csv"
    rows = list(csv.DictReader(results.open())) if results.exists() else []
    if a.summary:
        summary(rows)
        return
    exe = Path(a.exe)
    if not exe.exists():
        exe = exe.with_suffix("")
    done = {(int(r["seed"]), r["example"], int(r["step"]), r["mode"]) for r in rows}
    new = not results.exists()
    f = results.open("a", newline="")
    w = csv.DictWriter(f, fieldnames=FIELDS)
    if new:
        w.writeheader()
        f.flush()

    def record(row):
        w.writerow(row)
        f.flush()
        rows.append({k: str(v) for k, v in row.items()})
        done.add((row["seed"], row["example"], row["step"], row["mode"]))

    steps, every = count(a.steps), count(a.every)
    at = [count(s) for s in a.at.split(",")]
    examples = a.examples.split(",")
    began = time.perf_counter()
    stamp = lambda: f"[{(time.perf_counter() - began) / 3600:5.2f} h]"
    for seed in (int(s) for s in a.seeds.split(",")):
        # phase 1: the checkpoints
        for ex in examples:
            ck = out / "checkpoints" / str(seed) / ex
            if (seed, ex, steps, "full") in done and (ck / f"step_{steps}.json").exists():
                continue
            size, wall = build(exe, ex, out / "runs" / "full" / ex,
                               ["--steps", str(steps), "--seed", str(seed), "--checkpoints", str(ck), "--checkpoint-every", str(every)])
            record({"seed": seed, "example": ex, "step": steps, "mode": "full", "extra_steps": 0, "size": size, "wall": f"{wall:.1f}"})
            print(f"{stamp()} seed {seed} {ex}: {steps} steps -> {size} bytes in {wall:.0f} s", flush=True)
        # phase 2: the polishes and the extra steps at each checkpoint
        for s in at:
            for ex in examples:
                ck = out / "checkpoints" / str(seed) / ex / f"step_{s}.json"
                if not ck.exists():
                    print(f"  no checkpoint {ck}", flush=True)
                    continue
                base = ["--resume", str(ck), "--seed", str(seed)]
                res = {}
                for mode, extra in (("quick", ["--steps", "0"]), ("wide", ["--steps", "0", "--polish"])):
                    if (seed, ex, s, mode) not in done:
                        size, wall = build(exe, ex, out / "runs" / mode / ex, base + extra)
                        record({"seed": seed, "example": ex, "step": s, "mode": mode, "extra_steps": 0, "size": size, "wall": f"{wall:.1f}"})
                    r = next(r for r in rows if (int(r["seed"]), r["example"], int(r["step"]), r["mode"]) == (seed, ex, s, mode))
                    res[mode] = (int(r["size"]), float(r["wall"]))
                if (seed, ex, s, "extra") not in done:
                    e = max(0, round((res["wide"][1] - res["quick"][1]) * walk_rate(ck)))
                    if e == 0:
                        size, wall = res["quick"]
                    else:
                        size, wall = build(exe, ex, out / "runs" / "extra" / ex, base + ["--steps", str(e)])
                    record({"seed": seed, "example": ex, "step": s, "mode": "extra", "extra_steps": e, "size": size, "wall": f"{wall:.1f}"})
                    print(f"{stamp()} seed {seed} {ex} at {s}: quick {res['quick'][0]}, wide {res['wide'][0]} "
                          f"(+{res['wide'][1] - res['quick'][1]:.0f} s), {e} more steps {size}", flush=True)
    f.close()
    summary(rows)


if __name__ == "__main__":
    main()
