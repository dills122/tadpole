#!/usr/bin/env bash
# Decide which CI gates a change needs, for the CI `changes` job.
#
#   scripts/ci-changes.sh <base-rev> <head-rev> <event>
#
# Prints exactly three lines on stdout, so the caller can append them to
# $GITHUB_OUTPUT:
#
#   code=true|false    anything other than a docs-only change (the fmt gate)
#   rust=true|false    the rust job (clippy and cargo test, macOS)
#   swift=true|false   the swift job (swift build and swift test, macOS)
#
# A docs-only change prints all three false. See docs/ci.md, "Which gates a
# change needs", for the rules and the reason for each dependency.
#
# Fail closed. Everything below that is in doubt prints all three true:
#   - <event> is neither `pull_request` nor `push` (a missing or unknown event
#     is a doubt),
#   - a missing argument, a failed diff or search, or no changed path at all,
#   - a changed path the rules below do not recognise.
# Always exits 0 so the answer can be used as a job output.
#
# Events. A pull request gets the per-job gating below. A push to main keeps the
# docs-only classification (docs-only: all false, as before), but any code
# change runs BOTH macOS jobs: the full post-merge check, with no per-job
# gating on main (owner, 2026-12-07, Gate 1 answer 7).
#
# Per path (first match wins), after the docs rules:
#   Markdown (*.md), docs/brand/*, docs/images/*   no gate, unless code reads the file
#   crates/core/*, crates/daemon/*                 rust and swift (the Swift tests build
#                                                  the daemon, and the daemon depends on core)
#   crates/{cli,conformance,demo,git-shim}/*       rust
#   app/*                                          swift
#   api/*                                          rust and swift (both read golden and schema)
#   Cargo.toml, Cargo.lock, rust-toolchain.toml    rust and swift (the daemon is built from them)
#   scripts/check.sh                               rust and swift (it runs both)
#   .github/*                                      rust and swift
#   scripts/*                                      rust
#   anything else, including every other docs/ file, and vfs/      rust and swift
#
# A docs or Markdown file that code reads is judged by who reads it: the source
# at <head-rev> is searched for a string literal that is a bare path to a docs/
# file, a relative path to a Markdown file, or the docs/ directory itself. The
# reader's location sets the gates: crates/core and crates/daemon give rust and
# swift, another crates/ directory rust, app/ swift, anywhere else both. This
# script and its test are left out of the search: they describe those literals
# and would otherwise match themselves. A deleted or renamed file is judged by
# its old path too (git diff --no-renames lists both).
set -u

ALL=$'code=true\nrust=true\nswift=true'
NONE=$'code=false\nrust=false\nswift=false'

# Gates collected while the paths are walked. A path that needs a gate sets it.
need_code=0
need_rust=0
need_swift=0

mark_rust() { need_code=1 need_rust=1; }
mark_swift() { need_code=1 need_swift=1; }
mark_both() { need_code=1 need_rust=1 need_swift=1; }

# Gates for a changed path that is not docs-only (or is read by code).
mark_path() {
    case "$1" in
    crates/core/* | crates/daemon/*) mark_both ;;
    crates/cli/* | crates/conformance/* | crates/demo/* | crates/git-shim/*) mark_rust ;;
    app/*) mark_swift ;;
    api/*) mark_both ;;
    Cargo.toml | Cargo.lock | rust-toolchain.toml) mark_both ;;
    scripts/check.sh) mark_both ;;
    .github/*) mark_both ;;
    scripts/*) mark_rust ;;
    *) mark_both ;;
    esac
}

# Gates for a file that code reads, by where the reader lives.
mark_reader() {
    case "$1" in
    crates/core/* | crates/daemon/*) mark_both ;;
    crates/*) mark_rust ;;
    app/*) mark_swift ;;
    *) mark_both ;;
    esac
}

# Prints the answer. Returns non-zero on an internal error (the caller then
# prints ALL).
classify() {
    local base="$1" head="$2" event="$3" files refs rc path ref rel file line found
    # classify runs in a command substitution, so this reaches only its pipelines.
    set -o pipefail

    case "$event" in
    pull_request | push) ;;
    *)
        echo "$ALL"
        return 0
        ;;
    esac
    if [ -z "$base" ] || [ -z "$head" ]; then
        echo "$ALL"
        return 0
    fi

    # --no-renames lists both the old and the new path of a rename, so moving a
    # file out of docs/ counts as code.
    files="$(git diff --name-only --no-renames "$base" "$head" 2>/dev/null)" || return 1
    if [ -z "$files" ]; then
        echo "$ALL"
        return 0
    fi

    # Files that code refers to by path, as `<reader>TAB<literal>`. git grep exits
    # 1 for "no match" (fine) and 2 or more for a real error (doubt).
    rc=0
    refs="$(git grep -z -oE '"((\.\./)*docs(/[^" ]*)?|(\.\./)+[^" ]+\.md)"' "$head" \
        -- ':!docs' ':!*.md' ':!scripts/ci-changes.sh' ':!scripts/test-ci-changes.sh' \
        2>/dev/null | tr '\0' '\t')" || rc=$?
    if [ "$rc" -gt 1 ]; then
        return 1
    fi

    while IFS= read -r path; do
        [ -n "$path" ] || continue

        # Who reads this path? Union over every reader.
        found=0
        while IFS=$'\t' read -r file line; do
            [ -n "$file" ] || continue
            file="${file#"$head":}"
            ref="${line#\"}"
            ref="${ref%\"}"
            rel="$ref"
            while [ "${rel#../}" != "$rel" ]; do rel="${rel#../}"; done
            if [ "$path" = "$rel" ]; then
                found=1
                mark_reader "$file"
                continue
            fi
            # The docs/ directory itself is named: everything under it is read.
            case "$rel" in
            docs | docs/)
                case "$path" in docs/*) found=1; mark_reader "$file" ;; esac
                ;;
            esac
            # A relative Markdown include cannot be anchored to the repo root
            # here, so match it by trailing path.
            case "$line" in
            *'"../'*) case "$path" in */"$rel") found=1; mark_reader "$file" ;; esac ;;
            esac
        done <<<"$refs"
        [ "$found" = 1 ] && continue

        case "$path" in
        *.md | docs/brand/* | docs/images/*) ;;
        *) mark_path "$path" ;;
        esac
    done <<<"$files"

    if [ "$need_code" = 0 ]; then
        echo "$NONE"
        return 0
    fi
    # A push to main runs the full check for any code change: no per-job gating.
    # Code with no gate cannot happen by construction; if it does, run everything.
    if [ "$event" = push ] || { [ "$need_rust" = 0 ] && [ "$need_swift" = 0 ]; }; then
        echo "$ALL"
        return 0
    fi
    echo "code=true"
    if [ "$need_rust" = 1 ]; then echo "rust=true"; else echo "rust=false"; fi
    if [ "$need_swift" = 1 ]; then echo "swift=true"; else echo "swift=false"; fi
}

out="$(classify "${1:-}" "${2:-}" "${3:-}")" || out="$ALL"
case "$out" in
"$ALL" | "$NONE") ;;
code=true$'\n'rust=true$'\n'swift=false | code=true$'\n'rust=false$'\n'swift=true) ;;
*) out="$ALL" ;;
esac
echo "$out"
exit 0
