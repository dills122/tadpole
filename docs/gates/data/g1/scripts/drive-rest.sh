#!/bin/bash
# Waits for the line 2 driver, then runs the rest of G1 in order. Each step logs to its own file.
ROOT=/Users/dsteele/.ao/data/worktrees/treepool/treepool-75
cd "$ROOT" || exit 1
D=$ROOT/docs/gates/data/g1
LOCK=/tmp/tp-timing.lock
locked() { # run a command holding the shared timing lock (for harnesses that do not take it themselves)
  for i in $(seq 1 360); do mkdir "$LOCK" 2>/dev/null && break; sleep 5; done
  "$@"; rc=$?; rmdir "$LOCK" 2>/dev/null; return $rc
}
stamp() { echo "=== $1 $(date '+%F %T') load: $(uptime | sed 's/.*load averages: //')"; }
while ! grep -q "^=== DONE" $D/line2/drive.log 2>/dev/null; do sleep 20; done
stamp "line2 driver done; rest starts"
stamp "BUILD"; cargo test --release --offline -p treepool-conformance --no-run > $D/build.log 2>&1; echo "build rc=$?"
mkdir -p $D/space $D/correctness $D/swarm $D/build $D/coverage
stamp "G1_SPACE_DEFAULT_TESTS"; cargo test --release --offline -p treepool-conformance --test g1_space > $D/correctness/g1_space-tests.log 2>&1; echo "rc=$?"
stamp "LINE3"; TREEPOOL_G1_OUT=$D/space locked cargo test --release --offline -p treepool-conformance --test g1_space record_g1_line3 -- --ignored --nocapture --test-threads=1 > $D/space/line3.log 2>&1; echo "rc=$?"
stamp "LINE4"; TREEPOOL_G1_OUT=$D/space TREEPOOL_G1_REPOS=/tmp/g1work/repos.tsv locked cargo test --release --offline -p treepool-conformance --test g1_space record_g1_line4 -- --ignored --nocapture --test-threads=1 > $D/space/line4.log 2>&1; echo "rc=$?"
stamp "CENSUS"; /tmp/g1work/census.sh > $D/coverage/census.log 2>&1; echo "rc=$?"
stamp "RUST_TESTS"; cargo test --release --offline -p treepool-core -p treepool-conformance > $D/correctness/rust-tests.log 2>&1; echo "rc=$?"
stamp "S3_S4_S5"; TREEPOOL_SWARM_OUT=$D/swarm locked cargo test --release --offline -p treepool-conformance --test swarm record_1_8r -- --ignored --nocapture --test-threads=1 > $D/swarm/drive.log 2>&1; echo "rc=$?"
TREEPOOL_SWARM_OUT=$D/swarm cargo test --release --offline -p treepool-conformance --test swarm summarize_1_8r -- --ignored > $D/swarm/summarize.log 2>&1
stamp "S6"; TREEPOOL_BUILD_OUT=$D/build locked cargo test --release --offline -p treepool-conformance --test build record_1_12 -- --ignored --nocapture --test-threads=1 > $D/build/drive.log 2>&1; echo "rc=$?"
TREEPOOL_BUILD_OUT=$D/build cargo test --release --offline -p treepool-conformance --test build summarize_1_12 -- --ignored > $D/build/summarize.log 2>&1
stamp "LINE2_20000_W10"; TREEPOOL_E17_OUT=$D/line2 TREEPOOL_E17_SET=g1 TREEPOOL_E17_SHAPES=20000x2048 TREEPOOL_E17_WIDTHS=10 TREEPOOL_E17_PAIRS=5 cargo test --release --offline -p treepool-conformance --test latency_cold record_e17_latency -- --ignored --nocapture --test-threads=1 > $D/line2/drive-20000-w10.log 2>&1; echo "rc=$?"
stamp "ALL DONE"
