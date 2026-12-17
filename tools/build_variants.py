"""Build variants of the release binary and time them on the same search (S4 in docs/TODO.md).

    python tools/build_variants.py build [--variants base,native,fat,mimalloc,pgo]
    python tools/build_variants.py time --checkpoints DIR [--examples a,b] [--steps 2k] [--repeats 3]

build: each variant into build/variants/<name>/manchego.exe, from its own target directory so
they don't rebuild each other:
  base      cargo build --release
  native    the same with RUSTFLAGS=-Ctarget-cpu=native
  fat       --profile release-fat (fat LTO, one codegen unit)
  mimalloc  --features mimalloc
  pgo       an instrumented build runs the time workload once (--checkpoints needed), its profile
            is merged with llvm-profdata (rustup component llvm-tools), and the release build is
            rebuilt with -Cprofile-use
time: every built variant resumes the same checkpoints (DIR/<example>/step_<N>.json, the 50k
step by default) for --steps more steps with no polish, --repeats times, interleaved, and prints
the wall time per variant and example. The variants must write the same .cmd: a variant that
doesn't is reported and its times are worthless. Run it on a quiet machine.

Only the standard library; Python 3.9+.
"""

import argparse
import filecmp
import glob
import os
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "build" / "variants"
EXAMPLES = ["kornell_box", "highway_4k", "core_critical", "incendium"]
VARIANTS = ["base", "native", "fat", "mimalloc", "pgo"]


def cargo(target_dir, args, rustflags=None):
    env = dict(os.environ)
    if rustflags:
        env["RUSTFLAGS"] = rustflags
    cmd = ["cargo", "build", "--target-dir", str(target_dir)] + args
    print(" ".join(cmd), f"(RUSTFLAGS={rustflags})" if rustflags else "")
    subprocess.run(cmd, cwd=ROOT, env=env, check=True)


def keep(name, target_dir, profile="release"):
    dest = OUT / name
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copy2(Path(target_dir) / profile / "manchego.exe", dest / "manchego.exe")
    print(f"  -> {dest / 'manchego.exe'}")


def llvm_profdata():
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True).stdout.strip()
    hits = glob.glob(os.path.join(sysroot, "lib", "rustlib", "*", "bin", "llvm-profdata*"))
    if not hits:
        sys.exit("llvm-profdata not found: rustup component add llvm-tools")
    return hits[0]


def workload(exe, checkpoints, examples, step, steps, out_dir):
    """One run of every example; (example -> wall seconds), the .cmd files in out_dir."""
    walls = {}
    for ex in examples:
        cp = Path(checkpoints) / ex / f"step_{step}.json"
        d = Path(out_dir) / ex
        d.mkdir(parents=True, exist_ok=True)
        cmd = [str(exe), str(ROOT / "examples" / ex), "--quiet", "--output.dir", str(d),
               "--resume", str(cp), "--steps", steps, "--no-polish"]
        began = time.perf_counter()
        p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
        walls[ex] = time.perf_counter() - began
        if p.returncode != 0:
            sys.exit(f"failed: {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return walls


def build(a):
    for v in a.variants:
        td = ROOT / "target" / "variants" / v
        if v == "base":
            cargo(td, ["--release"]); keep(v, td)
        elif v == "native":
            cargo(td, ["--release"], "-Ctarget-cpu=native"); keep(v, td)
        elif v == "fat":
            cargo(td, ["--profile", "release-fat"]); keep(v, td, "release-fat")
        elif v == "mimalloc":
            cargo(td, ["--release", "--features", "mimalloc"]); keep(v, td)
        elif v == "pgo":
            if not a.checkpoints:
                sys.exit("pgo needs --checkpoints for its training run")
            prof = (ROOT / "target" / "variants" / "pgo-data").resolve()
            shutil.rmtree(prof, ignore_errors=True)
            prof.mkdir(parents=True)
            cargo(td / "gen", ["--release"], f"-Cprofile-generate={prof}")
            workload(td / "gen" / "release" / "manchego.exe", a.checkpoints, a.examples, a.step, a.steps,
                     ROOT / "target" / "variants" / "pgo-run")
            merged = prof / "merged.profdata"
            subprocess.run([llvm_profdata(), "merge", "-o", str(merged)] + glob.glob(str(prof / "*.profraw")), check=True)
            cargo(td / "use", ["--release"], f"-Cprofile-use={merged}")
            keep(v, td / "use")
        else:
            sys.exit(f"unknown variant {v}")


def time_them(a):
    exes = {v: OUT / v / "manchego.exe" for v in VARIANTS if (OUT / v / "manchego.exe").exists()}
    if not exes:
        sys.exit("no variants built: run `build` first")
    walls = {v: {ex: [] for ex in a.examples} for v in exes}
    for r in range(a.repeats):
        for v, exe in exes.items():
            out = ROOT / "target" / "variants" / "time" / v
            for ex, w in workload(exe, a.checkpoints, a.examples, a.step, a.steps, out).items():
                walls[v][ex].append(w)
            print(f"repeat {r + 1}: {v} done", flush=True)
    base = next(iter(exes))
    for v in exes:
        for ex in a.examples:
            f = f"{ex}.cmd"
            same = filecmp.cmp(ROOT / "target/variants/time" / base / ex / f, ROOT / "target/variants/time" / v / ex / f, shallow=False)
            if not same:
                print(f"WARNING: {v} wrote a different {f} than {base}")
    print(f"\nmedian wall seconds over {a.repeats} repeats ({a.steps} steps from step {a.step}):")
    print(f"{'variant':<10}" + "".join(f"{ex:>16}" for ex in a.examples) + f"{'total':>10}{'vs ' + base:>10}")
    tot0 = sum(statistics.median(walls[base][ex]) for ex in a.examples)
    for v in exes:
        meds = [statistics.median(walls[v][ex]) for ex in a.examples]
        print(f"{v:<10}" + "".join(f"{m:16.2f}" for m in meds) + f"{sum(meds):10.2f}{sum(meds) / tot0:10.3f}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("what", choices=["build", "time"])
    ap.add_argument("--variants", default=",".join(VARIANTS))
    ap.add_argument("--checkpoints", help="a seed's checkpoint dir: <dir>/<example>/step_<N>.json")
    ap.add_argument("--examples", default=",".join(EXAMPLES))
    ap.add_argument("--step", type=int, default=50000)
    ap.add_argument("--steps", default="2k")
    ap.add_argument("--repeats", type=int, default=3)
    a = ap.parse_args()
    a.variants = a.variants.split(",")
    a.examples = a.examples.split(",")
    if a.what == "build":
        build(a)
    else:
        if not a.checkpoints:
            sys.exit("time needs --checkpoints")
        time_them(a)


if __name__ == "__main__":
    main()
