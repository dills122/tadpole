//! `setup --upgrade-only`, `--events`, the `update` object, the hold after a rollback and
//! `--rollback --keep-app` (#909, finish-updating.md section 13). Fake services, scratch HOME.

use std::cell::RefCell;
use std::cmp::Ordering;

use serde_json::Value;

use super::*;

/// Run as version `v` with `flags`, collecting the `--events` lines.
fn run_events(s: &Scratch, host: &Fake, v: &'static str, flags: Flags) -> (Output, Vec<Value>) {
    let seen: RefCell<Vec<Value>> = RefCell::new(Vec::new());
    let sink = |e: &Value| seen.borrow_mut().push(e.clone());
    let out = {
        let mut c = ctx(s, host);
        c.version = v;
        c.flags = flags;
        c.events = Some(&sink);
        setup_run(&mut c, yes())
    };
    (out, seen.into_inner())
}

/// What the app runs: `--yes --keep-app --upgrade-only --events --app <app>`.
fn finish_flags(app: &Flags) -> Flags {
    Flags {
        keep_app: true,
        upgrade_only: true,
        events: true,
        ..app.clone()
    }
}

fn dry(s: &Scratch, host: &Fake, v: &'static str) -> Output {
    run_as(
        s,
        host,
        v,
        Flags::default(),
        Options {
            dry_run: true,
            yes: false,
        },
    )
}

fn result_of(out: &Output) -> (&str, Option<&str>, Option<&str>) {
    let f = &out.json["finish"];
    (
        f["result"].as_str().unwrap_or("<none>"),
        f["needs_attention_kind"].as_str(),
        f["retry_reason"].as_str(),
    )
}

fn programs(s: &Scratch) -> Vec<Vec<u8>> {
    let tad = s.home.path().join(".tadpole");
    [
        "bin/tadpole",
        "bin/tadpoled",
        "shimbin/git",
        "shimbin/git-shim.conf",
    ]
    .iter()
    .map(|r| bytes(&tad.join(r)))
    .collect()
}

fn hold_file(s: &Scratch) -> PathBuf {
    s.home.path().join(".tadpole").join(upgrade::HOLD_FILE)
}

// ---- version order -------------------------------------------------------------------------

#[test]
fn version_order_matches_the_apps_rule_with_rehearsals_before_their_release() {
    use Ordering::*;
    for (a, b, want) in [
        ("0.1.0-alpha.4-rc1", "0.1.0-alpha.4", Less),
        ("0.1.0-alpha.4-rc2", "0.1.0-alpha.4-rc10", Less),
        ("0.1.0-alpha.4", "0.1.0-alpha.5", Less),
        ("0.1.0-alpha.3", "0.1.0-alpha.4-rc1", Less),
        ("0.1.0-alpha.4-rc1", "0.1.0-alpha.5-rc1", Less),
        ("0.1.0-alpha.2", "0.1.0", Less),
        ("0.1.0-alpha.10", "0.1.0-beta.1", Less),
        ("0.1.0-alpha.2", "0.1.0-alpha.10", Less),
        ("0.1.9", "0.1.10", Less),
        ("0.1.0-rc2", "0.1.0", Less),
        ("1.2.3", "1.2.3", Equal),
        ("1.2.3+abc", "1.2.3+def", Equal),
        ("0.1.0-alpha.4", "0.1.0-alpha.4-rc3", Greater),
        ("2.0.0", "1.99.99", Greater),
    ] {
        assert_eq!(upgrade::version_order(a, b), want, "{a} vs {b}");
        assert_eq!(upgrade::version_order(b, a), want.reverse(), "{b} vs {a}");
    }
}

// ---- the `update` object -------------------------------------------------------------------

#[test]
fn the_update_object_says_what_an_update_would_do_without_changing_anything() {
    let s = scratch();
    let host = Fake::good();
    // No record: nothing pending, no `from`.
    let u = dry(&s, &host, "1.2.3").json["update"].clone();
    assert_eq!(u["pending"], json!(false), "{u}");
    assert_eq!(u["from"], Value::Null);
    assert_eq!(u["to"], json!("1.2.3"));
    assert_eq!(u["direction"], Value::Null);
    assert_eq!(u["held"], json!(false));

    assert_eq!(
        run_as(&s, &host, "1.2.3", Flags::default(), yes()).code,
        exit::OK
    );
    let u = dry(&s, &host, "1.2.3").json["update"].clone();
    assert_eq!(u["pending"], json!(false), "same programs: {u}");
    assert_eq!(u["from"], json!("1.2.3"));

    let before = programs(&s);
    new_build(&s, "v2");
    let u = dry(&s, &host, "1.3.0").json["update"].clone();
    assert_eq!(
        u,
        json!({"pending": true, "from": "1.2.3", "to": "1.3.0", "direction": "upgrade",
               "interrupted": false, "held": false})
    );
    assert_eq!(
        dry(&s, &host, "1.2.0").json["update"]["direction"],
        json!("downgrade")
    );
    assert_eq!(
        dry(&s, &host, "1.2.3").json["update"]["direction"],
        json!("same_version")
    );
    assert_eq!(programs(&s), before, "a dry run changes nothing");
    // A real run carries it too, worked out before anything ran.
    let out = run_as(&s, &host, "1.3.0", Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(out.json["update"]["pending"], json!(true));
    assert_eq!(out.json["update"]["from"], json!("1.2.3"));
    assert!(
        out.json.get("finish").is_none(),
        "finish only with --upgrade-only"
    );
}

// ---- --upgrade-only: the happy path and its events -----------------------------------------

#[test]
fn upgrade_only_finishes_the_update_with_only_the_upgrade_steps_and_reports_progress() {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    *host.snapshot.borrow_mut() = Some(snap(2, 7));
    let app = installed_with_app(&s, &host);
    let home_names = {
        let mut n = names_in(s.home.path());
        n.sort();
        n
    };
    let old = programs(&s);
    new_build(&s, "v2");

    let (out, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("done", None, None),
        "{}",
        out.json["finish"]
    );
    assert_eq!(out.json["finish"]["from"], json!("1.2.3"));
    assert_eq!(out.json["finish"]["to"], json!("1.3.0"));
    assert_eq!(out.json["finish"]["reason"], Value::Null);
    assert_eq!(out.json["outcome"], json!("done"));
    assert!(out.json.get("only").is_none(), "{}", out.json);
    assert!(
        out.json.get("doctor").is_some(),
        "the doctor report still ends the run"
    );
    // Only the upgrade steps are reported; nothing about shell files, repositories or the app.
    let ids: Vec<&str> = out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "preflight",
            "manifest",
            "upgrade-prep",
            "binaries",
            "shim",
            "service-login",
            "service",
            "upgrade-verify"
        ]
    );
    let calls = host.calls.borrow().clone();
    assert!(
        !calls.iter().any(|c| c.starts_with("quit_app")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("enroll") || c.starts_with("install_app_login")),
        "{calls:?}"
    );
    assert_ne!(programs(&s)[0], old[0], "the programs are replaced");
    assert_eq!(programs(&s)[3], old[3], "the pin is kept");
    let mut names = names_in(s.home.path());
    names.sort();
    assert_eq!(
        names, home_names,
        "nothing new in the home folder (no shell file)"
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.version, "1.3.0");

    // The events: a plan first, then each planned step started and ended in order, and the wait.
    assert_eq!(events[0]["event"], json!("plan"), "{events:?}");
    let planned: Vec<String> = events[0]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let of = planned.len();
    assert_eq!(events[0]["of"], json!(of));
    assert!(
        planned.contains(&"upgrade-prep".to_string())
            && planned.contains(&"upgrade-verify".to_string()),
        "{planned:?}"
    );
    let steps: Vec<&Value> = events.iter().filter(|e| e["event"] == "step").collect();
    assert_eq!(steps.len(), of * 2, "{events:?}");
    for (i, id) in planned.iter().enumerate() {
        let (start, end) = (steps[i * 2], steps[i * 2 + 1]);
        for e in [start, end] {
            assert_eq!(e["n"], json!(i + 1), "{e}");
            assert_eq!(e["of"], json!(of), "{e}");
            assert_eq!(e["id"], json!(id), "{e}");
        }
        assert_eq!(start["state"], json!("started"));
        assert_eq!(end["state"], json!("done"));
    }
    let waiting: Vec<&Value> = events.iter().filter(|e| e["event"] == "waiting").collect();
    assert_eq!(
        waiting,
        [&json!({"event": "waiting", "id": "upgrade-prep", "for": "service_stop"})]
    );
    // No path or name in any event.
    let home = s.home.path().display().to_string();
    for e in &events {
        assert!(
            !e.to_string().contains(&home) && !e.to_string().contains('/'),
            "{e}"
        );
    }

    // Run again: up to date, nothing changed, no events.
    host.calls.borrow_mut().clear();
    let (again, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(again.code, exit::OK, "{}", again.text);
    assert_eq!(result_of(&again).0, "up_to_date");
    assert!(events.is_empty(), "{events:?}");
    assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
}

#[test]
fn upgrade_only_never_touches_the_path_line_even_when_it_would_ask() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    // A shell the person uses, with no Tadpole line yet: a full setup would offer the line.
    let zprofile = s.home.path().join(".zprofile");
    std::fs::write(&zprofile, "# mine\n").unwrap();
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.shell_env = Some("/bin/zsh".into());
    c.flags = Flags {
        add_path_line: false,
        ..finish_flags(&app)
    };
    let out = setup_run(&mut c, yes());
    assert_eq!(result_of(&out).0, "done", "{}", out.text);
    assert_eq!(std::fs::read_to_string(&zprofile).unwrap(), "# mine\n");
    assert!(!out.json["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["id"] == "path-line"));
}

#[test]
fn a_hand_added_tadpole_line_does_not_block_the_finish_and_is_not_adopted() {
    // The owner's case (#869, #902): the Tadpole line is in .zprofile but not in the record. A
    // full setup would want to note it in the record first; finishing an update must not.
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let zprofile = s.home.path().join(".zprofile");
    let text = format!("# mine\n{}\n", super::path_line::Shell::Zsh.line());
    std::fs::write(&zprofile, &text).unwrap();
    let record = s.home.path().join(".tadpole/install.json");
    let before = Manifest::load(&record).unwrap().unwrap();
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.shell_env = Some("/bin/zsh".into());
    c.flags = finish_flags(&app);
    let dry_check = super::path_line::PathLine.check(&c);
    assert!(
        matches!(dry_check, Check::Todo(_)),
        "the case this test is for: {dry_check:?}"
    );
    let out = setup_run(&mut c, yes());
    assert_eq!(result_of(&out).0, "done", "{}", out.text);
    assert_eq!(std::fs::read_to_string(&zprofile).unwrap(), text);
    let after = Manifest::load(&record).unwrap().unwrap();
    assert_eq!(after.path_line, before.path_line, "the line is not adopted");
    assert_eq!(after.shell_records(), before.shell_records());
}

// ---- --upgrade-only: the gates -------------------------------------------------------------

/// Run the finish and check that it stopped at a gate with nothing changed.
fn gated(s: &Scratch, host: &Fake, v: &'static str, flags: Flags, kind: &str) -> Output {
    let before = programs(s);
    host.calls.borrow_mut().clear();
    let (out, events) = run_events(s, host, v, flags);
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("refused_needs_decision", Some(kind), None),
        "{}",
        out.text
    );
    assert!(
        out.json["finish"]["reason"]
            .as_str()
            .unwrap()
            .contains("Nothing was changed"),
        "{}",
        out.json
    );
    assert_eq!(out.json["changed"], json!(false));
    assert!(events.is_empty(), "{events:?}");
    assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
    assert_eq!(programs(s), before, "nothing changed");
    out
}

#[test]
fn upgrade_only_without_an_install_is_not_set_up() {
    let s = scratch();
    let host = Fake::good();
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&Flags::default()));
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("refused_needs_decision", Some("not_set_up"), None)
    );
    assert!(
        !s.home.path().join(".tadpole").exists(),
        "nothing was written"
    );
}

#[test]
fn upgrade_only_refuses_programs_changed_outside_tadpole() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    executable(
        &s.home.path().join(".tadpole/bin/tadpoled"),
        "#!/bin/sh\n# someone else\n",
    );
    let out = gated(
        &s,
        &host,
        "1.3.0",
        finish_flags(&app),
        "changed_outside_tadpole",
    );
    assert!(out.text.contains("bin/tadpoled"), "{}", out.text);
}

#[test]
fn upgrade_only_refuses_a_downgrade() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "old");
    gated(&s, &host, "1.1.0", finish_flags(&app), "downgrade");
}

#[test]
fn upgrade_only_refuses_a_missing_pinned_git_unless_the_person_picks_one() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let conf = s.home.path().join(".tadpole/shimbin/git-shim.conf");
    let pinned = super::steps_files::conf_pin(&std::fs::read_to_string(&conf).unwrap()).unwrap();
    std::fs::remove_file(&pinned).unwrap();
    gated(&s, &host, "1.3.0", finish_flags(&app), "pinned_git_missing");
    // The person picks a Git (here a new one on the fake PATH): the finish goes ahead with it.
    let other = s.bin.path().join("git");
    executable(&other, "#!/bin/sh\n# another real git\n");
    let picked = Flags {
        git: Some(other.display().to_string()),
        ..finish_flags(&app)
    };
    let (out, _) = run_events(&s, &host, "1.3.0", picked);
    assert_eq!(result_of(&out).0, "done", "{}", out.text);
    let text = std::fs::read_to_string(&conf).unwrap();
    assert_eq!(
        super::steps_files::conf_pin(&text).unwrap(),
        other.display().to_string()
    );
}

#[test]
fn upgrade_only_refuses_when_more_than_one_version_is_kept() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    assert_eq!(
        run_as(&s, &host, "1.3.0", app.clone(), yes()).code,
        exit::OK
    );
    // A second kept folder made by hand.
    let prev = s.home.path().join(".tadpole/previous");
    let copy = prev.join("0.9.0");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::copy(prev.join("1.2.3/before.json"), copy.join("before.json")).unwrap();
    new_build(&s, "v3");
    gated(
        &s,
        &host,
        "1.4.0",
        finish_flags(&app),
        "kept_version_blocks",
    );
}

// ---- --upgrade-only: refusals the app retries ------------------------------------------------

#[test]
fn a_worktree_being_created_is_retryable_with_nothing_changed() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let before = programs(&s);
    *host.freeze.borrow_mut() = vec!["a worktree is being created in /r".into()];
    let (out, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("refused_retryable", None, Some("worktree_being_created"))
    );
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(programs(&s), before);
    assert!(!host.calls.borrow().iter().any(|c| c == "stop_service"));
}

#[test]
fn a_service_that_will_not_stop_is_retryable_with_nothing_replaced() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let before = programs(&s);
    host.stop_fails.set(true);
    let (out, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("refused_retryable", None, Some("service_did_not_stop")),
        "{}",
        out.json
    );
    assert_eq!(programs(&s), before);
    let failed: Vec<&Value> = events.iter().filter(|e| e["state"] == "failed").collect();
    assert_eq!(failed.len(), 1, "{events:?}");
    assert_eq!(failed[0]["id"], json!("upgrade-prep"));
}

#[test]
fn another_setup_holding_the_record_is_retryable() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let before = programs(&s);
    let held = super::manifest::lock(s.home.path()).unwrap();
    let (out, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    drop(held);
    assert_eq!(
        result_of(&out),
        ("refused_retryable", None, Some("another_setup_running")),
        "{}",
        out.text
    );
    assert!(
        events.is_empty(),
        "the plan comes only once the lock is held: {events:?}"
    );
    assert_eq!(programs(&s), before);
}

// ---- --upgrade-only: failures ----------------------------------------------------------------

#[test]
fn a_failure_before_any_program_is_replaced_starts_the_old_service_again() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    let before = programs(&s);
    assert!(host.answers.get(), "the old service runs");
    // `previous` cannot be made: a file stands where the folder goes.
    std::fs::write(s.home.path().join(".tadpole/previous"), "in the way").unwrap();
    host.calls.borrow_mut().clear();
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("failed_before_replace", None, None),
        "{}",
        out.json
    );
    assert_eq!(out.json["finish"]["service_restarted"], json!(true));
    assert!(
        detail_of(&out, "upgrade-prep").contains("the old service was started again"),
        "{}",
        out.text
    );
    assert_eq!(programs(&s), before, "nothing was replaced");
    let calls = host.calls.borrow().clone();
    let daemon = s.home.path().join(".tadpole/bin/tadpoled");
    let stop = calls
        .iter()
        .position(|c| c == "stop_service")
        .expect("stopped");
    let start = calls
        .iter()
        .position(|c| *c == format!("start_plain {}", daemon.display()))
        .expect("the OLD service was started again");
    assert!(stop < start, "{calls:?}");
    assert!(host.answers.get());
}

#[test]
fn the_old_service_is_started_again_for_a_terminal_upgrade_too() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    std::fs::write(s.home.path().join(".tadpole/previous"), "in the way").unwrap();
    let out = run_as(&s, &host, "1.3.0", app, yes());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text.contains("the old service was started again"),
        "{}",
        out.text
    );
    assert!(host.answers.get());
}

#[test]
fn a_restart_that_fails_is_reported_as_not_restarted() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    std::fs::write(s.home.path().join(".tadpole/previous"), "in the way").unwrap();
    host.fail_next_start.set(true);
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&out).0, "failed_before_replace", "{}", out.text);
    assert_eq!(out.json["finish"]["service_restarted"], json!(false));
    assert!(
        detail_of(&out, "upgrade-prep").contains("could not be started again"),
        "{}",
        out.text
    );
}

#[test]
fn a_failed_check_after_the_programs_were_replaced_is_failed_after_replace() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    *host.doctor_failing.borrow_mut() = vec!["the service is not happy".into()];
    let (out, events) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(
        result_of(&out),
        ("failed_after_replace", None, None),
        "{}",
        out.json
    );
    assert!(out.json["finish"]["reason"]
        .as_str()
        .unwrap()
        .contains("tadpole setup --rollback"));
    assert_eq!(
        events.last().unwrap()["state"],
        json!("failed"),
        "{events:?}"
    );
    assert_eq!(events.last().unwrap()["id"], json!("upgrade-verify"));
    // The same command again finishes it once the cause is gone.
    host.doctor_failing.borrow_mut().clear();
    let (again, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&again).0, "done", "{}", again.text);
}

// ---- the hold after a rollback, and --rollback --keep-app ------------------------------------

#[test]
fn a_rollback_from_the_app_keeps_it_open_and_holds_the_update_until_the_person_chooses() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    let old = programs(&s);
    new_build(&s, "v2");
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&out).0, "done", "{}", out.text);

    // "Go back to 1.2.3": --rollback --keep-app --yes from the bundle's helper.
    host.calls.borrow_mut().clear();
    let back = run_as(
        &s,
        &host,
        "1.3.0",
        Flags {
            rollback: true,
            keep_app: true,
            ..app.clone()
        },
        yes(),
    );
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert_eq!(back.json["outcome"], json!("rolled_back"));
    assert_eq!(back.json["held"], json!(true));
    assert!(
        back.text
            .contains("will not update its programs to version 1.3.0 again by itself"),
        "{}",
        back.text
    );
    let calls = host.calls.borrow().clone();
    assert!(
        !calls.iter().any(|c| c.starts_with("quit_app")),
        "the app is not asked to quit: {calls:?}"
    );
    assert_eq!(programs(&s), old);
    let hold: Value =
        serde_json::from_str(&std::fs::read_to_string(hold_file(&s)).unwrap()).unwrap();
    assert_eq!(hold["schema"], json!(1));
    assert_eq!(hold["rolled_back_from"], json!("1.3.0"));
    assert_eq!(hold["rolled_back_to"], json!("1.2.3"));
    assert!(hold["at"].as_str().unwrap().ends_with('Z'));

    // The next launch: pending, but held, and the finish stops for the person.
    let u = dry(&s, &host, "1.3.0").json["update"].clone();
    assert_eq!(
        (u["pending"].clone(), u["held"].clone()),
        (json!(true), json!(true)),
        "{u}"
    );
    gated(
        &s,
        &host,
        "1.3.0",
        finish_flags(&app),
        "held_after_rollback",
    );
    // A newer helper is not held.
    assert_eq!(dry(&s, &host, "1.4.0").json["update"]["held"], json!(false));

    // "Update now": --release-hold takes the hold away and finishes.
    let (now, _) = run_events(
        &s,
        &host,
        "1.3.0",
        Flags {
            release_hold: true,
            ..finish_flags(&app)
        },
    );
    assert_eq!(result_of(&now).0, "done", "{}", now.text);
    assert!(!hold_file(&s).exists());
    assert_eq!(dry(&s, &host, "1.3.0").json["update"]["held"], json!(false));
}

#[test]
fn a_rollback_without_keep_app_still_asks_the_app_to_quit_and_a_terminal_setup_clears_the_hold() {
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    assert_eq!(
        run_as(&s, &host, "1.3.0", app.clone(), yes()).code,
        exit::OK
    );
    host.calls.borrow_mut().clear();
    let back = run_as(
        &s,
        &host,
        "1.3.0",
        Flags {
            rollback: true,
            ..app.clone()
        },
        yes(),
    );
    assert_eq!(back.code, exit::OK, "{}", back.text);
    assert!(host
        .calls
        .borrow()
        .iter()
        .any(|c| c.starts_with("quit_app")));
    assert!(hold_file(&s).exists());
    // A plain `tadpole setup` in Terminal is the person's choice: it upgrades and clears the hold.
    let out = run_as(&s, &host, "1.3.0", app, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!hold_file(&s).exists());
}

#[test]
fn going_back_after_a_finish_that_failed_after_replacing_still_holds_the_version_left() {
    // Review of #910: after `failed_after_replace` the record still names the OLD version (it moves
    // forward only in upgrade-verify), so the hold must name the version from the kept record.
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    let old = programs(&s);
    new_build(&s, "v2");
    *host.doctor_failing.borrow_mut() = vec!["the service is not happy".into()];
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&out).0, "failed_after_replace", "{}", out.text);
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(m.version, "1.2.3", "the case this test is for");

    // "Go back to 1.2.3" from the failure state.
    let back = run_as(
        &s,
        &host,
        "1.3.0",
        Flags {
            rollback: true,
            keep_app: true,
            ..app.clone()
        },
        yes(),
    );
    assert_eq!(back.json["outcome"], json!("rolled_back"), "{}", back.text);
    assert_eq!(programs(&s), old);
    let hold: Value =
        serde_json::from_str(&std::fs::read_to_string(hold_file(&s)).unwrap()).unwrap();
    assert_eq!(hold["rolled_back_from"], json!("1.3.0"), "{hold}");
    assert_eq!(hold["rolled_back_to"], json!("1.2.3"), "{hold}");
    assert!(
        back.text.contains("version 1.3.0 again by itself"),
        "{}",
        back.text
    );

    // The next launch does not re-apply 1.3.0 by itself.
    host.doctor_failing.borrow_mut().clear();
    assert_eq!(dry(&s, &host, "1.3.0").json["update"]["held"], json!(true));
    gated(
        &s,
        &host,
        "1.3.0",
        finish_flags(&app),
        "held_after_rollback",
    );
}

#[test]
fn a_missing_recorded_program_is_not_up_to_date_but_a_decision() {
    // Review of #910: a recorded install whose `tadpoled` is gone must not read as up to date.
    for (v, build) in [("1.3.0", true), ("1.2.3", false)] {
        let s = scratch();
        let host = Fake::good();
        let app = installed_with_app(&s, &host);
        if build {
            new_build(&s, "v2");
        }
        let daemon = s.home.path().join(".tadpole/bin/tadpoled");
        std::fs::remove_file(&daemon).unwrap();
        let u = dry(&s, &host, v).json["update"].clone();
        assert_eq!(u["pending"], json!(true), "{v}: {u}");
        host.calls.borrow_mut().clear();
        let (out, events) = run_events(&s, &host, v, finish_flags(&app));
        assert_eq!(out.code, exit::REFUSED, "{v}: {}", out.text);
        assert_eq!(
            result_of(&out),
            (
                "refused_needs_decision",
                Some("changed_outside_tadpole"),
                None
            ),
            "{v}: {}",
            out.json
        );
        assert!(
            out.text.contains("bin/tadpoled") && out.text.contains("missing"),
            "{}",
            out.text
        );
        assert!(
            events.is_empty() && host.calls.borrow().is_empty(),
            "{events:?}"
        );
        assert!(!daemon.exists(), "nothing was put back by itself");
    }
}

#[test]
fn upgrade_only_never_offers_a_new_login_agent_even_in_a_terminal() {
    // Review of #910: the person never chose the service login agent. An interactive
    // `--upgrade-only` without `--yes` must not ask for it, let alone add it.
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    assert!(host.agent.borrow().is_none(), "no login agent was chosen");
    new_build(&s, "v2");
    let asked: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let mut yes_to_all = |q: &str| {
        asked.borrow_mut().push(q.to_string());
        Ok(true)
    };
    let mut c = ctx(&s, &host);
    c.version = "1.3.0";
    c.flags = Flags {
        keep_app: true,
        upgrade_only: true,
        ..app.clone()
    };
    let out = run(
        &mut c,
        Options {
            dry_run: false,
            yes: false,
        },
        true,
        &mut yes_to_all,
    )
    .unwrap();
    assert_eq!(result_of(&out).0, "done", "{}", out.text);
    let asked = asked.into_inner();
    assert_eq!(
        asked,
        ["Make these changes? [y/N] "],
        "only the overall question: {asked:?}"
    );
    assert_eq!(status_of(&out, "service-login"), "skipped", "{}", out.text);
    assert!(
        !host
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("install_agent")),
        "{:?}",
        host.calls.borrow()
    );
    let m = Manifest::load(&s.home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(
        m.agents.is_empty(),
        "no login agent recorded: {:?}",
        m.agents
    );
}

#[test]
fn a_hold_that_cannot_be_removed_leaves_the_upgrade_unverified_and_a_rerun_finishes_it() {
    // Review of #910: the hold is removed BEFORE the version moves forward and before the kept
    // record says "verified", so a failure there leaves a state the next run finishes.
    let s = scratch();
    let host = Fake::good();
    let app = installed_with_app(&s, &host);
    new_build(&s, "v2");
    // A folder where the hold file goes: it cannot be removed as a file (and is not read as a hold).
    let hold = hold_file(&s);
    std::fs::create_dir_all(hold.join("x")).unwrap();
    let (out, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&out).0, "failed_after_replace", "{}", out.text);
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    let record = s.home.path().join(".tadpole/install.json");
    assert_eq!(Manifest::load(&record).unwrap().unwrap().version, "1.2.3");
    let kept: Value = serde_json::from_str(
        &std::fs::read_to_string(s.home.path().join(".tadpole/previous/1.2.3/before.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        kept["verified"],
        json!(false),
        "not marked verified: {kept}"
    );
    // Once the hold can go, the same command finishes it: the version moves forward.
    std::fs::remove_dir_all(&hold).unwrap();
    let (again, _) = run_events(&s, &host, "1.3.0", finish_flags(&app));
    assert_eq!(result_of(&again).0, "done", "{}", again.text);
    assert_eq!(Manifest::load(&record).unwrap().unwrap().version, "1.3.0");
}
