#!/bin/sh
# A restartable benchmark queue: runs QUEUE's lines (default build/queue/queue.txt) one at a time
# from the repository root, in order. A line that finishes (exit 0) goes to QUEUE.done, one that
# fails to QUEUE.failed; both are skipped when the queue runs again. So after an interruption,
# rerun this script: it starts again at the first line in neither file. The tools it runs
# (arms_bench.py, checkpoint_builds.sh) skip the builds they already have, so at most the build in
# progress is lost. To retry a failed line, delete it from QUEUE.failed. Lines starting with #
# are skipped; lines may be appended while it runs. Output: QUEUE.log (starts and ends) and
# QUEUE.out (everything).
#
#   sh tools/queue_run.sh [QUEUE]
cd "$(dirname "$0")/.."
Q=${1:-build/queue/queue.txt}
touch "$Q.done" "$Q.failed"
while true; do
  line=$(grep -v '^#' "$Q" | grep -v '^[[:space:]]*$' | while IFS= read -r l; do
    if ! grep -qxF -- "$l" "$Q.done" && ! grep -qxF -- "$l" "$Q.failed"; then printf '%s\n' "$l"; break; fi
  done)
  [ -z "$line" ] && break
  echo "=== $(date '+%Y-%m-%d %H:%M:%S') start: $line" | tee -a "$Q.log" "$Q.out"
  { sh -c "$line"; echo $? > "$Q.rc"; } 2>&1 | tee -a "$Q.out"
  rc=$(cat "$Q.rc")
  if [ "$rc" = 0 ]; then
    echo "$line" >> "$Q.done"
    echo "=== $(date '+%Y-%m-%d %H:%M:%S') done: $line" | tee -a "$Q.log" "$Q.out"
  else
    echo "$line" >> "$Q.failed"
    echo "=== $(date '+%Y-%m-%d %H:%M:%S') FAILED ($rc): $line" | tee -a "$Q.log" "$Q.out"
  fi
done
echo "=== $(date '+%Y-%m-%d %H:%M:%S') queue empty" | tee -a "$Q.log" "$Q.out"
