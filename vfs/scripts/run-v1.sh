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
#     4. times three things in both setups: "git status", a real build, and an
#        editor-style scan of every file,
#     5. checks a list of file behaviours (symlinks, permissions, case, ...),
#     6. unmounts everything, stops the server and deletes the temporary folder.
#   Results are saved in vfs/out/v1-<time>/ inside the Treepool worktree.
#
# WHAT IT WILL NOT DO
#   No sudo, no password, no installs, no downloads, no system settings, no
#   touching your own repositories, nothing reachable from other machines.
#   Mounts exist only under the temporary folder. They are removed when the
#   script ends, even on Ctrl-C or an error.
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
#   run-v1.sh                 full measurement (see the printed estimate)
#   run-v1.sh --dry-run       no mounts: build, fixture, server check, plain-Git arm only
#   run-v1.sh --diagnose      at most 3 minutes after setup: ONE view, up to two "git status" calls,
#                             server tracing, a 10 s sample of the server, nfsstat before/after.
#                             Explains why a run is slow. Run this before the full run.
#   options: --yes (skip the y/N question), --help
# EXIT CODES
#   0 done, 1 error, 2 refused (preflight), 3 macOS blocked reading the mount,
#   4 no answer from macOS in 120 s, 130 interrupted
# IF SOMETHING LOOKS WRONG: press Ctrl-C, then run cleanup-v1.sh from this folder.
set -u -o pipefail

MODE=full
YES=0
for a in "$@"; do
  case "$a" in
    --dry-run) MODE=dry ;;
    --probe-only) MODE=probe ;;
    --diagnose) MODE=diag ;;
    --yes|-y) YES=1 ;;
    -h|--help) sed -n '2,50p' "$0"; exit 0 ;;
    *) echo "run-v1: unknown option $a (try --help)" >&2; exit 2 ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
VFS_DIR="$(cd "$SCRIPT_DIR/.." && pwd -P)"
CLEANUP="$SCRIPT_DIR/cleanup-v1.sh"
# The dry run cannot see the NFS arm, so this is a guess, not a measurement. The first
# full run took 2 minutes per git status pass and was stopped after 39 minutes.
ESTIMATE_MIN="${TPV1_ESTIMATE_MIN:-30}"
PEAK_DISK_MB="${TPV1_PEAK_DISK_MB:-1000}"

say() { printf '%s\n' "$*"; }
die() { say "run-v1: $*" >&2; exit "${2:-2}"; }

ROOT=""
LOCK=""
RC=0
cleaned=0
finish() {
  [ "$cleaned" = 1 ] && return
  cleaned=1
  if [ -n "$ROOT" ]; then
    say ""
    say "Cleaning up (unmount, stop server, delete temp folder)..."
    "$CLEANUP" --root "$ROOT"
  fi
  # only the run that created the lock removes it
  if [ -n "$LOCK" ]; then rmdir "$LOCK" 2>/dev/null; fi
  return 0
}
# shellcheck disable=SC2329
on_exit() { RC=$?; finish; exit "$RC"; }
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
  diag)  WHAT="DIAGNOSE (about 4 minutes in total, 3 of them mounted): one NFS view, up to two git status calls, server tracing." ;;
  dry)   WHAT="DRY RUN (no mounts): build, fixture, server check, plain-Git arm only, about 5 minutes." ;;
  full)  WHAT="FULL RUN (about $ESTIMATE_MIN minutes): ten NFS views vs ten plain Git worktrees, 3 workloads, probes." ;;
esac
say "Treepool V.1 NFS loopback measurement"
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
OUT="$VFS_DIR/out/v1-$STAMP$SUFFIX"
mkdir -p "$OUT"
say "Setting up the test repository and ten plain worktrees in $ROOT ..."
SETUP_FLAG=""; [ "$MODE" = diag ] && SETUP_FLAG="--light"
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
  *) say ""; say "The run stopped with an error (code $HRC). See $OUT/summary.md." ;;
esac

finish
say ""
say "Output folder: $OUT"
say "  summary.md   human summary"
say "  results.jsonl, results.json   raw results"
if [ "$MODE" = diag ]; then
  say "Please send back the whole folder: $OUT"
elif [ -f "$OUT/summary.md" ]; then
  sed -n '/Result per target/,/Plain-language result/p' "$OUT/summary.md"
fi
exit "$HRC"
