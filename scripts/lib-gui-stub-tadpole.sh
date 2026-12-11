#!/usr/bin/env bash
# macOS Bash 3.2+. Scratch GUI run only (scripts/gui-update-run.sh, docs/testing/gui-update-run.md).
# Sealed into the SCRATCH app bundle as Contents/Resources/guirun-tadpole-stub.sh and started by the
# Contents/Helpers/tadpole launcher in place of the real `tadpole`. It never changes this Mac: it answers the
# app's setup questions with fixed JSON, and a real `setup --yes` run waits while the scratch hold file exists,
# so the app's WorkGuard reports busy (setup screen "working") for as long as the runbook wants.
#
# The app starts it with HOME = the scratch home (CFFIXED_USER_HOME). It refuses (exit 3) unless that home
# sits inside a marked scratch root (<root>/.guirun-root and <root>/home), so it can never write a real home.
#   --json setup --dry-run ...     fixed dry-run report; upgrade-prep would_do when install.json differs
#   --json setup ... --yes         waits while <root>/state/hold exists (at most 30 min), then writes
#                                  <home>/.tadpole/install.json with this bundle's version, prints a done report
#   anything else                  exit 2 with a one-line message on stderr (Launchers etc. show "unavailable")
# Exit: 0 answered, 2 unsupported arguments, 3 refused (not a scratch home), 4 bundle version unreadable.
set -u
export LC_ALL=C
PATH=/usr/bin:/bin:/usr/sbin:/sbin

home="${HOME:-}"
case "$home" in
/?*) ;;
*) echo "guirun stub: HOME is not an absolute path; refusing" >&2; exit 3 ;;
esac
root="$(cd "$home/.." 2>/dev/null && pwd -P)" || { echo "guirun stub: cannot resolve the scratch root" >&2; exit 3; }
if [ ! -f "$root/.guirun-root" ] || [ ! -f "$root/.tadpole-scratch" ] || [ "$(cd "$home" && pwd -P)" != "$root/home" ]; then
    echo "guirun stub: HOME is not a marked scratch home; refusing" >&2
    exit 3
fi
state="$root/state"
log="$state/stub.log"
note() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >>"$log"; }

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
version="$(plutil -extract CFBundleShortVersionString raw -o - "$here/../Info.plist" 2>/dev/null)" || version=""
[ -n "$version" ] || { echo "guirun stub: cannot read this bundle's version" >&2; exit 4; }
record="$home/.tadpole/install.json"
installed="$(plutil -extract version raw -o - "$record" 2>/dev/null)" || installed=""

json=0; setup=0; dry=0; yes=0
for a in "$@"; do
    case "$a" in
    --json) json=1 ;;
    setup) setup=1 ;;
    --dry-run) dry=1 ;;
    --yes) yes=1 ;;
    esac
done
note "called: $*"
if [ "$json" != 1 ] || [ "$setup" != 1 ]; then
    echo "guirun stub: only 'tadpole --json setup' is answered in the scratch GUI run" >&2
    exit 2
fi

step() { # step <n> <id> <status> <detail>
    printf '{"n":%s,"id":"%s","status":"%s","detail":"%s","fix":null}' "$1" "$2" "$3" "$4"
}

if [ "$dry" = 1 ]; then
    if [ "$installed" = "$version" ]; then up=already_done; else up=would_do; fi
    printf '{"dry_run":true,"outcome":"would_change","changed":false,"steps":[%s,%s,%s]}\n' \
        "$(step 1 preflight ok 'Scratch GUI run: nothing on this Mac is changed.')" \
        "$(step 2 upgrade-prep "$up" 'Scratch GUI run: no programs are replaced.')" \
        "$(step 3 binaries would_do 'Scratch GUI run: nothing is copied.')"
    exit 0
fi
if [ "$yes" != 1 ]; then
    echo "guirun stub: a real run needs --yes" >&2
    exit 2
fi

waited=0
if [ -e "$state/hold" ]; then
    printf '%s\n' "$$" >"$state/setup-running"
    note "hold-start"
    while [ -e "$state/hold" ] && [ "$waited" -lt 1800 ]; do
        sleep 1
        waited=$((waited + 1))
    done
    rm -f "$state/setup-running"
    note "hold-end after ${waited}s"
fi
mkdir -p "$home/.tadpole"
printf '{"version":"%s"}\n' "$version" >"$record.tmp" && mv "$record.tmp" "$record"
note "run-done version=$version"
printf '{"dry_run":false,"outcome":"done","changed":true,"steps":[%s,%s,%s],"what_now":["Scratch GUI run: nothing on this Mac was changed."]}\n' \
    "$(step 1 preflight ok 'Scratch GUI run.')" \
    "$(step 2 upgrade-prep "done" 'Scratch GUI run: no programs were replaced.')" \
    "$(step 3 binaries "done" 'Scratch GUI run: nothing was copied.')"
exit 0
