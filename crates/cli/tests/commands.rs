//! Every CLI command against a golden-replay daemon (the stub's answers) on a temp socket.

mod support;

use serde_json::{json, Value};
use std::fs;
use support::{golden, tadpole, tadpole_with, Daemon};

fn params_of_golden(name: &str) -> Value {
    golden(name)["params"].clone()
}

#[test]
fn every_command_sends_the_golden_request() {
    let d = Daemon::start();
    let s = &d.socket;
    assert_eq!(
        tadpole(
            s,
            &["enroll", "/Users/dev/code/acme-web-worktrees/fix-login"],
            None
        )
        .code,
        0
    );
    assert_eq!(tadpole(s, &["pause", "repo_a1b2c3"], None).code, 0);
    assert_eq!(tadpole(s, &["resume", "repo_a1b2c3"], None).code, 0);
    assert_eq!(tadpole(s, &["release", "repo_a1b2c3"], None).code, 0);
    assert_eq!(tadpole(s, &["status"], None).code, 0);
    assert_eq!(tadpole(s, &["inventory", "repo_a1b2c3"], None).code, 0);

    assert_eq!(
        d.params_of("repos.enroll"),
        params_of_golden("repos.enroll.request")
    );
    assert_eq!(
        d.params_of("repos.pause"),
        params_of_golden("repos.pause.request")
    );
    assert_eq!(
        d.params_of("repos.resume"),
        params_of_golden("repos.resume.request")
    );
    assert_eq!(
        d.params_of("repos.remove"),
        params_of_golden("repos.remove.request")
    );
    assert_eq!(
        d.params_of("diagnostics.status"),
        params_of_golden("diagnostics.status.request")
    );
    assert_eq!(
        d.params_of("worktrees.list"),
        params_of_golden("worktrees.list.request")
    );
    for r in d.seen() {
        assert_eq!(r["jsonrpc"], "2.0");
        assert_eq!(r["tadpole"], "tadpole/0");
        assert!(r["id"].is_number());
    }
}

#[test]
fn status_text_and_json() {
    let d = Daemon::start();
    let text = tadpole(&d.socket, &["status"], None);
    assert_eq!(text.code, 0, "{}", text.stderr);
    for want in [
        "Tadpole service 0.0.0 (process 4242), running for 6h 30m",
        "Registry: ok (schema 1)",
        "Repositories: 2. Worktrees: 5 (managed 2, pending 1, missed 1, unmanaged 1, unknown 0)",
        "/  online, APFS, 182.4 GB free",
        "/Volumes/Work  offline",
        "codex-desktop  not seen in 7 days",
        "Needs attention:",
        "missed coverage, repository repo_a1b2c3, worktree wt_feat04",
    ] {
        assert!(
            text.stdout.contains(want),
            "missing {want:?} in:\n{}",
            text.stdout
        );
    }
    let json = tadpole(&d.socket, &["--json", "status"], None);
    assert_eq!(json.code, 0);
    assert_eq!(json.json(), golden("diagnostics.status.response")["result"]);
}

#[test]
fn enroll_new_and_already_enrolled() {
    let d = Daemon::start();
    let already = tadpole(&d.socket, &["enroll", "/Users/dev/code/acme-web"], None);
    assert_eq!(already.code, 0);
    assert!(already.stdout.contains("acme-web is already enrolled"));

    let mut fresh = golden("repos.enroll.response")["result"].clone();
    fresh["already_enrolled"] = json!(false);
    d.override_result("repos.enroll", fresh);
    let out = tadpole(&d.socket, &["enroll", "/Users/dev/code/acme-web"], None);
    assert!(out.stdout.contains("Enrolled acme-web."), "{}", out.stdout);
}

#[test]
fn enroll_defaults_to_the_current_directory_and_sends_it_absolute() {
    let d = Daemon::start();
    let tmp = tempfile::tempdir().unwrap();
    let run = tadpole(&d.socket, &["enroll"], Some(tmp.path()));
    assert_eq!(run.code, 0, "{}", run.stderr);
    let sent = d.params_of("repos.enroll")["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(sent, tmp.path().canonicalize().unwrap().to_str().unwrap());
    // A relative path is made absolute against the working directory.
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    tadpole(&d.socket, &["enroll", "sub"], Some(tmp.path()));
    let sent = d
        .seen()
        .iter()
        .rfind(|r| r["method"] == "repos.enroll")
        .unwrap()["params"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        sent,
        tmp.path()
            .join("sub")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
}

#[test]
fn enroll_not_a_repository_is_explained_and_exits_4() {
    let d = Daemon::start();
    d.force_error("repos.enroll", "repos.enroll.error.not_a_repository");
    let run = tadpole(&d.socket, &["enroll", "/Users/dev/Documents"], None);
    assert_eq!(run.code, 4);
    assert!(run
        .stderr
        .contains("The path is not inside a Git repository."));
    assert!(run.stderr.contains("Give a path inside a Git repository."));
    assert!(run.stdout.is_empty());
}

#[test]
fn pause_resume_release_find_the_repository_by_id_name_or_path() {
    let d = Daemon::start();
    for reference in [
        "repo_a1b2c3",
        "acme-web",
        "/Users/dev/code/acme-web/src/deep",
    ] {
        let run = tadpole(&d.socket, &["pause", reference], None);
        assert_eq!(run.code, 0, "{reference}: {}", run.stderr);
        assert!(run.stdout.contains("Paused acme-web."), "{}", run.stdout);
    }
    let sent: Vec<Value> = d
        .seen()
        .into_iter()
        .filter(|r| r["method"] == "repos.pause")
        .map(|r| r["params"]["repo_id"].clone())
        .collect();
    assert_eq!(sent, vec![json!("repo_a1b2c3"); 3]);

    let resume = tadpole(&d.socket, &["resume", "acme-web"], None);
    assert_eq!(resume.code, 0);
    assert!(resume.stdout.contains("Resumed acme-web."));
    let release = tadpole(&d.socket, &["release", "acme-web"], None);
    assert_eq!(release.code, 0);
    assert!(
        release.stdout.contains("Released acme-web"),
        "{}",
        release.stdout
    );
    assert!(release.stdout.contains("3 worktrees released"));
    assert!(release.stdout.contains("Nothing was deleted."));
}

#[test]
fn resume_says_when_a_recheck_started() {
    let d = Daemon::start();
    let mut result = golden("repos.resume.response")["result"].clone();
    result["reconcile_started"] = json!(true);
    d.override_result("repos.resume", result);
    let run = tadpole(&d.socket, &["resume", "acme-web"], None);
    assert!(run.stdout.contains("re-checking"), "{}", run.stdout);
}

#[test]
fn unknown_repository_is_refused_before_any_change() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["release", "nope"], None);
    assert_eq!(run.code, 4);
    assert!(run
        .stderr
        .contains("does not know a repository called `nope`"));
    assert!(!d.seen_methods().contains(&"repos.remove".to_string()));
    // No argument means "the repository I am standing in".
    let tmp = tempfile::tempdir().unwrap();
    let here = tadpole(&d.socket, &["pause"], Some(tmp.path()));
    assert_eq!(here.code, 4);
    assert!(here.stderr.contains("containing"));
    assert!(!d.seen_methods().contains(&"repos.pause".to_string()));
}

#[test]
fn ambiguous_name_asks_for_an_id() {
    let d = Daemon::start();
    let mut list = golden("repos.list.response")["result"].clone();
    list["repos"][1]["display_name"] = json!("acme-web");
    d.override_result("repos.list", list);
    let run = tadpole(&d.socket, &["pause", "acme-web"], None);
    assert_eq!(run.code, 2);
    assert!(
        run.stderr.contains("repo_a1b2c3, repo_d4e5f6"),
        "{}",
        run.stderr
    );
    assert!(!d.seen_methods().contains(&"repos.pause".to_string()));
}

#[test]
fn release_busy_keeps_the_repository_and_names_the_worktrees() {
    let d = Daemon::start();
    d.force_error("repos.remove", "repos.remove.error.busy");
    let run = tadpole(&d.socket, &["release", "acme-web"], None);
    assert_eq!(run.code, 4);
    assert!(run.stderr.contains("The repository stays registered."));
    assert!(run.stderr.contains("wt_feat02"));
    assert!(run.stderr.contains("Close it, then try again."));
}

#[test]
fn release_low_space_and_resume_volume_unavailable_are_explained() {
    let d = Daemon::start();
    d.force_error("repos.remove", "repos.remove.error.low_space");
    let run = tadpole(&d.socket, &["release", "acme-web"], None);
    assert_eq!(run.code, 4);
    assert!(run.stderr.contains("Free some disk space"));
    d.force_error("repos.resume", "repos.resume.error.volume_unavailable");
    let run = tadpole(&d.socket, &["resume", "acme-web"], None);
    assert_eq!(run.code, 4);
    assert!(run.stderr.contains("Reconnect the volume"));
}

#[test]
fn inventory_lists_every_repository_and_worktree() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["inventory"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for want in [
        "acme-web (repo_a1b2c3): enabled, available, 5 worktrees",
        "renderer (repo_d4e5f6): paused, volume offline",
        "fix-login",
        "wt_feat02",
        "pending (busy process)",
        "(detached)",
        "ready to remove",
        "48.0 MB",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?} in:\n{}",
            run.stdout
        );
    }
    // The second repository has no worktrees in the golden answer.
    assert!(run.stdout.contains("(no worktrees listed)"));
    assert_eq!(d.params_of("worktrees.list"), json!({}));
}

#[test]
fn inventory_json_has_repos_and_worktrees() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["--json", "inventory", "acme-web"], None);
    assert_eq!(run.code, 0);
    let doc = run.json();
    assert_eq!(doc["repos"].as_array().unwrap().len(), 1);
    assert_eq!(doc["repos"][0]["id"], "repo_a1b2c3");
    assert_eq!(
        doc["worktrees"],
        golden("worktrees.list.response")["result"]["worktrees"]
    );
    assert_eq!(
        d.params_of("worktrees.list"),
        json!({"repo_id": "repo_a1b2c3"})
    );
}

#[test]
fn inventory_never_shows_missing_space_as_zero() {
    let d = Daemon::start();
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][1]["space"] = json!({
        "shared_bytes": null, "private_bytes": null, "estimated_reclaimable_bytes": null});
    d.override_result("worktrees.list", list);
    let run = tadpole(&d.socket, &["inventory", "acme-web"], None);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("wt_feat01"))
        .unwrap();
    assert!(line.contains("unknown"), "{line}");
    assert!(!line.contains(" 0 B"), "{line}");
}

#[test]
fn space_lists_each_worktree_with_what_removing_it_could_free() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["space", "acme-web"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for want in [
        "acme-web (repo_a1b2c3)",
        "fix-login",
        "spike-cache",
        "could free",
        // 48.0 MB + 310 MB of the two linked worktrees that share storage with another.
        "358",
        "an estimate",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?} in:\n{}",
            run.stdout
        );
    }
    assert_eq!(
        d.params_of("worktrees.list"),
        json!({"repo_id": "repo_a1b2c3"})
    );
    assert_eq!(
        d.seen_methods()
            .iter()
            .filter(|m| m.contains("remove"))
            .count(),
        0
    );
}

#[test]
fn space_never_shows_unmeasured_as_zero_and_says_how_many_are_missing() {
    let d = Daemon::start();
    let mut list = golden("worktrees.list.response")["result"].clone();
    list["worktrees"][1]["space"] = json!({
        "shared_bytes": null, "private_bytes": null, "estimated_reclaimable_bytes": null});
    d.override_result("worktrees.list", list);
    let run = tadpole(&d.socket, &["space", "acme-web"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let line = run
        .stdout
        .lines()
        .find(|l| l.contains("wt_feat01"))
        .unwrap();
    assert!(line.contains("unknown"), "{line}");
    assert!(!line.contains(" 0 B"), "{line}");
    assert!(
        run.stdout.contains("1 worktree could not be counted"),
        "{}",
        run.stdout
    );
}

#[test]
fn space_json_is_the_repos_and_worktrees_and_extra_arguments_are_refused() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["--json", "space"], None);
    assert_eq!(run.code, 0);
    let doc = run.json();
    assert_eq!(doc["repos"].as_array().unwrap().len(), 2);
    assert_eq!(
        doc["worktrees"],
        golden("worktrees.list.response")["result"]["worktrees"]
    );
    assert!(doc["could_free_bytes"].is_u64(), "{doc}");
    assert_eq!(tadpole(&d.socket, &["space", "a", "b"], None).code, 2);
}

#[test]
fn settings_shows_the_app_settings_and_repository_overrides() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["settings"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    for want in [
        "inactivity: 30 days",
        "launch at login: yes",
        "low space: warn",
        "repo_d4e5f6: 14 days",
    ] {
        assert!(
            run.stdout.contains(want),
            "missing {want:?} in:\n{}",
            run.stdout
        );
    }
    assert_eq!(d.params_of("settings.get"), json!({}));
}

#[test]
fn settings_for_one_repository_says_what_applies_and_why() {
    let d = Daemon::start();
    d.override_result(
        "settings.get",
        golden("settings.get.response.repo_override")["result"].clone(),
    );
    let run = tadpole(&d.socket, &["settings", "get", "acme-web"], None);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("acme-web"), "{}", run.stdout);
    assert!(run.stdout.contains("applies:"), "{}", run.stdout);
    assert_eq!(
        d.params_of("settings.get"),
        json!({"repo_id": "repo_a1b2c3"})
    );
}

#[test]
fn settings_set_inactivity_days_for_the_app_and_for_one_repository() {
    let d = Daemon::start();
    let run = tadpole(
        &d.socket,
        &["settings", "set", "inactivity_days", "45"],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("45 days"), "{}", run.stdout);
    assert_eq!(
        d.params_of("settings.set"),
        json!({"app": {"inactivity_days": 45}})
    );

    let d = Daemon::start();
    let run = tadpole(
        &d.socket,
        &[
            "settings",
            "set",
            "inactivity_days",
            "14",
            "--repo",
            "acme-web",
        ],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        d.params_of("settings.set"),
        json!({"repo_override": {"repo_id": "repo_a1b2c3", "inactivity_days": 14}})
    );

    // The largest accepted value goes through, for the app and for a repository.
    for (args, params) in [
        (
            vec!["settings", "set", "inactivity_days", "10000"],
            json!({"app": {"inactivity_days": 10000}}),
        ),
        (
            vec![
                "settings",
                "set",
                "inactivity_days",
                "1",
                "--repo",
                "acme-web",
            ],
            json!({"repo_override": {"repo_id": "repo_a1b2c3", "inactivity_days": 1}}),
        ),
    ] {
        let d = Daemon::start();
        let run = tadpole(&d.socket, &args, None);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert_eq!(d.params_of("settings.set"), params);
    }

    // `default` clears the repository's own number so it inherits the app default again.
    let d = Daemon::start();
    let run = tadpole(
        &d.socket,
        &[
            "settings",
            "set",
            "inactivity_days",
            "default",
            "--repo",
            "acme-web",
        ],
        None,
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        d.params_of("settings.set"),
        json!({"repo_override": {"repo_id": "repo_a1b2c3", "inactivity_days": null}})
    );
}

#[test]
fn settings_set_refuses_bad_values_without_asking_the_service_to_change_anything() {
    let d = Daemon::start();
    for args in [
        &["settings", "set", "inactivity_days", "0"][..],
        &["settings", "set", "inactivity_days", "-3"],
        &["settings", "set", "inactivity_days", "soon"],
        &["settings", "set", "inactivity_days", "1.5"],
        // Above the cleanup policy's maximum (10000 days): it would be stored and then ignored.
        &["settings", "set", "inactivity_days", "10001"],
        &[
            "settings",
            "set",
            "inactivity_days",
            "10001",
            "--repo",
            "acme-web",
        ],
        &["settings", "set", "inactivity_days", "4294967296"],
        // The app default has no "default" to go back to.
        &["settings", "set", "inactivity_days", "default"],
        &["settings", "set", "colour", "blue"],
        &["settings", "set", "inactivity_days"],
        &["settings", "put"],
    ] {
        let run = tadpole(&d.socket, args, None);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
    }
    assert!(!d.seen_methods().iter().any(|m| m == "settings.set"));
}

#[test]
fn settings_set_shows_the_services_refusal() {
    let d = Daemon::start();
    d.force_error("settings.set", "settings.set.error.invalid_params");
    let run = tadpole(
        &d.socket,
        &["settings", "set", "inactivity_days", "5"],
        None,
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
}

#[test]
fn inventory_with_no_repositories_says_how_to_start() {
    let d = Daemon::start();
    d.override_result("repos.list", json!({"repos": [], "volumes": []}));
    d.override_result("worktrees.list", json!({"worktrees": []}));
    let run = tadpole(&d.socket, &["inventory"], None);
    assert_eq!(run.code, 0);
    assert!(run
        .stdout
        .contains("No repositories are enrolled yet. Run `tadpole enroll`"));
}

#[test]
fn doctor_reports_a_repository_hint_without_echoing_spool_text() {
    let d = Daemon::start();
    let tmp = tempfile::tempdir().unwrap();
    let mut list = golden("repos.list.response")["result"].clone();
    list["repos"][0]["common_dir"] = json!(tmp.path());
    d.override_result("repos.list", list);
    let dir = tmp.path().join("tadpole/spool");
    std::fs::create_dir_all(&dir).unwrap();
    let events = dir.join("events.jsonl");
    let line = |why| json!({"v":1, "kind":"declined", "id":"1", "at":1, "why":why}).to_string();
    std::fs::write(
        &events,
        format!(
            "{}\n{}\n{}",
            line("injected_config_not_allowed"),
            line("private-sentinel"),
            line("malformed_injected_config")
        ),
    )
    .unwrap();
    let run = tadpole(&d.socket, &["doctor"], None);
    assert_eq!(run.code, 5);
    assert!(run
        .stdout
        .contains("acme-web passed an add to plain Git because of injected Git config"));
    assert!(!run.stdout.contains("private-sentinel"));
    assert!(run
        .stdout
        .contains("The record does not identify the worktree"));
    let denied = |key: &str, path: &str| {
        let event = json!({"v":1, "kind":"declined", "id":"2","at":2,
            "why":"injected_config_not_allowed", "key":key, "path":path,
            "value":"private-sentinel"});
        std::fs::write(&events, format!("{event}\n")).unwrap();
        let out = tadpole(&d.socket, &["doctor"], None).stdout;
        assert!(!out.contains("private-sentinel"));
        out
    };
    let detail = denied("http.<scope>.newSetting", "/tmp/a worktree");
    assert!(detail.contains("http.<scope>.newSetting"), "{detail}");
    assert!(detail.contains("/tmp/a worktree"));
    assert!(!detail.contains("The record does not identify the worktree"));
    let forged = denied(
        "http.https://private-sentinel.secret",
        "/tmp/\nprivate-sentinel\x1b",
    );
    assert!(forged.contains("The record does not identify the worktree"));
    denied(
        "core.hooksPath=private-sentinel",
        "relative/private-sentinel",
    );
    // Rotation is checked before the append. The newest whole line can
    // extend past 256 KiB and still explain a handoff after rotation.
    let crossing = format!(
        "{}\n{}\n",
        "x".repeat(256 * 1024 - 10),
        line("malformed_injected_config")
    );
    std::fs::write(&events, crossing).unwrap();
    std::fs::rename(&events, dir.join("events.old.jsonl")).unwrap();
    assert!(tadpole(&d.socket, &["doctor"], None)
        .stdout
        .contains("incomplete or invalid injected Git config"));
    std::fs::rename(dir.join("events.old.jsonl"), dir.join("other")).unwrap();
    std::os::unix::fs::symlink("other", events).unwrap();
    assert!(!tadpole(&d.socket, &["doctor"], None)
        .stdout
        .contains("injected Git config"));
}

#[test]
fn doctor_reports_attention_and_exits_5() {
    let d = Daemon::start();
    let run = tadpole(&d.socket, &["doctor"], None);
    assert_eq!(run.code, 5, "{}", run.stdout);
    assert!(run.stdout.contains("[ok  ] service: running"));
    assert!(run.stdout.contains("[ok  ] protocol: tadpole/0"));
    assert!(run.stdout.contains("[ok  ] registry"));
    assert!(run
        .stdout
        .contains("[look] volumes: /Volumes/Work is offline"));
    assert!(run
        .stdout
        .contains("[look] repositories: renderer is volume offline"));
    assert!(run.stdout.contains("[look] attention: missed coverage"));
    // One line per item, each naming the worktree, not a single line of ids.
    let attention: Vec<&str> = run
        .stdout
        .lines()
        .skip_while(|l| !l.starts_with("[look] attention"))
        .take_while(|l| !l.starts_with("[") || l.starts_with("[look] attention"))
        .collect();
    assert!(!attention.is_empty());
    assert!(
        attention
            .iter()
            .all(|l| l.matches("repo_").count() <= 1 && l.len() < 200),
        "{attention:#?}"
    );
    assert!(run.stdout.contains("Something needs a look"));
    let doc = tadpole(&d.socket, &["--json", "doctor"], None);
    assert_eq!(doc.code, 5);
    assert_eq!(doc.json()["ok"], false);
}

#[test]
fn doctor_service_checks_all_clear_without_a_shim_needs_a_look() {
    // The service side is healthy; the shim side is judged on a PATH with no shim in it
    // (an empty directory), so the result does not depend on the machine running the test.
    // The all-clear exit 0 with a shim installed is in tests/ux1.rs.
    let d = Daemon::start();
    let mut status = golden("diagnostics.status.response")["result"].clone();
    status["attention"] = json!([]);
    status["volumes"] = json!([status["volumes"][0].clone()]);
    d.override_result("diagnostics.status", status);
    let mut list = golden("repos.list.response")["result"].clone();
    list["repos"] = json!([list["repos"][0].clone()]);
    d.override_result("repos.list", list);
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().as_os_str();
    let run = tadpole_with(&d.socket, &["doctor"], None, &[("PATH", path)], None);
    for ok in [
        "[ok  ] service",
        "[ok  ] protocol",
        "[ok  ] registry",
        "[ok  ] volumes",
        "[ok  ] repositories",
        "[ok  ] attention",
    ] {
        assert!(run.stdout.contains(ok), "missing {ok:?}:\n{}", run.stdout);
    }
    assert!(
        run.stdout.contains("[look] shim installed"),
        "{}",
        run.stdout
    );
    assert_eq!(run.code, 5);
    let doc = tadpole_with(
        &d.socket,
        &["--json", "doctor"],
        None,
        &[("PATH", path)],
        None,
    );
    assert_eq!(doc.json()["ok"], false);
}

#[test]
fn doctor_fails_on_a_protocol_mismatch_and_a_bad_registry() {
    let d = Daemon::start();
    let mut status = golden("diagnostics.status.response")["result"].clone();
    status["api_version"] = json!("tadpole/9");
    status["registry"]["state"] = json!("corrupt");
    d.override_result("diagnostics.status", status);
    let run = tadpole(&d.socket, &["doctor"], None);
    assert_eq!(run.code, 5);
    assert!(run.stdout.contains("[FAIL] protocol"));
    assert!(run.stdout.contains("[FAIL] registry"));
}

#[test]
fn not_implemented_from_an_older_daemon_is_explained() {
    let d = Daemon::start();
    d.force_error("repos.list", "rpc.error.not_implemented");
    let run = tadpole(&d.socket, &["pause", "acme-web"], None);
    assert_eq!(run.code, 4);
    assert!(
        run.stderr.contains("does not support that yet"),
        "{}",
        run.stderr
    );
    let doctor = tadpole(&d.socket, &["doctor"], None);
    assert_eq!(doctor.code, 5);
    assert!(doctor
        .stdout
        .contains("[look] repositories: could not list them"));
}

#[test]
fn json_errors_go_to_stdout_with_the_same_exit_code() {
    let d = Daemon::start();
    d.force_error("repos.remove", "repos.remove.error.busy");
    let run = tadpole(&d.socket, &["--json", "release", "acme-web"], None);
    assert_eq!(run.code, 4);
    assert!(run.stderr.is_empty());
    let doc = run.json();
    assert_eq!(doc["error"]["kind"], "busy");
    assert_eq!(doc["error"]["exit_code"], 4);
    assert_eq!(doc["error"]["details"]["worktree_ids"][0], "wt_feat02");
}

#[test]
fn unreadable_replies_exit_1() {
    let d = Daemon::start();
    d.reply_raw("diagnostics.status", "this is not json");
    let run = tadpole(&d.socket, &["status"], None);
    assert_eq!(run.code, 1);
    assert!(run.stderr.contains("did not answer as expected"));
    d.reply_raw("diagnostics.status", r#"{"jsonrpc":"2.0","id":null}"#);
    assert_eq!(tadpole(&d.socket, &["status"], None).code, 1);
}

#[test]
fn doctor_on_a_service_that_cannot_report_status_exits_5_not_4() {
    let d = Daemon::start();
    d.force_error("diagnostics.status", "rpc.error.not_implemented");
    let run = tadpole(&d.socket, &["doctor"], None);
    assert_eq!(run.code, 5, "{}", run.stdout);
    assert!(run.stdout.contains("[FAIL] service"));
    assert!(run.stdout.contains("does not support that yet"));
}

#[test]
fn a_path_inside_a_linked_worktree_finds_its_repository() {
    let d = Daemon::start();
    // The golden worktrees live outside the primary checkout.
    for reference in [
        "/Users/dev/code/acme-web-worktrees/agent-7",
        "/Users/dev/code/acme-web-worktrees/agent-7/src/deep",
    ] {
        let run = tadpole(&d.socket, &["pause", reference], None);
        assert_eq!(run.code, 0, "{reference}: {}", run.stderr);
        assert!(run.stdout.contains("Paused acme-web."), "{}", run.stdout);
    }
    let sent = d.params_of("repos.pause");
    assert_eq!(sent, json!({"repo_id": "repo_a1b2c3"}));
    // A sibling that is not a worktree still does not match.
    let run = tadpole(
        &d.socket,
        &["pause", "/Users/dev/code/acme-web-worktrees"],
        None,
    );
    assert_eq!(run.code, 4);
}

#[test]
fn a_daemon_that_cannot_list_worktrees_leaves_a_clean_not_found() {
    let d = Daemon::start();
    d.force_error("worktrees.list", "rpc.error.not_implemented");
    let run = tadpole(
        &d.socket,
        &["pause", "/Users/dev/code/acme-web-worktrees/agent-7"],
        None,
    );
    assert_eq!(run.code, 4);
    assert!(
        run.stderr.contains("does not know a repository containing"),
        "{}",
        run.stderr
    );
}

// #869 item 4: `doctor --shells` labels the zsh row with the file zsh reads under $ZDOTDIR.
#[test]
fn doctor_shells_labels_the_zsh_row_with_the_zdotdir_profile() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let zdotdir = tmp.path().join("zdotdir");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&zdotdir).unwrap();
    let socket = tmp.path().join("none.sock");
    let env = [("HOME", home.as_os_str()), ("ZDOTDIR", zdotdir.as_os_str())];
    let want = zdotdir.join(".zprofile").display().to_string();
    let home_profile = home.join(".zprofile").display().to_string();

    let json = tadpole_with(&socket, &["doctor", "--shells", "--json"], None, &env, None);
    assert_eq!(json.code, 0, "{}{}", json.stdout, json.stderr);
    let doc = json.json();
    let zsh = doc["shells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["shell"] == "zsh")
        .unwrap_or_else(|| panic!("no zsh row in {doc}"));
    assert_eq!(zsh["file"], want, "{doc}");

    let text = tadpole_with(&socket, &["doctor", "--shells"], None, &env, None);
    assert_eq!(text.code, 0, "{}{}", text.stdout, text.stderr);
    let row = text
        .stdout
        .lines()
        .find(|l| l.trim_start().starts_with("zsh  "))
        .unwrap_or_else(|| panic!("no zsh row in\n{}", text.stdout));
    assert!(row.contains(&want), "{}", text.stdout);
    assert!(!row.contains(&home_profile), "{}", text.stdout);
}

// #909: the app's finish command, end to end through the binary, in an empty disposable HOME.
// With no install record it stops at its first gate, before any step, service or launchd call.
#[test]
fn setup_upgrade_only_without_an_install_reports_not_set_up_and_prints_no_events() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let socket = tmp.path().join("none.sock");
    let env = [("HOME", home.as_os_str())];
    let run = tadpole_with(
        &socket,
        &[
            "--json",
            "setup",
            "--yes",
            "--keep-app",
            "--upgrade-only",
            "--events",
        ],
        None,
        &env,
        None,
    );
    assert_eq!(run.code, 4, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["finish"]["result"], "refused_needs_decision", "{doc}");
    assert_eq!(doc["finish"]["needs_attention_kind"], "not_set_up", "{doc}");
    assert_eq!(doc["update"]["pending"], false, "{doc}");
    assert_eq!(doc["update"]["from"], Value::Null, "{doc}");
    assert!(run.stderr.trim().is_empty(), "no events: {}", run.stderr);
    assert!(!home.join(".tadpole").exists(), "nothing was written");
}
