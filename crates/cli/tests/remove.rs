//! `tadpole remove <path>`: one worktree, dry run first, typed confirmation, never forced.
//! Safety: nothing is removed without a dry run and the typed folder name (or `--yes`); a
//! blocker, local changes, a commit at risk or a nested repository refuses before any real
//! request; the main checkout and unknown paths are refused; no force removal exists.

mod support;

use serde_json::{json, Value};
use support::{golden, tadpole, tadpole_with, Daemon};

const WT: &str = "/Users/dev/code/acme-web-worktrees/fix-login";

/// The `worktrees.remove` requests the daemon saw, as (worktree_id, dry_run).
fn removals(d: &Daemon) -> Vec<(Value, Value)> {
    d.seen()
        .iter()
        .filter(|r| r["method"] == "worktrees.remove")
        .map(|r| {
            (
                r["params"]["worktree_id"].clone(),
                r["params"]["dry_run"].clone(),
            )
        })
        .collect()
}

fn with_stdin(d: &Daemon, args: &[&str], stdin: &str) -> support::Run {
    tadpole_with(&d.socket, args, None, &[], Some(stdin))
}

fn preview(local: [u64; 4], commits: Value, blockers: Value, nested: Value) -> Value {
    json!({"dry_run": true, "result": null, "preview": {
        "worktree_id": "wt_feat01", "path": WT,
        "local_data": {"staged_files": local[0], "unstaged_files": local[1],
                       "untracked_files": local[2], "ignored_files": local[3]},
        "commits_at_risk": commits, "blockers": blockers, "nested_repositories": nested,
        "estimated_reclaimable_bytes": 48000000}})
}

/// The service's answer for a removable worktree: the preview, and (for the real call) the
/// result of removing it.
fn removable() -> Value {
    let mut answer = preview([0; 4], json!(0), json!([]), json!([]));
    answer["result"] = json!({"worktree_id": "wt_feat01", "path": WT, "status": "removed",
        "reason": null, "estimated_bytes": 48000000, "measured_reclaimed_bytes": 47296512,
        "pending_free_bytes": 0});
    answer
}

#[test]
fn without_an_answer_the_dry_run_is_all_that_happens() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["remove", WT], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for want in ["fix-login", "48.0 MB", "Nothing was changed"] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?}:\n{}",
            run.stdout
        );
    }
    assert_eq!(removals(&d), vec![(json!("wt_feat01"), json!(true))]);
}

#[test]
fn only_the_typed_folder_name_confirms() {
    for wrong in ["y\n", "yes\n", "remove\n", "wt_feat01\n", "\n", "fix\n"] {
        let d = Daemon::start();
        let run = with_stdin(&d, &["remove", WT], wrong);
        assert_eq!(run.code, 0, "{wrong:?}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stdout.contains("Nothing was changed"),
            "{wrong:?}: {}",
            run.stdout
        );
        assert_eq!(removals(&d).len(), 1, "{wrong:?}: only the dry run");
    }
    let d = Daemon::start();
    d.override_result("worktrees.remove", removable());
    let run = with_stdin(&d, &["remove", WT], "fix-login\n");
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        removals(&d),
        vec![
            (json!("wt_feat01"), json!(true)),
            (json!("wt_feat01"), json!(false))
        ]
    );
    assert!(run.stdout.contains("Removed"), "{}", run.stdout);
    assert!(
        run.stdout.contains("branch"),
        "the branch stays: {}",
        run.stdout
    );
}

#[test]
fn a_worktree_id_works_and_yes_skips_the_question_not_the_dry_run() {
    let d = Daemon::start();
    d.override_result("worktrees.remove", removable());
    let run = tadpole(&d.socket, &["remove", "wt_feat01", "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        removals(&d),
        vec![
            (json!("wt_feat01"), json!(true)),
            (json!("wt_feat01"), json!(false))
        ]
    );
}

#[test]
fn anything_that_blocks_or_is_at_risk_refuses_before_a_real_request() {
    let cases = [
        (
            "a blocker",
            preview([0; 4], json!(0), json!(["busy"]), json!([])),
        ),
        (
            "a staged file",
            preview([1, 0, 0, 0], json!(0), json!([]), json!([])),
        ),
        (
            "an unstaged file",
            preview([0, 2, 0, 0], json!(0), json!([]), json!([])),
        ),
        (
            "an untracked file",
            preview([0, 0, 3, 0], json!(0), json!([]), json!([])),
        ),
        (
            "a commit at risk",
            preview([0; 4], json!(2), json!([]), json!([])),
        ),
        (
            "an unknown commit count",
            preview([0; 4], Value::Null, json!([]), json!([])),
        ),
        (
            "a nested repository",
            preview([0; 4], json!(0), json!([]), json!(["/x/y"])),
        ),
    ];
    for (name, answer) in cases {
        let d = Daemon::start();
        d.override_result("worktrees.remove", answer);
        let run = tadpole(&d.socket, &["remove", WT, "--yes"], None);
        assert_eq!(run.code, 4, "{name}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stderr.contains("Nothing was removed")
                || run.stdout.contains("Nothing was removed"),
            "{name}: {}{}",
            run.stdout,
            run.stderr
        );
        assert_eq!(
            removals(&d),
            vec![(json!("wt_feat01"), json!(true))],
            "{name}"
        );
    }
}

/// Issue #543: on a real Mac the strict idle check is unknown for every worktree that is
/// not clean, so the service's blockers say `unavailable`. The refusal still names the real
/// reason (local changes, a commit at risk, another repository, a commit on no branch),
/// and keeps the blocker too.
#[test]
fn the_real_reason_is_named_before_a_generic_blocker() {
    let cases = [
        (
            preview([0, 1, 0, 0], json!(0), json!(["unavailable"]), json!([])),
            "It has 1 unstaged file.",
        ),
        (
            preview([0, 0, 2, 0], json!(0), json!(["unavailable"]), json!([])),
            "It has 2 untracked files.",
        ),
        (
            preview(
                [0; 4],
                json!(0),
                json!(["unavailable"]),
                json!(["/x/y/.git"]),
            ),
            "It contains another repository.",
        ),
        (
            preview(
                [0; 4],
                json!(3),
                json!(["locked", "unavailable"]),
                json!([]),
            ),
            "It has 3 commits that exist nowhere else.",
        ),
    ];
    for (answer, want) in cases {
        let d = Daemon::start();
        d.override_result("worktrees.remove", answer);
        let run = tadpole(&d.socket, &["remove", WT, "--yes"], None);
        let all = format!("{}{}", run.stdout, run.stderr);
        assert_eq!(run.code, 4, "{want}: {all}");
        assert!(all.contains(want), "{want}: {all}");
        assert!(
            all.contains("unavailable"),
            "the blocker is still named: {all}"
        );
        assert!(all.contains("Nothing was removed"), "{all}");
        assert_eq!(removals(&d), vec![(json!("wt_feat01"), json!(true))]);
    }

    // A detached HEAD: the commit count is unknown, and the reason is that it is on no
    // branch, not only "unavailable".
    let d = Daemon::start();
    let mut list = golden("worktrees.list.response")["result"].clone();
    for w in list["worktrees"].as_array_mut().unwrap() {
        if w["id"] == "wt_feat01" {
            w["detached"] = json!(true);
            w["branch"] = Value::Null;
        }
    }
    d.override_result("worktrees.list", list);
    d.override_result(
        "worktrees.remove",
        preview([0; 4], Value::Null, json!(["unavailable"]), json!([])),
    );
    let run = tadpole(&d.socket, &["remove", WT, "--yes"], None);
    let all = format!("{}{}", run.stdout, run.stderr);
    assert_eq!(run.code, 4, "{all}");
    assert!(all.contains("not on a branch"), "{all}");
    assert_eq!(removals(&d), vec![(json!("wt_feat01"), json!(true))]);
}

#[test]
fn ignored_files_alone_do_not_refuse() {
    let d = Daemon::start();
    let mut answer = removable();
    answer["preview"]["local_data"]["ignored_files"] = json!(5);
    d.override_result("worktrees.remove", answer);
    let run = with_stdin(&d, &["remove", WT], "fix-login\n");
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

#[test]
fn the_main_checkout_and_unknown_paths_are_refused_without_any_removal_request() {
    let d = Daemon::start();
    let list = golden("worktrees.list.response");
    let main_path = list["result"]["worktrees"][0]["path"]
        .as_str()
        .unwrap()
        .to_string();
    for target in [
        main_path.as_str(),
        "wt_main01",
        "/nowhere/at/all",
        // A folder inside a worktree is not the worktree.
        "/Users/dev/code/acme-web-worktrees/fix-login/src",
    ] {
        let run = tadpole(&d.socket, &["remove", target, "--yes"], None);
        assert_eq!(run.code, 4, "{target}: {}{}", run.stdout, run.stderr);
    }
    assert!(removals(&d).is_empty());
}

#[test]
fn the_services_refusal_and_a_skipped_result_are_shown_and_exit_4() {
    let d = Daemon::start();
    d.force_error("worktrees.remove", "worktrees.remove.error.protected");
    let run = tadpole(&d.socket, &["remove", WT, "--yes"], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert_eq!(removals(&d), vec![(json!("wt_feat01"), json!(true))]);

    let d = Daemon::start();
    let mut answer = preview([0; 4], json!(0), json!([]), json!([]));
    answer["result"] = json!({"worktree_id": "wt_feat01", "path": WT, "status": "skipped",
        "reason": "changed", "estimated_bytes": 0, "measured_reclaimed_bytes": null,
        "pending_free_bytes": 0});
    d.override_result("worktrees.remove", answer);
    let run = tadpole(&d.socket, &["remove", WT, "--yes"], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("changed"), "{}", run.stdout);
    assert!(run.stdout.contains("Nothing was removed"), "{}", run.stdout);
}

#[test]
fn bad_command_lines_are_usage_errors_and_there_is_no_force() {
    let d = Daemon::start();
    for args in [
        &["remove"][..],
        &["remove", "a", "b"],
        &["remove", WT, "--force"],
        &["remove", WT, "--purge"],
    ] {
        let run = tadpole(&d.socket, args, None);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
    }
    assert!(d.seen().is_empty());
}

#[test]
fn json_output_carries_the_preview_and_the_result() {
    let d = Daemon::start();
    d.override_result("worktrees.remove", removable());
    let run = tadpole(&d.socket, &["--json", "remove", WT, "--yes"], None);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["removed"], json!(true));
    assert!(
        doc["preview"]["estimated_reclaimable_bytes"].is_u64(),
        "{doc}"
    );
}

#[test]
fn a_bare_folder_name_from_the_parent_folder_finds_the_worktree() {
    let parent = tempfile::tempdir().unwrap();
    let wt = parent.path().join("fix-login");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    let d = Daemon::start();
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][1]["path"] = json!(wt.to_str().unwrap());
    d.override_result("worktrees.list", list);
    let run = tadpole_with(
        &d.socket,
        &["remove", "fix-login"],
        Some(parent.path()),
        &[],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(removals(&d), vec![(json!("wt_feat01"), json!(true))]);
    // The same name from inside the worktree is a folder inside it, not the worktree.
    let d = Daemon::start();
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][1]["path"] = json!(wt.to_str().unwrap());
    d.override_result("worktrees.list", list);
    let run = tadpole_with(&d.socket, &["remove", "src"], Some(&wt), &[], None);
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    assert!(removals(&d).is_empty());
}
