#!/usr/bin/env bash
# Link and claim check for the trust documents (#393).
#
#   scripts/test-docs-links.sh              check docs/safety-evidence.md and docs/trust.md
#   scripts/test-docs-links.sh <file>...    check these Markdown files instead
#   scripts/test-docs-links.sh --self-test  prove the checker catches each kind of break
#
# For each file it checks that:
#   1. every relative Markdown link [text](path) points to a file or folder that exists;
#   2. every #anchor (alone or after a path to a Markdown file) matches a heading there
#      (GitHub's slug rule), an explicit HTML anchor (<a id="..."> or <a name="...">),
#      or is a line anchor like #L10 on an existing file;
#   3. every repository path written in backticks (crates/..., docs/..., scripts/..., app/...,
#      api/..., .github/...) exists; a path with * or < > is a pattern and is skipped;
#   4. every claim marker holds. A marker is an HTML comment
#          <!-- check: <text> | <path from the repository root> -->
#      and the text must appear in that file (used for the numbers and test names the page quotes,
#      for example the 3,926 command pairs in the pass-through report).
# Web links (http, https, mailto) are not fetched: this script is offline. Exit 0 = all hold,
# 1 = something is broken (each problem is printed as file:line: message).
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

# check_file <file> <repo-root-for-claims-and-backtick-paths>
check_file() {
    local file="$1" base="${2:-$ROOT}" dir line lineno=0 fence=0 bad=0
    local re_fence='^[[:space:]]*(```|~~~)' re_claim='<!-- check: (.*) \| (.*) -->'
    dir="$(dirname "$file")"
    problem() { echo "$file:$lineno: $1"; bad=1; }

    # headings_slugs <file>: GitHub heading anchors of a Markdown file, one per line.
    headings_slugs() {
        awk '/^[[:space:]]*(```|~~~)/ { f = !f; next } !f && /^#+ / { sub(/^#+ +/, ""); sub(/ +#+ *$/, ""); print }' "$1" |
            sed 's/\[\([^]]*\)\]([^)]*)/\1/g' | tr 'A-Z' 'a-z' | sed 's/[^a-z0-9 _-]//g; s/ /-/g'
    }
    # explicit_anchors <file>: HTML anchors (<a id="..."> or <a name="...">) links can target.
    explicit_anchors() {
        awk '/^[[:space:]]*(```|~~~)/ { f = !f; next } !f' "$1" |
            grep -oE '<a[[:space:]][^>]*>' |
            grep -oE "(id|name)=(\"[^\"]+\"|'[^']+')" |
            sed -E "s/^(id|name)=[\"']//; s/[\"']\$//"
    }
    has_anchor() { # has_anchor <markdown file> <anchor>
        headings_slugs "$1" | grep -Eq -e "^$2(-[0-9]+)?$" && return 0
        explicit_anchors "$1" | grep -Fxq -e "$2"
    }

    while IFS= read -r line || [ -n "$line" ]; do
        lineno=$((lineno + 1))
        if [[ $line =~ $re_fence ]]; then fence=$((1 - fence)); continue; fi
        [ "$fence" -eq 1 ] && continue

        if [[ $line =~ $re_claim ]]; then
            local text="${BASH_REMATCH[1]}" cpath="${BASH_REMATCH[2]}"
            if [ ! -f "$base/$cpath" ]; then problem "claim names a file that does not exist: $cpath"
            elif ! grep -qF -- "$text" "$base/$cpath"; then problem "claim '$text' does not appear in $cpath"; fi
            continue
        fi

        local nocode link target path anchor tfile links
        nocode="$(printf '%s' "$line" | sed 's/`[^`]*`//g')"
        # A variable, not `done < <(...)`: bash 3.2 (macOS /bin/bash) corrupts its heap inside
        # this per-line loop and aborts (exit 134) once a file passes about 125 lines (#759).
        links="$(printf '%s\n' "$nocode" | grep -oE '\]\([^)]+\)' || true)"
        while IFS= read -r link; do
            [ -n "$link" ] || continue
            target="${link#](}"; target="${target%)}"; target="${target%% *}"
            case "$target" in http://* | https://* | mailto:*) continue ;; esac
            path="${target%%#*}"; anchor=""
            case "$target" in *#*) anchor="${target#*#}" ;; esac
            if [ -z "$path" ]; then tfile="$file"; else tfile="$dir/$path"; fi
            if [ ! -e "$tfile" ]; then problem "link target does not exist: $path"; continue; fi
            if [ -n "$anchor" ]; then
                case "$anchor" in
                    L[0-9]*) ;;
                    *) case "$tfile" in
                        *.md) has_anchor "$tfile" "$anchor" || problem "no heading for anchor #$anchor in ${path:-this file}" ;;
                    esac ;;
                esac
            fi
        done <<<"$links"

        local span cp spans
        spans="$(printf '%s\n' "$line" | grep -oE '`(crates|docs|scripts|app|api|vfs|\.github)/[^ `]*`' || true)"
        while IFS= read -r span; do
            [ -n "$span" ] || continue
            cp="${span//\`/}"
            case "$cp" in *'*'* | *'<'* | *'>'* | *'{'* | *'}'*) continue ;; esac
            cp="$(printf '%s' "$cp" | sed -E 's/:[0-9].*$//; s|/+$||')"
            [ -e "$base/$cp" ] || problem "path in code does not exist: $cp"
        done <<<"$spans"
    done <"$file"
    return "$bad"
}

if [ "${1:-}" = "--self-test" ]; then
    # shellcheck source=lib-safe-tmp.sh
    . "$ROOT/scripts/lib-safe-tmp.sh"
    SB="$(safe_tmp_dir docs-links-test)" || exit 2
    trap 'safe_rm_rf "$SB"' EXIT
    FAILS=0
    ok() { echo "ok   $1"; }
    bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }
    mkdir -p "$SB/docs" "$SB/crates/x"
    printf '# Other\n\n<a id="decisions"></a>\n\n<a name="legacy-anchor"></a>\n\n```\n<a id="fenced-only"></a>\n```\n\n## Some heading, with `code`\n\ntext 3,926 pairs\n' >"$SB/docs/other.md"
    echo 'fn kill_matrix() {}' >"$SB/crates/x/a.rs"

    # expect <name> <expected exit> <message pattern or ""> <markdown body>
    expect() {
        local name="$1" want="$2" pat="$3" body="$4" out rc
        printf '%s\n' "$body" >"$SB/docs/page.md"
        out="$(check_file "$SB/docs/page.md" "$SB" 2>&1)"; rc=$?
        if [ "$rc" -eq "$want" ] && { [ -z "$pat" ] || printf '%s' "$out" | grep -q -e "$pat"; }; then ok "$name"
        else bad "$name (exit $rc, wanted $want)"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
    }

    expect "good links, anchors, paths and claims pass" 0 "" '# Page

[a](other.md) [b](other.md#some-heading-with-code) [c](#page) [d](https://example.invalid/x) [e](../crates/x/a.rs#L1)
See `crates/x/a.rs` and `crates/x/*.rs`.
<!-- check: 3,926 | docs/other.md -->
<!-- check: kill_matrix | crates/x/a.rs -->'
    expect "a missing file is reported" 1 "missing.md" '# Page
[a](missing.md)'
    expect "a link to an explicit id anchor passes" 0 "" '# Page
[a](other.md#decisions)'
    expect "a link to an explicit name anchor passes" 0 "" '# Page
[a](other.md#legacy-anchor)'
    expect "an anchor inside a code fence is ignored" 1 "fenced-only" '# Page
[a](other.md#fenced-only)'
    expect "a bad anchor in another file is reported" 1 "no-such-heading" '# Page
[a](other.md#no-such-heading)'
    expect "a bad anchor in the same file is reported" 1 "#nope" '# Page
[a](#nope)'
    expect "a backtick path that does not exist is reported" 1 "crates/x/gone.rs" '# Page
See `crates/x/gone.rs`.'
    expect "a claim whose text is not in the file is reported" 1 "4,000" '# Page
<!-- check: 4,000 | docs/other.md -->'
    expect "a claim about a missing file is reported" 1 "docs/nope.md" '# Page
<!-- check: x | docs/nope.md -->'
    expect "a link inside a code fence is ignored" 0 "" '# Page
```
[a](missing.md) `crates/none.rs`
```'

    # A file that is not one of the two default documents goes through the normal run, and is
    # long enough that bash 3.2's heap corruption in the checker's per-line loops used to abort
    # the whole check before its summary (#759).
    long="$SB/docs/long.md"
    {
        printf '# Long\n\n[gone](gone-long.md)\n'
        for ((n = 1; n <= 200; n++)); do printf 'line %s\n' "$n"; done
    } >"$long"
    out="$(bash "$ROOT/scripts/test-docs-links.sh" "$long" 2>&1)"; rc=$?
    if [ "$rc" -eq 1 ] && printf '%s' "$out" | grep -q 'gone-long.md'; then
        ok "a non-default file is checked normally and its problem is reported"
    else
        bad "a non-default file is checked normally and its problem is reported (exit $rc)"
        printf '%s\n' "$out" | sed 's/^/     /' >&2
    fi

    if [ "$FAILS" -ne 0 ]; then echo "test-docs-links self-test: $FAILS failed" >&2; exit 1; fi
    echo "test-docs-links self-test: all passed"
    exit 0
fi

# --- normal run ----------------------------------------------------------------------------------
if [ "$#" -eq 0 ]; then set -- "$ROOT/docs/safety-evidence.md" "$ROOT/docs/trust.md"; fi
STATUS=0
for f in "$@"; do
    if [ ! -f "$f" ]; then echo "test-docs-links: no such file: $f" >&2; STATUS=1; continue; fi
    if check_file "$f" "$ROOT"; then echo "ok   ${f#"$ROOT"/}"; else STATUS=1; fi
done
[ "$STATUS" -eq 0 ] && echo "test-docs-links: all links, paths and claims hold" || echo "test-docs-links: problems found" >&2
exit "$STATUS"
