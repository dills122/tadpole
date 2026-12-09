#!/usr/bin/env bash
# Is a NEWER push to main already holding (or queued for) the macOS slot of this job?
#
#   REPO=o/r RUN_NUMBER=<this run's number> GH_TOKEN=... scripts/ci-newer-slot.sh <rust|swift>
#
# Prints the head sha of the newest later CI push run on main whose job of that name exists and is
# not `skipped`, or nothing. Exit 0 either way; any API problem prints nothing ("no evidence").
#
# Why (2026-12-09, run 885, tip 58242bd): the job-level concurrency group of `rust`/`swift` keeps
# the newest ARRIVAL, not the newest commit. An older run whose `changes` job was slow (2 min 46 s)
# reached the group after the tip's run and cancelled the tip's pending jobs ("Canceling since a
# higher priority waiting request ... exists"), so the tip had no macOS verdict. `changes` calls
# this script so that an older run does not ask for the slot when a newer commit already has it.
set -u
job="${1:?job name}"
n="${RUN_NUMBER:-0}"
newer="$(gh api "repos/${REPO}/actions/runs?branch=main&event=push&per_page=30" 2>/dev/null |
    jq -r --argjson n "$n" '[.workflow_runs[] | select(.name == "CI" and .run_number > $n)] | sort_by(.run_number) | reverse | .[0:5][] | "\(.id) \(.head_sha)"' 2>/dev/null)" || exit 0
while read -r id sha; do
    [ -n "$id" ] || continue
    count="$(gh api "repos/${REPO}/actions/runs/${id}/jobs?per_page=100" 2>/dev/null |
        jq -r --arg j "$job" '[.jobs[] | select(.name == $j and .conclusion != "skipped")] | length' 2>/dev/null)" || count=0
    if [ "${count:-0}" != 0 ] 2>/dev/null; then
        echo "$sha"
        exit 0
    fi
done <<<"$newer"
exit 0
