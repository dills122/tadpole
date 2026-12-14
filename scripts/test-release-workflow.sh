#!/usr/bin/env bash
# Structural test for the release workflows (.github/workflows/release.yml and appcast.yml). It reads the YAML as text
# (no network, no GitHub, no secret) and checks the rules that keep signing and publishing safe, then proves each rule
# can fail: a mutated copy of the workflow (a rule broken on purpose) must be refused.
#
#   scripts/test-release-workflow.sh
#
# What it can and cannot show: it shows the text of the workflows keeps the rules. It does not run the workflow; only a
# real run shows that the jobs work (docs/release.md, "What is and is not verified").
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
# shellcheck source=lib-safe-tmp.sh
. "$ROOT/scripts/lib-safe-tmp.sh"
SB="$(safe_tmp_dir release-workflow-test)" || exit 2
trap 'safe_rm_rf "$SB"' EXIT
FAILS=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; FAILS=$((FAILS + 1)); }

# job_block FILE JOB: the lines of one job (two-space-indented key under `jobs:`), up to the next job.
job_block() {
    awk -v j="$2" '
        /^jobs:/ { injobs = 1; next }
        injobs && /^  [A-Za-z0-9_-]+:[[:space:]]*$/ { cur = $1; sub(":", "", cur) }
        injobs && cur == j { print }
    ' "$1"
}
# job_names FILE: every job key.
job_names() { awk '/^jobs:/ { injobs = 1; next } injobs && /^  [A-Za-z0-9_-]+:[[:space:]]*$/ { n = $1; sub(":", "", n); print n }' "$1"; }
# code_lines: a block without comment-only lines (a comment may say anything).
code_lines() { grep -v -E '^[[:space:]]*#'; }

# rules DIR: prints one "FAILED: <rule>" line per broken rule, nothing when all hold.
rules() {
    local d="$1" r="$1/release.yml" a="$1/appcast.yml" j
    fail() { echo "FAILED: $1"; }

    # --- release.yml ------------------------------------------------------------------------------
    grep -q -E '^  (pull_request|pull_request_target):' "$r" && fail "release.yml must not run on a pull request"
    grep -q -E '^  push:' "$r" || fail "release.yml must run on a pushed tag"
    grep -q -E '^  workflow_dispatch:' "$r" || fail "release.yml must keep the manual (unsigned) run"

    # The six Apple secrets and the update key are read only by the sign job. (Each name may appear anywhere in it.)
    for j in $(job_names "$r"); do
        [ "$j" = sign ] && continue
        job_block "$r" "$j" | code_lines | grep -q -E 'secrets\.(APPLE_|SPARKLE_)' && fail "job $j reads a signing secret; only sign may"
    done
    job_block "$r" sign | grep -q -E '^    environment: release[[:space:]]*$' || fail "sign must run in the protected environment release"
    for j in $(job_names "$r"); do
        [ "$j" = sign ] && continue
        job_block "$r" "$j" | code_lines | grep -q -E '^    environment:' && fail "job $j names an environment; only sign may (it holds the approval gate)"
    done

    # Write permission: contents: write only in publish; id-token and attestations only in attest.
    for j in $(job_names "$r"); do
        [ "$j" = publish ] || { job_block "$r" "$j" | code_lines | grep -q -E 'contents:[[:space:]]*write' && fail "job $j has contents: write; only publish may"; }
        [ "$j" = attest ] || { job_block "$r" "$j" | code_lines | grep -q -E '(id-token|attestations|artifact-metadata):[[:space:]]*write' && fail "job $j can write attestations; only attest may"; }
    done
    grep -q -E '^permissions:' "$r" && sed -n '/^permissions:/,/^$/p' "$r" | grep -q 'write' && fail "the workflow-level permissions must stay read-only"

    # The handoff to the signing job must carry Sparkle.framework (make-app-bundle.sh refuses --bin without it).
    job_block "$r" build | grep -q 'Sparkle.framework' || fail "build must hand Sparkle.framework to the signing job"
    # A real update key is checked early, before a build is spent.
    job_block "$r" verify | grep -q 'sparkle_key_is_real' || fail "verify must refuse a release while the update key is the placeholder"

    # The update key (pending owner confirmation): mapped once, to one step; every other mention is a presence test, a
    # message that names it, or the key going to a tool on standard input. Never echoed, never an argument.
    [ "$(grep -c 'secrets\.SPARKLE_ED25519_PRIVATE_KEY' "$r")" -le 1 ] || fail "the update key may be mapped into one step only"
    code_lines <"$r" | grep 'SPARKLE_ED25519_PRIVATE_KEY' \
        | grep -v -E 'secrets\.SPARKLE_ED25519_PRIVATE_KEY|-z "\$\{SPARKLE_ED25519_PRIVATE_KEY:-\}"|printf .%s. "\$SPARKLE_ED25519_PRIVATE_KEY" \| tr|::warning::|^ *- name: ' \
        | grep -q . && fail "the update key is used in a way other than a presence check or standard input"

    # No command tracing anywhere (it would print secrets into the log).
    grep -q -E '(set -[a-zA-Z]*x|xtrace)' "$r" && fail "no step may turn on command tracing"

    # --- attest ----------------------------------------------------------------------------------------
    local at
    at="$(job_block "$r" attest)"
    if [ -z "$at" ]; then
        fail "release.yml needs an attest job"
    else
        printf '%s\n' "$at" | grep -q -E "^    needs:.*sign" || fail "attest must wait for sign"
        printf '%s\n' "$at" | grep -q "release == 'true'" || fail "attest must run on a release (tag) run only"
        printf '%s\n' "$at" | grep -q -E 'id-token:[[:space:]]*write' || fail "attest needs id-token: write"
        printf '%s\n' "$at" | grep -q -E 'attestations:[[:space:]]*write' || fail "attest needs attestations: write"
        printf '%s\n' "$at" | grep -q -E 'contents:[[:space:]]*read' || fail "attest needs contents: read"
        printf '%s\n' "$at" | grep -q 'actions/attest@[0-9a-f]\{40\} # v' || fail "attest must use actions/attest pinned by commit SHA with a version comment"
        printf '%s\n' "$at" | grep -q 'signed-release' || fail "attest must attest the files the signing job kept (signed-release)"
        printf '%s\n' "$at" | grep -q 'Tadpole-\*.dmg' || fail "attest must cover the disk image"
        printf '%s\n' "$at" | grep -q 'SHA256SUMS' || fail "attest must cover SHA256SUMS"
        printf '%s\n' "$at" | grep -q 'sbom' || fail "attest must cover the bill of materials"
        printf '%s\n' "$at" | grep -q -E 'github\.event\.repository\.fork|fork' || fail "attest must not run on a fork"
    fi
    job_block "$r" publish | grep -q -E '^    needs:.*attest' || fail "publish must wait for attest"
    job_block "$r" publish | grep -q 'appcast-ci.sh check' || fail "publish must check the update signature against the committed public key before the draft exists"
    # actions/checkout empties the workspace: in any job that checks out AND downloads, the checkout comes first.
    for j in $(job_names "$r"); do
        job_block "$r" "$j" | awk '/uses: actions\/checkout@/ {c = NR} /uses: actions\/download-artifact@/ {if (!d) d = NR} END {exit (c && d && c > d) ? 1 : 0}' || fail "job $j downloads an artifact before it checks out (checkout would delete the download)"
    done
    job_block "$r" sign | grep -q 'plutil -extract SUPublicEDKey' || fail "sign must check the app's public key is the committed one before it signs for updates"
    job_block "$r" publish | awk '/appcast-ci.sh check/{c=NR} /gh release create/{g=NR} END{exit !(c && g && c<g)}' || fail "the update-signature check must come before gh release create"
    grep -q 'gh attestation verify' "$r" || fail "the release notes must say how to check the attestation (gh attestation verify)"
    # A rehearsal tag (v...-rc<N>) makes a draft that is never published. The draft path may only CHECK the feed; only
    # appcast.yml (after a person publishes) may commit it, and only through the script that refuses a rehearsal tag.
    code_lines <"$r" | grep -q 'appcast-ci.sh commit' && fail "release.yml must never commit the appcast (only appcast.yml, after the owner publishes, does; a rehearsal tag has a draft and no feed)"

    # --- appcast.yml (after the owner publishes) ---------------------------------------------------------
    if [ ! -f "$a" ]; then
        fail "appcast.yml is missing"
    else
        grep -q -E '^  release:' "$a" || fail "appcast.yml must run on a release event"
        sed -n '/^on:/,/^[a-z]/p' "$a" | grep -q -E 'types:.*published' || fail "appcast.yml must run when a release is published"
        grep -q -E '^  (push|pull_request|pull_request_target|workflow_dispatch|schedule):' "$a" && fail "appcast.yml must run on the published event only"
        [ "$(job_names "$a" | wc -l | tr -d ' ')" = 1 ] || fail "appcast.yml must have exactly one job"
        job_block "$a" appcast | grep -q -E '^    runs-on: ubuntu' || fail "the appcast job must run on an ubuntu runner (no signing key is needed there)"
        job_block "$a" appcast | grep -q -E 'contents:[[:space:]]*write' || fail "the appcast job needs contents: write (it commits to site)"
        grep -q -E 'id-token:[[:space:]]*write|attestations:[[:space:]]*write' "$a" && fail "the appcast job must not write attestations"
        code_lines <"$a" | grep -q -E 'secrets\.' && fail "the appcast job must not read any secret but the job token"
        code_lines <"$a" | grep -q -E 'git push|--force|-f[[:space:]]' && fail "the appcast job must not push with git, and never force"
        code_lines <"$a" | grep -q -E 'refs/heads/main|branch=main|branch:[[:space:]]*main|ref: main' && fail "the appcast job must never touch main"
        code_lines <"$a" | grep -q 'scripts/appcast-ci.sh commit' || fail "the appcast job must write the feed through scripts/appcast-ci.sh commit (the script that refuses a rehearsal -rc tag)"
        code_lines <"$a" | grep -q 'gh attestation verify' || fail "the appcast job must re-check the attestation of the published image"
        code_lines <"$a" | grep -q 'SHA256SUMS' || fail "the appcast job must re-check the published image against SHA256SUMS"
        grep -q -E "github\.event\.release\.draft|fork" "$a" || fail "the appcast job must refuse a fork"
    fi
}

# --- the real files must pass --------------------------------------------------------------------------
out="$(rules "$ROOT/.github/workflows")"
if [ -z "$out" ]; then ok "the real release workflows keep every rule"; else bad "the real release workflows break a rule"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi

# --- mutation: break one rule at a time in a copy; the rule check must say so ------------------------------
mutate() { # mutate <name> <file> <sed expression> <expected text in the output>
    local name="$1" file="$2" expr="$3" want="$4" d="$SB/m"
    rm -rf "$d"; mkdir -p "$d"; cp "$ROOT"/.github/workflows/release.yml "$ROOT"/.github/workflows/appcast.yml "$d/" 2>/dev/null
    sed -i.bak -E "$expr" "$d/$file"
    if cmp -s "$d/$file" "$d/$file.bak"; then bad "mutation '$name' changed nothing (the test is stale)"; return; fi
    out="$(rules "$d")"
    if printf '%s\n' "$out" | grep -q -F "$want"; then ok "mutation refused: $name"; else bad "mutation NOT refused: $name"; printf '%s\n' "$out" | sed 's/^/     /' >&2; fi
}
mutate "attest gains contents: write" release.yml '/^  attest:/,/^  publish:/ s/(      contents: )read/\1write/' "job attest has contents: write"
mutate "build job loses Sparkle.framework" release.yml 's/Sparkle\.framework/Spark.framework/g' "build must hand Sparkle.framework"
mutate "publish stops waiting for attest" release.yml '/^  publish:/,$ s/needs: \[verify, sign, attest\]/needs: [verify, sign]/' "publish must wait for attest"
mutate "publish skips the update-signature check" release.yml 's/appcast-ci\.sh check/true #/' "check the update signature against the committed public key"
mutate "sign skips the app public key check" release.yml 's/plutil -extract SUPublicEDKey/plutil -extract CFBundleName/' "sign must check the app's public key"
mutate "publish checks out again after the download" release.yml '/^  publish:/,$ s#^          path: release-files$#          path: release-files\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 \# v7.0.1#' "downloads an artifact before it checks out"
mutate "attest pinned by a tag" release.yml 's#actions/attest@[0-9a-f]{40} \# v#actions/attest@v4 \# v#' "pinned by commit SHA"
mutate "attest loses id-token" release.yml 's/id-token: write/id-token: read/' "attest needs id-token: write"
mutate "build job reads the update key" release.yml '/^  build:/,/^  sign:/ s/(    permissions:)/    env:\n      K: ${{ secrets.SPARKLE_ED25519_PRIVATE_KEY }}\n\1/' "job build reads a signing secret"
mutate "the update key is echoed" release.yml 's/^(          with_key\(\) \{)/          echo "$SPARKLE_ED25519_PRIVATE_KEY"\n\1/' "update key is used in a way other than"
mutate "the update key is mapped into a second step" release.yml 's/^(      - name: Keep the signed appcast until)/      - run: echo ${{ secrets.SPARKLE_ED25519_PRIVATE_KEY }}\n\1/' "update key may be mapped into one step only"
mutate "xtrace on" release.yml 's/^(          set -eu)$/\1x/' "command tracing"
mutate "appcast pushes with git" appcast.yml 's#scripts/appcast-ci.sh fetch#git push origin site; scripts/appcast-ci.sh fetch#' "must not push with git"
mutate "appcast runs on push" appcast.yml 's/^on:/on:\n  push:/' "published event only"
mutate "appcast job loses the SHA256SUMS check" appcast.yml 's/SHA256SUMS/SUMS/g' "re-check the published image against SHA256SUMS"
mutate "appcast job stops using the script that refuses a rehearsal tag" appcast.yml 's#scripts/appcast-ci\.sh commit#scripts/publish-appcast.sh#' "must write the feed through scripts/appcast-ci.sh commit"
mutate "the draft path commits the feed" release.yml 's#scripts/appcast-ci\.sh check --dir check --tag "\$TAG"#scripts/appcast-ci.sh check --dir check --tag "$TAG"; scripts/appcast-ci.sh commit --dir check --tag "$TAG" --repo "$GITHUB_REPOSITORY"#' "release.yml must never commit the appcast"
mutate "appcast job gets id-token" appcast.yml 's/(    permissions:)/\1\n      id-token: write/' "must not write attestations"

# Execute the actual feed-discovery step, with only GitHub and backoff replaced.
# Catches green-on-error, no retry, stale partial downloads and selecting another tag's run.
command -v ruby >/dev/null 2>&1 || { echo "ruby is required for the workflow-step test" >&2; exit 1; }
STEP="$SB/feed-step.sh"
ruby -ryaml -e 'w = YAML.load_file(ARGV[0]); s = w.fetch("jobs").fetch("appcast").fetch("steps").find { |x| x["id"] == "feed" }; File.write(ARGV[1], s.fetch("run"))' \
    "$ROOT/.github/workflows/appcast.yml" "$STEP" || exit 1
FAKE="$SB/fakebin"; mkdir -p "$FAKE" "$SB/home"
cat >"$FAKE/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$CASE/gh.log"
if [ "$1" = api ]; then
    case "$2" in
        *release.yml/runs\?*)
            op=lookup
            response='{"workflow_runs":[{"id":41,"head_branch":"v0.1.0-alpha.9","conclusion":"success","created_at":"2026-12-10T00:00:00Z"},{"id":42,"head_branch":"v0.1.0-alpha.10","conclusion":"success","created_at":"2026-12-11T00:00:00Z"}]}' ;;
        */runs/41/artifacts\?*)
            op=metadata
            response='{"total_count":1,"artifacts":[{"id":71,"name":"sparkle-appcast","expired":false}]}'
            case "$MODE" in absent) response='{"total_count":0,"artifacts":[]}' ;; empty-metadata) response='' ;; malformed-metadata) response='{"artifacts":null}' ;; expired) response='{"total_count":1,"artifacts":[{"id":71,"name":"sparkle-appcast","expired":true}]}' ;; esac ;;
        *) echo "unexpected API: $*" >&2; exit 1 ;;
    esac
elif [ "$1" = run ] && [ "$2" = download ]; then
    [ "$3" = 41 ] || { echo "wrong tag's run: $3" >&2; exit 1; }
    op=download
else echo "unexpected gh: $*" >&2; exit 1
fi
n=0; [ ! -f "$CASE/$op.count" ] || n="$(cat "$CASE/$op.count")"
n=$((n + 1)); echo "$n" >"$CASE/$op.count"
if [ "$op" = "$FAIL_OP" ] && { [ "$RECOVER" = no ] || { [ "$RECOVER" = yes ] && [ "$n" -lt 3 ]; }; }; then
    if [ "$op" = download ]; then
        while [ $# -gt 0 ]; do if [ "$1" = --dir ]; then mkdir -p "$2"; echo partial >"$2/partial"; break; fi; shift; done
    fi
    printf '%s\n' "$ERROR" >&2; exit 1
fi
if [ "$op" = lookup ]; then
    if [ "$MODE" != other-tag ]; then response='{"workflow_runs":[{"id":41,"head_branch":"v0.1.0-alpha.9","conclusion":"success","created_at":"2026-12-10T00:00:00Z"}]}'; fi
    query=""
    while [ $# -gt 0 ]; do if [ "$1" = --jq ]; then query="$2"; break; fi; shift; done
    if [ -n "$query" ]; then printf '%s\n' "$response" | jq -r "$query"; exit 0; fi
fi
if [ "$op" != download ]; then printf '%s\n' "$response"; exit 0; fi
while [ $# -gt 0 ]; do if [ "$1" = --dir ]; then dest="$2"; break; fi; shift; done
mkdir -p "$dest"
[ "$MODE" != empty ] || exit 0
printf 'signed feed bytes\n' >"$dest/appcast.xml"
[ "$MODE" != partial ] || exit 0
printf 'signature\n' >"$dest/Tadpole-0.1.0-alpha.9.dmg.edsig"
printf 'checksum\n' >"$dest/dmg.sha256"
GH
cat >"$FAKE/sleep" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$1" >>"$CASE/sleep.log"
SH
chmod +x "$FAKE/gh" "$FAKE/sleep"
feed_case() { # name, failure operation, error, recover?, mode, expected status, expected attempts
    local name="$1" op="$2" err="$3" recover="$4" mode="$5" want="$6" attempts="$7" rc=0 n=0
    local c="$SB/case"
    rm -rf "$c"; mkdir -p "$c/tmp" "$c/scripts"; : >"$c/output"
    cp "$ROOT/scripts/appcast-ci.sh" "$ROOT/scripts/lib-sparkle.sh" "$ROOT/scripts/lib-safe-tmp.sh" "$c/scripts/"
    ( cd "$c" && env -i PATH="$FAKE:$PATH" HOME="$SB/home" TMPDIR="$c/tmp" CASE="$c" \
        REPO=o/r TAG=v0.1.0-alpha.9 GITHUB_SHA=abcdef GITHUB_OUTPUT="$c/output" \
        FAIL_OP="$op" ERROR="$err" RECOVER="$recover" MODE="$mode" \
        bash -e "$STEP" ) >"$c/log" 2>&1 || rc=$?
    [ ! -f "$c/$op.count" ] || n="$(cat "$c/$op.count")"
    if [ "$want" = error ]; then
        if [ "$rc" -ne 0 ] && [ ! -s "$c/output" ] && [ ! -e "$c/work/appcast.xml" ] && grep -qF "$err" "$c/log" && [ "$n" = "$attempts" ]; then ok "$name"; else bad "$name (exit $rc, attempts $n)"; cat "$c/log" >&2; fi
    elif [ "$want" = skip ]; then
        if [ "$rc" = 0 ] && grep -qx 'found=false' "$c/output" && [ ! -e "$c/download.count" ]; then ok "$name"; else bad "$name"; cat "$c/log" >&2; fi
    else
        if [ "$rc" = 0 ] && grep -qx 'found=true' "$c/output" && [ "$(cat "$c/work/appcast.xml")" = 'signed feed bytes' ] && [ ! -e "$c/work/partial" ] && [ "$n" = "$attempts" ]; then ok "$name"; else bad "$name (exit $rc, attempts $n)"; cat "$c/log" >&2; fi
    fi
    if [ "$attempts" -gt 1 ]; then
        if [ "$(cat "$c/sleep.log" 2>/dev/null)" = "$(printf '1\n2')" ]; then ok "$name: bounded exponential backoff"; else bad "$name: backoff"; fi
    fi
    if [ -n "$(ls -A "$c/tmp")" ]; then bad "$name: scratch directory leaked"; fi
}
# Literal failures must remain red; only a successful artifact-list response proves absence.
for op in lookup metadata download; do
    for err in 'HTTP 502: Bad Gateway' 'HTTP 429: Too Many Requests' 'dial tcp: connection reset by peer'; do
        feed_case "$op retries then reports $err" "$op" "$err" no normal error 3
        feed_case "$op recovers from $err without partial files" "$op" "$err" yes normal success 3
    done
    for err in 'HTTP 404: Not Found' 'HTTP 403: Forbidden' 'no artifact matches any of the names or patterns provided'; do
        feed_case "$op does not disguise $err as absence" "$op" "$err" no normal error 1
    done
done
feed_case "confirmed absence skips without a download" metadata '' never absent skip 0
feed_case "confirmed expired artifact skips without a download" metadata '' never expired skip 0
feed_case "empty metadata response fails closed" metadata 'invalid artifact response' never empty-metadata error 1
feed_case "malformed metadata response fails closed" metadata 'invalid artifact response' never malformed-metadata error 1
feed_case "empty successful download fails closed" download 'incomplete' never empty error 1
feed_case "partial successful download fails closed" download 'incomplete' never partial error 1
feed_case "success picks this tag and keeps signed bytes unchanged" download '' never other-tag success 1

[ "$FAILS" -eq 0 ] && { echo "all checks passed"; exit 0; }
echo "$FAILS check(s) failed" >&2
exit 1
