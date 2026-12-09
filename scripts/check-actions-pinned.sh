#!/usr/bin/env bash
# Fails if any `uses:` line in the workflow files is not pinned to a full commit (#395).
#
#   scripts/check-actions-pinned.sh [workflow-dir]     (default: .github/workflows)
#
# A pinned action is `owner/repo[/path]@<40 lower-case hex characters>`, optionally with a
# `# version` comment. A tag (`@v4`), a branch, a short or long SHA, or no `@` at all is a
# finding. A local action (`./...`) is allowed. A `docker://` image must be pinned by digest
# (`@sha256:<64 hex>`). Every finding is printed as `file:line: message`. Exit 0 = all pinned,
# 1 = at least one finding, 2 = no workflow files to check. Reads only; no network.
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DIR="${1:-$ROOT/.github/workflows}"
[ -d "$DIR" ] || { echo "check-actions-pinned: no such folder: $DIR" >&2; exit 2; }

FILES=()
for f in "$DIR"/*.yml "$DIR"/*.yaml; do [ -f "$f" ] && FILES+=("$f"); done
[ "${#FILES[@]}" -gt 0 ] || { echo "check-actions-pinned: no workflow files in $DIR" >&2; exit 2; }

BAD=0
TOTAL=0
for f in "${FILES[@]}"; do
    name="${f#"$ROOT"/}"
    [ "$name" = "$f" ] && name="$(basename "$f")"
    lineno=0
    while IFS= read -r line || [ -n "$line" ]; do
        lineno=$((lineno + 1))
        # a `uses:` key, as a list item or a plain key; a comment line is not one
        if [[ $line =~ ^[[:space:]]*(-[[:space:]]+)?uses:[[:space:]]*(.*)$ ]]; then
            ref="${BASH_REMATCH[2]}"
            ref="${ref%%#*}"                       # drop a trailing comment
            ref="${ref%"${ref##*[![:space:]]}"}"   # trim trailing blanks
            ref="${ref#\"}"; ref="${ref%\"}"; ref="${ref#\'}"; ref="${ref%\'}"
            TOTAL=$((TOTAL + 1))
            case "$ref" in
                ./*) continue ;;
                docker://*@sha256:*)
                    [[ ${ref##*@sha256:} =~ ^[0-9a-f]{64}$ ]] && continue
                    echo "$name:$lineno: docker image is not pinned by a full digest: $ref"; BAD=$((BAD + 1)); continue ;;
                docker://*)
                    echo "$name:$lineno: docker image is not pinned by digest (@sha256:...): $ref"; BAD=$((BAD + 1)); continue ;;
            esac
            case "$ref" in
                *@*) ;;
                *) echo "$name:$lineno: no @ in '$ref', so it is not pinned to a commit"; BAD=$((BAD + 1)); continue ;;
            esac
            if [[ ${ref##*@} =~ ^[0-9a-f]{40}$ ]]; then continue; fi
            echo "$name:$lineno: '$ref' is not pinned to a full 40-character commit SHA (@${ref##*@})"
            BAD=$((BAD + 1))
        fi
    done <"$f"
done

if [ "$BAD" -eq 0 ]; then echo "check-actions-pinned: all $TOTAL action reference(s) are pinned"; exit 0; fi
echo "check-actions-pinned: $BAD of $TOTAL action reference(s) are not pinned" >&2
exit 1
