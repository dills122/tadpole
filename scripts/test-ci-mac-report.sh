#!/usr/bin/env bash
# Checks for scripts/ci-mac-report.sh with a stub `gh` (no network). Needs jq.
# The `mac-report` CI job runs it first. Exits 1 on any mismatch.
#
#   scripts/test-ci-mac-report.sh
# shellcheck disable=SC2016 # backticks are markdown here, not command substitution
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPORT="$ROOT/scripts/ci-mac-report.sh"
FAILS=0
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

expect() { # expect <name> <want> <got>
    if [ "$3" = "$2" ]; then
        echo "ok   mac-report: $1"
    else
        echo "FAIL mac-report: $1"
        echo "  want: $2"
        echo "  got:  $3"
        FAILS=$((FAILS + 1))
    fi
}

# --- decide: only a job that started and failed is a report; a starved or skipped one is silent.
d() { "$REPORT" decide "$@"; }
expect "both green is a pass" passed "$(d success success)"
expect "rust failed" "failed rust" "$(d failure success)"
expect "swift failed" "failed swift" "$(d success failure)"
expect "both failed" "failed rust swift" "$(d failure failure)"
expect "rust failed, swift starved: the failure is real" "failed rust" "$(d failure cancelled)"
expect "rust starved is INFRA, silent" silent "$(d cancelled success)"
expect "both starved is INFRA, silent" silent "$(d cancelled cancelled)"
expect "a superseded commit (skipped) is silent" silent "$(d skipped skipped)"
expect "a docs-only push (nothing ran) never closes an issue" silent "$(d skipped skipped)"
expect "one green, one not run: not a full pass" silent "$(d success skipped)"

# --- body
B="$("$REPORT" body https://github.com/o/r/actions/runs/77 2 0123456789abcdef "fast clone extended" 'rust:a::t1' 'rust:b::t2' 'swift:')"
case "$B" in *'`a::t1`<br>`b::t2`'*) ok=1 ;; *) ok=0 ;; esac
expect "body lists every failing Rust test" 1 "$ok"
case "$B" in *'| `swift` | (no test named'*) ok=1 ;; *) ok=0 ;; esac
expect "body says a failed job with no named test" 1 "$ok"
case "$B" in *'<!-- mac-tier-run:77:2:fast+clone+extended -->'*) ok=1 ;; *) ok=0 ;; esac
expect "body carries the run, attempt and tiers marker" 1 "$ok"
case "$B" in *'0123456789ab`'*) ok=1 ;; *) ok=0 ;; esac
expect "body names the short commit" 1 "$ok"

# --- run, against a stub gh. State: $TMP/open (a number when an issue is open), $TMP/thread (its
# text), $TMP/log (every call), $TMP/joblog (the log of the failed job).
mkdir -p "$TMP/bin"
cat >"$TMP/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$FAKE/log"
case "$1 $2" in
"label create") exit 0 ;;
"issue list") [ -s "$FAKE/open" ] && sort -n "$FAKE/open"; exit 0 ;;
"issue create")
    n=41
    # FAKE_RACE: a concurrent run opened #40 just before this create, so both are open.
    if [ -n "${FAKE_RACE:-}" ]; then echo 40 >>"$FAKE/open"; n=42; fi
    echo "$n" >>"$FAKE/open"
    while [ $# -gt 0 ]; do [ "$1" = --body ] && printf '%s\n' "$2" >"$FAKE/thread"; shift; done
    echo "https://github.com/o/r/issues/$n"
    exit 0
    ;;
"issue comment")
    while [ $# -gt 0 ]; do [ "$1" = --body ] && printf '%s\n' "$2" >>"$FAKE/thread"; shift; done
    exit 0
    ;;
"issue close") grep -vx "$3" "$FAKE/open" >"$FAKE/open.new"; mv "$FAKE/open.new" "$FAKE/open"; exit 0 ;;
"issue view") cat "$FAKE/thread"; exit 0 ;;
esac
if [ "$1" = api ]; then
    case "$2" in
    */attempts/*/jobs*) echo 9001; exit 0 ;;
    */jobs/9001/logs) cat "$FAKE/joblog"; exit 0 ;;
    esac
fi
exit 1
STUB
chmod +x "$TMP/bin/gh"
export FAKE="$TMP"
reset() { : >"$TMP/open"; : >"$TMP/thread"; : >"$TMP/log"; printf '%s\n' "$1" >"$TMP/joblog"; }
# TIERS is the tier choice of the run: `fast clone extended` on a push, `all` on the nightly or a manual run.
r() { PATH="$TMP/bin:$PATH" "$REPORT" run o/r "$@" "${TIERS:-fast clone extended}" >/dev/null 2>&1; }
calls() { grep -c "^$1" "$TMP/log"; }

reset "2026-12-09T06:31:03Z test physical::tests::an_image_test ... FAILED"
r 100 1 abcdef0123456789 failure success
expect "a real failure with no issue opens one" 1 "$(calls 'issue create')"
expect "the issue is titled for the macOS tier" 1 "$(grep -c -- '--title macOS tier failing on main' "$TMP/log")"
expect "the issue lists the failing test" 1 "$(grep -c 'physical::tests::an_image_test' "$TMP/thread")"

r 101 1 bbbbbbbbbbbbbbbb failure success
expect "a second failure comments, it does not open another issue" 1 "$(calls 'issue create')"
expect "a second failure on the open issue is one comment" 1 "$(calls 'issue comment')"

r 101 1 bbbbbbbbbbbbbbbb failure success
expect "the same run and attempt is not written twice" 1 "$(calls 'issue comment')"

r 101 2 bbbbbbbbbbbbbbbb failure success
expect "a new attempt of the same run is a new comment" 2 "$(calls 'issue comment')"

r 102 1 cccccccccccccccc cancelled success
expect "a starved job is silent: no new comment" 2 "$(calls 'issue comment')"
expect "a starved job does not close the issue" 0 "$(calls 'issue close')"
r 102 1 cccccccccccccccc skipped skipped
expect "a run that did not run macOS does not close the issue" 0 "$(calls 'issue close')"

r 103 1 dddddddddddddddd success success
expect "a full macOS pass closes the open issue" 1 "$(calls 'issue close')"
expect "the closing pass is explained in a comment" 3 "$(calls 'issue comment')"

r 104 1 eeeeeeeeeeeeeeee success success
expect "a pass with no open issue does nothing" 1 "$(calls 'issue close')"

reset "no test line here"
r 105 1 ffffffffffffffff success failure
expect "a failure after a close opens an issue again" 1 "$(calls 'issue create')"
expect "a failed job whose log names no test is still reported" 1 "$(grep -c 'no test named' "$TMP/thread")"

# Two open issues (a race between two runs): a failure keeps the lowest and closes the other;
# a pass closes every open one.
reset "x"
printf '41\n42\n' >"$TMP/open"
r 110 1 aaaaaaaaaaaaaaaa failure success
expect "two open issues are folded: the duplicate is closed" "41" "$(tr '\n' ' ' <"$TMP/open" | sed 's/ $//')"
expect "the report goes on the kept issue" 1 "$(grep -c 'issue comment 41' "$TMP/log")"
reset "x"
printf '41\n42\n' >"$TMP/open"
r 111 1 bbbbbbbbbbbbbbbb success success
expect "a pass closes every open issue" 0 "$(wc -l <"$TMP/open" | tr -d ' ')"
expect "a pass closed both" 2 "$(calls 'issue close')"

# A create that races with another run (#40 is open by the time ours exists): ours is folded away
# and its report lands on #40.
reset "test a::b ... FAILED"
FAKE_RACE=1 r 112 1 cccccccccccccccc failure success
expect "a racing create leaves one open issue, the lowest" "40" "$(tr '\n' ' ' <"$TMP/open" | sed 's/ $//')"
expect "the racing run's report is on the kept issue" 1 "$(grep -c 'issue comment 40 --repo o/r --body The macOS tier failed' "$TMP/log")"

# A failure of the nightly (every tier, `measure` included) is not closed by an ordinary push,
# which does not run `measure`; only another run of every tier closes it.
reset "test a::b ... FAILED"
TIERS=all r 120 1 aaaaaaaaaaaaaaaa failure success
expect "the nightly's failure opens the issue" 1 "$(calls 'issue create')"
expect "the issue records the tiers of the run" 1 "$(grep -c 'mac-tier-run:120:1:all' "$TMP/thread")"
r 121 1 bbbbbbbbbbbbbbbb success success
expect "a pass of a push does not close the nightly's issue" 0 "$(calls 'issue close')"
expect "a pass of a push does not even comment on it" 0 "$(calls 'issue comment')"
TIERS=all r 122 1 cccccccccccccccc success success
expect "a pass of every tier closes it" 1 "$(calls 'issue close')"

# A failure of a push is closed by the next pass of a push (the same tiers), and by a pass of every tier.
reset "test a::b ... FAILED"
r 130 1 aaaaaaaaaaaaaaaa failure success
r 131 1 bbbbbbbbbbbbbbbb success success
expect "a push failure is closed by a later push pass" 1 "$(calls 'issue close')"
reset "test a::b ... FAILED"
r 132 1 aaaaaaaaaaaaaaaa failure success
TIERS=all r 133 1 bbbbbbbbbbbbbbbb success success
expect "a push failure is closed by a pass of every tier" 1 "$(calls 'issue close')"

# A push failure, then the nightly fails too (it is on the same issue): then only every tier closes it.
reset "test a::b ... FAILED"
r 140 1 aaaaaaaaaaaaaaaa failure success
TIERS=all r 141 1 bbbbbbbbbbbbbbbb failure success
r 142 1 cccccccccccccccc success success
expect "once the nightly has reported on it, a push pass leaves it open" 0 "$(calls 'issue close')"
TIERS=all r 143 1 dddddddddddddddd success success
expect "and a pass of every tier closes it" 1 "$(calls 'issue close')"

reset ""
printf '%s\n' '#!/usr/bin/env bash' 'exit 1' >"$TMP/bin/gh"
PATH="$TMP/bin:$PATH" "$REPORT" run o/r 106 1 aaaa failure success >/dev/null 2>&1
expect "an unusable API never fails the job" 0 "$?"

if [ "$FAILS" -ne 0 ]; then
    echo "$FAILS check(s) failed"
    exit 1
fi
echo "all mac-report checks passed"
