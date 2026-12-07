#!/bin/bash
# run-v1.sh: Treepool V.1 measurement, one command, guaranteed cleanup.
#
# WHAT THIS DOES (plain words)
#   Treepool wants to know whether a virtual folder served over NFS on this
#   Mac (loopback only) is fast enough for ten Git worktrees. This script:
#     1. builds a small NFS server (offline; it never downloads anything),
#     2. creates a throw-away test repository and ten ordinary Git worktrees
#        of it inside a fresh temporary folder,
#     3. starts the server on 127.0.0.1 (this Mac only, your user only) and
#        mounts ten read-only views of the same files inside that folder,
#     4. runs a PREFLIGHT on one view (the run stops here if it fails, or if the full sample
#        cannot fit the time budget: nothing is timed before the preflight passes),
#     5. times three things in both setups: "git status", an editor-style scan of every
#        file, and a real build (modes: one view after another, and all ten at once),
#     6. then, only if time remains, some informational extras: "cargo check", a fresh
#        remount, and a revisit after 65 s idle. These have no pass or fail,
#     7. checks a list of file behaviours (symlinks, permissions, case, ...),
#     8. unmounts everything, stops the server and deletes the temporary folder.
#   Results are saved in vfs/out/v1-<time>/ inside the Treepool worktree.
#
# RUN CONTROLS (fixed in advance; they bound the run, they do not change the targets)
#   30 s per git status pass, 60 s per scan pass, 120 s per build pass; 15 minutes in total for
#   the measurement; 90 s for cleanup. The first error, dirty status, wrong checksum or
#   timeout stops the whole run. A stopped run is reported as incomplete, never as passed.
#
# WHAT IT WILL NOT DO
#   No sudo, no password, no installs, no downloads, no system settings, no
#   touching your own repositories, nothing reachable from other machines.
#   Mounts exist only under the temporary folder. They are removed when the
#   script ends, even on Ctrl-C or an error. If cleanup itself fails the run
#   FAILS (exit 6) and tells you what is left.
#
# THE ONE PROMPT YOU MAY SEE
#   The first read of a mounted folder can make macOS ask whether Terminal may
#   access files on a network volume. Click Allow. (Revoke later in System
#   Settings > Privacy & Security > Files & Folders > Terminal > Network Volumes.)
#
# PLEASE
#   Do not use the Mac heavily during the full run: timings are being measured.
#
# DEVIATION FROM THE PRODUCTION DECISION
#   The owner decided hard mounts for production (Q9). This measurement uses
#   SOFT mounts with short timeouts so a dead server cannot hang tools. Hard
#   mount behaviour is measured later in V.3.
#
# USAGE
#   run-v1.sh --probe-only    under a minute: start, mount one view, read it, unmount
#   run-v1.sh --diagnose      about 3 minutes: the preflight alone (one view). Run this first.
#   run-v1.sh                 the corrected full run (15 minute cap)
#   run-v1.sh --dry-run       no mounts: build, fixture, server check, plain-Git arm only
#   options: --yes (skip the y/N question), --help
#            --rehearse (TEST ONLY: no mount, plain copies; output is marked REHEARSAL, no verdicts)
# EXIT CODES
#   0 done, 1 error, 2 refused (preflight), 3 macOS blocked reading the mount,
#   4 no answer from macOS in 120 s, 5 stopped by a run control (preflight, error, timeout,
#   deadline, budget), 6 cleanup failed, 130 interrupted
# IF SOMETHING LOOKS WRONG: press Ctrl-C (cleanup still runs), then run cleanup-v1.sh from this folder.
set -u -o pipefail

MODE=full
YES=0
REHEARSE=0
for a in "$@"; do
  case "$a" in
    --rehearse) REHEARSE=1 ;;
    --dry-run) MODE=dry ;;
    --probe-only) MODE=probe ;;
    --diagnose) MODE=diag ;;
    --yes|-y) YES=1 ;;
    -h|--help) awk 'NR > 1 && /^#/ { print; next } NR > 1 { exit }' "$0"; exit 0 ;;
    *) echo "run-v1: unknown option $a (try --help)" >&2; exit 2 ;;
  esac
done

# TEST ONLY. TPV1_REHEARSAL=1 makes the harness copy trees instead of mounting, so its "NFS" arm is
# plain APFS. It is only honoured with the explicit --rehearse flag, so a variable left in your
# shell cannot turn a real run into a rehearsal (or the other way round).
if [ "$REHEARSE" = 1 ]; then
  export TPV1_REHEARSAL=1
elif [ -n "${TPV1_REHEARSAL:-}" ]; then
  echo "run-v1: TPV1_REHEARSAL is set in your environment (value '${TPV1_REHEARSAL}'). That would make this a rehearsal with no NFS mount." >&2
  echo "run-v1: unset it (unset TPV1_REHEARSAL) and run again, or pass --rehearse if a rehearsal is what you want. Refusing." >&2
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
VFS_DIR="$(cd "$SCRIPT_DIR/.." && pwd -P)"
CLEANUP="$SCRIPT_DIR/cleanup-v1.sh"
PEAK_DISK_MB="${TPV1_PEAK_DISK_MB:-1000}"

say() { printf '%s\n' "$*"; }
die() { say "run-v1: $*" >&2; exit "${2:-2}"; }

ROOT=""
LOCK=""
RC=0
cleaned=0
CLEANUP_FAILED=0
finish() {
  [ "$cleaned" = 1 ] && return 0
  # a second Ctrl-C must not cut the cleanup short
  trap '' INT TERM HUP
  if [ -n "$ROOT" ]; then
    say ""
    say "Cleaning up (unmount, stop server, delete temp folder; at most 90 s)..."
    if "$CLEANUP" --root "$ROOT"; then
      cleaned=1
    else
      CLEANUP_FAILED=1
      say "CLEANUP FAILED: some mounts or processes could not be removed. The folder was kept."
      say "Run $CLEANUP again. This run counts as FAILED."
    fi
  else
    cleaned=1
  fi
  say "mount | grep tpv1-run: $(/sbin/mount | grep -c '/tpv1-run\.' || true) left"
  # only the run that created the lock removes it, and only after a clean cleanup
  if [ "$cleaned" = 1 ] && [ -n "$LOCK" ]; then rmdir "$LOCK" 2>/dev/null; fi
  return 0
}
# shellcheck disable=SC2329
on_exit() { RC=$?; finish; if [ "$CLEANUP_FAILED" = 1 ]; then exit 6; fi; exit "$RC"; }
trap on_exit EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

# ---- preflight --------------------------------------------------------
[ "$(id -u)" != 0 ] || die "do not run this as root."
[ "$(uname -s)" = Darwin ] || die "macOS only."
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
OSV="$(sw_vers -productVersion)"; ARCH="$(uname -m)"
case "$OSV" in 26.*) ;; *) say "note: this was prepared for macOS 26.6.2; you have $OSV. Results are only valid for the tested version." ;; esac
TMPD="$(cd "${TMPDIR:-/tmp}" && pwd -P)" || die "no usable TMPDIR"
FREE_MB=$(( $(df -k "$TMPD" | awk 'NR==2 {print $4}') / 1024 ))
[ "$FREE_MB" -gt $(( PEAK_DISK_MB * 2 )) ] || die "only ${FREE_MB} MB free in $TMPD; need about $(( PEAK_DISK_MB * 2 )) MB."
for t in git cargo rustc python3 shasum; do command -v "$t" >/dev/null || die "missing tool: $t"; done
python3 -c 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)' || die "python3 3.11 or newer is needed (found $(python3 --version 2>&1))."
rustup toolchain list 2>/dev/null | grep -q '^1.97.1' || die "Rust toolchain 1.97.1 is not installed. This script never installs anything."
[ -z "$(/sbin/mount | grep '/tpv1-run\.' || true)" ] || die "leftover tpv1 mounts exist. Run $CLEANUP first."
if /usr/bin/pgrep -f 'tpvfs .*tpv1-run\.' >/dev/null 2>&1; then die "a leftover tpvfs server exists. Run $CLEANUP first."; fi
LOCK="$TMPD/tpv1.lock"
if ! mkdir "$LOCK" 2>/dev/null; then LOCK=""; die "another run seems active (lock $TMPD/tpv1.lock). If not, remove that folder and retry."; fi

# ---- summary + confirmation ---------------------------------------------
case "$MODE" in
  probe) WHAT="PROBE ONLY (about 1 minute): start the server, mount ONE view, read it, unmount." ;;
  diag)  WHAT="DIAGNOSE (about 3 minutes after a short setup): the preflight on ONE view with server tracing. Nothing is timed for a result." ;;
  dry)   WHAT="DRY RUN (no mounts): build, fixture, server check, plain-Git arm only, a few minutes." ;;
  full)  WHAT="CORRECTED FULL RUN: ten NFS views vs ten plain Git worktrees. Hard cap 15 minutes of measurement, plus about 1.5 minutes of setup and up to 90 s of cleanup. It stops earlier if the preflight fails or the sample cannot fit." ;;
esac
say "Treepool V.1 NFS loopback measurement"
[ "$REHEARSE" = 1 ] && say "  *** REHEARSAL: no NFS mount will be used; the numbers mean nothing about NFS ***"
say "  $WHAT"
say "  macOS $OSV ($ARCH). Temp folder under $TMPD. Peak disk about $PEAK_DISK_MB MB, ${FREE_MB} MB free."
say "  Server: 127.0.0.1 only, current user only. Soft mounts with short timeouts (differs from the hard-mount production decision)."
say "  No sudo, no installs, no downloads. Everything is removed at the end; results go to vfs/out/."
[ "$MODE" = dry ] || say "  macOS may ask once whether Terminal can access a network volume: click Allow."
[ "$MODE" != full ] || say "  Please keep the Mac otherwise idle while it runs."
if [ "$YES" != 1 ]; then
  printf 'Continue? [y/N] '
  read -r ans
  case "$ans" in y|Y|yes|YES) ;; *) say "Cancelled."; exit 0 ;; esac
fi

# ---- build (offline only) -------------------------------------------------
say "Building the server and scan tool (offline)..."
( cd "$VFS_DIR" && cargo build --release --offline --locked --quiet ) \
  || die "offline build failed. Dependencies must already be in the local cargo cache; this script never downloads. Nothing was changed." 1

# ---- fresh temp folder + setup ----------------------------------------------
ROOT="$(mktemp -d "$TMPD/tpv1-run.XXXXXX")" || die "mktemp failed" 1
touch "$ROOT/.tpv1-root"
STAMP="$(date +%Y%m%d-%H%M%S)"
SUFFIX=""; [ "$MODE" = full ] || SUFFIX="-$MODE"
[ "$REHEARSE" = 1 ] && SUFFIX="$SUFFIX-REHEARSAL"
OUT="$VFS_DIR/out/v1-$STAMP$SUFFIX"
mkdir -p "$OUT"
say "Setting up the test repository and worktrees in $ROOT ..."
SETUP_FLAG=""; { [ "$MODE" = diag ] || [ "$MODE" = probe ]; } && SETUP_FLAG="--light"
# shellcheck disable=SC2086
python3 -I "$VFS_DIR/harness/v1.py" setup "$ROOT" $SETUP_FLAG >"$OUT/setup.json" || die "setup failed" 1

# ---- run ----------------------------------------------------------------
FLAG=""
[ "$MODE" = dry ] && FLAG="--dry-run"
[ "$MODE" = probe ] && FLAG="--probe-only"
[ "$MODE" = diag ] && FLAG="--diagnose"
# shellcheck disable=SC2086
python3 -I "$VFS_DIR/harness/v1.py" run "$ROOT" --out "$OUT" $FLAG
HRC=$?

case "$HRC" in
  0) ;;
  3) say ""
     say "macOS refused to let this program read the mounted folder (Operation not permitted)."
     say "macOS should have shown a window asking to allow access to files on a network volume."
     say "If it did not, open System Settings > Privacy & Security > Files & Folders > Terminal and"
     say "turn on Network Volumes (or add Terminal under Full Disk Access), then run this again." ;;
  4) say ""; say "macOS did not answer within 120 s. If a permission window is open, answer it and run again." ;;
  5) say ""; say "The run was STOPPED by a run control (see below). This is an incomplete result, not a pass."
     [ -f "$OUT/summary.md" ] && grep -E "Run stopped|Preflight:" "$OUT/summary.md" | head -3 ;;
  6) say ""; say "Cleanup failed. See above." ;;
  *) say ""; say "The run stopped with an error (code $HRC). See $OUT/summary.md." ;;
esac

finish
say ""
say "Output folder: $OUT"
say "  summary.md   human summary"
say "  results.jsonl, results.json   raw results"
if [ "$CLEANUP_FAILED" = 1 ]; then HRC=6; fi
if [ "$REHEARSE" = 1 ]; then
  say "*** REHEARSAL: no NFS mount was used. Nothing here is a result. ***"
elif [ "$MODE" = diag ] || [ "$MODE" = full ]; then
  say "Please tell the orchestrator: results are in ($OUT)"
fi
if [ "$MODE" != diag ] && [ -f "$OUT/summary.md" ]; then
  sed -n '/Result per target/,/Decision-rule inputs/p' "$OUT/summary.md"
fi
exit "$HRC"
