"""Walk-pruning benchmark: at a checkpoint, keep all 8 walks, or keep only the best 4 and run each
of them twice. Uses the checkpoints of tools/polish_bench.py.

    python tools/prune_bench.py --bench build/polish_bench --out build/prune_bench \
        --seeds 0,100,200 --at 50k --steps 150k

Per seed and example, two builds resumed from the checkpoint at --at (--resume), each making
--steps more steps and then the default (quick) polish:
  keep   the checkpoint's walks as they are
  prune  a checkpoint made from it: its best half of the walks, each twice (walk i and walk
         i + half), so the copies go on from the same state on different seeds
Both arms start their acceptance history afresh, so the only difference is which states the walks
start from. Each build writes checkpoints every --every steps, so the summary can compare the arms
at every horizon as well as at the end: the best walk's cost and the final page.

Rows go to OUT/results.csv as they finish; a rerun skips the rows already there. The binary is the
one in BENCH (the one that wrote the checkpoints), so the costs match. Runs never overlap and each
uses every thread: don't build or benchmark anything else meanwhile. Only the search at Brotli's
cost has walks to prune: every build gets --search.cost brotli. Standard library only.
"""

import argparse
import json

from bench import EXAMPLES, ROOT, Results, build, count, executable, stopwatch

FIELDS = ["seed", "example", "arm", "size", "wall", "walk_costs"]


def pruned(checkpoint, target):
    """Write the checkpoint with its best half of walks, each twice."""
    c = json.loads(checkpoint.read_text())
    walks = sorted(c["walks"], key=lambda w: w["cost"])
    half = walks[: len(walks) // 2]
    c["walks"] = [dict(w) for w in half + half]
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(c))


def horizons(ck_dir):
    """{steps after the resume: sorted walk costs} from the checkpoints a build wrote."""
    out = {}
    for f in ck_dir.glob("step_*.json"):
        c = json.loads(f.read_text())
        out[c["step"]] = sorted(w["cost"] for w in c["walks"])
    return out


def summary(rows, out, unit_bits=8):
    by = {(int(r["seed"]), r["example"], r["arm"]): r for r in rows}
    seeds = sorted({k[0] for k in by})
    pairs = [(s, ex) for s in seeds for ex in EXAMPLES if (s, ex, "keep") in by and (s, ex, "prune") in by]
    if not pairs:
        return
    print(f"\nFinal pages over {len(pairs)} builds per arm (bytes):")
    k = sum(int(by[(s, ex, "keep")]["size"]) for s, ex in pairs)
    p = sum(int(by[(s, ex, "prune")]["size"]) for s, ex in pairs)
    wins = sum(int(by[(s, ex, "prune")]["size"]) < int(by[(s, ex, "keep")]["size"]) for s, ex in pairs)
    ties = sum(int(by[(s, ex, "prune")]["size"]) == int(by[(s, ex, "keep")]["size"]) for s, ex in pairs)
    print(f"  keep {k}   prune {p}   prune-keep {p - k:+}   prune smaller/tie/bigger {wins}/{ties}/{len(pairs) - wins - ties}")
    # best walk cost at each horizon, in bytes
    hs = None
    best = {}
    for s, ex in pairs:
        for arm in ("keep", "prune"):
            h = horizons(out / "checkpoints" / arm / str(s) / ex)
            hs = sorted(h) if hs is None else [x for x in hs if x in h]
            best[(s, ex, arm)] = h
    print("\nBest walk before the polish, summed (bytes), by step of the whole search:")
    for step in hs or []:
        kb = sum(best[(s, ex, "keep")][step][0] for s, ex in pairs) / unit_bits
        pb = sum(best[(s, ex, "prune")][step][0] for s, ex in pairs) / unit_bits
        print(f"  {step:>8}  keep {kb:9.1f}  prune {pb:9.1f}  prune-keep {pb - kb:+7.1f}")
    print("\nPer example (summed over the seeds): keep / prune final bytes")
    for ex in EXAMPLES:
        got = [(int(by[(s, ex, "keep")]["size"]), int(by[(s, ex, "prune")]["size"])) for s in seeds if (s, ex) in pairs]
        if got:
            kk, pp = sum(g[0] for g in got), sum(g[1] for g in got)
            print(f"  {ex:<20} {kk:>7} {pp:>7} {pp - kk:+5}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bench", default="build/polish_bench")
    ap.add_argument("--out", default="build/prune_bench")
    ap.add_argument("--seeds", default="0,100,200")
    ap.add_argument("--at", default="50k")
    ap.add_argument("--steps", default="150k")
    ap.add_argument("--every", default="50k")
    ap.add_argument("--examples", default=",".join(EXAMPLES))
    ap.add_argument("--summary", action="store_true", help="only print the summary of OUT/results.csv")
    a = ap.parse_args()
    bench, out = (ROOT / a.bench).resolve(), (ROOT / a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = Results(out / "results.csv", FIELDS)
    rows = results.rows
    if a.summary:
        summary(rows, out)
        return
    exe = executable(bench / "manchego.exe")
    done = {(int(r["seed"]), r["example"], r["arm"]) for r in rows}
    results.open()
    at = count(a.at)
    stamp = stopwatch()
    for seed in (int(s) for s in a.seeds.split(",")):
        for ex in a.examples.split(","):
            src = bench / "checkpoints" / str(seed) / ex / f"step_{at}.json"
            if not src.exists():
                print(f"  no checkpoint {src}", flush=True)
                continue
            starts = {"keep": src, "prune": out / "starts" / str(seed) / ex / f"step_{at}.json"}
            pruned(src, starts["prune"])
            for arm, start in starts.items():
                if (seed, ex, arm) in done:
                    continue
                ck = out / "checkpoints" / arm / str(seed) / ex
                for old in ck.glob("step_*.json"):
                    old.unlink()
                size, wall, _ = build(exe, ex, out / "runs" / arm / ex,
                                      ["--search.cost", "brotli", "--resume", str(start), "--seed", str(seed), "--steps", a.steps,
                                       "--checkpoints", str(ck), "--checkpoint-every", a.every])
                h = horizons(ck)
                row = {"seed": seed, "example": ex, "arm": arm, "size": size, "wall": f"{wall:.1f}",
                       "walk_costs": " ".join(map(str, h[max(h)])) if h else ""}
                results.add(row)
                print(f"{stamp()} seed {seed} {ex} {arm}: {size} bytes in {wall:.0f} s", flush=True)
    summary(rows, out)


if __name__ == "__main__":
    main()
