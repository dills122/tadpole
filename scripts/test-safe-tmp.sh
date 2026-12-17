#!/usr/bin/env bash
# Checks for scripts/lib-safe-tmp.sh and for every script that deletes or resets something in a
# scratch directory (#207). A fake `mktemp` that fails, prints nothing, prints a relative path,
# prints the root of a Git work tree, or prints an existing non-empty directory is put first on
# the PATH, and each script is started with its working directory inside a disposable "victim"
# repository. A script must exit 2 and leave the victim's HEAD, work tree and files exactly as
# they were. Everything runs inside one directory made here; the real repository is never the
# working directory of any command. Needs git; make-app-bundle's test needs macOS.
#
#   scripts/test-safe-tmp.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
LIB="$ROOT/scripts/lib-safe-tmp.sh"
FAILS=0

# The one scratch directory of this test, made with the real mktemp and checked by hand
# (the library under test is not trusted to make it).
SB="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/safe-tmp-test.XXXXXX")" || exit 2
case "$SB" in /?*) ;; *) echo "test-safe-tmp: unusable scratch dir '$SB'" >&2; exit 2 ;; esac
[ -d "$SB" ] && [ -z "$(ls -A "$SB")" ] || { echo "test-safe-tmp: '$SB' is not a fresh directory" >&2; exit 2; }
SB="$(cd "$SB" && pwd -P)" || exit 2
if env -u GIT_DIR -u GIT_WORK_TREE git -C "$SB" rev-parse --git-dir >/dev/null 2>&1; then
    echo "test-safe-tmp: '$SB' is inside a Git work tree; set TMPDIR elsewhere" >&2
    rmdir "$SB"
    exit 2
fi
trap 'rm -rf "$SB"' EXIT

ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }

GIT="env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git"
VICTIM="$SB/victim"
PRECIOUS="$SB/precious"
FAKEBIN="$SB/fakebin"
STUBS="$SB/stubs"
mkdir -p "$FAKEBIN" "$STUBS"

snapshot() { # snapshot <dir>: everything a reset or a delete would change
    {
        $GIT -C "$1" rev-parse HEAD 2>/dev/null
        $GIT -C "$1" status --porcelain 2>/dev/null
        (cd "$1" && find . -path ./.git -prune -o -type f -print | sort | xargs cat 2>/dev/null)
    } | cksum
}
# (Re)build the two directories no script may touch: a Git repository with a branch to lose,
# and a plain directory with a file in it. Called before every case, so one failure cannot
# cascade into the next.
make_fixtures() {
    rm -rf "$VICTIM" "$PRECIOUS"
    mkdir -p "$VICTIM" "$PRECIOUS"
    $GIT -C "$VICTIM" init -q
    $GIT -C "$VICTIM" config user.email test@example.invalid
    $GIT -C "$VICTIM" config user.name test
    echo one >"$VICTIM/a.txt"
    $GIT -C "$VICTIM" add -A && $GIT -C "$VICTIM" commit -qm one
    echo two >"$VICTIM/a.txt"
    $GIT -C "$VICTIM" commit -qam two
    echo "uncommitted edit" >>"$VICTIM/a.txt"
    echo "untracked" >"$VICTIM/untracked.txt"
    echo "keep me" >"$PRECIOUS/file.txt"
    VICTIM_SNAP="$(snapshot "$VICTIM")"
    PRECIOUS_SNAP="$(snapshot "$PRECIOUS")"
}

cat >"$FAKEBIN/mktemp" <<'SH'
#!/bin/sh
case "${FAKE_MKTEMP:-}" in
fail) echo "mktemp: fake failure" >&2; exit 1 ;;
empty) exit 0 ;;
path) printf '%s\n' "$FAKE_MKTEMP_PATH"; exit 0 ;;
*) exec /usr/bin/mktemp "$@" ;;
esac
SH
chmod 755 "$FAKEBIN/mktemp"
for b in tadpole tadpoled git; do
    printf '#!/bin/sh\nexit 0\n' >"$STUBS/$b"
    chmod 755 "$STUBS/$b"
done

make_fixtures

check_untouched() { # check_untouched <label>
    if [ "$(snapshot "$VICTIM")" = "$VICTIM_SNAP" ] && [ "$(snapshot "$PRECIOUS")" = "$PRECIOUS_SNAP" ]; then
        ok "$1: nothing was touched"
    else
        bad "$1: the victim repository or the precious directory CHANGED"
        make_fixtures
    fi
}

# --- the library -------------------------------------------------------------------------

if [ ! -f "$LIB" ]; then
    bad "scripts/lib-safe-tmp.sh exists"
else
    # shellcheck source=lib-safe-tmp.sh
    . "$LIB"

    d="$(safe_tmp_dir unit "$SB" 2>/dev/null)"
    if [ -d "$d" ] && [ -f "$d/.tadpole-scratch" ] && case "$d" in "$SB"/unit.*) true ;; *) false ;; esac; then
        ok "safe_tmp_dir makes a marked directory under the root"
    else
        bad "safe_tmp_dir makes a marked directory under the root (got '$d')"
    fi
    safe_rm_rf "$d" 2>/dev/null
    [ ! -e "$d" ] && ok "safe_rm_rf removes a directory safe_tmp_dir made" || bad "safe_rm_rf removes a directory safe_tmp_dir made"

    safe_rm_rf "$PRECIOUS" 2>/dev/null && bad "safe_rm_rf refuses a directory without the marker" || ok "safe_rm_rf refuses a directory without the marker"
    safe_rm_rf "$VICTIM" 2>/dev/null && bad "safe_rm_rf refuses a Git work tree it did not make" || ok "safe_rm_rf refuses a Git work tree it did not make"
    for bogus in "" "/" "relative/dir" "$SB/does-not-exist"; do
        safe_rm_rf "$bogus" 2>/dev/null && bad "safe_rm_rf refuses '$bogus'" || ok "safe_rm_rf refuses '$bogus'"
    done
    check_untouched "safe_rm_rf refusals"

    # A temp root inside a work tree is refused before anything is created.
    safe_tmp_dir unit "$VICTIM" >/dev/null 2>&1 && bad "safe_tmp_dir refuses a root inside a Git work tree" || ok "safe_tmp_dir refuses a root inside a Git work tree"
    safe_tmp_dir unit "relative" >/dev/null 2>&1 && bad "safe_tmp_dir refuses a relative root" || ok "safe_tmp_dir refuses a relative root"
    safe_tmp_dir unit "$SB/missing" >/dev/null 2>&1 && bad "safe_tmp_dir refuses a missing root" || ok "safe_tmp_dir refuses a missing root"
    check_untouched "safe_tmp_dir root refusals"

    # Every way mktemp can answer badly.
    for mode in fail empty relative victim precious; do
        case "$mode" in
        fail | empty) export FAKE_MKTEMP="$mode" FAKE_MKTEMP_PATH="" ;;
        relative) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="relative/dir" ;;
        victim) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="$VICTIM" ;;
        precious) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="$PRECIOUS" ;;
        esac
        if (cd "$VICTIM" && PATH="$FAKEBIN:$PATH" safe_tmp_dir unit "$SB" >/dev/null 2>&1); then
            bad "safe_tmp_dir refuses a mktemp that answers '$mode'"
        else
            ok "safe_tmp_dir refuses a mktemp that answers '$mode'"
        fi
        check_untouched "safe_tmp_dir with mktemp '$mode'"
    done
    unset FAKE_MKTEMP FAKE_MKTEMP_PATH
fi

# --- the scripts -------------------------------------------------------------------------

# run_script <label> <script> [args...]: run it with the working directory inside the victim,
# under each bad mktemp, and with a TMPDIR that does not exist. Expect exit 2 and no change.
run_script() {
    local label="$1" script="$2" mode status
    shift 2
    for mode in ${MODES:-fail empty relative victim precious missing-tmpdir}; do
        case "$mode" in
        fail | empty) export FAKE_MKTEMP="$mode" FAKE_MKTEMP_PATH="" ;;
        relative) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="relative/dir" ;;
        victim) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="$VICTIM" ;;
        precious) export FAKE_MKTEMP=path FAKE_MKTEMP_PATH="$PRECIOUS" ;;
        missing-tmpdir) unset FAKE_MKTEMP FAKE_MKTEMP_PATH ;;
        esac
        make_fixtures
        local tmpdir="${TMPDIR:-/tmp}"
        [ "$mode" = missing-tmpdir ] && tmpdir="$SB/no/such/tmpdir"
        (cd "$VICTIM" && PATH="$FAKEBIN:$PATH" TMPDIR="$tmpdir" bash "$ROOT/scripts/$script" "$@" >"$SB/out.txt" 2>&1)
        status=$?
        if [ "$status" -eq 2 ]; then
            ok "$label ($mode): exits 2"
        else
            bad "$label ($mode): exit $status, want 2 ($(tail -n 2 "$SB/out.txt" | tr '\n' ' '))"
        fi
        check_untouched "$label ($mode)"
    done
    unset FAKE_MKTEMP FAKE_MKTEMP_PATH
}

run_script "test-ci-tiers.sh" test-ci-tiers.sh
run_script "test-ci-changes.sh" test-ci-changes.sh
if [ "$(uname -s)" = Darwin ]; then
    run_script "test-make-app-bundle.sh" test-make-app-bundle.sh
fi
# These two always use /tmp (a short path for Unix sockets), so TMPDIR does not apply to them.
MODES="fail empty relative victim precious" run_script "alpha-smoke.sh" alpha-smoke.sh --bin-dir "$STUBS"
MODES="fail empty relative victim precious" run_script "alpha-up.sh" alpha-up.sh --bin-dir "$STUBS"

# alpha-up --down only removes a directory that alpha-up marked as its own.
mkdir -p "$SB/tadpole-up.fake/svc"
echo "$STUBS" >"$SB/tadpole-up.fake/bindir"
(cd "$VICTIM" && bash "$ROOT/scripts/alpha-up.sh" --down "$SB/tadpole-up.fake" >/dev/null 2>&1)
[ -d "$SB/tadpole-up.fake/svc" ] && ok "alpha-up --down refuses a directory outside /tmp" || bad "alpha-up --down refuses a directory outside /tmp"
check_untouched "alpha-up --down"

# --- a script that is not run: no raw mktemp, no fixed /tmp deletion ---------------------

# Include subdirectory scripts when present, including a restored E0 runner.
shopt -s nullglob
scripts=("$ROOT"/scripts/*.sh "$ROOT"/scripts/*/*.sh)
shopt -u nullglob
raw="$(grep -nE '\bmktemp\b' "${scripts[@]}" 2>/dev/null |
    grep -vE '^[^:]*/(lib-safe-tmp|test-safe-tmp)\.sh:' | grep -vE '^[^:]*:[0-9]+:[[:space:]]*#' || true)"
if [ -z "$raw" ]; then
    ok "no script calls mktemp except through lib-safe-tmp.sh"
else
    bad "scripts call mktemp directly: $raw"
fi
fixed="$(grep -nE 'rm[[:space:]]+-[a-zA-Z]*[[:space:]]+(/tmp|/private/tmp|/var)\b' "${scripts[@]}" 2>/dev/null |
    grep -vE '^[^:]*/test-safe-tmp\.sh:' || true)"
if [ -z "$fixed" ]; then
    ok "no script deletes a fixed /tmp path"
else
    bad "scripts delete a fixed /tmp path: $fixed"
fi

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS case(s) failed" >&2
    exit 1
fi
echo "all cases passed"
