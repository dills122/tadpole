//! `tadpole cleanup`: list, dry run, and the confirmed run, against a golden-replay daemon.
//! The safety rules: nothing is removed without `--apply`; only candidates the service marks
//! selectable and ready are ever sent; the run removes exactly what the dry run said it would;
//! a typed confirmation (or `--yes`) is needed; a refusal removes nothing.

mod support;

use serde_json::{json, Value};
use support::{golden, tadpole, tadpole_with, Daemon};

/// The `cleanup.remove` requests the daemon saw, as (worktree_ids, dry_run).
fn removals(d: &Daemon) -> Vec<(Value, Value)> {
    d.seen()
        .iter()
        .filter(|r| r["method"] == "cleanup.remove")
        .map(|r| {
            (
                r["params"]["worktree_ids"].clone(),
                r["params"]["dry_run"].clone(),
            )
        })
        .collect()
}

fn run_with_stdin(d: &Daemon, args: &[&str], stdin: &str) -> support::Run {
    tadpole_with(&d.socket, args, None, &[], Some(stdin))
}

#[test]
fn cleanup_lists_candidates_and_previews_but_removes_nothing() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["cleanup"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for want in [
        "wt_feat01",
        "wt_feat03",
        "ready to remove",
        "needs review",
        "Nothing was removed",
        "--apply",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?} in:\n{}",
            run.stdout
        );
    }
    // One dry run, for the one candidate that is selectable and ready; never a real removal.
    assert_eq!(removals(&d), vec![(json!(["wt_feat01"]), json!(true))]);
}

#[test]
fn the_apply_hint_keeps_the_repository_the_dry_run_was_for() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["cleanup", "acme-web"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("`tadpole cleanup --apply repo_a1b2c3`"),
        "{}",
        run.stdout
    );
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["cleanup"], None);
    assert!(
        run.stdout.contains("`tadpole cleanup --apply`"),
        "{}",
        run.stdout
    );
}

#[test]
fn cleanup_dry_run_flag_is_the_same_as_no_flag() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["cleanup", "--dry-run", "acme-web"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(removals(&d), vec![(json!(["wt_feat01"]), json!(true))]);
    assert_eq!(
        d.params_of("cleanup.candidates")["repo_id"],
        json!("repo_a1b2c3")
    );
}

#[test]
fn apply_without_an_answer_changes_nothing() {
    let d = Daemon::start();
    // No standard input at all, as in a script that forgot --yes.
    let run = tadpole(&d.socket, &["cleanup", "--apply"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Nothing was changed"), "{}", run.stdout);
    assert_eq!(removals(&d), vec![(json!(["wt_feat01"]), json!(true))]);
}

#[test]
fn only_the_typed_phrase_confirms() {
    for wrong in ["y\n", "yes\n", "remove 2\n", "remove\n", "\n"] {
        let d = Daemon::start();
        let run = run_with_stdin(&d, &["cleanup", "--apply"], wrong);
        assert_eq!(run.code, 0, "{wrong:?}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stdout.contains("Nothing was changed"),
            "{wrong:?}: {}",
            run.stdout
        );
        assert_eq!(removals(&d).len(), 1, "{wrong:?}: only the dry run");
    }
    let d = Daemon::start();
    let run = run_with_stdin(&d, &["cleanup", "--apply"], "remove 1\n");
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        removals(&d),
        vec![
            (json!(["wt_feat01"]), json!(true)),
            (json!(["wt_feat01"]), json!(false))
        ],
        "the run removes exactly what the dry run said it would"
    );
    assert!(run.stdout.contains("Removed 1"), "{}", run.stdout);
    // The candidate list and the dry run are on screen before the question is read, so the
    // person confirms what they were shown (they go to standard error with the question).
    let before_question = run.stderr.split("Type `remove 1`").next().unwrap();
    for want in [
        "wt_feat01",
        "acme-web-worktrees/fix-login",
        "A dry run would remove 1",
    ] {
        assert!(
            before_question.contains(want),
            "missing {want:?} before the question:\n{}",
            run.stderr
        );
    }
    assert!(
        run.stdout.contains("wt_feat02"),
        "the skipped one is reported: {}",
        run.stdout
    );
}

#[test]
fn yes_skips_the_question_for_scripts_but_not_the_dry_run() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        removals(&d),
        vec![
            (json!(["wt_feat01"]), json!(true)),
            (json!(["wt_feat01"]), json!(false))
        ]
    );
}

#[test]
fn only_what_the_dry_run_would_remove_is_sent_to_the_real_run() {
    let d = Daemon::start();
    // Two ready candidates; the service's dry run says only one would be removed (the other
    // changed since the list). The real run must carry just that one.
    let mut cands = golden("cleanup.candidates.response")["result"].clone();
    let mut second = cands["candidates"][0].clone();
    second["worktree"]["id"] = json!("wt_feat09");
    cands["candidates"].as_array_mut().unwrap().push(second);
    d.override_result("cleanup.candidates", cands);
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let calls = removals(&d);
    assert_eq!(calls[0], (json!(["wt_feat01", "wt_feat09"]), json!(true)));
    assert_eq!(calls[1], (json!(["wt_feat01"]), json!(false)), "{calls:?}");
}

#[test]
fn nothing_ready_means_no_removal_call_at_all() {
    let d = Daemon::start();
    let mut cands = golden("cleanup.candidates.response")["result"].clone();
    cands["candidates"] = json!([cands["candidates"][1].clone()]); // needs review, not selectable
    d.override_result("cleanup.candidates", cands);
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("Nothing is ready to remove"),
        "{}",
        run.stdout
    );
    assert!(removals(&d).is_empty());
}

#[test]
fn a_dry_run_that_would_remove_nothing_is_never_followed_by_a_real_run() {
    let d = Daemon::start();
    d.override_result(
        "cleanup.remove",
        json!({"dry_run": true, "removed": [],
               "skipped": [{"worktree_id": "wt_feat01", "path": "/p", "status": "skipped",
                            "reason": "busy", "estimated_bytes": 0,
                            "measured_reclaimed_bytes": null, "pending_free_bytes": 0}],
               "failed": [], "combined_estimate_bytes": 0, "measured_reclaimed_bytes": 0}),
    );
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("busy"), "{}", run.stdout);
    assert_eq!(removals(&d), vec![(json!(["wt_feat01"]), json!(true))]);
}

#[test]
fn a_service_refusal_is_shown_and_removes_nothing() {
    let d = Daemon::start();
    d.force_error("cleanup.remove", "cleanup.remove.error.invalid_params");
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert_eq!(removals(&d), vec![(json!(["wt_feat01"]), json!(true))]);
}

#[test]
fn contradictory_or_pointless_options_are_usage_errors() {
    let d = Daemon::start();
    for args in [
        &["cleanup", "--apply", "--dry-run"][..],
        &["cleanup", "--yes"],
        &["cleanup", "--dry-run", "--yes"],
        &["cleanup", "a", "b"],
    ] {
        let run = tadpole(&d.socket, args, None);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
    }
    assert!(d.seen().is_empty(), "nothing was asked of the service");
}

#[test]
fn json_output_carries_the_preview_and_the_result() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["--json", "cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["applied"], json!(true));
    assert!(doc["preview"]["removed"].is_array(), "{doc}");
    assert!(doc["result"]["removed"].is_array(), "{doc}");
}

#[test]
fn a_removal_that_failed_exits_nonzero_even_when_another_was_removed() {
    // The replay daemon answers the dry run and the real run alike, so the answer lists one
    // worktree as removable and one as failed; what matters is the exit status of the run.
    let d = Daemon::start();
    d.override_result(
        "cleanup.remove",
        json!({"dry_run": false,
            "removed": [{"worktree_id": "wt_feat01", "path": "/p", "status": "removed",
                "reason": null, "estimated_bytes": 1, "measured_reclaimed_bytes": null,
                "pending_free_bytes": 0}],
            "skipped": [],
            "failed": [{"worktree_id": "wt_feat09", "path": "/q", "status": "failed",
                "reason": "git_refused", "estimated_bytes": 0, "measured_reclaimed_bytes": null,
                "pending_free_bytes": 0}],
            "combined_estimate_bytes": 1, "measured_reclaimed_bytes": 0}),
    );
    let run = tadpole(&d.socket, &["cleanup", "--apply", "--yes"], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Failed:"), "{}", run.stdout);
    assert!(run.stdout.contains("wt_feat09"), "{}", run.stdout);
    assert!(
        run.stdout.contains("wt_feat01"),
        "what was removed is still reported"
    );
}
