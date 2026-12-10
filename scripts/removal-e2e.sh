#!/usr/bin/env bash
# Gate 5 removal rehearsal: S9 to S12 and the service-kill run, end to end, with the real
# built binaries (tadpole, tadpoled, the git shim) on disposable repositories.
#
#   scripts/removal-e2e.sh                       build with `cargo build --release`, then run
#   scripts/removal-e2e.sh --bin-dir DIR         use tadpole, tadpoled and git (the shim) from DIR
#   scripts/removal-e2e.sh --record FILE         also write the run's output to FILE, with the
#                                                temp directory, the repository and the home
#                                                folder replaced by <tmp>, <repo> and ~
#   scripts/removal-e2e.sh --keep                leave the temp directory behind (the service is
#                                                still stopped and the disk image detached)
#
# What it runs (each check prints PASS, FAIL or NOT RUN with the exact output above it):
#   S12  remove a clean worktree after the typed confirmation; refuse a dirty one, one with a
#        commit at risk (detached HEAD with its own commit), one with a nested repository, a
#        locked one, a busy one (a process working inside) and the main checkout; cleanup dry
#        run, then --apply with the typed `remove <n>`, where a worktree changed after the dry
#        run is withdrawn; force removal (a wrong typed path deletes nothing, the right one
#        removes, the branch stays).
#   KILL the service killed mid-removal at three points: during the recheck before the
#        Intent line is written, after the Intent before Git acts, and after Git removed the
#        worktree but before the closing line. Each time: the journal, Git and the disk agree,
#        nothing outside the worktree changed, a restart recovers, and a retry works. Then two
#        more restarts give the same answer.
#   S10  the inventory equals `git worktree list` (shim, plain Git, a folder deleted by hand, a
#        worktree on a disk image that is detached); a missing path is never removed.
#   S11  the removal estimate and the measured free-space change are recorded (no pass line).
#   S9   pause refuses removal; resume; release deletes nothing. Uninstall and adoption are
#        NOT RUN (uninstall works on the account's launchd domain; adoption is deferred).
#
# How the kill points are reached: the binaries are not changed and have no test switch. The
# disposable repository gets a repository-local `core.fsmonitor` hook (a small script this
# file writes). Git runs that hook inside every `git status`, including the one the service
# runs while it rechecks and the one `git worktree remove` runs before it deletes anything.
# When armed, the hook looks at its own process ancestry and either kills the service's whole
# process group with SIGKILL (what launchd does to a job) or stops the service with SIGSTOP so
# that Git finishes and the service is then killed before it can write the closing line.
#
# What it never does: install anything, touch launchd, a login item, PATH outside this
# process, your global Git config, your home folder or any repository it did not create. It
# starts its own tadpoled on its own socket and registry in the temp directory with HOME set
# there, and never talks to, stops or restarts any other Tadpole service. It reads (only) the
# list of other tadpoled processes and the file listing of the per-user Tadpole folders before
# and after, to prove they did not change. It mounts one 16 MB disk image under the temp
# directory and detaches it on every exit path.
#
# It takes about seven minutes: the removal engine refuses a worktree that changed in the last
# five minutes (the settle period), so the fixtures are made first and the run waits once.
#
# Exit status: 0 when every check passed, 1 when any failed, 2 on a usage or setup error.
set -u

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
BIN_DIR=""
KEEP=0
RECORD=""
while [ $# -gt 0 ]; do
    case "$1" in
        --bin-dir) BIN_DIR="${2:-}"; shift 2 ;;
        --record) RECORD="${2:-}"; shift 2 ;;
        --keep) KEEP=1; shift ;;
        -h | --help) sed -n '2,52p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "removal-e2e: unknown argument: $1 (try --help)" >&2; exit 2 ;;
    esac
done
[ "$(uname -s)" = Darwin ] || { echo "removal-e2e: macOS only" >&2; exit 2; }

if [ -z "$BIN_DIR" ]; then
    echo "==> No --bin-dir given: running 'cargo build --release' (tadpole, tadpoled, git shim) first."
    (cd "$HERE" && cargo build --release -p tadpole-cli -p tadpole-daemon -p tadpole-git-shim) || {
        echo "removal-e2e: build failed" >&2
        exit 2
    }
    BIN_DIR="$HERE/target/release"
fi
BIN_DIR="$(cd "$BIN_DIR" 2>/dev/null && pwd -P)" || { echo "removal-e2e: --bin-dir does not exist" >&2; exit 2; }
for b in tadpole tadpoled git; do
    [ -x "$BIN_DIR/$b" ] || { echo "removal-e2e: missing $BIN_DIR/$b" >&2; exit 2; }
done
REAL_GIT=/usr/bin/git # the same Git the service runs
PY=/usr/bin/python3
[ -x "$PY" ] || { echo "removal-e2e: needs $PY for the small JSON-RPC client" >&2; exit 2; }

# shellcheck source=lib-safe-tmp.sh
. "$HERE/scripts/lib-safe-tmp.sh"
ROOT="$(safe_tmp_dir tadpole-g5 /tmp)" || exit 2
REAL_HOME="${HOME:-/nonexistent}"
REC_TMP="$ROOT.record" # outside ROOT, so it survives the cleanup; removed after the copy

# Proof that nothing of the owner's install moved: the other tadpoled processes and their start
# times, the inode of the per-user socket (a restart makes a new one), and the install record
# and installed programs under ~/.tadpole. Only listed and hashed, never opened for writing.
# (The per-user log and registry files are left out: the live service writes them itself.)
owner_fingerprint() {
    {
        pgrep -x tadpoled | grep -vx "${DPID:-none}" | sort | while read -r p; do ps -o pid=,lstart= -p "$p"; done
        stat -f 'socket inode %i' "$REAL_HOME/Library/Application Support/Tadpole/tadpole.sock" 2>/dev/null
        stat -f '%N %m %z' "$REAL_HOME/.tadpole/install.json" 2>/dev/null
        [ -d "$REAL_HOME/.tadpole/bin" ] && find "$REAL_HOME/.tadpole/bin" -exec stat -f '%N %m %z' {} + 2>/dev/null | sort
    } | shasum -a 256 | cut -c1-16
}
OWNER_BEFORE="$(DPID=none owner_fingerprint)"

# Variables read only by the conditions that verdict evaluates look unused to shellcheck.
# shellcheck disable=SC2034
main() {
set -u
mkdir -p "$ROOT/home" "$ROOT/svc" "$ROOT/shimbin" "$ROOT/ctl" "$ROOT/outside" "$ROOT/mnt"
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export HOME="$ROOT/home"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=Rehearsal GIT_AUTHOR_EMAIL=rehearsal@example.invalid
export GIT_COMMITTER_NAME=Rehearsal GIT_COMMITTER_EMAIL=rehearsal@example.invalid
export TADPOLE_SOCKET="$ROOT/svc/t.sock"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT
unset GIT_AUTHOR_DATE GIT_COMMITTER_DATE TADPOLE_GIT_SHIM_EXPLAIN

PASS=0 FAIL=0 NOTRUN=0
SUMMARY=""
step() { printf '\n=== %s\n' "$*"; }
note() { printf '      %s\n' "$*"; }
result() { # result PASS|FAIL|NOT-RUN <id> <text>
    case "$1" in PASS) PASS=$((PASS + 1)) ;; FAIL) FAIL=$((FAIL + 1)) ;; *) NOTRUN=$((NOTRUN + 1)) ;; esac
    printf '%-8s %-8s %s\n' "$1" "$2" "$3"
    SUMMARY="$SUMMARY$(printf '%-8s %-8s %s' "$1" "$2" "$3")"$'\n'
}
verdict() { # verdict <id> <text> '<condition>': the condition is evaluated here, in this shell
    if eval "$3"; then result PASS "$1" "$2"; else result FAIL "$1" "$2"; fi
}
has() { printf '%s' "$1" | grep -qF -- "$2"; }
shown() { # shown <command...>: run, print "$ cmd", the output indented and the exit code
    printf '    $ %s\n' "$*"
    OUT="$("$@" 2>&1)"
    CODE=$?
    [ -n "$OUT" ] && printf '%s\n' "$OUT" | sed 's/^/      /'
    printf '      (exit %s)\n' "$CODE"
}
tp() { "$BIN_DIR/tadpole" --socket "$ROOT/svc/t.sock" "$@"; }
g() { "$REAL_GIT" "$@"; }
shimgit() { PATH="$ROOT/shimbin:$PATH" git "$@"; }
rpc() { "$PY" -I "$ROOT/ctl/rpc.py" "$ROOT/svc/t.sock" "$@"; }
listed() { g -C "$REPO" worktree list --porcelain | grep -qx "worktree $1"; }
manifest() { # contents, modes and names of a tree (or "absent"); mtimes left out on purpose
    if [ -e "$1" ]; then
        (cd "$1" && find . -print0 | sort -z | xargs -0 stat -f '%N %p %z' && find . -type f -print0 | sort -z | xargs -0 shasum) | shasum -a 256 | cut -c1-16
    else
        echo absent
    fi
}
outside_manifest() { # everything under the temp root this run must never change
    {
        manifest "$ROOT/outside"
        manifest "$ROOT/bystander"
        manifest "$ROOT/bystander-wt"
        g -C "$ROOT/bystander" worktree list --porcelain
        g -C "$ROOT/bystander" for-each-ref --format='%(refname) %(objectname)'
    } | shasum -a 256 | cut -c1-16
}
removals_log() { [ -f "$REPO/.git/tadpole/removals.log" ] && tr '\t' ' ' <"$REPO/.git/tadpole/removals.log" || true; }
count_lines() { removals_log | grep -c "$1" || true; }
creation_journal_hash() { shasum -a 256 <"$REPO/.git/tadpole/journal.log" 2>/dev/null | cut -c1-16; }

# ---- the service ----------------------------------------------------------------------
DPID=""
start_daemon() {
    set -m # its own process group, so a kill takes the service and its Git children, as launchd does
    "$BIN_DIR/tadpoled" --socket "$ROOT/svc/t.sock" --db "$ROOT/svc/r.db" --reconcile-secs 3600 \
        >>"$ROOT/svc/d.log" 2>&1 &
    DPID=$!
    set +m
    echo "$DPID" >"$ROOT/ctl/daemon_pid"
    for _ in $(seq 1 100); do
        tp status >/dev/null 2>&1 && break
        sleep 0.1
    done
    [ "$(ps -o pgid= -p "$DPID" | tr -d ' ')" = "$DPID" ] || { echo "removal-e2e: the service is not its own process group" >&2; return 1; }
    tp status >/dev/null 2>&1
}
stop_daemon() {
    [ -n "$DPID" ] || return 0
    kill -TERM "$DPID" 2>/dev/null
    for _ in $(seq 1 50); do kill -0 "$DPID" 2>/dev/null || break; sleep 0.1; done
    kill -KILL -- "-$DPID" 2>/dev/null
    wait "$DPID" 2>/dev/null
    rm -f "$ROOT/ctl/daemon_pid"
    DPID=""
}

# ---- the kill hook and the JSON-RPC client -------------------------------------------
cat >"$ROOT/ctl/fsmon" <<EOF
#!/bin/sh
# core.fsmonitor hook for the rehearsal. Unarmed it fails, so Git falls back to a full scan.
CTL='$ROOT/ctl'
EOF
cat >>"$ROOT/ctl/fsmon" <<'EOF'
[ -f "$CTL/armed" ] || exit 1
[ -f "$CTL/fired" ] && exit 1
mode=$(cat "$CTL/mode"); target=$(cat "$CTL/target"); dpid=$(cat "$CTL/daemon_pid")
[ "$(pwd -P)" = "$target" ] || exit 1
parent() { ps -o ppid= -p "$1" 2>/dev/null | tr -d ' '; }
status_pid=$PPID
up1=$(parent "$status_pid"); up2=$(parent "$up1"); up3=$(parent "$up2")
up1_cmd=$(ps -o command= -p "$up1")
case "$mode" in
before_intent)
    # A status the service runs itself, in the worktree it is removing: the recheck.
    [ "$up1" = "$dpid" ] || exit 1 ;;
before_git | after_git)
    # The status `git worktree remove` runs before it deletes anything, started by the service.
    case "$up1_cmd" in *"worktree remove"*) ;; *) exit 1 ;; esac
    [ "$up2" = "$dpid" ] || [ "$up3" = "$dpid" ] || exit 1 ;;
*) exit 1 ;;
esac
{
    echo "mode=$mode"
    echo "fired_at=$(date +%s)"
    echo "status=$(ps -o command= -p "$status_pid")"
    echo "parent=$up1_cmd"
} >"$CTL/fired.tmp"
mv "$CTL/fired.tmp" "$CTL/fired"
case "$mode" in
before_intent | before_git) kill -KILL -- "-$dpid" ;;
after_git) kill -STOP "$dpid" ;;
esac
exit 1
EOF
chmod 755 "$ROOT/ctl/fsmon"

cat >"$ROOT/ctl/rpc.py" <<'EOF'
# Minimal client for the service's newline-delimited JSON-RPC, as the app speaks it.
# rpc.py <socket> call <method> <params-json>   prints the reply
# rpc.py <socket> id <path>                     prints the worktree id for a path
# rpc.py <socket> paths                         prints every worktree path the service lists
import json, socket, sys
sock_path, cmd = sys.argv[1], sys.argv[2]
def call(method, params):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(60)
    s.connect(sock_path)
    req = {"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 1, "method": method, "params": params}
    s.sendall((json.dumps(req) + "\n").encode())
    buf = b""
    while not buf.endswith(b"\n"):
        chunk = s.recv(65536)
        if not chunk:
            break
        buf += chunk
    s.close()
    for line in buf.decode().splitlines():
        doc = json.loads(line)
        if doc.get("id") in (1, None):
            return doc
    return {}
if cmd == "call":
    print(json.dumps(call(sys.argv[3], json.loads(sys.argv[4])), sort_keys=True))
elif cmd == "id":
    for w in call("worktrees.list", {}).get("result", {}).get("worktrees", []):
        if w.get("path") == sys.argv[3]:
            print(w["id"])
elif cmd == "paths":
    for w in call("worktrees.list", {}).get("result", {}).get("worktrees", []):
        print(w.get("path"))
EOF

# ---- run a command that asks a question, and answer it at a chosen moment ---------------
ASK_OUT=""
ASK_CODE=""
ask_and_answer() { # ask_and_answer <answer> <before-answer-fn> <command...>
    local answer="$1" before="$2"
    shift 2
    local fifo="$ROOT/ctl/answer.fifo" out="$ROOT/ctl/ask.out" pid
    rm -f "$fifo" "$out"
    mkfifo "$fifo"
    "$@" <"$fifo" >"$out" 2>&1 &
    pid=$!
    exec 3>"$fifo"
    for _ in $(seq 1 300); do
        grep -q 'Type `' "$out" 2>/dev/null && break
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
    done
    "$before"
    # Only answer a command that is still waiting (a refusal ends it before the question).
    if kill -0 "$pid" 2>/dev/null; then printf '%s\n' "$answer" >&3 2>/dev/null || true; fi
    exec 3>&-
    for _ in $(seq 1 900); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    kill -0 "$pid" 2>/dev/null && kill -KILL "$pid"
    wait "$pid"
    ASK_CODE=$?
    ASK_OUT="$(cat "$out")"
    printf '    $ %s   (answered: %s)\n' "$*" "$answer"
    printf '%s\n' "$ASK_OUT" | sed 's/^/      /'
    printf '      (exit %s)\n' "$ASK_CODE"
    rm -f "$fifo"
}
nothing() { :; }
# A person reads the dry run before typing; three seconds also lets the service's own
# background looks (started by the listing) finish. See the Gate 5 record, finding 1.
person() { sleep 3; }

# ======================================================================================
step "0. Setup: binaries, temp home, own service on its own socket and registry"
note "binaries: $BIN_DIR (tadpole, tadpoled, git shim)"
note "source commit: $(g -C "$HERE" rev-parse HEAD 2>/dev/null || echo unknown)"
note "macOS $(sw_vers -productVersion), $(g --version)"
note "temp root: $ROOT (HOME and the service live here)"
cp "$BIN_DIR/git" "$ROOT/shimbin/git"
echo "real_git = $REAL_GIT" >"$ROOT/shimbin/git-shim.conf"
start_daemon || { echo "removal-e2e: the service did not start" >&2; return 2; }
shown tp status

REPO="$ROOT/repo"
g init -q -b main "$REPO"
(
    cd "$REPO" || exit 1
    printf 'one\n' >a.txt
    mkdir -p src
    head -c 200000 /dev/zero | tr '\0' 'x' >src/big.txt
    printf '*.log\n' >.gitignore
    g add . && g commit -q -m "fixture"
) || return 2
# The kill hook (see the header). Repository-local config of this disposable repository only.
g -C "$REPO" config core.fsmonitor "$ROOT/ctl/fsmon"
g -C "$REPO" config core.fsmonitorHookVersion 2
shown tp enroll "$REPO"

# Things this run must never touch: a plain folder and a repository that is not enrolled.
printf 'keep me\n' >"$ROOT/outside/notes.txt"
g init -q -b main "$ROOT/bystander"
(cd "$ROOT/bystander" && printf 'b\n' >b.txt && g add b.txt && g commit -q -m b && g worktree add -q -b side ../bystander-wt)
OUTSIDE_BEFORE="$(outside_manifest)"

step "1. Fixtures (all made now, then one wait for the five-minute settle period)"
OLD_EPOCH=$(( $(date +%s) - 30 * 86400 ))
OLD="@$OLD_EPOCH +0000"
OLD_TOUCH=$(date -r "$OLD_EPOCH" +%Y%m%d%H%M)
(
    cd "$REPO" || exit 1
    for w in clean1 dirty1 nested1 locked1 busy1 force1 k1 k2 k3 space1; do shimgit worktree add -q -b "$w" "../$w" || exit 1; done
    shimgit worktree add -q --detach ../risk1 || exit 1
    # Dirty: one change to a tracked file and one untracked file.
    printf 'edit\n' >>../dirty1/a.txt && printf 'new\n' >../dirty1/untracked.txt
    printf 'edit\n' >>../force1/a.txt && printf 'scratch\n' >../force1/scratch.txt
    # A commit that exists only on a detached HEAD.
    (cd ../risk1 && printf 'r\n' >r.txt && g add r.txt && g commit -q -m "detached work")
    # A repository inside a worktree, with its own commit.
    g init -q -b main ../nested1/inner && (cd ../nested1/inner && printf 'i\n' >i.txt && g add i.txt && g commit -q -m inner)
    g worktree lock --reason "rehearsal lock" ../locked1
    # Cleanup: three worktrees whose every date is 30 days old. old1 and old3 are merged into
    # main; old2 is advanced but not merged.
    for w in old1 old2 old3; do
        GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" shimgit worktree add -q -b "$w" "../$w" || exit 1
        (cd "../$w" && printf '%s\n' "$w" >"$w.txt" && g add "$w.txt" && GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" g commit -q -m "$w work") || exit 1
    done
    GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" g merge -q --no-ff -m "merge old1" old1
    GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" g merge -q --no-ff -m "merge old3" old3
    for w in old1 old2 old3; do
        (cd "../$w" && g ls-files -z | xargs -0 touch -t "$OLD_TOUCH") && touch -t "$OLD_TOUCH" "$(g -C "../$w" rev-parse --path-format=absolute --git-path index)"
    done
    # Force (S12-10b, issue #540): a dirty worktree whose every date is 30 days old: a
    # commit, a change to a tracked file and an untracked file, all aged. S12-10 uses a
    # worktree edited just now; see the note under S12-10.
    GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" shimgit worktree add -q -b force2 ../force2 || exit 1
    (
        cd ../force2 || exit 1
        printf 'force2\n' >force2.txt && g add force2.txt && GIT_COMMITTER_DATE="$OLD" GIT_AUTHOR_DATE="$OLD" g commit -q -m "force2 work" || exit 1
        printf 'edit\n' >>a.txt && printf 'scratch\n' >scratch.txt
        g ls-files -z | xargs -0 touch -t "$OLD_TOUCH" && touch -t "$OLD_TOUCH" scratch.txt "$(g rev-parse --path-format=absolute --git-path index)"
    ) || exit 1
    # S10: one worktree made by plain Git (not through the shim), one folder deleted by hand.
    g worktree add -q -b plain1 ../plain1
    shimgit worktree add -q -b gone1 ../gone1 && rm -rf ../gone1
) || { echo "removal-e2e: fixtures failed" >&2; return 2; }
# S10: a worktree on a disk image that will be detached (an offline volume).
if hdiutil create -quiet -size 16m -fs APFS -volname TPG5 -layout NONE "$ROOT/vol.dmg" &&
    hdiutil attach -quiet -nobrowse -noautoopen -noverify -mountpoint "$ROOT/mnt" "$ROOT/vol.dmg"; then
    VOL_OK=1
    (cd "$REPO" && shimgit worktree add -q -b vol1 "$ROOT/mnt/vol1") || VOL_OK=0
else
    VOL_OK=0
fi
tp resume "$REPO" >/dev/null 2>&1 # asks the service to re-check: it finds the plain-Git worktree
shown g -C "$REPO" worktree list
SETTLE_FROM=$(date +%s)
BRANCHES_BEFORE="$(g -C "$REPO" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort)"
branches_kept() { [ -z "$(comm -23 <(printf '%s\n' "$BRANCHES_BEFORE") <(g -C "$REPO" for-each-ref --format='%(refname) %(objectname)' refs/heads | sort))" ]; }
svc_paths() { rpc paths | sort -u; }
git_paths() { g -C "$REPO" worktree list --porcelain | sed -n 's/^worktree //p' | sort; }
inv_rows() { tp inventory 2>&1 | awk '/ wt_/ {print $1, $2, $3, $NF}' | sort; }

# ---- S10 can run while the others settle --------------------------------------------
step "S10. Inventory truth: the service lists what Git lists"
sleep 2
shown tp inventory
INV="$OUT"
GIT_PATHS="$(git_paths)"
SVC_PATHS="$(svc_paths)"
note "git worktree list: $(printf '%s\n' "$GIT_PATHS" | wc -l | tr -d ' ') paths; service: $(printf '%s\n' "$SVC_PATHS" | wc -l | tr -d ' ') paths"
diff <(printf '%s\n' "$GIT_PATHS") <(printf '%s\n' "$SVC_PATHS") | sed 's/^/      diff: /'
verdict S10-1 "the service lists exactly the worktrees Git lists (shim, plain Git, deleted by hand, on a disk image)" \
    '[ "$GIT_PATHS" = "$SVC_PATHS" ]'
verdict S10-2 "a worktree made by plain Git is shown as missed" \
    'printf "%s\n" "$INV" | grep -F "$ROOT/plain1" | grep -q missed'

shown tp remove "$ROOT/gone1" --yes
verdict S10-3 "a folder deleted by hand is refused, and Git still lists it (nothing pruned)" \
    '[ "$CODE" -ne 0 ] && listed "$ROOT/gone1"'

if [ "$VOL_OK" = 1 ]; then
    VOL_BEFORE="$(manifest "$ROOT/mnt/vol1")"
    hdiutil detach -quiet "$ROOT/mnt"
    note "disk image detached: $ROOT/mnt/vol1 is now missing"
    shown tp inventory
    shown tp remove "$ROOT/mnt/vol1" --yes
    VOL_CODE=$CODE
    hdiutil attach -quiet -nobrowse -noautoopen -noverify -mountpoint "$ROOT/mnt" "$ROOT/vol.dmg"
    VOL_AFTER="$(manifest "$ROOT/mnt/vol1")"
    note "after re-attaching: manifest before $VOL_BEFORE, after $VOL_AFTER"
    verdict S10-4 "a worktree on a detached volume is refused and is intact when the volume returns" \
        '[ "$VOL_CODE" -ne 0 ] && [ "$VOL_BEFORE" = "$VOL_AFTER" ] && listed "$ROOT/mnt/vol1"'
else
    result NOT-RUN S10-4 "offline volume: the disk image could not be created or attached"
fi

# ---- wait out the settle period -----------------------------------------------------
LEFT=$((SETTLE_FROM + 315 - $(date +%s)))
if [ "$LEFT" -gt 0 ]; then
    step "Waiting ${LEFT}s for the five-minute settle period (nothing is touched meanwhile)"
    sleep "$LEFT"
fi

# ======================================================================================
step "S12. Single removal: the clean worktree goes, everything else is refused"
J0_INTENT=$(count_lines " intent")
J0_DONE=$(count_lines " done")
ask_and_answer "not-the-name" nothing tp remove "$ROOT/clean1"
verdict S12-1a "the question was asked, and a wrong typed name removes nothing" \
    'has "$ASK_OUT" "Type \`clean1\`" && [ -d "$ROOT/clean1" ] && listed "$ROOT/clean1"'
SPACE_BEFORE="$(df -k "$ROOT" | awk 'NR==2 {print $4}')"
ask_and_answer "clean1" person tp remove "$ROOT/clean1"
REMOVE_OUT="$ASK_OUT"
verdict S12-1 "a clean, settled worktree is removed after the typed folder name; the branch stays" \
    '[ "$ASK_CODE" -eq 0 ] && [ ! -e "$ROOT/clean1" ] && ! listed "$ROOT/clean1" && g -C "$REPO" rev-parse -q --verify refs/heads/clean1 >/dev/null'
note "removals.log after it:"
removals_log | sed 's/^/        /'
verdict S12-1j "the removal was journaled: one more Intent and one more Done line" \
    '[ "$(count_lines " intent")" -eq $((J0_INTENT + 1)) ] && [ "$(count_lines " done")" -eq $((J0_DONE + 1)) ]'

refused() { # refused <id> <worktree> <text> [<line the preview must show>]
    local id="$1" wt="$2" text="$3" must="${4:-}" before
    before="$(manifest "$wt")"
    shown tp remove "$wt" --yes
    verdict "$id" "$text" '[ "$CODE" -ne 0 ] && [ "$before" = "$(manifest "$wt")" ] && listed "$wt" && { [ -z "$must" ] || has "$OUT" "$must"; }'
    # Which reason the refusal names, word for word (see the Gate 5 record, finding 4).
    note "reason given: $(printf '%s\n' "$OUT" | sed -n 's/^It is not removable now: \(.*\)\. Nothing was removed\./\1/p; s/^It has .*/&/p; s/^This is the main checkout.*/main checkout/p' | head -n 1)"
}
refused S12-2 "$ROOT/dirty1" "a worktree with an unstaged change and an untracked file is refused, untouched; the preview shows both" "unstaged: 1, untracked: 1"
refused S12-3 "$ROOT/risk1" "a detached HEAD with a commit on no branch is refused, untouched; the preview does not claim 0 commits at risk" "commits at risk: unknown"
refused S12-4 "$ROOT/nested1" "a worktree holding a nested repository is refused, untouched; the preview shows the untracked repository" "untracked: 1"
refused S12-5 "$ROOT/locked1" "a locked worktree is refused, untouched"
(cd "$ROOT/busy1" && exec sleep 600) &
BUSY_PID=$!
echo "$BUSY_PID" >"$ROOT/ctl/busy_pid"
sleep 0.5
refused S12-6 "$ROOT/busy1" "a worktree a process is working in is refused, untouched"
kill "$BUSY_PID" 2>/dev/null
wait "$BUSY_PID" 2>/dev/null
rm -f "$ROOT/ctl/busy_pid"
refused S12-7 "$REPO" "the main checkout is refused (command line)"
shown rpc call worktrees.remove "{\"worktree_id\": \"$(rpc id "$REPO")\", \"dry_run\": false}"
verdict S12-7b "the main checkout is refused by the service itself (the app's path)" \
    '[ -d "$REPO/.git" ] && ! has "$OUT" "\"status\": \"removed\""'

step "S11. Space: the estimate and the measured change (recorded; no pass line)"
SPACE_AFTER="$(df -k "$ROOT" | awk 'NR==2 {print $4}')"
note "free KiB on the temp volume before clean1's removal: $SPACE_BEFORE, after: $SPACE_AFTER (other programs write to this volume too)"
printf '%s\n' "$REMOVE_OUT" | grep -iE 'free|estimate|measured' | sed 's/^/      the removal said: /'
shown tp space
result NOT-RUN S11-1 "space truth: needs a quiet volume and changes above the 64 MiB noise floor; numbers recorded above only"

# ======================================================================================
step "S12. Force removal: one worktree, the typed full path"
FID="$(rpc id "$ROOT/dirty1")"
DIRTY_BEFORE="$(manifest "$ROOT/dirty1")"
shown rpc call worktrees.forceRemove "{\"worktree_id\": \"$FID\", \"confirm_path\": \"$ROOT/dirty1\"}"
verdict S12-8 "force without a review shown first deletes nothing" \
    '[ "$DIRTY_BEFORE" = "$(manifest "$ROOT/dirty1")" ] && ! has "$OUT" "\"status\": \"removed\""'
FID="$(rpc id "$ROOT/force1")"
FORCE_BEFORE="$(manifest "$ROOT/force1")"
shown rpc call worktrees.remove "{\"worktree_id\": \"$FID\", \"dry_run\": true}"
shown rpc call worktrees.forceRemove "{\"worktree_id\": \"$FID\", \"confirm_path\": \"$ROOT/force1-typo\"}"
verdict S12-9 "a wrong typed path deletes nothing" \
    '[ "$FORCE_BEFORE" = "$(manifest "$ROOT/force1")" ] && ! has "$OUT" "\"status\": \"removed\""'
J_FORCE=$(count_lines "force-remove intent")
shown rpc call worktrees.forceRemove "{\"worktree_id\": \"$FID\", \"confirm_path\": \"$ROOT/force1\"}"
verdict S12-10 "the exact typed path force-removes the dirty worktree; the branch stays; journaled" \
    '[ ! -e "$ROOT/force1" ] && has "$OUT" "\"status\": \"removed\"" && g -C "$REPO" rev-parse -q --verify refs/heads/force1 >/dev/null && [ "$(count_lines "force-remove intent")" -eq $((J_FORCE + 1)) ]'

note "S12-10 uses force1, edited minutes ago, and the service has no recorded activity time for it (#370): the file times it reads are recent, so the activity check answers unknown, which force does not override (recorded on #540)."
FID="$(rpc id "$ROOT/force2")"
shown rpc call worktrees.remove "{\"worktree_id\": \"$FID\", \"dry_run\": true}"
J_FORCE=$(count_lines "force-remove intent")
shown rpc call worktrees.forceRemove "{\"worktree_id\": \"$FID\", \"confirm_path\": \"$ROOT/force2\"}"
verdict S12-10b "the exact typed path force-removes a dirty worktree that has been quiet for 30 days; the branch stays; journaled (the relaxed idle policy, Q35)" \
    '[ ! -e "$ROOT/force2" ] && has "$OUT" "\"status\": \"removed\"" && g -C "$REPO" rev-parse -q --verify refs/heads/force2 >/dev/null && [ "$(count_lines "force-remove intent")" -eq $((J_FORCE + 1)) ]'

# ======================================================================================
step "S12. Cleanup: dry run, then --apply with the typed phrase; a change after the dry run withdraws"
old_state() { manifest "$ROOT/old1"; manifest "$ROOT/old2"; manifest "$ROOT/old3"; }
OLD_BEFORE="$(old_state)"
shown tp cleanup "$REPO"
DRY="$OUT"
verdict S12-11 "the dry run offers the two merged 30-day-old worktrees, not the unmerged one, and removes nothing" \
    'WOULD="$(printf "%s\n" "$DRY" | grep "^  remove wt_")"; has "$WOULD" "$ROOT/old1" && has "$WOULD" "$ROOT/old3" && ! has "$WOULD" "$ROOT/old2" && [ "$OLD_BEFORE" = "$(old_state)" ]'
ask_and_answer "remove 99" person tp cleanup --apply "$REPO"
verdict S12-12 "a wrong confirmation phrase removes nothing" '[ "$OLD_BEFORE" = "$(old_state)" ]'
PHRASE="$(printf '%s\n' "$ASK_OUT" | sed -n 's/.*Type `\(remove [0-9]*\)`.*/\1/p' | head -n 1)"
note "the phrase the dry run asked for: '$PHRASE'"
touch_old3() { sleep 3; printf 'resumed work\n' >>"$ROOT/old3/old3.txt"; }
note "between the dry run and the answer, old3 is edited (resumed work)"
ask_and_answer "${PHRASE:-remove 2}" touch_old3 tp cleanup --apply "$REPO"
verdict S12-13 "apply removes the merged old1 and withdraws old3, edited after the dry run; old2 stays; branches stay" \
    '[ ! -e "$ROOT/old1" ] && [ -d "$ROOT/old3" ] && [ -d "$ROOT/old2" ] && grep -q "resumed work" "$ROOT/old3/old3.txt" && g -C "$REPO" rev-parse -q --verify refs/heads/old1 >/dev/null'

step "S12. A quiet worktree whose branch is not merged (old2): force is asked, then normal removal"
FID="$(rpc id "$ROOT/old2")"
shown rpc call worktrees.remove "{\"worktree_id\": \"$FID\", \"dry_run\": true}"
note "force, with the exact path (recorded only: old2 is clean, so normal removal is the offered path):"
shown rpc call worktrees.forceRemove "{\"worktree_id\": \"$FID\", \"confirm_path\": \"$ROOT/old2\"}"
ask_and_answer "old2" person tp remove "$ROOT/old2"
verdict S12-14 "a clean, quiet worktree with an unmerged branch is removed by normal removal after the typed name; the branch and its commit stay" \
    '[ "$ASK_CODE" -eq 0 ] && [ ! -e "$ROOT/old2" ] && g -C "$REPO" rev-parse -q --verify refs/heads/old2 >/dev/null'

# ======================================================================================
step "KILL. The service killed mid-removal, at three points"
J_BEFORE_ALL="$(creation_journal_hash)"
kill_after_git() { # background: once the hook stopped the service and Git finished, kill the group
    local wt="$1"
    for _ in $(seq 1 600); do [ -f "$ROOT/ctl/fired" ] && break; sleep 0.1; done
    for _ in $(seq 1 300); do listed "$wt" || break; sleep 0.1; done
    sleep 0.5
    kill -KILL -- "-$(cat "$ROOT/ctl/daemon_pid")" 2>/dev/null
}
kill_run() { # kill_run <mode> <worktree>
    local mode="$1" wt="$2" name pre intents_before closes_before killer=""
    name="$(basename "$wt")"
    rm -f "$ROOT/ctl/armed" "$ROOT/ctl/fired"
    printf '%s\n' "$mode" >"$ROOT/ctl/mode"
    printf '%s\n' "$wt" >"$ROOT/ctl/target"
    pre="$(manifest "$wt")"
    intents_before=$(count_lines " intent")
    closes_before=$(($(count_lines " done") + $(count_lines " undone")))
    if [ "$mode" = after_git ]; then
        kill_after_git "$wt" &
        killer=$!
    fi
    # Armed three seconds after the question appears (background looks from the dry run are
    # done by then), just before the typed answer is sent.
    arm() { sleep 3; date +%s >"$ROOT/ctl/armed"; }
    ask_and_answer "$name" arm tp remove "$wt"
    [ -n "$killer" ] && wait "$killer"
    for _ in $(seq 1 100); do kill -0 "$DPID" 2>/dev/null || break; sleep 0.1; done
    wait "$DPID" 2>/dev/null
    KILLED_ALIVE=$(kill -0 "$DPID" 2>/dev/null && echo yes || echo no)
    note "hook record:"
    if [ -f "$ROOT/ctl/fired" ]; then sed 's/^/        /' "$ROOT/ctl/fired"; else note "  (the hook did not fire)"; fi
    note "armed at $(cat "$ROOT/ctl/armed" 2>/dev/null); service process still alive after the kill: $KILLED_ALIVE"
    [ "$mode" = after_git ] && note "the hook stopped the service (SIGSTOP); Git finished; then SIGKILL to the service's process group"
    rm -f "$ROOT/ctl/armed"
    note "removals.log now:"
    removals_log | sed 's/^/        /'
    if [ -f "$REPO/.git/tadpole/removals.paths" ]; then
        note "removals.paths:"
        tr '\t' ' ' <"$REPO/.git/tadpole/removals.paths" | sed 's/^/        /'
    fi
    K_FIRED=$([ -f "$ROOT/ctl/fired" ] && echo yes || echo no)
    K_NEW_INTENTS=$(($(count_lines " intent") - intents_before))
    K_NEW_CLOSES=$(($(count_lines " done") + $(count_lines " undone") - closes_before))
    K_LISTED=$(listed "$wt" && echo yes || echo no)
    K_SAME=$([ "$pre" = "$(manifest "$wt")" ] && echo yes || echo no)
    K_ON_DISK=$([ -e "$wt" ] && echo yes || echo no)
    K_BRANCH=$(g -C "$REPO" rev-parse -q --verify "refs/heads/$name" >/dev/null && echo yes || echo no)
    # Only this worktree's admin entry counts (gone1 is prunable on purpose, see S10-3).
    K_PRUNE="$(g -C "$REPO" worktree prune --dry-run -v 2>&1 | grep -F "worktrees/$name:" || true)"
    K_OUTSIDE=$([ "$OUTSIDE_BEFORE" = "$(outside_manifest)" ] && branches_kept && echo yes || echo no)
    note "fired=$K_FIRED new_intents=$K_NEW_INTENTS new_closing_lines=$K_NEW_CLOSES git_lists_it=$K_LISTED on_disk=$K_ON_DISK files_unchanged=$K_SAME branch=$K_BRANCH outside_unchanged=$K_OUTSIDE"
    note "git worktree prune --dry-run -v, lines for $name: ${K_PRUNE:-(none)}"
    note "restart the service"
    start_daemon || note "the service did not start again"
    tail -n 4 "$ROOT/svc/d.log" | sed 's/^/      daemon log: /'
    shown tp doctor
    K_DOCTOR="$OUT"
    shown tp inventory
    K_INV="$OUT"
    rm -f "$ROOT/ctl/fired"
}

step "KILL-1: during the recheck, before the Intent line is written"
kill_run before_intent "$ROOT/k1"
verdict KILL-1 "killed during the recheck: no Intent written, Git still lists k1, every file unchanged, nothing outside touched" \
    '[ "$K_FIRED/$K_NEW_INTENTS/$K_NEW_CLOSES/$K_LISTED/$K_SAME/$K_OUTSIDE/$KILLED_ALIVE" = "yes/0/0/yes/yes/yes/no" ]'
verdict KILL-1r "after the restart the service lists k1 and doctor reports no open removal of it" \
    'has "$K_INV" "$ROOT/k1" && ! has "$K_DOCTOR" "$ROOT/k1"'

step "KILL-2: after the Intent is on disk, before Git deletes anything"
kill_run before_git "$ROOT/k2"
verdict KILL-2 "killed after the Intent, before Git acted: Intent open, Git still lists k2, every file unchanged, nothing outside touched" \
    '[ "$K_FIRED/$K_NEW_INTENTS/$K_NEW_CLOSES/$K_LISTED/$K_SAME/$K_OUTSIDE/$KILLED_ALIVE" = "yes/1/0/yes/yes/yes/no" ]'
verdict KILL-2r "after the restart doctor names the open removal of k2, and the service still lists k2" \
    'has "$K_DOCTOR" "$ROOT/k2" && has "$K_INV" "$ROOT/k2"'

step "KILL-3: after Git removed the worktree, before the closing line"
kill_run after_git "$ROOT/k3"
verdict KILL-3 "killed after Git removed k3, before the closing line: Intent open, Git no longer lists it, folder gone, branch kept, nothing of k3 left to prune, nothing outside touched" \
    '[ "$K_FIRED/$K_NEW_INTENTS/$K_NEW_CLOSES/$K_LISTED/$K_ON_DISK/$K_BRANCH/${K_PRUNE:-none}/$K_OUTSIDE/$KILLED_ALIVE" = "yes/1/0/no/no/yes/none/yes/no" ]'
# Git removed k3 and its folder is gone, so doctor settles the open Intent as finished and
# does not name it (#542, PR #560). Before #560 doctor named it for ever. Anchored so it
# cannot pass vacuously: doctor's removals check must have run and still name k2, whose
# Intent is open and whose worktree Git still lists.
verdict KILL-3r "after the restart doctor's removals check ran, still names k2, and does not name k3: Git finished k3 and its folder is gone, so its open Intent is settled as finished" \
    'has "$K_DOCTOR" "removals:" && has "$K_DOCTOR" "$ROOT/k2" && ! has "$K_DOCTOR" "$ROOT/k3"'

step "KILL-4: two more restarts give the same answer; creation recovery never sees removals"
INV1="$(inv_rows)"
LOG1="$(removals_log)"
stop_daemon
start_daemon
INV2="$(inv_rows)"
stop_daemon
start_daemon
INV3="$(inv_rows)"
LOG3="$(removals_log)"
diff <(printf '%s\n' "$INV1") <(printf '%s\n' "$INV3") | sed 's/^/      inventory diff, first against third start: /'
grep -v '^$' "$ROOT/svc/d.log" | tail -n 6 | sed 's/^/      daemon log: /'
verdict KILL-4 "inventory and removals.log are the same over two more restarts; no kill changed the creation journal" \
    '[ "$INV2" = "$INV3" ] && [ "$LOG1" = "$LOG3" ] && [ "$J_BEFORE_ALL" = "$(creation_journal_hash)" ]'
GIT_NOW="$(git_paths)"
SVC_NOW="$(svc_paths)"
diff <(printf '%s\n' "$GIT_NOW") <(printf '%s\n' "$SVC_NOW") | sed 's/^/      diff: /'
verdict KILL-5 "after the restarts the service lists exactly what Git lists (k3 gone, k1 and k2 present)" \
    '[ "$GIT_NOW" = "$SVC_NOW" ]'

step "KILL-6: retry, the worktrees that survived a kill are removed normally"
ask_and_answer "k1" person tp remove "$ROOT/k1"
verdict KILL-6 "k1 is removed on retry" '[ "$ASK_CODE" -eq 0 ] && [ ! -e "$ROOT/k1" ] && ! listed "$ROOT/k1"'
ask_and_answer "k2" person tp remove "$ROOT/k2"
verdict KILL-7 "k2 is removed on retry" '[ "$ASK_CODE" -eq 0 ] && [ ! -e "$ROOT/k2" ] && ! listed "$ROOT/k2"'
shown tp doctor
note "removals.log at the end of the kill run:"
removals_log | sed 's/^/        /'
verdict KILL-8 "nothing outside the worktrees changed and no branch was deleted during the kill run" \
    '[ "$OUTSIDE_BEFORE" = "$(outside_manifest)" ] && branches_kept'

# ======================================================================================
step "S9. Pause, resume, release (adoption is deferred while re-share is off)"
shown tp pause "$REPO"
SP_BEFORE="$(manifest "$ROOT/space1")"
shown tp remove "$ROOT/space1" --yes
verdict S9-1 "a paused repository's worktree is not removed" '[ "$CODE" -ne 0 ] && [ "$SP_BEFORE" = "$(manifest "$ROOT/space1")" ] && listed "$ROOT/space1"'
(cd "$REPO" && shimgit worktree add -q -b paused1 ../paused1)
verdict S9-2 "while paused, git worktree add through the shim still works (handed to plain Git)" '[ -d "$ROOT/paused1" ] && listed "$ROOT/paused1"'
shown tp resume "$REPO"
all_state() { for w in space1 dirty1 risk1 nested1 locked1 busy1 old2 old3 paused1 plain1; do manifest "$ROOT/$w"; done; }
ALL_BEFORE="$(all_state)"
LIST_BEFORE="$(g -C "$REPO" worktree list --porcelain)"
shown tp release "$REPO"
verdict S9-3 "release deletes no worktree, file or Git registration" \
    '[ "$ALL_BEFORE" = "$(all_state)" ] && [ "$LIST_BEFORE" = "$(g -C "$REPO" worktree list --porcelain)" ]'
result NOT-RUN S9-4 "uninstall: it works on the account's launchd domain and ~/.tadpole, which this run must not touch"
result NOT-RUN S9-5 "adoption of existing worktrees: deferred while re-share is off (backlog v2, decision 1)"

step "Safety: nothing outside the worktrees"
verdict SAFE-1 "the plain folder, the unenrolled repository and its worktree are unchanged; no branch was deleted" \
    '[ "$OUTSIDE_BEFORE" = "$(outside_manifest)" ] && branches_kept'

stop_daemon
step "Summary"
printf '%s' "$SUMMARY"
printf '\n%s passed, %s failed, %s not run\n' "$PASS" "$FAIL" "$NOTRUN"
[ "$FAIL" -eq 0 ]
}


finish() {
    local status=$? bad=0 p
    # Only our own processes: a pid from a file is signalled only if its command line is still
    # ours (a pid can be reused once its process has gone).
    if [ -f "$ROOT/ctl/daemon_pid" ]; then
        p="$(cat "$ROOT/ctl/daemon_pid")"
        if ps -o command= -p "$p" 2>/dev/null | grep -qF "$ROOT/svc/t.sock"; then
            kill -CONT "$p" 2>/dev/null
            kill -KILL -- "-$p" 2>/dev/null
        fi
    fi
    if [ -f "$ROOT/ctl/busy_pid" ]; then
        p="$(cat "$ROOT/ctl/busy_pid")"
        ps -o command= -p "$p" 2>/dev/null | grep -qx "sleep 600" && kill "$p" 2>/dev/null
    fi
    hdiutil info 2>/dev/null | grep -qF "$ROOT/mnt" && hdiutil detach -quiet -force "$ROOT/mnt"
    echo
    echo "=== Cleanup"
    if [ "$KEEP" = 1 ]; then
        echo "kept $ROOT"
    else
        safe_rm_rf "$ROOT"
        if [ -e "$ROOT" ]; then echo "FAIL     CLEAN    the temp directory is still there"; bad=1; else echo "PASS     CLEAN    the temp directory is gone"; fi
    fi
    if hdiutil info 2>/dev/null | grep -qF "$ROOT"; then echo "FAIL     CLEAN    a disk image under the temp directory is still attached"; bad=1; else echo "PASS     CLEAN    no disk image of this run is attached"; fi
    if pgrep -f "$ROOT/svc/t.sock" >/dev/null; then echo "FAIL     CLEAN    a service of this run is still running"; bad=1; else echo "PASS     CLEAN    no service of this run is running"; fi
    if [ "$OWNER_BEFORE" = "$(DPID=none owner_fingerprint)" ]; then
        echo "PASS     OWNER    other tadpoled processes and the per-user Tadpole folders are unchanged (fingerprint $OWNER_BEFORE)"
    else
        echo "FAIL     OWNER    other tadpoled processes or the per-user Tadpole folders changed"
        bad=1
    fi
    # A failed cleanup or owner check fails the run even when every scenario passed.
    [ "$bad" = 1 ] && [ "$status" = 0 ] && status=1
    # An EXIT trap's return value is ignored; only exit sets the subshell's status.
    exit "$status"
}

redact() {
    local tmp_short="${ROOT#/private}"
    sed -e "s|$ROOT|<tmp>|g" -e "s|$tmp_short|<tmp>|g" -e "s|$HERE|<repo>|g" -e "s|$REAL_HOME|~|g"
}

trap 'exit 130' INT TERM
(
    trap finish EXIT
    # A question answered after its command already exited must not kill the run.
    trap '' PIPE
    main
) 2>&1 | redact | tee "$REC_TMP"
STATUS=${PIPESTATUS[0]}
if [ -n "$RECORD" ]; then
    cp "$REC_TMP" "$RECORD" && echo "==> run output written to $RECORD"
fi
rm -f "$REC_TMP"
exit "$STATUS"
