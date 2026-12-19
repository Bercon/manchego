#!/usr/bin/env python3
"""The encoder settings (the brotli: experiments) on fixed pages: no search, no seed noise.

Step 1 makes the pages (into OUT/pages): the nine examples' unsearched pages (--no-search
builds), and with --checkpoints DIR the final page of every checkpoint DIR/<seed>/<example>/
step_<--step>.json (a build resumed from it with --steps 0: the polish of its walks). Step 2
compresses every page with each arm's encoder settings (src/bin/brotli_probe.rs `sizes`) and
prints per page set the totals against the default encoder; the tables go to OUT/<arm>.tsv.

  python tools/encoder_probe.py rounds best_pass seed context_costs context_map
  python tools/encoder_probe.py --checkpoints build/polish_bench/checkpoints best_pass context_map
  python tools/encoder_probe.py --setting "{context_map_search: 1, keep_best_pass: true}"

Deterministic: the same pages and settings give the same numbers. Single-threaded by default
(--threads), so it can run beside a benchmark.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXAMPLES = ["core_critical", "feenikslintu", "fluid_dynamics_101", "highway_4k", "incendium",
            "knits_n_sips", "kornell_box", "newton_protocol", "virgo_1302"]
# each arm: settings compared with the default ({}), which is always first
ARMS = {
    "rounds": ["{splitter_rounds: 10}"],
    "best_pass": ["{keep_best_pass: true}", "{zopfli_damping: 3}", "{zopfli_damping: 1}",
           "{keep_best_pass: true, zopfli_damping: 3}"],
    "seed": [f"{{splitter_seed: {s}}}" for s in range(1, 17)],
    "context_costs": ["{context_literal_costs: true}", "{context_literal_costs: true, zopfli_passes: 2}", "{zopfli_passes: 2}",
           "{context_literal_costs: true, zopfli_passes: 4}"],
    "context_map": ["{context_map_search: 1}", "{context_map_search: 4}"],
}


def exe(path):
    p = Path(path)
    return p if p.exists() else p.with_suffix("")


def run(cmd, cwd=None):
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"failed: {' '.join(map(str, cmd))}\n{r.stdout}{r.stderr}")
    return r.stdout


def make_pages(a, out):
    """The page sets: name -> list of page files."""
    manchego = exe(a.exe)
    sets = {"nosearch": []}
    for ex in a.examples.split(","):
        d = out / "pages" / "nosearch" / ex
        page = d / f"{ex}_uncompressed.html"
        if not page.exists():
            run([manchego, "--no-search", "--quiet", "--output.dir", d.resolve()], cwd=ROOT / "examples" / ex)
        sets["nosearch"].append(page)
    if a.checkpoints:
        sets["final"] = []
        for seed_dir in sorted(Path(a.checkpoints).iterdir()):
            for ex in a.examples.split(","):
                ck = seed_dir / ex / f"step_{a.step}.json"
                if not ck.exists():
                    continue
                d = out / "pages" / "final" / seed_dir.name / ex
                page = d / f"{ex}_uncompressed.html"
                if not page.exists():
                    walks = len(json.loads(ck.read_text())["walks"])
                    run([manchego, "--resume", ck.resolve(), "--steps", "0", "--seed", seed_dir.name, "--walks", walks,
                         "--threads", walks * 4, "--quiet", "--output.dir", d.resolve()], cwd=ROOT / "examples" / ex)
                # one name per seed: the probe prints file names
                named = d / f"{ex}_{seed_dir.name}.html"
                named.write_bytes(page.read_bytes())
                sets["final"].append(named)
    return sets


def sizes(a, settings, pages):
    """brotli_probe sizes: per page [(bits, bytes)] per setting, and the totals."""
    cmd = [exe(a.probe), "sizes", "--threads", a.threads]
    for s in settings:
        cmd += ["-e", s]
    text = run(cmd + pages)
    rows = {}
    for line in text.splitlines():
        if line.startswith("#") or line.startswith("page\t") or line.startswith("total\t"):
            continue
        f = line.split("\t")
        vals = [int(x) for x in f[2:]]
        out, k = [], 0
        for i in range(len(settings)):
            out.append((vals[k], vals[k + 1]))
            k += 2 if i == 0 else 4
        rows[f[0]] = out
    return text, rows


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("arms", nargs="*", help="rounds best_pass seed context_costs context_map (default: all)")
    ap.add_argument("--setting", action="append", default=[], help="an extra arm: a brotli: setting in YAML flow style")
    ap.add_argument("--exe", default=str(ROOT / "target/release/manchego.exe"))
    ap.add_argument("--probe", default=str(ROOT / "target/release/brotli_probe.exe"))
    ap.add_argument("--out", default=str(ROOT / "target/encoder_probe"))
    ap.add_argument("--examples", default=",".join(EXAMPLES))
    ap.add_argument("--checkpoints", help="DIR/<seed>/<example>/step_N.json: their final pages too")
    ap.add_argument("--step", default="200000", help="the checkpoints' step (default 200000)")
    ap.add_argument("--threads", default="1", help="pages compressed at once (default 1)")
    a = ap.parse_args()
    out = Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    arms = {k: ARMS[k] for k in (a.arms or ([] if a.setting else ARMS))}
    for i, s in enumerate(a.setting):
        arms[f"setting{i}"] = [s]
    sets = make_pages(a, out)
    for arm, settings in arms.items():
        settings = ["{}"] + settings
        for set_name, pages in sets.items():
            text, rows = sizes(a, settings, [str(p) for p in pages])
            (out / f"{arm}_{set_name}.tsv").write_text(text)
            base = sum(r[0][0] for r in rows.values())
            print(f"{arm} on {len(pages)} {set_name} pages (default: {base} bits, "
                  f"{sum(r[0][1] for r in rows.values())} bytes):")
            for k, s in enumerate(settings[1:], 1):
                dbits = [r[k][0] - r[0][0] for r in rows.values()]
                dbytes = sum(r[k][1] - r[0][1] for r in rows.values())
                better, worse = sum(d < 0 for d in dbits), sum(d > 0 for d in dbits)
                print(f"  {s:50} {sum(dbits):+7} bits {dbytes:+5} bytes  smaller on {better}, bigger on {worse}")
            if arm == "seed":
                # the spread over the seeds (the default, 7, included) and the default's rank
                spreads, ranks = [], []
                for name, r in rows.items():
                    bits = [x[0] for x in r]
                    spreads.append(max(bits) - min(bits))
                    ranks.append(sorted(bits).index(bits[0]) + 1)
                print(f"  spread over {len(settings)} seeds, bits per page: mean {sum(spreads) / len(spreads):.1f}, "
                      f"max {max(spreads)}; the default seed's rank (1 = smallest): mean {sum(ranks) / len(ranks):.1f}")


if __name__ == "__main__":
    main()
