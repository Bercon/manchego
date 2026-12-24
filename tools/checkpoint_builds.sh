#!/bin/sh
# Fresh builds with fine checkpoints (each walk's best and current state), for offline analyses of
# the search (docs/EXPERIMENTS.md: the noise, the allocation of walks, the landscape). At Brotli's cost
# (--search.cost brotli): the default search has no checkpoints every EVERY steps, only its best state
# after each of its four rounds. Restartable: a build whose `done` file exists is skipped; one cut
# off is run again from the start.
#
#   sh tools/checkpoint_builds.sh EXE OUT STEPS EVERY [SEEDS] [EXAMPLES]
#   sh tools/checkpoint_builds.sh build/queue/manchego.exe build/checkpoints/200k 200k 12500
#
# Checkpoints go to OUT/cp/<seed>/<example>/step_<N>.json (the layout --resume-dir expects),
# the pages and logs to OUT/out/<seed>/<example>, and a line per build to OUT/results.csv.
cd "$(dirname "$0")/.."
EXE=$1; OUT=$2; STEPS=$3; EVERY=$4
SEEDS=${5:-0 100 200}
EXAMPLES=${6:-kornell_box fluid_dynamics_101 highway_4k core_critical newton_protocol virgo_1302 knits_n_sips feenikslintu incendium}
mkdir -p "$OUT"
[ -f "$OUT/results.csv" ] || echo "seed,example,size,wall" > "$OUT/results.csv"
for seed in $SEEDS; do
  for ex in $EXAMPLES; do
    cp="$OUT/cp/$seed/$ex"; od="$OUT/out/$seed/$ex"
    [ -f "$cp/done" ] && continue
    rm -rf "$cp" "$od"; mkdir -p "$cp" "$od"
    abs_cp=$(cd "$cp" && pwd -W 2>/dev/null || pwd); abs_od=$(cd "$od" && pwd -W 2>/dev/null || pwd)
    t0=$(date +%s)
    "$EXE" "examples/$ex" --quiet --debug walks --search.cost brotli --seed "$seed" --steps "$STEPS" \
      --checkpoints "$abs_cp" --checkpoint-every "$EVERY" --output.dir "$abs_od" > "$od/log.txt" 2>&1 || exit 1
    wall=$(( $(date +%s) - t0 ))
    size=$(sed -n 's/.*final size \([0-9]*\) bytes.*/\1/p' "$od/log.txt" | tail -n 1)
    echo "$seed,$ex,$size,$wall" >> "$OUT/results.csv"
    echo "$STEPS seed $seed $ex: $size bytes in $wall s"
    touch "$cp/done"
  done
done
