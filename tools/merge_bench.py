"""Merge benchmark: do children of merged walks (--merge) beat their parents after more steps?
Uses the checkpoints of tools/polish_bench.py.

    python tools/merge_bench.py --bench build/polish_bench --out build/merge_bench \
        --seeds 0,100,200 --at 50k,100k --steps 50k --every 10k

Per seed, example and checkpoint step in --at, two builds resumed from that checkpoint, each with
8 walks making --steps more steps (checkpoints every --every):
  heat    --merge 0+1,0+1,0+1+2+3,0+1+2+3,0,1,0,1            (the heat rule)
  random  --merge 0+1,0+1,0+1+2+3,0+1+2+3,2,3,2,3 --merge-rule random
so every start runs twice, on different seeds: the heat and random children of the best two walks
and of the best four, and the parents (walks 0 to 3 by rank). A start's result at a step is the
better of its two walks. The summary compares the children with their parents at every step:
the child of 0+1 with parent 0 (the better parent) and the child of 0+1+2+3 the same.

Rows go to OUT/results.csv (one per build, checkpoint and walk) as builds finish; a rerun skips the
builds already there. The binary is copied to OUT once (--exe, the current release build by
default), so later builds don't change the run. Runs never overlap and each uses every thread.
Standard library only.
"""

import argparse
import csv
import json
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ["kornell_box", "fluid_dynamics_101", "highway_4k", "core_critical", "newton_protocol",
            "virgo_1302", "knits_n_sips", "feenikslintu", "incendium"]
LAYOUT = {
    "heat": ("0+1,0+1,0+1+2+3,0+1+2+3,0,1,0,1", []),
    "random": ("0+1,0+1,0+1+2+3,0+1+2+3,2,3,2,3", ["--merge-rule", "random"]),
}
# start name -> (build, its two walk slots)
STARTS = {"heat 0+1": ("heat", (0, 1)), "heat 0+1+2+3": ("heat", (2, 3)),
          "random 0+1": ("random", (0, 1)), "random 0+1+2+3": ("random", (2, 3)),
          "parent 0": ("heat", (4, 6)), "parent 1": ("heat", (5, 7)),
          "parent 2": ("random", (4, 6)), "parent 3": ("random", (5, 7))}
FIELDS = ["seed", "example", "at", "build", "step", "walk", "cost", "unit"]


def count(text):
    t = text.strip().lower()
    mult = 1
    if t.endswith("k"):
        t, mult = t[:-1], 1000
    elif t.endswith("m"):
        t, mult = t[:-1], 1000000
    return int(float(t) * mult)


def run(exe, example, out_dir, args):
    cmd = [str(exe), str(ROOT / "examples" / example), "--quiet", "--output.dir", str(out_dir)] + args
    began = time.perf_counter()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if p.returncode != 0 or "final size" not in p.stdout + p.stderr:
        sys.exit(f"failed: {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return time.perf_counter() - began


def summary(rows):
    # (seed, example, at, build, step) -> {walk: bytes}
    walks = {}
    for r in rows:
        k = (int(r["seed"]), r["example"], int(r["at"]), r["build"], int(r["step"]))
        walks.setdefault(k, {})[int(r["walk"])] = int(r["cost"]) / int(r["unit"])
    keys = {(k[0], k[1], k[2]) for k in walks}
    for at in sorted({k[2] for k in keys}):
        builds = sorted(k[:2] for k in keys if k[2] == at)
        steps = sorted({k[4] for k in walks if k[2] == at})
        print(f"\nFrom the {at // 1000}k checkpoints: each start's better walk, summed over the builds (bytes)")
        names = list(STARTS)
        print(f"{'step':>8} {'n':>3} " + " ".join(f"{n:>15}" for n in names))
        for step in steps:
            tot = {n: 0.0 for n in names}
            got = 0
            for seed, ex in builds:
                ws = {b: walks.get((seed, ex, at, b, step)) for b in LAYOUT}
                if not all(ws.values()):
                    continue
                got += 1
                for n, (b, slots) in STARTS.items():
                    tot[n] += min(ws[b][s] for s in slots)
            if got:
                print(f"{step:>8} {got:>3} " + " ".join(f"{tot[n]:>15.1f}" for n in names))
        # wins at the last step
        last = steps[-1]
        print(f"At step {last}, child against parent 0 (smaller / tie / bigger), and the mean difference:")
        for child in ("heat 0+1", "random 0+1", "heat 0+1+2+3", "random 0+1+2+3"):
            d = []
            for seed, ex in builds:
                ws = {b: walks.get((seed, ex, at, b, last)) for b in LAYOUT}
                if not all(ws.values()):
                    continue
                best = lambda n: min(ws[STARTS[n][0]][s] for s in STARTS[n][1])
                d.append(best(child) - best("parent 0"))
            if d:
                print(f"  {child:<16} {sum(x < -0.01 for x in d)}/{sum(abs(x) <= 0.01 for x in d)}/{sum(x > 0.01 for x in d)}  {sum(d) / len(d):+.2f}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bench", default="build/polish_bench")
    ap.add_argument("--out", default="build/merge_bench")
    ap.add_argument("--exe", default=str(ROOT / "target" / "release" / "manchego.exe"))
    ap.add_argument("--seeds", default="0,100,200")
    ap.add_argument("--at", default="50k,100k")
    ap.add_argument("--steps", default="50k")
    ap.add_argument("--every", default="10k")
    ap.add_argument("--examples", default=",".join(EXAMPLES))
    ap.add_argument("--summary", action="store_true", help="only print the summary of OUT/results.csv")
    a = ap.parse_args()
    bench, out = (ROOT / a.bench).resolve(), (ROOT / a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = out / "results.csv"
    rows = list(csv.DictReader(results.open())) if results.exists() else []
    if a.summary:
        summary(rows)
        return
    exe = out / Path(a.exe).name
    if not exe.exists():
        src = Path(a.exe)
        if not src.exists():
            src = src.with_suffix("")
        shutil.copy2(src, out / src.name)
        exe = out / src.name
    done = {(int(r["seed"]), r["example"], int(r["at"]), r["build"]) for r in rows}
    new = not results.exists()
    f = results.open("a", newline="")
    w = csv.DictWriter(f, fieldnames=FIELDS)
    if new:
        w.writeheader()
        f.flush()
    began = time.perf_counter()
    stamp = lambda: f"[{(time.perf_counter() - began) / 3600:5.2f} h]"
    for seed in (int(s) for s in a.seeds.split(",")):
        for at in (count(s) for s in a.at.split(",")):
            for ex in a.examples.split(","):
                src = bench / "checkpoints" / str(seed) / ex / f"step_{at}.json"
                if not src.exists():
                    print(f"  no checkpoint {src}", flush=True)
                    continue
                for b, (spec, extra) in LAYOUT.items():
                    if (seed, ex, at, b) in done:
                        continue
                    ck = out / "checkpoints" / str(seed) / ex / str(at) / b
                    for old in ck.glob("step_*.json"):
                        old.unlink()
                    wall = run(exe, ex, out / "runs" / b / ex,
                               ["--resume", str(src), "--seed", str(seed), "--steps", a.steps, "--merge", spec] + extra
                               + ["--checkpoints", str(ck), "--checkpoint-every", a.every])
                    for c in sorted(ck.glob("step_*.json"), key=lambda p: int(p.stem[5:])):
                        d = json.loads(c.read_text())
                        for i, wk in enumerate(d["walks"]):
                            w.writerow({"seed": seed, "example": ex, "at": at, "build": b, "step": d["step"], "walk": i, "cost": wk["cost"], "unit": d["unit"]})
                            rows.append({"seed": seed, "example": ex, "at": at, "build": b, "step": d["step"], "walk": i, "cost": wk["cost"], "unit": d["unit"]})
                    f.flush()
                    print(f"{stamp()} seed {seed} {ex} from {at} {b}: {wall:.0f} s", flush=True)
    f.close()
    summary(rows)


if __name__ == "__main__":
    main()
