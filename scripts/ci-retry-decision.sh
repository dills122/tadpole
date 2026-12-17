#!/usr/bin/env bash
# Read paginated jobs JSON for one completed attempt. Print retry or no.
# Only rust/swift can be starved. mac may fail on the first attempt or
# report INFRA (success) on subsequent attempts. A cancelled mac means
# supersession or cancellation of the whole run. Never retry that or a
# failed sibling, including the separate Ubuntu verdict.
set -u

jobs_json="$(jq -s '[.[] | (.jobs // [])[]]' 2>/dev/null)" || {
    echo "unreadable jobs JSON" >&2
    echo no
    exit 0
}

verdict="$(printf '%s' "$jobs_json" | jq -r '
    # Keep in sync with the checkout-free mac aggregate in ci.yml.
    def starved:
        (.name == "rust" or .name == "swift") and .conclusion == "cancelled"
        and has("runner_name") and (.runner_name == "" or .runner_name == null)
        and has("runner_id") and (.runner_id == 0 or .runner_id == null)
        and (.steps | type == "array")
        and all(.steps[]; .status == "queued" and has("started_at") and .started_at == null and .conclusion == null);
    def fine: .conclusion == "success" or .conclusion == "skipped";
    [.[] | select(.name == "mac" or .name == "rust" or .name == "swift")] as $gates
    | [.[] | select(fine | not)] as $bad
    | if ($bad | length) == 0 then "no: nothing failed"
      elif ($gates | group_by(.name) | any(length > 1)) then "no: duplicate macOS jobs"
      elif ($gates | any(.name == "mac" and (.conclusion == "success" or .conclusion == "failure")) | not)
        then "no: missing or cancelled mac verdict"
      elif ([$bad[] | select(starved)] | length) == 0 then "no: no macOS job was starved before its first step"
      elif ([$bad[] | select((starved or (.name == "mac" and .conclusion == "failure")) | not)] | length) > 0
        then "no: a job other than a starved macOS job or mac did not succeed: "
             + ([$bad[] | select((starved or (.name == "mac" and .conclusion == "failure")) | not) | .name + "=" + (.conclusion // "null")] | join(" "))
      else "retry: starved " + ([$bad[] | select(starved) | .name] | join(" "))
      end' 2>/dev/null)" || verdict="no: could not evaluate"

echo "$verdict" >&2
case "$verdict" in
retry*) echo retry ;;
*) echo no ;;
esac
exit 0
