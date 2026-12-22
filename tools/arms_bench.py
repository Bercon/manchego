"""Arms benchmark: paired builds of experiment arms.

    python tools/arms_bench.py --out build/arms/letters --arm base= \\
        --arm letters="--opt.letter_moves 0.1" --seeds 0,100,200 --steps 20k --examples all

    python tools/arms_bench.py --out build/arms/equal_time --arm base25k="--steps 25k" \\
        --arm letters="--opt.letter_moves 0.1" --steps 20k --examples all

    python tools/arms_bench.py --out build/arms/aa --arm a= --arm b= --seed-offset b=1 \\
        --resume-dir build/polish_bench/checkpoints --at 50k --steps 20k --examples 4k

An arm's own --steps replaces the benchmark's (an arm at equal time). --seed-offset NAME=K
builds arm NAME on seed SEED+K: an A/A arm of the same code on other seeds, for the noise.

An arm is NAME=ARGS: the manchego options it adds to every build of it (split like a shell
command line; empty for the code's defaults); a word like X=1 with X in capitals is an environment
variable, for an experiment that has no setting. --arm-exe NAME=PATH builds an arm with another
binary. The first arm is the baseline the others are compared with (or --baseline NAME).

Fresh builds (no --resume-dir): per seed, example and arm one build of --steps on --seed SEED.
Resumed builds: per seed, example and arm one build resumed from RESUME_DIR/SEED/EXAMPLE/
step_AT.json (--resume) for --steps more steps, on --seed SEED. A seed is a block: with
--examples 4k a block is the seven 4K intros. The arms of one build run one after another, so
any drift of the machine hits them alike.

Each build runs with --quiet --debug walks, which prints every walk's final cost in bits and its
steps. Rows go to OUT/results.csv as they finish: arm, seed, example, final size (bytes), wall
time (s), the walks' costs (bits) and steps, and the experiments' diagnostic lines (notes: the
mildest ascent's). A rerun skips the rows already there, so the
benchmark can be stopped and continued (and arms or seeds added later). At the end, or with
--summary alone, it prints per arm:
  - the total of the final pages, of the best walk and of the mean walk (bytes: bits / 8, before
    the polish), and the total wall time;
  - against the baseline, for the final page and for the mean walk: the paired difference, the
    sign split (smaller / tie / bigger) and the two-sided sign-test p-value of the untied builds;
  - per example: the totals over the seeds, and per seed (block) the totals over the examples.

Only the standard library; Python 3.9+. Untimed arms can run beside other work; timed ones need a
quiet machine (the wall times are only comparable then).
"""

import argparse
import csv
import math
import os
import re
import shlex
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ["kornell_box", "fluid_dynamics_101", "highway_4k", "core_critical", "newton_protocol",
            "virgo_1302", "knits_n_sips", "feenikslintu", "incendium"]
# the 4K intros: search experiments on resumed builds leave the two 1K intros out
EXAMPLES_4K = EXAMPLES[2:]
FIELDS = ["arm", "seed", "example", "size", "wall", "walk_costs", "walk_steps", "notes"]
# lines of the build's output kept in the notes column: the experiments' diagnostics
NOTES = re.compile(r"^Mildest ascent: .*$", re.M)
ENV = re.compile(r"[A-Z][A-Z0-9_]*=")


def count(text):
    t = text.strip().lower()
    mult = 1
    if t.endswith("k"):
        t, mult = t[:-1], 1000
    elif t.endswith("m"):
        t, mult = t[:-1], 1000000
    return int(float(t) * mult)


def parse_arm(text):
    name, sep, args = text.partition("=")
    if not sep or not name or not re.fullmatch(r"[\w.-]+", name):
        sys.exit(f"--arm {text}: NAME=ARGS (NAME letters, digits, _ . -)")
    return name, shlex.split(args, posix=True)


def build(exe, example, out_dir, args):
    """One build: (final size, wall seconds, walk costs in bits, walk steps, notes)."""
    env = dict(a.split("=", 1) for a in args if ENV.match(a))
    args = [a for a in args if not ENV.match(a)]
    cmd = [str(exe), str(ROOT / "examples" / example), "--quiet", "--debug", "walks",
           "--output.dir", str(out_dir)] + args
    began = time.perf_counter()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, env={**os.environ, **env})
    wall = time.perf_counter() - began
    out = p.stdout + p.stderr
    m = re.search(r"final size (\d+) bytes", out)
    costs = re.search(r"^Walk costs \(bits\): ([\d ]+)$", out, re.M)
    steps = re.search(r"^Walk steps: ([\d ]+)$", out, re.M)
    if p.returncode != 0 or not m or not costs or not steps:
        sys.exit(f"failed: {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    notes = " | ".join(n.group(0).strip() for n in NOTES.finditer(out))
    return int(m.group(1)), wall, costs.group(1).split(), steps.group(1).split(), notes


def sign_p(smaller, bigger):
    """Two-sided exact sign-test p-value of the untied pairs."""
    n = smaller + bigger
    if n == 0:
        return 1.0
    k = min(smaller, bigger)
    tail = sum(math.comb(n, i) for i in range(k + 1)) / 2 ** n
    return min(1.0, 2 * tail)


def metrics(row):
    """(final size, best walk, mean walk) in bytes."""
    costs = [int(c) for c in row["walk_costs"].split()]
    return int(row["size"]), min(costs) / 8, sum(costs) / len(costs) / 8


def summary(rows, arms, baseline):
    by = {(r["arm"], int(r["seed"]), r["example"]): r for r in rows}
    builds = sorted({(k[1], k[2]) for k in by}, key=lambda b: (b[0], EXAMPLES.index(b[1]) if b[1] in EXAMPLES else 99, b[1]))
    # the arms named (--arm), or with none named every arm in the file
    names = [a for a in arms if any(k[0] == a for k in by)] or sorted({k[0] for k in by})
    if baseline not in names:
        baseline = names[0] if names else baseline
    # the builds every arm has: a paired comparison
    common = [b for b in builds if all((a, *b) in by for a in names)]
    if not common:
        print("\nNo build has every arm yet.")
        return
    print(f"\n{len(common)} builds with every arm ({len(names)} arms); baseline {baseline}. Bytes; walks before the polish.")
    print(f"{'arm':<16} {'final':>8} {'best walk':>10} {'mean walk':>10} {'wall s':>8}  "
          f"{'final-base':>10} {'<':>3} {'=':>3} {'>':>3} {'p':>6}  {'mean-base':>9} {'<':>3} {'=':>3} {'>':>3} {'p':>6}")
    for a in names:
        tot = [0, 0.0, 0.0, 0.0]
        diff_f = diff_m = 0.0
        split_f = [0, 0, 0]
        split_m = [0, 0, 0]
        for b in common:
            f, bw, mw = metrics(by[(a, *b)])
            bf, _, bm = metrics(by[(baseline, *b)])
            tot[0] += f
            tot[1] += bw
            tot[2] += mw
            tot[3] += float(by[(a, *b)]["wall"])
            diff_f += f - bf
            diff_m += mw - bm
            split_f[(f > bf) - (f < bf) + 1] += 1
            split_m[(mw > bm) - (mw < bm) + 1] += 1
        if a == baseline:
            print(f"{a:<16} {tot[0]:>8} {tot[1]:>10.1f} {tot[2]:>10.1f} {tot[3]:>8.0f}")
        else:
            print(f"{a:<16} {tot[0]:>8} {tot[1]:>10.1f} {tot[2]:>10.1f} {tot[3]:>8.0f}  "
                  f"{diff_f:>+10.0f} {split_f[0]:>3} {split_f[1]:>3} {split_f[2]:>3} {sign_p(split_f[0], split_f[2]):>6.3f}  "
                  f"{diff_m:>+9.1f} {split_m[0]:>3} {split_m[1]:>3} {split_m[2]:>3} {sign_p(split_m[0], split_m[2]):>6.3f}")
    seeds = sorted({b[0] for b in common})
    examples = [e for e in EXAMPLES if any(b[1] == e for b in common)] + sorted({b[1] for b in common} - set(EXAMPLES))
    print("\nPer example, over the seeds: final page (mean walk)")
    print(f"  {'example':<20} " + " ".join(f"{a:>18}" for a in names))
    for e in examples:
        cells = []
        for a in names:
            got = [metrics(by[(a, s, e)]) for s in seeds if (s, e) in common]
            cells.append(f"{sum(g[0] for g in got):>8} ({sum(g[2] for g in got):>7.1f})")
        print(f"  {e:<20} " + " ".join(f"{c:>18}" for c in cells))
    print("\nPer seed (block), over the examples: final page (mean walk)")
    for s in seeds:
        cells = []
        for a in names:
            got = [metrics(by[(a, s, e)]) for e in examples if (s, e) in common]
            cells.append(f"{sum(g[0] for g in got):>8} ({sum(g[2] for g in got):>7.1f})")
        print(f"  {s:<20} " + " ".join(f"{c:>18}" for c in cells))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", default="target/arms_bench")
    ap.add_argument("--exe", default=str(ROOT / "target" / "release" / "manchego.exe"))
    ap.add_argument("--arm-exe", action="append", default=[], help="NAME=PATH: the binary of arm NAME (default --exe)")
    ap.add_argument("--arm", action="append", default=[], help="NAME=ARGS, repeatable; the first is the baseline")
    ap.add_argument("--baseline", help="the arm the others are compared with (default: the first)")
    ap.add_argument("--common", default="", help="options added to every build of every arm (e.g. \"--threads 32\")")
    ap.add_argument("--seeds", default="0,100,200", help="the blocks: one build per seed, example and arm")
    ap.add_argument("--steps", default="20k", help="a walk's steps (fresh), or the steps after the resume")
    ap.add_argument("--resume-dir", help="resumed builds: checkpoints in DIR/SEED/EXAMPLE/step_AT.json")
    ap.add_argument("--at", default="50k", help="with --resume-dir: the checkpoint's step")
    ap.add_argument("--examples", default="4k", help="4k (the seven 4K intros), all, or a comma-separated list")
    ap.add_argument("--seed-offset", action="append", default=[], help="NAME=K: arm NAME builds on seed SEED+K (an A/A arm of the same code on other seeds)")
    ap.add_argument("--summary", action="store_true", help="only print the summary of OUT/results.csv")
    a = ap.parse_args()
    arms = [parse_arm(t) for t in a.arm]
    if len({n for n, _ in arms}) != len(arms):
        sys.exit("an arm name given twice")
    names = [n for n, _ in arms]
    baseline = a.baseline or (names[0] if names else "base")
    if a.baseline and a.baseline not in names and not a.summary:
        sys.exit(f"--baseline {a.baseline}: not an arm")
    out = (ROOT / a.out).resolve() if not Path(a.out).is_absolute() else Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    results = out / "results.csv"
    rows = list(csv.DictReader(results.open())) if results.exists() else []
    if rows and "notes" not in rows[0]:
        sys.exit(f"{results}: written by an older version of this tool (no notes column); use another --out")
    if a.summary:
        summary(rows, names, baseline)
        return
    if not arms:
        sys.exit("no arms (--arm NAME=ARGS)")
    exe = Path(a.exe)
    if not exe.exists():
        exe = exe.with_suffix("")
    examples = {"4k": EXAMPLES_4K, "all": EXAMPLES}.get(a.examples, a.examples.split(","))
    for e in examples:
        if not (ROOT / "examples" / e).is_dir():
            sys.exit(f"--examples: no example {e}")
    common = shlex.split(a.common, posix=True)
    done = {(r["arm"], int(r["seed"]), r["example"]) for r in rows}
    new = not results.exists()
    f = results.open("a", newline="")
    w = csv.DictWriter(f, fieldnames=FIELDS)
    if new:
        w.writeheader()
        f.flush()
    began = time.perf_counter()
    stamp = lambda: f"[{(time.perf_counter() - began) / 3600:5.2f} h]"
    offsets = {n: int(k) for n, k in (o.split("=", 1) for o in a.seed_offset)}
    exes = {n: Path(p) for n, p in (o.split("=", 1) for o in a.arm_exe)}
    for seed in (int(s) for s in a.seeds.split(",")):
        for ex in examples:
            base = ["--steps", a.steps]
            if a.resume_dir:
                ck = Path(a.resume_dir) / str(seed) / ex / f"step_{count(a.at)}.json"
                if not ck.is_absolute():
                    ck = (ROOT / ck).resolve()
                if not ck.exists():
                    print(f"  no checkpoint {ck}", flush=True)
                    continue
                base += ["--resume", str(ck)]
            for arm, args in arms:
                if (arm, seed, ex) in done:
                    continue
                # an arm's own --steps (an equal-time arm) replaces the benchmark's
                own = base if "--steps" not in args else [x for i, x in enumerate(base) if x != "--steps" and (i == 0 or base[i - 1] != "--steps")]
                seeded = ["--seed", str(seed + offsets.get(arm, 0))] + own
                size, wall, costs, steps, notes = build(exes.get(arm, exe), ex, out / "runs" / arm / str(seed) / ex, seeded + common + args)
                row = {"arm": arm, "seed": seed, "example": ex, "size": size, "wall": f"{wall:.1f}",
                       "walk_costs": " ".join(costs), "walk_steps": " ".join(steps), "notes": notes}
                w.writerow(row)
                f.flush()
                rows.append({k: str(v) for k, v in row.items()})
                done.add((arm, seed, ex))
                best = min(int(c) for c in costs) / 8
                print(f"{stamp()} seed {seed} {ex} {arm}: {size} bytes (best walk {best:.1f}) in {wall:.0f} s", flush=True)
                if notes:
                    print(f"    {notes}", flush=True)
    f.close()
    summary(rows, names, baseline)


if __name__ == "__main__":
    main()
