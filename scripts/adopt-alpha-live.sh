#!/usr/bin/env bash
# Put a signed, notarized Tadpole.app (the alpha) in place of the programs a Mac is running now, with a way back.
#
# Written for the owner's own Mac on 2026-12-09 (swap from the unsigned 2026-12-08 cut-over build to 0.1.0-alpha.1).
# It is a one-off operations script, not part of the product. Read it before you run it.
#
#   adopt-alpha-live.sh baseline [<dir>]            read only: record what is running now (default dir: a new temp dir)
#   adopt-alpha-live.sh backup                      needs the service and the tray stopped; copies everything the swap changes into
#                                                   ~/.tadpole/rollback-alpha-<time>/ and prints that folder
#   adopt-alpha-live.sh rollback [--dry-run] [<backup dir>]
#                                                   put the backup back (default: the newest rollback-alpha-*). --dry-run changes
#                                                   nothing and checks that every file it would restore is there and intact.
#   adopt-alpha-live.sh run                         the whole swap: freeze check, baseline, stop, backup, install, verify.
#                                                   Any failed check runs the rollback by itself and exits 1.
#   adopt-alpha-live.sh verify <baseline dir>       only the checks, after a swap
#
# Layout decision (2026-12-09). The signed programs live in Tadpole.app/Contents/Helpers and stay the single source. The
# running install is made by the alpha's own `tadpole setup` (the supported path), which COPIES them to ~/.tadpole/bin and
# ~/.tadpole/shimbin and writes ~/.tadpole/install.json:
#   * paths that launchd, the shell PATH line, `tadpole doctor` and `tadpole uninstall` already know stay the same, so the two
#     launchd agents keep their shape (the app agent is repointed to /Applications/Tadpole.app);
#   * a copy is byte-identical to its Helpers original (checked by sha256 here), so it keeps the Developer ID signature;
#   * the Git shim must sit next to git-shim.conf in a directory of its own, named `git`, so it cannot run from Helpers anyway;
#   * replacing /Applications/Tadpole.app later does not swap the program under a running service.
# install.json also keeps the app from opening its first-run window over a working install.
#
# Never: a reboot, deleting a worktree, touching any repository except reading it, deleting rollback-r1, handling a secret.
# The real repositories are only read (git status, worktree list, refs). The shim probes use a disposable repo under /tmp.
set -u

# shellcheck source=lib-safe-tmp.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib-safe-tmp.sh"

H="${HOME:?}"
TPD="$H/.tadpole"
N="$H/Library/Application Support/Tadpole"
LA="$H/Library/LaunchAgents"
LOGD="$H/Library/Logs/Tadpole"
APP="${TADPOLE_ALPHA_APP:-/Applications/Tadpole.app}"
HELP="$APP/Contents/Helpers"
SVC=io.github.dills122.tadpole.service
APPL=io.github.dills122.tadpole.app
GIT=/usr/bin/git
UIDN="$(id -u)"
WANT_VERSION="${WANT_VERSION:-0.1.0-alpha.1}"
MODE="${1:-}"; [ $# -gt 0 ] && shift

[ "$(uname)" = Darwin ] || { echo "refusing: macOS only"; exit 9; }
[ "$UIDN" != 0 ] || { echo "refusing: do not run as root"; exit 9; }
# Plain Git and no shim for every read this script makes, and no Orchestrator wrapper directory.
PATH="$(printf '%s' "$PATH" | tr ':' '\n' | grep -v '/\.tadpole/shimbin$' | grep -v '/ao-path/' | paste -sd: -)"
export PATH

STEP="-"; FAILED=0; AUTO_ROLLBACK=0; DRY=0
step() { STEP="$1"; echo; echo "=== [$(date '+%H:%M:%S')] $1 ==="; }
say() { echo "    $*"; }
pass() { echo "[PASS] $1"; }
warn() { echo "[WARN] $1"; }
# The probe repository is enrolled in the live registry for a moment. Whatever fails after that, take it out again BEFORE any
# rollback stops the service (a rollback leaves the registry alone when the schema is unchanged).
PROBE_DIR=""
probe_cleanup() {
  local P="$PROBE_DIR" real
  [ -n "$P" ] || return 0
  PROBE_DIR=""
  case "$P" in */tadpole-alpha-probe.?*) ;; *) echo "[WARN] not cleaning up unexpected probe dir '$P'"; return 0;; esac
  [ -d "$P" ] || return 0
  if [ -d "$P/repo" ]; then
    "$GIT" -C "$P/repo" worktree remove --force "$P/repo-x" >/dev/null 2>&1
    ( cd "$P/repo" && "$TPD/bin/tadpole" release --purge --yes >/dev/null 2>&1 )
    # the registry stores the physical path (/private/tmp/...), not the /tmp symlink path
    real="$(cd "$P/repo" && pwd -P)"
    if "$TPD/bin/tadpole" inventory --json 2>/dev/null | jq -e --arg p "$real" '[.repos[].primary_path] | index($p) | not' >/dev/null 2>&1; then
      echo "[ok]   probe repository released and no longer enrolled"
    else
      echo "[WARN] the probe repository may still be enrolled: run  cd $P/repo && $TPD/bin/tadpole release --purge --yes  (the folder is kept for that)"
      return 0
    fi
  fi
  safe_rm_rf "$P" && echo "[ok]   probe directory removed"
}
fail() {
  echo "[FAIL] $1"; FAILED=1
  probe_cleanup
  if [ "$AUTO_ROLLBACK" = 1 ]; then
    AUTO_ROLLBACK=0
    echo "STOPPED at: $STEP. Running the rollback now."
    local rb=0
    if [ -n "${BK:-}" ] && [ -f "$BK/SHA256" ]; then do_rollback "$BK" 0 || rb=1; else restart_old || rb=1; fi
    if [ "$rb" = 0 ]; then
      echo "ROLLED BACK because: $1"
    else
      echo "ROLLBACK FAILED (the original failure was: $1). The alpha may still be installed or the service may be down."
      if [ -n "${BK:-}" ] && [ -f "$BK/SHA256" ]; then
        echo "Restore by hand from $BK, or run: bash $0 rollback $BK   (RESTORE_STATE=1 also restores the saved service state)"
      else
        echo "Nothing was replaced. Start the old service by hand: launchctl bootstrap gui/$UIDN $LA/$SVC.plist && launchctl kickstart gui/$UIDN/$SVC; open $TPD/Tadpole.app"
      fi
    fi
  else
    echo "STOPPED at: $STEP."
  fi
  exit 1
}
# Nothing was replaced yet (no finished backup): only start again what the stop step ended.
restart_old() {
  echo "Nothing was replaced. Starting again what was stopped: the old service through launchd, then the old tray."
  launchctl bootstrap "gui/$UIDN" "$LA/$SVC.plist" 2>/dev/null; launchctl kickstart "gui/$UIDN/$SVC"
  if wait_listen; then echo "[ok]   old service answers again"; else echo "[FAIL] the old service does not answer; run: launchctl bootstrap gui/$UIDN $LA/$SVC.plist"; open "$TPD/Tadpole.app"; return 1; fi
  open "$TPD/Tadpole.app"
}
chk() { local d="$1"; shift; if "$@" >/dev/null 2>&1; then pass "$d"; else fail "$d   (command: $*)"; fi; }
not() { ! "$@"; }
sha() { shasum -a 256 < "$1" | cut -d' ' -f1; }
listens() { nc -U -w 1 "$1" </dev/null >/dev/null 2>&1; }
nproc_named() { pgrep -x "$1" | wc -l | tr -d ' '; }
wait_gone() { local n; for n in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do pgrep -x "$1" >/dev/null || return 0; sleep 1; done; return 1; }
wait_listen() { local n; for n in $(seq 1 30); do listens "$N/tadpole.sock" && return 0; sleep 1; done; return 1; }
agent_loaded() { launchctl print "gui/$UIDN/$1" >/dev/null 2>&1; }
cdir() { "$GIT" -C "$1" rev-parse --path-format=absolute --git-common-dir; }
msha() { local f="$1/enabled"; [ -e "$f" ] || f="$1/paused"; shasum -a 256 < "$f"; }
run() { # run a command, or only print it in a dry run
  if [ "$DRY" = 1 ]; then echo "    would run: $*"; else "$@"; fi
}

# Repositories in the live registry, from the registry itself (read only; the service may be stopped).
repos_from_registry() {
  sqlite3 -readonly "$N/registry.db" "select cast(primary_path as text) from repository"
}

# ---------------------------------------------------------------------------------------------------------------------
# BASELINE: read only. Uses the programs that are installed now.
do_baseline() {
  local B="$1" T="$TPD/bin/tadpole"
  mkdir -p "$B" || return 1
  "$T" --version > "$B/version.txt" 2>&1
  "$T" status --json > "$B/status.json" || return 1
  "$T" status > "$B/status.txt" 2>&1
  "$T" doctor > "$B/doctor.txt" 2>&1; echo "$?" > "$B/doctor.exit"
  "$T" inventory --json > "$B/inventory.json" || return 1
  jq -S '.counts' "$B/status.json" > "$B/counts.json"
  jq -r '.daemon.pid' "$B/status.json" > "$B/daemon.pid"
  jq -r '.daemon.version' "$B/status.json" > "$B/daemon.version"
  jq -r '.socket_path' "$B/status.json" > "$B/socket.path"
  jq -r '.repos[].primary_path' "$B/inventory.json" > "$B/repos.txt"
  local i=0 r cd
  : > "$B/repos.table"
  while IFS= read -r r; do
    [ -n "$r" ] || continue
    cd="$(cdir "$r")" || return 1
    "$T" inventory "$r" --json 2>/dev/null | jq -S '[.worktrees[] | {path, id, branch, kind, coverage}] | sort_by(.path)' > "$B/repo$i.inventory.json"
    "$GIT" -C "$r" worktree list --porcelain | grep -v '^HEAD ' > "$B/repo$i.git-worktrees.txt"
    "$GIT" -C "$r" for-each-ref | shasum -a 256 | cut -d' ' -f1 > "$B/repo$i.refs.sha"
    "$GIT" -C "$r" status --porcelain=v1 | shasum -a 256 | cut -d' ' -f1 > "$B/repo$i.git-status.sha"
    msha "$cd/tadpole" | cut -d' ' -f1 > "$B/repo$i.marker.sha"
    echo "$cd" > "$B/repo$i.common"
    printf '%s\t%s worktrees in the service, %s in git\n' "$r" "$(jq length "$B/repo$i.inventory.json")" "$(grep -c '^worktree ' "$B/repo$i.git-worktrees.txt")" >> "$B/repos.table"
    i=$((i + 1))
  done < "$B/repos.txt"
  echo "$i" > "$B/repos.count"
  cat "$N/installed_at" > "$B/installed_at.txt"
  cat "$N/epochs.json" > "$B/epochs.json"
  sqlite3 -readonly "$N/registry.db" "pragma user_version" > "$B/user_version.txt"
  [ -e "$TPD/install.json" ] && echo yes > "$B/install-json.txt" || echo no > "$B/install-json.txt"
  pgrep -x tadpoled | paste -sd, - > "$B/pids.tadpoled"
  pgrep -x TadpoleMenuBar | paste -sd, - > "$B/pids.tray"
  { agent_loaded "$SVC" && echo loaded || echo not-loaded; } > "$B/agent.service"
  { agent_loaded "$APPL" && echo loaded || echo not-loaded; } > "$B/agent.app"
  shasum -a 256 "$TPD"/bin/* "$TPD"/shimbin/* 2>/dev/null > "$B/binaries.sha"
  cp -p "$LA"/io.github.dills122.tadpole.*.plist "$B/" 2>/dev/null
  wc -l < "$LOGD/service.log" 2>/dev/null | tr -d ' ' > "$B/log.service.lines"
  wc -l < "$N/tadpoled.log" 2>/dev/null | tr -d ' ' > "$B/log.tadpoled.lines"
  date -u +%FT%TZ > "$B/taken-at"
}

print_baseline() {
  local B="$1"
  echo "  version:        $(cat "$B/version.txt")"
  echo "  daemon:         pid $(cat "$B/daemon.pid"), version $(cat "$B/daemon.version")"
  echo "  socket:         $(cat "$B/socket.path")  (answers: $(listens "$(cat "$B/socket.path")" && echo yes || echo no))"
  echo "  registry:       schema $(cat "$B/user_version.txt"); installed_at $(cat "$B/installed_at.txt")"
  echo "  counts:         $(jq -c . "$B/counts.json")"
  echo "  repositories:   $(cat "$B/repos.count")"; sed 's/^/    /' "$B/repos.table"
  echo "  launchd:        service $(cat "$B/agent.service"), app $(cat "$B/agent.app")"
  echo "  processes:      tadpoled [$(cat "$B/pids.tadpoled")], tray [$(cat "$B/pids.tray")]"
  echo "  install.json:   $(cat "$B/install-json.txt")"
  echo "  doctor:         exit $(cat "$B/doctor.exit")"; sed 's/^/    /' "$B/doctor.txt"
}

# ---------------------------------------------------------------------------------------------------------------------
# BACKUP: everything the swap changes, copied while nothing writes to it.
do_backup() { # prints the folder on the last line of stdout
  local R="$TPD/rollback-alpha-$(date +%Y%m%d-%H%M%S)" r
  # TADPOLE_TEST_BACKUP_RUNNING=1 is for a rehearsal on a COPY of the home folder only (the copy is then not consistent).
  [ -z "$(pgrep -x tadpoled)" ] || [ "${TADPOLE_TEST_BACKUP_RUNNING:-0}" = 1 ] || { echo "backup refused: tadpoled is still running (the registry and its WAL must be quiet)" >&2; return 1; }
  [ -e "$R" ] && { echo "backup refused: $R exists" >&2; return 1; }
  mkdir -p "$R/bin" "$R/shimbin" "$R/LaunchAgents" || return 1
  cp -cR "$TPD/bin/." "$R/bin/" || return 1
  cp -cR "$TPD/shimbin/." "$R/shimbin/" || return 1
  cp -cR "$TPD/Tadpole.app" "$R/Tadpole.app" || return 1
  cp -p "$LA"/io.github.dills122.tadpole.*.plist "$R/LaunchAgents/" || return 1
  cp -cR "$N" "$R/Tadpole.state" || return 1          # registry.db, registry.db-wal, registry.db-shm, epochs.json, installed_at, logs
  if [ -e "$TPD/install.json" ]; then cp -p "$TPD/install.json" "$R/install.json"; echo yes > "$R/had-install-json"; else echo no > "$R/had-install-json"; fi
  [ -e "$TPD/previous" ] && echo yes > "$R/had-previous" || echo no > "$R/had-previous"
  sqlite3 -readonly "$N/registry.db" "pragma user_version" > "$R/user_version.txt"
  i=0; : > "$R/repos.txt"
  while IFS= read -r r; do
    [ -n "$r" ] || continue
    local cd; cd="$(cdir "$r")" || return 1
    cp -cR "$cd/tadpole" "$R/repo$i-tadpole.state" || return 1   # the repository's marker and journal only; nothing else of the repository
    printf '%s\t%s\n' "$i" "$cd" >> "$R/repos.txt"
    i=$((i + 1))
  done < <(repos_from_registry)
  ( cd "$R" && find bin shimbin LaunchAgents Tadpole.app Tadpole.state -type f -exec shasum -a 256 {} + | sort -k2 ) > "$R/SHA256" || return 1
  echo "$R"
}

# ---------------------------------------------------------------------------------------------------------------------
# ROLLBACK
latest_backup() { ls -1d "$TPD"/rollback-alpha-* 2>/dev/null | sort | tail -1; }

do_rollback() { # $1 backup dir, $2 = 1 for a dry run
  local R="$1" dry="${2:-0}" f p n
  DRY="$dry"
  step "ROLLBACK from ${R:-<none>}$([ "$dry" = 1 ] && echo ' (dry run: nothing is changed)')"
  [ -n "$R" ] && [ -d "$R" ] || { echo "[FAIL] no backup folder; nothing to restore from"; return 1; }
  [ -f "$R/SHA256" ] || { echo "[FAIL] $R has no SHA256: the backup is not finished; nothing was replaced before step backup"; return 1; }
  # 0. the backup itself must be intact before anything is stopped or replaced
  if ( cd "$R" && shasum -a 256 -c SHA256 >/dev/null 2>&1 ); then pass "backup is intact: every file in $R matches its recorded sha256"; else echo "[FAIL] backup checksums do not match; refusing to roll back from a damaged backup"; ( cd "$R" && shasum -a 256 -c SHA256 2>&1 | grep -v ': OK$' | head ); return 1; fi
  for f in bin/tadpole bin/tadpoled shimbin/git shimbin/git-shim.conf Tadpole.app/Contents/MacOS/TadpoleMenuBar \
           LaunchAgents/$SVC.plist LaunchAgents/$APPL.plist Tadpole.state/registry.db Tadpole.state/epochs.json Tadpole.state/installed_at; do
    [ -e "$R/$f" ] || { echo "[FAIL] backup is missing $f"; return 1; }
  done
  pass "backup holds the programs, shim, tray, both launchd plists and the service state"
  # 1. stop what runs now
  say "1. stop: tray, then the launchd agents (service and app), then any stray tadpoled"
  run pkill -x TadpoleMenuBar
  run launchctl bootout "gui/$UIDN/$APPL"
  run launchctl bootout "gui/$UIDN/$SVC"
  run pkill -x tadpoled
  if [ "$dry" = 0 ]; then
    wait_gone TadpoleMenuBar; wait_gone tadpoled
    pgrep -x tadpoled >/dev/null && { echo "[FAIL] a tadpoled still runs after the stop"; return 1; }
    listens "$N/tadpole.sock" && { echo "[FAIL] something still listens on the socket"; return 1; }
  fi
  # 2. restore, temp file + rename
  say "2. restore programs and shim (temp file, then rename)"
  for f in bin/tadpole bin/tadpoled shimbin/git shimbin/git-shim.conf; do
    run cp -p "$R/$f" "$TPD/$f.rb"; run mv "$TPD/$f.rb" "$TPD/$f"
  done
  say "   restore the tray app folder"
  run rm -rf "$TPD/Tadpole.app"; run cp -cR "$R/Tadpole.app" "$TPD/Tadpole.app"
  say "   restore both launchd plists"
  run cp -p "$R/LaunchAgents/$SVC.plist" "$LA/$SVC.plist"
  run cp -p "$R/LaunchAgents/$APPL.plist" "$LA/$APPL.plist"
  say "   put back the install record state: install.json was there before: $(cat "$R/had-install-json")"
  if [ "$(cat "$R/had-install-json")" = no ]; then
    # only the one file the alpha's setup wrote, and only because the backup says there was none
    [ -e "$TPD/install.json" ] && { run mv "$TPD/install.json" "$TPD/install.json.removed-by-rollback.$(date +%Y%m%d-%H%M%S)"; }
  else
    run cp -p "$R/install.json" "$TPD/install.json"
  fi
  if [ "$(cat "$R/had-previous")" = no ] && [ -e "$TPD/previous" ]; then
    run mv "$TPD/previous" "$TPD/previous.removed-by-rollback.$(date +%Y%m%d-%H%M%S)"
  fi
  # 3. state: only when the alpha changed the schema, or when asked. The old service reads the current state otherwise.
  local now_ver="" bk_ver; bk_ver="$(cat "$R/user_version.txt")"
  [ -f "$N/registry.db" ] && now_ver="$(sqlite3 -readonly "$N/registry.db" 'pragma user_version' 2>/dev/null)"
  if [ "${RESTORE_STATE:-0}" = 1 ] || [ "$now_ver" != "$bk_ver" ]; then
    say "3. restore the service state (schema now '${now_ver:-unreadable}', backup $bk_ver, RESTORE_STATE=${RESTORE_STATE:-0}); current folder is moved aside, not deleted"
    run mv "$N" "$N.after-alpha.$(date +%Y%m%d-%H%M%S)"; run cp -cR "$R/Tadpole.state" "$N"
    while IFS=$'\t' read -r i cd; do
      [ -n "$i" ] || continue
      run mv "$cd/tadpole" "$cd/tadpole.after-alpha.$(date +%Y%m%d-%H%M%S)"; run cp -cR "$R/repo$i-tadpole.state" "$cd/tadpole"
    done < "$R/repos.txt"
  else
    say "3. service state and repository markers: left as they are (schema $now_ver = backup $bk_ver; RESTORE_STATE=1 restores them)"
  fi
  # 4. verify the restored files, then start the old service the way it ran
  if [ "$dry" = 0 ]; then
    ( cd "$R" && shasum -a 256 -c SHA256 2>&1 | grep -E 'bin/|shimbin/|LaunchAgents/' | grep -v ': OK$' ) | head -3 | grep -q . \
      && { echo "[FAIL] restored files differ from the backup"; return 1; }
    for f in bin/tadpole bin/tadpoled shimbin/git shimbin/git-shim.conf; do cmp -s "$R/$f" "$TPD/$f" || { echo "[FAIL] $f differs from the backup after restore"; return 1; }; done
    for f in $SVC $APPL; do cmp -s "$R/LaunchAgents/$f.plist" "$LA/$f.plist" || { echo "[FAIL] plist $f differs from the backup after restore"; return 1; }; done
    pass "restored programs, shim and plists are byte-identical to the backup"
  fi
  say "4. start the old service through launchd (bootstrap + kickstart, what \`tadpole service install\` does)"
  run launchctl bootstrap "gui/$UIDN" "$LA/$SVC.plist"
  run launchctl kickstart "gui/$UIDN/$SVC"
  if [ "$dry" = 0 ]; then
    wait_listen || { echo "[FAIL] no listener after the rollback start"; return 1; }
    agent_loaded "$SVC" && pass "launchd has the service job" || { echo "[FAIL] launchd does not have the service job"; return 1; }
    "$TPD/bin/tadpole" status >/dev/null && pass "old status answers: $("$TPD/bin/tadpole" --version)" || { echo "[FAIL] status does not answer"; return 1; }
  fi
  say "5. reopen the old tray (it was running before the swap)"
  run open "$TPD/Tadpole.app"
  if [ "$dry" = 0 ]; then
    sleep 4
    [ "$(nproc_named tadpoled)" = 1 ] && pass "exactly one tadpoled" || echo "[WARN] tadpoled count is $(nproc_named tadpoled)"
    [ "$(nproc_named TadpoleMenuBar)" = 1 ] && pass "exactly one tray" || echo "[WARN] tray count is $(nproc_named TadpoleMenuBar)"
    "$TPD/bin/tadpole" doctor 2>&1 | sed 's/^/    /'
  fi
  [ "$dry" = 1 ] && echo "DRY RUN OK: the backup is intact and every restore step above has its source. Nothing was changed."
  DRY=0
  return 0
}

# ---------------------------------------------------------------------------------------------------------------------
# VERIFY: after the swap. $1 = baseline dir.
do_verify() {
  local B="$1" T="$TPD/bin/tadpole" i r cd out V
  step "VERIFY 1: programs are the alpha, byte for byte, and signed"
  for pair in "tadpole:tadpole" "tadpoled:tadpoled"; do
    [ "$(sha "$TPD/bin/${pair%%:*}")" = "$(sha "$HELP/${pair##*:}")" ] && pass "~/.tadpole/bin/${pair%%:*} == Helpers/${pair##*:}" || fail "~/.tadpole/bin/${pair%%:*} differs from Helpers/${pair##*:}"
  done
  [ "$(sha "$TPD/shimbin/git")" = "$(sha "$HELP/tadpole-git-shim")" ] && pass "~/.tadpole/shimbin/git == Helpers/tadpole-git-shim" || fail "shim differs from Helpers/tadpole-git-shim"
  for f in "$TPD/bin/tadpole" "$TPD/bin/tadpoled" "$TPD/shimbin/git"; do
    chk "codesign strict verify $f" codesign --verify --strict "$f"
    codesign -dvv "$f" 2>&1 | grep -q 'TeamIdentifier=3DDR84M4JS' && pass "  team 3DDR84M4JS ($f)" || fail "$f is not signed by team 3DDR84M4JS"
  done
  chk "bin holds exactly tadpole and tadpoled" test "$(ls "$TPD/bin" | paste -sd, -)" = "tadpole,tadpoled"
  chk "shimbin holds exactly git and git-shim.conf" test "$(ls "$TPD/shimbin" | paste -sd, -)" = "git,git-shim.conf"
  chk "pinned real git is /usr/bin/git" grep -q '^real_git *= */usr/bin/git$' "$TPD/shimbin/git-shim.conf"
  chk "install.json exists (keeps the app's first-run window away)" test -s "$TPD/install.json"
  chk "install.json is valid JSON" jq -e . "$TPD/install.json"

  step "VERIFY 2: the daemon is the alpha, the socket answers, state kept"
  wait_listen || fail "no listener on the socket"
  pass "socket answers: $N/tadpole.sock"
  "$T" status --json > "$B/after.status.json" || fail "status --json failed"
  v="$(jq -r '.daemon.version' "$B/after.status.json")"; p="$(jq -r '.daemon.pid' "$B/after.status.json")"
  [ "$v" = "$WANT_VERSION" ] && pass "daemon version $v, pid $p (was pid $(cat "$B/daemon.pid"), version $(cat "$B/daemon.version"))" || fail "daemon version is '$v', wanted $WANT_VERSION"
  [ "$p" != "$(cat "$B/daemon.pid")" ] && pass "daemon pid changed: it is a new process" || fail "daemon pid is still the old one"
  ps -o command= -p "$p" | grep -q "^$TPD/bin/tadpoled " && pass "daemon runs $TPD/bin/tadpoled" || fail "daemon pid $p does not run $TPD/bin/tadpoled"
  chk "tadpole --version says the alpha" sh -c "'$T' --version | grep -q '$WANT_VERSION'"
  [ "$(cat "$N/installed_at")" = "$(cat "$B/installed_at.txt")" ] && pass "installed_at kept ($(cat "$N/installed_at"))" || fail "installed_at changed"
  [ "$(jq -S . "$N/epochs.json" | shasum)" = "$(jq -S . "$B/epochs.json" | shasum)" ] && pass "epochs.json kept" || fail "epochs.json changed"
  now_ver="$(sqlite3 -readonly "$N/registry.db" 'pragma user_version')"
  [ "$now_ver" = "$(cat "$B/user_version.txt")" ] && pass "registry schema unchanged ($now_ver)" || fail "registry schema changed from $(cat "$B/user_version.txt") to $now_ver (rollback will restore the saved state)"
  jq -S '.counts' "$B/after.status.json" > "$B/after.counts.json"
  if diff -q "$B/counts.json" "$B/after.counts.json" >/dev/null; then pass "status counts equal the baseline: $(jq -c . "$B/after.counts.json")"; else
    echo "    baseline: $(jq -c . "$B/counts.json")"; echo "    now:      $(jq -c . "$B/after.counts.json")"
    CONCURRENT=1   # judged with the per-worktree comparison below, which separates a real change from another worker's
  fi

  step "VERIFY 3: every enrolled repository reconciles with the same worktrees; no data change"
  i=0
  while IFS= read -r r; do
    [ -n "$r" ] || continue
    cd="$(cat "$B/repo$i.common")"
    "$T" inventory "$r" --json 2>/dev/null | jq -S '[.worktrees[] | {path, id, branch, kind, coverage}] | sort_by(.path)' > "$B/repo$i.after.inventory.json" || fail "inventory of repo $i failed"
    "$GIT" -C "$r" worktree list --porcelain | grep -v '^HEAD ' > "$B/repo$i.after.git-worktrees.txt"
    if diff -q "$B/repo$i.inventory.json" "$B/repo$i.after.inventory.json" >/dev/null; then
      pass "repo $i ($r): $(jq length "$B/repo$i.after.inventory.json") worktrees, identical path/id/branch/kind/coverage to the baseline"
    else
      # another worker may have made or removed a worktree during the window: acceptable only when git moved by the same amount
      jq -r '.[].path' "$B/repo$i.inventory.json" | sort > "$B/repo$i.inv.before"; jq -r '.[].path' "$B/repo$i.after.inventory.json" | sort > "$B/repo$i.inv.after"
      sed -n 's/^worktree //p' "$B/repo$i.git-worktrees.txt" | sort > "$B/repo$i.git.before"; sed -n 's/^worktree //p' "$B/repo$i.after.git-worktrees.txt" | sort > "$B/repo$i.git.after"
      comm -13 "$B/repo$i.inv.before" "$B/repo$i.inv.after" > "$B/repo$i.inv.added"; comm -23 "$B/repo$i.inv.before" "$B/repo$i.inv.after" > "$B/repo$i.inv.gone"
      comm -13 "$B/repo$i.git.before" "$B/repo$i.git.after" > "$B/repo$i.git.added"; comm -23 "$B/repo$i.git.before" "$B/repo$i.git.after" > "$B/repo$i.git.gone"
      echo "    service added: $(paste -sd' ' "$B/repo$i.inv.added") | gone: $(paste -sd' ' "$B/repo$i.inv.gone")"
      echo "    git added:     $(paste -sd' ' "$B/repo$i.git.added") | gone: $(paste -sd' ' "$B/repo$i.git.gone")"
      comm -12 "$B/repo$i.inv.before" "$B/repo$i.inv.after" > "$B/repo$i.inv.common"
      keep='($c | split("\n")) as $cp | map(select(.path as $p | $cp | index($p)))'
      jq -S --rawfile c "$B/repo$i.inv.common" "$keep" "$B/repo$i.inventory.json" > "$B/repo$i.common.before.json"
      jq -S --rawfile c "$B/repo$i.inv.common" "$keep" "$B/repo$i.after.inventory.json" > "$B/repo$i.common.after.json"
      if diff -q "$B/repo$i.inv.added" "$B/repo$i.git.added" >/dev/null && diff -q "$B/repo$i.inv.gone" "$B/repo$i.git.gone" >/dev/null \
         && diff -q "$B/repo$i.common.before.json" "$B/repo$i.common.after.json" >/dev/null; then
        warn "repo $i: the worktree list moved, and Git moved the same way (another worker created/removed a worktree during the window); all other worktrees identical"
      else
        diff "$B/repo$i.inventory.json" "$B/repo$i.after.inventory.json" | head -20
        fail "repo $i ($r): the service's worktrees differ from the baseline in a way Git does not explain"
      fi
    fi
    [ "$("$GIT" -C "$r" for-each-ref | shasum -a 256 | cut -d' ' -f1)" = "$(cat "$B/repo$i.refs.sha")" ] && pass "repo $i refs unchanged" || warn "repo $i refs changed (a branch moved: another worker; the swap never writes refs)"
    [ "$(msha "$cd/tadpole" | cut -d' ' -f1)" = "$(cat "$B/repo$i.marker.sha")" ] && pass "repo $i marker bytes unchanged" || fail "repo $i marker changed"
    [ "$("$GIT" -C "$r" status --porcelain=v1 | shasum -a 256 | cut -d' ' -f1)" = "$(cat "$B/repo$i.git-status.sha")" ] && pass "repo $i git status unchanged" || warn "repo $i git status changed (someone edited the main checkout; the swap never writes to it)"
    i=$((i + 1))
  done < "$B/repos.txt"
  [ "$i" = "$(cat "$B/repos.count")" ] && pass "all $i enrolled repositories checked" || fail "repository count differs"
  if [ "${CONCURRENT:-0}" = 1 ]; then
    # the status counts differed: allowed only when every repo comparison above passed or was explained by Git
    warn "status counts differ from the baseline; explained per repository above (any unexplained difference would have failed)"
  fi

  step "VERIFY 4: doctor and launchd"
  "$T" doctor --shim-dir "$TPD/shimbin" > "$B/after.doctor.txt" 2>&1; echo "    doctor exit $?"; sed 's/^/    /' "$B/after.doctor.txt"
  not grep -E '^\[(fail|FAIL|bad|stop|STOP|error)' "$B/after.doctor.txt" >/dev/null && pass "doctor has no failing line" || fail "doctor has a failing line"
  for k in service protocol registry volumes repositories markers unfinished 'shim installed' 'real git'; do
    grep -q "^\[ok  \] $k" "$B/after.doctor.txt" && pass "doctor [ok] $k" || fail "doctor does not say [ok] for: $k"
  done
  agent_loaded "$SVC" && pass "launchd: service agent loaded" || fail "launchd: service agent not loaded"
  launchctl print "gui/$UIDN/$SVC" | grep -q "program = $TPD/bin/tadpoled" && pass "launchd: service runs $TPD/bin/tadpoled" || fail "launchd: service program is not $TPD/bin/tadpoled"
  launchctl print "gui/$UIDN/$SVC" | grep -q 'state = running' && pass "launchd: service state = running" || fail "launchd: service not running"
  grep -q "$APP" "$LA/$APPL.plist" && pass "app login agent plist opens $APP" || fail "app login agent does not open $APP"
  plutil -lint "$LA/$SVC.plist" "$LA/$APPL.plist" >/dev/null && pass "both plists lint ok" || fail "plist lint failed"
  [ "$(nproc_named tadpoled)" = 1 ] && pass "exactly one tadpoled" || fail "tadpoled count is $(nproc_named tadpoled)"

  step "VERIFY 5: the menu bar app runs from /Applications and is signed"
  chk "Applications app: codesign deep strict" codesign --verify --deep --strict "$APP"
  chk "Applications app: Gatekeeper accepts it" spctl -a -t exec "$APP"
  chk "Applications app: notarization ticket stapled" xcrun stapler validate "$APP"
  if ! pgrep -x TadpoleMenuBar >/dev/null; then say "tray not running yet: opening $APP"; open "$APP"; fi
  for n in $(seq 1 50); do pgrep -x TadpoleMenuBar >/dev/null && break; sleep 0.2; done; sleep 3
  [ "$(nproc_named TadpoleMenuBar)" = 1 ] && pass "exactly one TadpoleMenuBar" || fail "TadpoleMenuBar count is $(nproc_named TadpoleMenuBar)"
  tp="$(pgrep -x TadpoleMenuBar)"
  ps -o command= -p "$tp" | grep -q "^$APP/Contents/MacOS/TadpoleMenuBar" && pass "tray pid $tp runs $APP/Contents/MacOS/TadpoleMenuBar" || fail "tray pid $tp does not run from $APP: $(ps -o command= -p "$tp")"
  codesign -dvv "$APP/Contents/MacOS/TadpoleMenuBar" 2>&1 | grep -q 'TeamIdentifier=3DDR84M4JS' && pass "tray executable signed by team 3DDR84M4JS" || fail "tray executable not signed by 3DDR84M4JS"
  step "VERIFY 6: logs (only lines written after the baseline)"
  bad=0
  for pair in "$LOGD/service.log:log.service.lines" "$N/tadpoled.log:log.tadpoled.lines"; do
    lf="${pair%%:*}"; off="$(cat "$B/${pair##*:}" 2>/dev/null || echo 0)"; [ -n "$off" ] || off=0
    [ -f "$lf" ] || { say "no $lf"; continue; }
    total="$(wc -l < "$lf" | tr -d ' ')"; [ "$total" -ge "$off" ] || off=0   # rotated by the new daemon: read the whole new file
    tail -n +"$((off + 1))" "$lf" > "$B/newlog.tmp"
    if grep -Eiq 'panic|fatal|error|failed|cannot|refus' "$B/newlog.tmp"; then
      echo "    error-like lines in $lf:"; grep -Ei 'panic|fatal|error|failed|cannot|refus' "$B/newlog.tmp" | tail -5 | sed 's/^/      /'; bad=1
    else pass "no error-like line in the $(wc -l < "$B/newlog.tmp" | tr -d ' ') new line(s) of $lf"; fi
  done
  [ "$bad" = 0 ] || fail "a log has error-like lines (read them above)"
  # informational only: the tray's own error log since it started (macOS prints some harmless ones for any app)
  /usr/bin/log show --last 3m --style compact --predicate "processID == $tp AND messageType == error" 2>/dev/null | grep -v '^Timestamp' | grep -v 'No entries' | head -5 | sed 's/^/    app error log: /'
  return 0
}

# Shim in a disposable repo, never a real one: plain git, then a clone-backend worktree create and remove, then release.
do_probe() {
  local P T="$TPD/bin/tadpole"
  step "VERIFY 7: the shim in a disposable repository (/tmp, never a real repository)"
  P="$(safe_tmp_dir tadpole-alpha-probe /tmp)" || fail "no temp dir"
  case "$P" in */tadpole-alpha-probe.?*) ;; *) fail "unexpected temp dir $P";; esac
  PROBE_DIR="$P"
  "$GIT" init -q -b main "$P/seed" && ( cd "$P/seed" && echo hi > f && "$GIT" add f && "$GIT" -c user.email=t@example.invalid -c user.name=t commit -qm init ) || fail "probe seed repo failed"
  "$GIT" clone -q --bare "$P/seed" "$P/origin.git" && "$GIT" clone -q "$P/origin.git" "$P/repo" || fail "probe clone failed"
  ( cd "$P/repo" && PATH="$TPD/shimbin:$PATH" git status --short >/dev/null && PATH="$TPD/shimbin:$PATH" git --version ) >/dev/null 2>&1 && pass "git status and git --version through the shim" || fail "git through the shim failed"
  first="$(cd "$P/repo" && PATH="$TPD/shimbin:$PATH" command -v git)"; [ "$first" = "$TPD/shimbin/git" ] && pass "shim is first for git in the probe PATH" || fail "shim is not first: $first"
  ( cd "$P/repo" && "$T" enroll "$P/repo" >/dev/null 2>&1 ) && pass "probe repository enrolled" || fail "enrol of the probe repo failed"
  out="$(cd "$P/repo" && PATH="$TPD/shimbin:$PATH" TADPOLE_GIT_SHIM_EXPLAIN=1 git worktree add -b probe-x "$P/repo-x" refs/remotes/origin/main 2>&1)"; rc=$?
  echo "$out" | sed 's/^/    /'
  if [ "$rc" = 0 ] && echo "$out" | grep -q 'tadpole-shim: created through the clone backend'; then pass "worktree add went through the clone backend"; else fail "worktree add through the shim failed or did not use the clone backend (rc $rc)"; fi
  [ "$(cat "$P/repo-x/f" 2>/dev/null)" = hi ] && pass "the new worktree has the file" || fail "the new worktree is empty"
  ( cd "$P/repo" && PATH="$TPD/shimbin:$PATH" git worktree list ) | grep -q "$P/repo-x" && pass "git worktree list shows it" || fail "git does not list the new worktree"
  ( cd "$P/repo" && PATH="$TPD/shimbin:$PATH" git worktree remove "$P/repo-x" ) && pass "git worktree remove through the shim" || fail "worktree remove failed"
  [ ! -e "$P/repo-x" ] && pass "the worktree folder is gone" || fail "the worktree folder is still there"
  ( cd "$P/repo" && "$T" release --purge --yes >/dev/null 2>&1 ) && pass "probe repository released (marker purged)" || warn "release of the probe repository failed; remove $P by hand after: tadpole release --purge"
  "$T" inventory --json | jq -e --arg p "$(cd "$P/repo" && pwd -P)" '[.repos[].primary_path] | index($p) | not' >/dev/null && pass "the probe repository is no longer enrolled" || fail "the probe repository is still enrolled"
  safe_rm_rf "$P"; PROBE_DIR=""; pass "probe directory removed"
}

# ---------------------------------------------------------------------------------------------------------------------
case "$MODE" in
  baseline)
    if [ -n "${1:-}" ]; then B="$1"; else B="$(safe_tmp_dir tadpole-baseline /tmp)" || { echo "[FAIL] no temp dir"; exit 2; }; fi
    step "BASELINE (read only) into $B"
    do_baseline "$B" || { echo "[FAIL] baseline failed"; exit 1; }
    print_baseline "$B"; echo "baseline dir: $B"
    ;;
  backup)
    step "BACKUP"
    BK="$(do_backup | tail -1)"; [ -d "$BK" ] || { echo "[FAIL] backup failed"; exit 1; }
    echo "backup folder: $BK"; du -sh "$BK" | cut -f1 | sed 's/^/size: /'
    ;;
  rollback)
    D=0; [ "${1:-}" = "--dry-run" ] && { D=1; shift; }
    BK="${1:-$(latest_backup)}"
    do_rollback "$BK" "$D"; exit $?
    ;;
  verify)
    [ -d "${1:-}" ] || { echo "usage: $0 verify <baseline dir>"; exit 2; }
    do_verify "$1"; do_probe; echo; echo "VERIFY DONE: all machine checks passed."
    ;;
  run)
    [ -d "$APP" ] || { echo "no $APP"; exit 2; }
    for f in tadpole tadpoled tadpole-git-shim; do [ -x "$HELP/$f" ] || { echo "no $HELP/$f"; exit 2; }; done
    step "PRE-FLIGHT: the alpha app is the published, signed one"
    chk "app codesign deep strict" codesign --verify --deep --strict "$APP"
    chk "app accepted by Gatekeeper" spctl -a -t exec "$APP"
    [ "$("$HELP/tadpole" --version)" = "tadpole $WANT_VERSION (Tadpole)" ] && pass "helpers say $WANT_VERSION" || fail "helpers do not say $WANT_VERSION"
    [ "${ASSUME_FROZEN:-0}" = 1 ] || { [ -t 0 ] && { printf 'No worker should be creating worktrees right now. Type yes to continue: '; read -r a; [ "$a" = yes ] || fail "not confirmed"; }; }
    chk "no git worktree add in flight" not pgrep -f 'git worktree add'
    chk "old service answers" "$TPD/bin/tadpole" status
    step "BASELINE (read only)"
    B="$(safe_tmp_dir tadpole-baseline /tmp)" || fail "no temp dir"; do_baseline "$B" || fail "baseline failed"; print_baseline "$B"; echo "baseline dir: $B"
    grep -q '^\[look\] unfinished' "$B/doctor.txt" && fail "doctor lists an unfinished worktree creation; settle it first"
    [ "$(cat "$B/install-json.txt")" = no ] || fail "install.json already exists: this script is for the first adoption"
    step "STOP: tray, launchd agents, service (nothing is replaced yet)"
    BK=""; AUTO_ROLLBACK=1
    pkill -x TadpoleMenuBar; wait_gone TadpoleMenuBar
    launchctl bootout "gui/$UIDN/$APPL" 2>/dev/null
    launchctl bootout "gui/$UIDN/$SVC" || echo "(bootout service: exit $?)"
    wait_gone tadpoled
    pgrep -x tadpoled >/dev/null && { pkill -x tadpoled; wait_gone tadpoled; }
    chk "no tadpoled running" not pgrep -x tadpoled
    chk "no tray running" not pgrep -x TadpoleMenuBar
    chk "nothing listens on the socket" not listens "$N/tadpole.sock"
    chk "launchd has no service job" not agent_loaded "$SVC"
    step "BACKUP"
    BK="$(do_backup | tail -1)"
    [ -f "$BK/SHA256" ] || { BK=""; fail "the backup did not finish (nothing was replaced)"; }
    echo "backup folder: $BK ($(du -sh "$BK" | cut -f1))"
    ( cd "$BK" && shasum -a 256 -c SHA256 >/dev/null 2>&1 ) && pass "backup checksums verify" || fail "backup does not verify (nothing was replaced)"
    cp -R "$B" "$BK/before" 2>/dev/null
    step "INSTALL: the alpha's own setup, from Helpers, service stopped"
    ( cd / && "$HELP/tadpole" setup --yes --login-service --login-app --git "$GIT" </dev/null ) 2>&1 | sed 's/^/    setup: /'
    [ "${PIPESTATUS[0]}" = 0 ] || fail "tadpole setup did not finish cleanly"
    pass "setup finished"
    sleep 2
    do_verify "$B"
    do_probe
    AUTO_ROLLBACK=0
    echo; echo "SWAP DONE. Backup kept in $BK (and rollback-r1 untouched). Baseline: $B"
    echo "EYES: menu bar icon from /Applications, popover shows connected and the same counts, no first-run window, About shows 0.1.0-alpha.1."
    ;;
  *)
    sed -n '2,20p' "$0"; exit 2 ;;
esac
