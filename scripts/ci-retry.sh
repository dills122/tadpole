#!/usr/bin/env bash
# Bash 3.2+. Run from the trusted default-branch checkout in ci-retry.yml.
# Each workflow_run event can request one retry. Recheck freshness AFTER
# backoff so a delayed event cannot restart a superseded or manual rerun.
set -euo pipefail

case "$RUN_ATTEMPT" in
1) delay=30 ;;
2) delay=60 ;;
3) delay=120 ;;
*) exit 0 ;;
esac

decision="$(gh api --paginate "repos/$REPO/actions/runs/$RUN_ID/attempts/$RUN_ATTEMPT/jobs?per_page=100" |
    "$(dirname "$0")/ci-retry-decision.sh")"
[ "$decision" = retry ] || exit 0
sleep "$delay"

# workflow_run.pull_requests can be empty. Match the live open PR by
# owner and branch, and require the same commit and continued opt-in.
if [ "$EVENT_NAME" = pull_request ]; then
    pulls="$(gh api --method GET "repos/$REPO/pulls" -f state=open -f base=main -f "head=${REPO%/*}:$HEAD_BRANCH")"
    if ! jq -e --arg sha "$HEAD_SHA" 'any(.[]; .head.sha == $sha and any(.labels[]; .name == "run-mac"))' <<<"$pulls" >/dev/null; then
        echo "No current run-mac PR for this commit. Skipping retry." >&2
        exit 0
    fi
fi

# The newest CI run for this branch and event must still be this completed
# attempt. GitHub can return an older run first for events in the same
# second (runs 1649 and 1650), so compare run numbers, not list position.
latest="$(gh api --method GET "repos/$REPO/actions/workflows/ci.yml/runs" \
    -f "branch=$HEAD_BRANCH" -f "event=$EVENT_NAME" -f per_page=30)"
if ! jq -e --argjson id "$RUN_ID" --argjson attempt "$RUN_ATTEMPT" '
    .workflow_runs | max_by(.run_number) | .id == $id and .run_attempt == $attempt and .status == "completed"
' <<<"$latest" >/dev/null; then
    echo "Run $RUN_ID attempt $RUN_ATTEMPT is no longer current. Skipping retry." >&2
    exit 0
fi

gh run rerun "$RUN_ID" --failed --repo "$REPO"
