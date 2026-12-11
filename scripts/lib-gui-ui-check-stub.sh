#!/usr/bin/env bash
# macOS Bash 3.2+. Scratch UI check only (scripts/gui-ui-check.sh, docs/testing/gui-ui-check.md).
# Sealed into the SCRATCH app bundle as Contents/Resources/guirun-tadpole-stub.sh, where the bundle's
# Contents/Helpers/tadpole launcher (scripts/lib-gui-stub-launcher.c) runs it in place of the real `tadpole`.
# It never changes this Mac. It answers the Launchers screen with fixed JSON and hands every other call to the
# GUI-run setup stub sealed next to it (guirun-setup-stub.sh, a copy of scripts/lib-gui-stub-tadpole.sh), which
# answers Set Up and holds a real setup run while <root>/state/hold exists.
#
#   --json launchers list ...            two scratch launchers: one "Not set up", one "Working"
#   launchers setup|undo ID --dry-run    waits <root>/state/launchers-delay seconds (0 when absent, at most 60),
#                                        then a preview numbered by <root>/state/launcher-previews: "Preview 3"
#   launchers ... (anything else)        exit 2: a real launcher change is refused in the scratch check
#   anything else                        the setup stub (same refusals: only `tadpole --json setup`)
# Refuses (exit 3) unless HOME is the home of a marked UI-check scratch root (<root>/.uicheck-root, <root>/home).
set -u
export LC_ALL=C
PATH=/usr/bin:/bin:/usr/sbin:/sbin

home="${HOME:-}"
case "$home" in
/?*) ;;
*) echo "ui-check stub: HOME is not an absolute path; refusing" >&2; exit 3 ;;
esac
root="$(cd "$home/.." 2>/dev/null && pwd -P)" || { echo "ui-check stub: cannot resolve the scratch root" >&2; exit 3; }
if [ ! -f "$root/.uicheck-root" ] || [ ! -f "$root/.tadpole-scratch" ] || [ "$(cd "$home" && pwd -P)" != "$root/home" ]; then
    echo "ui-check stub: HOME is not a marked UI-check scratch home; refusing" >&2
    exit 3
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
state="$root/state"

is_launchers=0; dry=0; action=""; id=""
for a in "$@"; do
    case "$a" in
    launchers) is_launchers=1 ;;
    --dry-run) dry=1 ;;
    --*) ;;
    *)
        if [ "$is_launchers" = 1 ] && [ -z "$action" ]; then action="$a"
        elif [ "$is_launchers" = 1 ] && [ -z "$id" ]; then id="$a"; fi ;;
    esac
done
if [ "$is_launchers" != 1 ]; then
    exec /bin/bash "$here/guirun-setup-stub.sh" "$@"
fi
printf '%s launchers %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >>"$state/stub.log"

item() { # item <id> <name> <state> <state_text> <wired 0|1>
    local wired=null
    [ "$5" = 1 ] && wired='{"mechanism":"path_line","file":"~/.zprofile"}'
    printf '{"id":"%s","name":"%s","supported":true,"installed":true,"installed_as":"command","running":false,"state":"%s","state_text":"%s","relaunch_required":false,"wired":%s,"seen_within_7_days":true}' \
        "$1" "$2" "$3" "$4" "$wired"
}
name_of() {
    case "$1" in
    claude_cli) echo "Claude Code" ;;
    codex_cli) echo "Codex" ;;
    *) echo "" ;;
    esac
}

case "$action" in
list)
    printf '{"schema":1,"service_running":true,"shim_dir":"~/.tadpole/bin","launchers":[%s,%s],"found_not_supported":[]}\n' \
        "$(item claude_cli "Claude Code" not_set_up "Not set up" 0)" "$(item codex_cli "Codex" working "Working" 1)"
    exit 0 ;;
setup|undo)
    name="$(name_of "$id")"
    if [ -z "$name" ] || [ "$dry" != 1 ]; then
        echo "ui-check stub: only a preview (--dry-run) of the two scratch launchers is answered; nothing changes" >&2
        exit 2
    fi
    # Number this request when it starts, so a late answer for an earlier request shows its own number.
    n="$(cat "$state/launcher-previews" 2>/dev/null)"
    case "$n" in ""|*[!0-9]*) n=0 ;; esac
    n=$((n + 1))
    printf '%s\n' "$n" >"$state/launcher-previews"
    delay="$(cat "$state/launchers-delay" 2>/dev/null)"
    case "$delay" in ""|*[!0-9]*) delay=0 ;; esac
    [ "$delay" -le 60 ] || delay=60
    asked="$(date '+%H:%M:%S')"
    printf '%s launchers preview %s waits %s s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$n" "$delay" >>"$state/stub.log"
    # The self-tests (scripts/test-gui-ui-check.sh) read the logged wait instead of waiting.
    if [ "$delay" != 0 ] && [ "${GUIRUN_TEST_FAKES:-0}" != 1 ]; then sleep "$delay"; fi
    printf '%s launchers preview %s answered (%s %s, asked %s)\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$n" "$action" "$id" "$asked" >>"$state/stub.log"
    printf '{"schema":1,"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":1,"id":"shim","status":"would_do","detail":"Preview %s: asked at %s (scratch UI check, nothing on this Mac changes)."}],"notes":["Scratch UI check: this is Preview %s."],"line":null,"tail":"Preview %s. Nothing was changed.","reason":null,"fix":null,"names":["%s"],"needs_terminal":false}\n' \
        "$n" "$asked" "$n" "$n" "$name"
    exit 0 ;;
*)
    echo "ui-check stub: launchers $action is not answered in the scratch UI check" >&2
    exit 2 ;;
esac
