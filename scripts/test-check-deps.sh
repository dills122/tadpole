#!/usr/bin/env bash
# Test for scripts/check-deps.sh (#389). Fixture workspaces in a disposable directory: a clean one
# passes; one with a disallowed licence fails; one with a git dependency (a local repository, so no
# network) fails; a missing cargo-deny exits 2 with install advice and installs nothing; the
# advisories step never changes the exit code. The cargo-deny based cases are SKIPPED, loudly, when
# cargo-deny is not installed. CARGO_HOME and HOME point into the scratch directory; the real ones
# are not used.
#
#   scripts/test-check-deps.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
CHECK="$ROOT/scripts/check-deps.sh"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SB="$(safe_tmp_dir check-deps-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }
dump() { printf '%s\n' "$1" | sed 's/^/     /' >&2; }

# rustup keeps the toolchains under the real home; point it there explicitly so cargo still runs.
REAL_HOME="$HOME"; REAL_CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME="$SB/home" CARGO_HOME="$SB/cargo-home"
mkdir -p "$HOME" "$CARGO_HOME"

# make_ws <dir> <licence> [extra dependency line]: a one-crate workspace plus the repository's policy.
make_ws() {
    mkdir -p "$1/src"
    printf '[package]\nname = "fixture"\nversion = "0.0.0"\nedition = "2021"\nlicense = "%s"\npublish = false\n[dependencies]\n%s\n' "$2" "${3:-}" >"$1/Cargo.toml"
    echo 'fn main() {}' >"$1/src/main.rs"
    cp "$ROOT/deny.toml" "$1/deny.toml"
}

# Without cargo-deny: exit 2, plain advice, nothing installed.
out="$(CARGO_DENY=no-such-cargo-deny-program "$CHECK" 2>&1)"; rc=$?
if [ "$rc" -eq 2 ] && printf '%s' "$out" | grep -q 'cargo install --locked cargo-deny' && printf '%s' "$out" | grep -q 'not installed'; then
    ok "missing cargo-deny: exit 2 with install advice"
else bad "missing cargo-deny: exit 2 with install advice (exit $rc)"; dump "$out"; fi

# Advisories never block, with a stub that fails only the advisories check.
STUB="$SB/stub-deny"
cat >"$STUB" <<'STUBEOF'
#!/bin/sh
case " $* " in *" advisories "*) echo "stub: advisory found" >&2; exit 1 ;; esac
exit 0
STUBEOF
chmod +x "$STUB"
make_ws "$SB/stubws" MIT
out="$(CARGO_DENY="$STUB" "$CHECK" --advisories "$SB/stubws" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ] && printf '%s' "$out" | grep -q '^NOTE advisories' && printf '%s' "$out" | grep -q 'advisories database:'; then
    ok "advisories finding is reported, exit stays 0"
else bad "advisories finding is reported, exit stays 0 (exit $rc)"; dump "$out"; fi
# And a policy failure still fails with --advisories.
STUB2="$SB/stub-deny2"
printf '#!/bin/sh\ncase " $* " in *" licenses "*) exit 1 ;; esac\nexit 0\n' >"$STUB2"; chmod +x "$STUB2"
out="$(CARGO_DENY="$STUB2" "$CHECK" --advisories "$SB/stubws" 2>&1)"; rc=$?
if [ "$rc" -eq 1 ]; then ok "policy failure exits 1 even with --advisories"; else bad "policy failure exits 1 even with --advisories (exit $rc)"; dump "$out"; fi

if ! command -v cargo-deny >/dev/null 2>&1; then
    echo "SKIP cargo-deny cases: cargo-deny is not installed (cargo install --locked cargo-deny)"
else
    make_ws "$SB/clean" MIT
    out="$("$CHECK" "$SB/clean" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ] && printf '%s' "$out" | grep -q '^PASS'; then ok "clean fixture passes"; else bad "clean fixture passes (exit $rc)"; dump "$out"; fi

    make_ws "$SB/gpl" "GPL-3.0-only"
    out="$("$CHECK" "$SB/gpl" 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ] && printf '%s' "$out" | grep -q 'failed to satisfy license requirements'; then ok "disallowed licence fails"; else bad "disallowed licence fails (exit $rc)"; dump "$out"; fi

    # A git dependency: a local repository, so cargo needs no network.
    G="$SB/gitdep"; mkdir -p "$G/src"
    printf '[package]\nname = "gitdep"\nversion = "0.0.0"\nedition = "2021"\nlicense = "MIT"\n' >"$G/Cargo.toml"
    : >"$G/src/lib.rs"
    GITENV=(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
        GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid)
    "${GITENV[@]}" git -C "$G" init -q && "${GITENV[@]}" git -C "$G" add -A && "${GITENV[@]}" git -C "$G" commit -q -m init
    make_ws "$SB/gitws" MIT "gitdep = { git = \"file://$G\" }"
    if (cd "$SB/gitws" && cargo fetch -q 2>"$SB/fetch.err"); then
        out="$("$CHECK" "$SB/gitws" 2>&1)"; rc=$?
        if [ "$rc" -eq 1 ] && printf '%s' "$out" | grep -q 'source-not-allowed'; then ok "git dependency fails"; else bad "git dependency fails (exit $rc)"; dump "$out"; fi
    else
        bad "git dependency fails (fixture could not be built: $(head -n 1 "$SB/fetch.err"))"
    fi

    # The real workspace needs the real cargo cache (read only: --offline).
    out="$(HOME="$REAL_HOME" CARGO_HOME="$REAL_CARGO_HOME" "$CHECK" 2>&1)"; rc=$?
    if [ "$rc" -eq 0 ]; then ok "this repository passes"; else bad "this repository passes (exit $rc)"; dump "$out"; fi
fi

if [ "$FAILS" -ne 0 ]; then echo "test-check-deps: $FAILS failed" >&2; exit 1; fi
echo "test-check-deps: all passed"
