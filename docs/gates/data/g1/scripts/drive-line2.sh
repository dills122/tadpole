#!/bin/bash
# G1 line 2 driver. Stages run one after another; each stage takes /tmp/tp-timing.lock per pair inside the harness.
cd /Users/dsteele/.ao/data/worktrees/treepool/treepool-75 || exit 1
export TREEPOOL_E17_OUT=$PWD/docs/gates/data/g1/line2
export TREEPOOL_E17_SET=g1
T="cargo test --release --offline -p treepool-conformance --test latency_cold"
stage() { echo "=== STAGE $1 start $(date '+%F %T') uptime: $(uptime)"; shift; env "$@" $T record_e17_latency -- --ignored --nocapture --test-threads=1; echo "=== rc=$? end $(date '+%F %T')"; }
stage S1-2000-w1  TREEPOOL_E17_SHAPES=2000x2048 TREEPOOL_E17_WIDTHS=1 TREEPOOL_E17_PAIRS=5 TREEPOOL_E17_SEQ=5
stage S2-20000-w1 TREEPOOL_E17_SHAPES=20000x2048 TREEPOOL_E17_WIDTHS=1 TREEPOOL_E17_PAIRS=5 TREEPOOL_E17_SEQ=3
stage S3-2000-w10 TREEPOOL_E17_SHAPES=2000x2048 TREEPOOL_E17_WIDTHS=10 TREEPOOL_E17_PAIRS=5
stage S4-large    TREEPOOL_E17_SHAPES=20x8388608 TREEPOOL_E17_WIDTHS=1,10 TREEPOOL_E17_PAIRS=5 TREEPOOL_E17_SEQ=5
echo "=== CALIBRATION $(date '+%F %T')"
mkdir -p $TREEPOOL_E17_OUT/calibration
TREEPOOL_E17_OUT=$TREEPOOL_E17_OUT/calibration $T record_e17_calibration -- --ignored --nocapture --test-threads=1
echo "=== DONE $(date '+%F %T')"
