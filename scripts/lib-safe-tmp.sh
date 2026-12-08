#!/usr/bin/env bash
# Scratch directories that scripts may delete or reset (#207). Source this file; do not run it.
#
#   . "$(dirname "${BASH_SOURCE[0]}")/lib-safe-tmp.sh"
#   D="$(safe_tmp_dir ci-tiers-test)" || exit 2     # exit 2 means "refused, nothing touched"
#   trap 'safe_rm_rf "$D"' EXIT
#
# Why: `git -C "" reset --hard` and `rm -rf "$EMPTY/x"` act on the current directory and on the
# filesystem root. A scratch directory from an unchecked `mktemp -d` is empty when mktemp fails
# (full or read-only TMPDIR), and a script that then runs `git init`, `git commit` and `git reset
# --hard` in it destroys whatever repository it was started in.
#
# safe_tmp_dir <prefix> [<root>]
#     Makes <root>/<prefix>.XXXXXX (root defaults to $TMPDIR, then /tmp) and prints its real path.
#     Refuses (returns 1, message on stderr) unless: the root is an absolute existing directory
#     that is NOT inside a Git work tree or Git directory; mktemp succeeded and printed something;
#     the result is absolute, exists, is a directory strictly inside the root, and is empty; and
#     the result is not inside a Git work tree either. Then writes the marker file
#     .treepool-scratch, which says "this script made this directory".
# safe_stage_dir <prefix> <root>
#     The same checks, except that the root may be inside a Git work tree (a staging directory
#     next to the output of a build). Still marked.
# safe_rm_rf <dir>
#     Removes <dir> only if it is absolute, deeper than one component, an existing directory that
#     carries the marker, and is not the current directory's repository root. Returns 1 otherwise.
#
# The Git calls ignore GIT_DIR, GIT_WORK_TREE and GIT_INDEX_FILE: a script that exports one of them
# must not make every directory look like a work tree (or like none).

SAFE_TMP_MARKER=".treepool-scratch"

_safe_tmp_err() { echo "safe-tmp: $*" >&2; }

# True if <dir> is inside a Git work tree, a Git directory or a bare repository.
_safe_tmp_in_git() {
    env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git -C "$1" rev-parse --git-dir >/dev/null 2>&1
}

_safe_tmp_make() { # _safe_tmp_make <allow-git: 0|1> <prefix> <root>
    local allow_git="$1" prefix="$2" root="$3" realroot d real
    case "$prefix" in
    "" | */* | . | ..) _safe_tmp_err "unusable prefix '$prefix'"; return 1 ;;
    esac
    case "$root" in
    /?*) ;;
    *) _safe_tmp_err "the temp root '$root' is not an absolute path"; return 1 ;;
    esac
    [ -d "$root" ] || { _safe_tmp_err "the temp root '$root' is not a directory"; return 1; }
    realroot="$(cd "$root" 2>/dev/null && pwd -P)" || { _safe_tmp_err "cannot enter the temp root '$root'"; return 1; }
    [ -n "$realroot" ] && [ "$realroot" != / ] || { _safe_tmp_err "refusing '/' as a temp root"; return 1; }
    if [ "$allow_git" != 1 ] && _safe_tmp_in_git "$realroot"; then
        _safe_tmp_err "the temp root '$realroot' is inside a Git work tree; set TMPDIR elsewhere"
        return 1
    fi

    d="$(mktemp -d "$realroot/$prefix.XXXXXX")" || { _safe_tmp_err "mktemp failed under '$realroot'"; return 1; }
    [ -n "$d" ] || { _safe_tmp_err "mktemp printed no path"; return 1; }
    case "$d" in
    /?*) ;;
    *) _safe_tmp_err "mktemp printed '$d', not an absolute path"; return 1 ;;
    esac
    [ -d "$d" ] || { _safe_tmp_err "mktemp printed '$d', which is not a directory"; return 1; }
    real="$(cd "$d" 2>/dev/null && pwd -P)" || { _safe_tmp_err "cannot enter '$d'"; return 1; }
    case "$real" in
    "$realroot"/?*) ;;
    *) _safe_tmp_err "mktemp printed '$d', which is not under '$realroot'"; return 1 ;;
    esac
    # Only a directory this call created can be empty: an existing one (a repository root, a
    # directory with files in it) is refused here, before a marker is written into it.
    if [ -n "$(ls -A "$real" 2>/dev/null)" ]; then
        _safe_tmp_err "'$real' is not empty; it was not made by this call"
        return 1
    fi
    if [ "$allow_git" != 1 ] && _safe_tmp_in_git "$real"; then
        _safe_tmp_err "'$real' is inside a Git work tree"
        return 1
    fi
    printf 'made by %s, pid %s\n' "${0##*/}" "$$" >"$real/$SAFE_TMP_MARKER" || {
        _safe_tmp_err "cannot write the marker into '$real'"
        return 1
    }
    printf '%s\n' "$real"
}

safe_tmp_dir() { # safe_tmp_dir <prefix> [<root>]
    _safe_tmp_make 0 "${1:-}" "${2:-${TMPDIR:-/tmp}}"
}

safe_stage_dir() { # safe_stage_dir <prefix> <root>
    _safe_tmp_make 1 "${1:-}" "${2:-}"
}

safe_rm_rf() { # safe_rm_rf <dir>
    local d="${1:-}" real top
    case "$d" in
    "" | / | //*) _safe_tmp_err "refusing to remove '$d'"; return 1 ;;
    /?*) ;;
    *) _safe_tmp_err "refusing to remove '$d': not an absolute path"; return 1 ;;
    esac
    [ -d "$d" ] || { _safe_tmp_err "refusing to remove '$d': not a directory"; return 1; }
    [ -f "$d/$SAFE_TMP_MARKER" ] || {
        _safe_tmp_err "refusing to remove '$d': no $SAFE_TMP_MARKER, so a script did not make it"
        return 1
    }
    real="$(cd "$d" 2>/dev/null && pwd -P)" || return 1
    case "$real" in
    /?*/?*) ;;
    *) _safe_tmp_err "refusing to remove '$real': too shallow"; return 1 ;;
    esac
    # Never the repository the script was started in, even if something wrote a marker there.
    top="$(env -u GIT_DIR -u GIT_WORK_TREE -u GIT_INDEX_FILE git rev-parse --show-toplevel 2>/dev/null || true)"
    if [ -n "$top" ] && [ "$(cd "$top" 2>/dev/null && pwd -P)" = "$real" ]; then
        _safe_tmp_err "refusing to remove '$real': it is the current repository"
        return 1
    fi
    rm -rf -- "$real"
}
