#!/usr/bin/env bash
# Test for scripts/check-actions-pinned.sh (#395). Fixture workflow folders in a disposable
# directory: pinned passes; a tag, a branch, a short or over-long SHA, a missing @ and an
# unpinned docker image fail; a local action and a comment that mentions `uses:` pass. The
# repository's own workflows pass today.
#
#   scripts/test-check-actions-pinned.sh
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
CHECK="$ROOT/scripts/check-actions-pinned.sh"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SB="$(safe_tmp_dir actions-pinned-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }

SHA=3d3c42e5aac5ba805825da76410c181273ba90b1

# case <name> <expected exit> <message pattern or ""> <workflow body>
case_() {
    local name="$1" want="$2" pat="$3" body="$4" d="$SB/w" out rc
    rm -rf "$d"; mkdir -p "$d"
    printf '%s\n' "$body" >"$d/wf.yml"
    out="$("$CHECK" "$d" 2>&1)"; rc=$?
    if [ "$rc" -eq "$want" ] && { [ -z "$pat" ] || printf '%s' "$out" | grep -q -e "$pat"; }; then ok "$name"
    else bad "$name (exit $rc, wanted $want)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
}

case_ "a full SHA with a version comment passes" 0 "" "jobs:
  a:
    steps:
      - uses: actions/checkout@$SHA # v7.0.1
      - uses: \"Swatinem/rust-cache@$SHA\"
      - uses: org/repo/sub/dir@$SHA"
case_ "a local action passes" 0 "" "steps:
  - uses: ./.github/actions/thing"
case_ "the word uses: in a comment is ignored" 0 "" "# uses: actions/checkout@v4
steps:
  - run: echo ok"
case_ "a version tag fails" 1 "wf.yml:3: .*actions/checkout@v4" "steps:
  - run: echo
  - uses: actions/checkout@v4"
case_ "a branch fails" 1 "@main" "steps:
  - uses: actions/checkout@main"
case_ "a 39-character SHA fails" 1 "@" "steps:
  - uses: actions/checkout@${SHA%?}"
case_ "a 41-character SHA fails" 1 "@" "steps:
  - uses: actions/checkout@${SHA}0"
case_ "a SHA with a non-hex character fails" 1 "@" "steps:
  - uses: actions/checkout@${SHA%?}g"
case_ "an upper-case SHA fails (the full SHA is written in lower case)" 1 "@" "steps:
  - uses: actions/checkout@$(printf '%s' "$SHA" | tr 'a-f' 'A-F')"
case_ "no @ at all fails" 1 "no @" "steps:
  - uses: actions/checkout"
case_ "a docker image by tag fails and by digest passes" 1 "docker://alpine:3" "steps:
  - uses: docker://alpine:3
  - uses: docker://alpine@sha256:$(printf 'a%.0s' $(seq 64))"
case_ "every problem is listed, not only the first" 1 "wf.yml:3: " "steps:
  - uses: a/b@v1
  - uses: c/d@v2"

# The repository's own workflows pass today.
out="$("$CHECK" 2>&1)"; rc=$?
if [ "$rc" -eq 0 ]; then ok "this repository's workflows pass"; else bad "this repository's workflows pass (exit $rc)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

# A folder with no workflow file is an error, not a silent pass.
mkdir -p "$SB/empty"
out="$("$CHECK" "$SB/empty" 2>&1)"; rc=$?
if [ "$rc" -eq 2 ]; then ok "a folder with no workflows is refused"; else bad "a folder with no workflows is refused (exit $rc)"; fi

if [ "$FAILS" -ne 0 ]; then echo "test-check-actions-pinned: $FAILS failed" >&2; exit 1; fi
echo "test-check-actions-pinned: all passed"
