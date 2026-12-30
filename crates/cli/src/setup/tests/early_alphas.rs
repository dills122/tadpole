//! Rollback to 0.1.0-alpha.1, alpha.2 and alpha.3 is gone (owner decision 2026-12-30, S147): it
//! refuses with nothing changed and says how to install that version again. Updating from them,
//! and rolling back to alpha.4 and later, work as before.

use super::*;
use std::collections::BTreeMap;

const EARLY: [&str; 3] = ["0.1.0-alpha.1", "0.1.0-alpha.2", "0.1.0-alpha.3"];
const NOW: &str = "0.1.0-alpha.9";

/// Every file under `dir`, with its bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                todo.push(e.path());
            } else {
                out.insert(e.path(), bytes(&e.path()));
            }
        }
    }
    out
}

/// `from` installed, with saved service state, and the programs of `NOW` ready to be placed.
fn ready_to_update(from: &'static str) -> (Scratch, Fake) {
    let s = scratch();
    let host = Fake::good();
    put_state(&s);
    let mut c = ctx(&s, &host);
    c.version = from;
    c.manifest = Manifest::new(from, UNIX_EPOCH);
    let out = setup_run(&mut c, yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(installed_manifest(&s).version, from);
    new_build(&s, "v2");
    (s, host)
}

fn updated_from(from: &'static str) -> (Scratch, Fake) {
    let (s, host) = ready_to_update(from);
    let out = run_as(&s, &host, NOW, Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
    host.calls.borrow_mut().clear();
    (s, host)
}

fn rollback_flags() -> Flags {
    Flags {
        rollback: true,
        ..Flags::default()
    }
}

/// The text says how to install `version` again, and never sends the person to `--rollback`.
fn assert_reinstall(text: &str, version: &str) {
    for part in [
        "`~/.tadpole/bin/tadpole uninstall`".to_string(),
        // Uninstall deletes the only copy of the service's data from before the update.
        format!("~/.tadpole/previous/{version}/state"),
        format!("Tadpole-{version}.dmg"),
        format!("https://github.com/dills122/tadpole/releases/tag/v{version}"),
    ] {
        assert!(text.contains(&part), "missing {part}: {text}");
    }
    assert!(!text.contains("setup --rollback"), "{text}");
}

#[test]
fn rollback_to_an_early_alpha_refuses_with_nothing_stopped_or_changed() {
    for from in EARLY {
        let (s, host) = updated_from(from);
        let before = tree(s.home.path());
        for (dry_run, restore_state) in [(true, false), (false, false), (false, true)] {
            let flags = Flags {
                restore_state,
                ..rollback_flags()
            };
            let out = run_as(&s, &host, NOW, flags, Options { yes: true, dry_run });
            assert_eq!(out.code, exit::REFUSED, "{from}: {}", out.text);
            assert_reinstall(&out.text, from);
            assert!(out.text.contains("Nothing was changed."), "{}", out.text);
            assert_eq!(out.json["outcome"], "refused");
            assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
            assert!(host.answers.get(), "the service still runs");
            assert!(tree(s.home.path()) == before, "{from}: a file changed");
        }
    }
}

#[test]
fn a_failed_check_after_an_update_from_an_early_alpha_says_how_to_install_it_again() {
    for from in EARLY {
        // `tadpole doctor` has a failing line.
        let (s, host) = ready_to_update(from);
        *host.doctor_failing.borrow_mut() = vec!["registry: cannot be read".into()];
        let out = run_as(&s, &host, NOW, Flags::default(), yes());
        assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
        assert!(out.text.contains("registry: cannot be read"));
        assert_reinstall(&out.text, from);

        // The numbers differ, in the automatic finish the app runs.
        let (s, host) = ready_to_update(from);
        *host.snapshot.borrow_mut() = Some(snap(2, 7));
        *host.snapshot_after_stop.borrow_mut() = Some(snap(2, 6));
        let out = run_as(&s, &host, NOW, automatic(), yes());
        assert_eq!(out.json["finish"]["result"], "failed_after_replace");
        assert_reinstall(out.json["finish"]["reason"].as_str().unwrap(), from);

        // Installed without the service, so not checked.
        let (s, host) = ready_to_update(from);
        let flags = Flags {
            no_service: true,
            ..Flags::default()
        };
        let out = run_as(&s, &host, NOW, flags, yes());
        assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
        assert_reinstall(&out.text, from);
    }
}

fn automatic() -> Flags {
    Flags {
        upgrade_only: true,
        keep_app: true,
        ..Flags::default()
    }
}

/// `text` sends the person to this version's own `setup` before it says anything about uninstall.
fn assert_setup_first(s: &Scratch, text: &str) {
    let setup = format!("`{}/tadpole setup`", s.src.path().display());
    let at = |part: &str| {
        text.find(part)
            .unwrap_or_else(|| panic!("no {part}: {text}"))
    };
    assert!(at(&setup) < at("tadpole uninstall`"), "{text}");
}

/// The way back does not depend on which step failed: the app shows this reason and no button.
#[test]
fn an_update_from_an_early_alpha_that_fails_at_another_step_says_how_to_install_it_again() {
    for flags in [Flags::default(), automatic()] {
        for from in EARLY {
            let (s, host) = ready_to_update(from);
            // The first run, then a second try: both stop because the new service does not start.
            for _ in 0..2 {
                host.fail_next_start.set(true);
                let out = run_as(&s, &host, NOW, flags.clone(), yes());
                assert_eq!(status_of(&out, "service"), "failed", "{}", out.text);
                assert_reinstall(&out.text, from);
                if flags.upgrade_only {
                    assert_eq!(out.json["finish"]["result"], "failed_after_replace");
                    assert_reinstall(out.json["finish"]["reason"].as_str().unwrap(), from);
                }
            }
        }
        // Setup goes back to alpha.4, and a first install has nothing to go back to.
        let (s, host) = ready_to_update("0.1.0-alpha.4");
        host.fail_next_start.set(true);
        let out = run_as(&s, &host, NOW, flags, yes());
        assert_eq!(status_of(&out, "service"), "failed", "{}", out.text);
        assert!(!out.text.contains("does not go back"), "{}", out.text);
    }
}

/// An older build went back to alpha.3 after its own update failed, so alpha.3 is installed and
/// works. A new update that stops before it replaces anything must not say to install it again.
#[test]
fn an_early_alpha_that_is_installed_again_is_not_something_to_reinstall() {
    let from = "0.1.0-alpha.3";
    let (s, host) = updated_from(from);
    let kept = s.home.path().join(".tadpole/previous").join(from);
    for rel in ["bin/tadpole", "bin/tadpoled", "shimbin/git"] {
        let to = s.home.path().join(".tadpole").join(rel);
        steps_files::copy_checked(&kept.join(rel), &to, 0o755).unwrap();
    }
    // `install.json` as that rollback left it, and its marks in the kept record.
    let path = s.home.path().join(".tadpole/install.json");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    m.version = from.into();
    for f in &mut m.files {
        f.sha256 = steps_files::sha_of(Path::new(&f.path)).unwrap();
    }
    m.save(&path).unwrap();
    let mut record = before_record(&s, from);
    record["verified"] = json!(false);
    record["rolled_back"] = json!(true);
    std::fs::write(kept.join("before.json"), record.to_string()).unwrap();
    host.stop_fails.set(true);
    let out = run_as(&s, &host, NOW, Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-prep"), "failed", "{}", out.text);
    assert!(!out.text.contains("does not go back"), "{}", out.text);
}

/// Uninstall leaves a program that is not the recorded one, so a half replaced pair has to be
/// made whole first.
#[test]
fn an_update_that_stops_between_two_programs_says_to_finish_it_before_uninstall() {
    use std::os::unix::fs::PermissionsExt;
    let (s, host) = ready_to_update("0.1.0-alpha.3");
    let unreadable = std::fs::Permissions::from_mode(0o111);
    std::fs::set_permissions(s.src.path().join("tadpoled"), unreadable).unwrap();
    let out = run_as(&s, &host, NOW, automatic(), yes());
    assert_eq!(status_of(&out, "binaries"), "failed", "{}", out.text);
    let bin = s.home.path().join(".tadpole/bin");
    assert_eq!(
        bytes(&bin.join("tadpole")),
        bytes(&s.src.path().join("tadpole"))
    );
    let reason = out.json["finish"]["reason"].as_str().unwrap();
    assert_reinstall(reason, "0.1.0-alpha.3");
    assert_setup_first(&s, reason);
}

/// An older build's rollback to alpha.3 stopped part way: the installed `tadpole` may be
/// alpha.3's, which refuses to uninstall a record it does not know.
#[test]
fn rollback_after_a_stopped_one_to_an_early_alpha_says_to_go_forward_first() {
    for replaced in [
        &["bin/tadpole"][..],
        &["bin/tadpole", "bin/tadpoled", "shimbin/git"][..],
    ] {
        let from = "0.1.0-alpha.3";
        let (s, host) = updated_from(from);
        let tad = s.home.path().join(".tadpole");
        let kept = tad.join("previous").join(from);
        let mut record = before_record(&s, from);
        record["rolling_back"] = json!(true);
        std::fs::write(kept.join("before.json"), record.to_string()).unwrap();
        for rel in replaced {
            steps_files::copy_checked(&kept.join(rel), &tad.join(rel), 0o755).unwrap();
        }
        let before = tree(s.home.path());
        let out = run_as(&s, &host, NOW, rollback_flags(), yes());
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert_reinstall(&out.text, from);
        assert_setup_first(&s, &out.text);
        assert!(host.calls.borrow().is_empty(), "{:?}", host.calls.borrow());
        assert!(tree(s.home.path()) == before, "a file changed");
    }
}

/// A stop between moving `install.json` forward and marking the kept record as checked leaves a
/// complete install. The next update keeps it, as it does when the kept version is a later one.
#[test]
fn a_complete_version_is_kept_even_when_the_early_alpha_before_it_was_never_marked_checked() {
    for flags in [Flags::default(), automatic()] {
        let from = "0.1.0-alpha.3";
        let (s, host) = updated_from(from);
        let mut record = before_record(&s, from);
        record["verified"] = json!(false);
        let kept = s.home.path().join(".tadpole/previous").join(from);
        std::fs::write(kept.join("before.json"), record.to_string()).unwrap();
        let complete = old_install(&s);
        new_build(&s, "v3");
        let out = run_as(&s, &host, "0.1.0-alpha.10", flags, yes());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(names_in(&s.home.path().join(".tadpole/previous")), [NOW]);
        let back = run_as(&s, &host, "0.1.0-alpha.10", rollback_flags(), yes());
        assert_eq!(back.json["outcome"], "rolled_back", "{}", back.text);
        assert_eq!(
            bytes(&s.home.path().join(".tadpole/bin/tadpoled")),
            complete.tadpoled
        );
    }
}

#[test]
fn uninstall_says_that_the_data_kept_from_before_the_update_goes_too() {
    let plan = |s: &Scratch, host: &Fake| {
        let out = crate::uninstall::run(
            &crate::uninstall::Env {
                home: s.home.path().to_owned(),
                services: host,
                purger: &NoPurge,
            },
            crate::uninstall::Options {
                dry_run: true,
                ..Default::default()
            },
            false,
            &mut no_questions(),
        )
        .unwrap();
        detail_of(&out, "record").to_string()
    };
    let (s, host) = ready_to_update("0.1.0-alpha.3");
    assert!(!plan(&s, &host).contains("previous"), "nothing is kept yet");
    let out = run_as(&s, &host, NOW, Flags::default(), yes());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let text = plan(&s, &host);
    assert!(text.contains("~/.tadpole/previous"), "{text}");
    assert!(text.contains("service's data"), "{text}");
}

#[test]
fn the_reinstall_step_can_start_after_a_failed_update_even_when_the_service_is_down() {
    let (s, host) = ready_to_update("0.1.0-alpha.3");
    *host.doctor_failing.borrow_mut() = vec!["registry: cannot be read".into()];
    let out = run_as(&s, &host, NOW, Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    host.answers.set(false);
    let out = crate::uninstall::run(
        &crate::uninstall::Env {
            home: s.home.path().to_owned(),
            services: &host,
            purger: &NoPurge,
        },
        crate::uninstall::Options {
            yes: true,
            ..Default::default()
        },
        false,
        &mut no_questions(),
    )
    .unwrap();
    assert_eq!(out.code, exit::OK, "{}", out.text);
    // No record is left for the old setup to stumble over, and the list of repositories stays.
    assert!(!s.home.path().join(".tadpole").exists());
    let state = s.home.path().join("Library/Application Support/Tadpole");
    assert_eq!(bytes(&state.join("registry.db")), b"registry v1");
}

#[test]
fn alpha4_still_rolls_back_and_a_failed_update_from_it_still_says_so() {
    let from = "0.1.0-alpha.4";
    let (s, host) = ready_to_update(from);
    let old = old_install(&s);
    *host.doctor_failing.borrow_mut() = vec!["registry: cannot be read".into()];
    let out = run_as(&s, &host, NOW, Flags::default(), yes());
    assert_eq!(status_of(&out, "upgrade-verify"), "failed", "{}", out.text);
    assert!(
        out.text
            .contains("Run `tadpole setup --rollback` to put version 0.1.0-alpha.4 back."),
        "{}",
        out.text
    );
    host.doctor_failing.borrow_mut().clear();
    let back = run_as(&s, &host, NOW, rollback_flags(), yes());
    assert_eq!(back.json["outcome"], "rolled_back", "{}", back.text);
    let tad = s.home.path().join(".tadpole");
    assert_eq!(bytes(&tad.join("bin/tadpole")), old.tadpole);
    assert_eq!(bytes(&tad.join("bin/tadpoled")), old.tadpoled);
    assert_eq!(bytes(&tad.join("shimbin/git")), old.shim);
    assert_eq!(installed_manifest(&s).version, from);
}

#[test]
fn an_update_from_an_early_alpha_goes_through_and_so_does_the_next_one() {
    for from in EARLY {
        let (s, host) = updated_from(from);
        assert_eq!(installed_manifest(&s).version, NOW);
        assert_eq!(before_record(&s, from)["verified"], true);
        new_build(&s, "v3");
        let out = run_as(&s, &host, "0.1.0-alpha.10", Flags::default(), yes());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(names_in(&s.home.path().join(".tadpole/previous")), [NOW]);
    }
}

/// A rollback to alpha.3 that an older build began and that stopped between two programs. It
/// cannot be finished any more, so setup goes forward: over the mixed programs, never keeping
/// them as a version to go back to.
#[test]
fn a_stopped_rollback_to_an_early_alpha_is_repaired_by_going_forward() {
    for (verified, flags) in [
        (json!(true), Flags::default()),
        (json!(true), automatic()),
        (json!("skipped"), Flags::default()),
        (json!(false), automatic()),
    ] {
        let from = "0.1.0-alpha.3";
        let (s, host) = updated_from(from);
        let tad = s.home.path().join(".tadpole");
        let kept = tad.join("previous").join(from);
        let mut record = before_record(&s, from);
        record["verified"] = verified;
        record["rolling_back"] = json!(true);
        std::fs::write(kept.join("before.json"), record.to_string()).unwrap();
        steps_files::copy_checked(&kept.join("bin/tadpole"), &tad.join("bin/tadpole"), 0o755)
            .unwrap();
        host.answers.set(false);
        let old = tree(&kept.join("bin"));

        let out = run_as(&s, &host, NOW, flags, yes());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(status_of(&out, "upgrade-verify"), "done", "{}", out.text);
        for name in ["tadpole", "tadpoled"] {
            assert_eq!(
                bytes(&tad.join("bin").join(name)),
                bytes(&s.src.path().join(name))
            );
        }
        assert_eq!(names_in(&tad.join("previous")), [from]);
        assert!(tree(&kept.join("bin")) == old, "the kept copy is as it was");
        let record = before_record(&s, from);
        assert_eq!(record["verified"], true);
        assert!(record.get("rolling_back").is_none(), "{record}");
        assert_eq!(installed_manifest(&s).version, NOW);
        // Nothing is left to do.
        let again = run_as(&s, &host, NOW, Flags::default(), yes());
        assert_eq!(again.json["changed"], false, "{}", again.text);
    }
}

#[test]
fn doctor_and_an_older_app_do_not_offer_a_rollback_to_an_early_alpha() {
    // An app older than the programs, with alpha.3 kept.
    let (s, host) = updated_from("0.1.0-alpha.3");
    new_build(&s, "v0");
    let out = run_as(&s, &host, "0.1.0-alpha.8", automatic(), yes());
    assert_eq!(out.json["finish"]["needs_attention_kind"], "downgrade");
    assert_reinstall(
        out.json["finish"]["reason"].as_str().unwrap(),
        "0.1.0-alpha.3",
    );

    // Doctor: the app is newer than the installed programs.
    for (installed, offers) in [("0.1.0-alpha.3", false), ("0.1.0-alpha.4", true)] {
        let (s, _host) = ready_to_update(installed);
        let app = s.home.path().join("Applications/Tadpole.app");
        std::fs::create_dir_all(app.join("Contents/Helpers")).unwrap();
        for name in ["tadpole", "tadpoled"] {
            executable(
                &app.join("Contents/Helpers").join(name),
                "#!/bin/sh\n# new\n",
            );
        }
        let path = s.home.path().join(".tadpole/install.json");
        let mut m = Manifest::load(&path).unwrap().unwrap();
        m.app_path = Some(app.display().to_string());
        m.save(&path).unwrap();
        let line = upgrade::programs_differ(s.home.path()).unwrap();
        assert!(line.contains("/tadpole setup`"), "{line}");
        assert_eq!(line.contains("setup --rollback"), offers, "{line}");
    }
}

#[test]
fn retiring_a_kept_early_alpha_does_not_promise_a_rollback() {
    let (s, host) = updated_from("0.1.0-alpha.2");
    let flags = Flags {
        retire_rollback: true,
        ..Flags::default()
    };
    let out = run_as(&s, &host, NOW, flags, dry_options());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!out.text.contains("restores"), "{}", out.text);
    assert!(!out.text.contains("setup --rollback"), "{}", out.text);
}

/// The mark of a rollback that stopped before it replaced anything means nothing any more. One
/// that left mixed programs still has to be repaired first, by going forward.
#[test]
fn retiring_a_kept_early_alpha_waits_only_for_mixed_programs() {
    for mixed in [false, true] {
        let from = "0.1.0-alpha.3";
        let (s, host) = updated_from(from);
        let tad = s.home.path().join(".tadpole");
        let kept = tad.join("previous").join(from);
        let mut record = before_record(&s, from);
        record["rolling_back"] = json!(true);
        std::fs::write(kept.join("before.json"), record.to_string()).unwrap();
        if mixed {
            steps_files::copy_checked(&kept.join("bin/tadpole"), &tad.join("bin/tadpole"), 0o755)
                .unwrap();
        }
        let flags = Flags {
            retire_rollback: true,
            ..Flags::default()
        };
        let out = run_as(&s, &host, NOW, flags, yes());
        assert_eq!(kept.exists(), mixed, "{}", out.text);
        assert!(!out.text.contains("setup --rollback"), "{}", out.text);
    }
}

#[test]
fn only_the_three_early_alphas_count_as_early() {
    for v in EARLY {
        assert_eq!(upgrade::early_alpha(v), Some(v));
        assert_eq!(upgrade::early_alpha(&format!("{v}-rc2")), Some(v));
        assert_eq!(upgrade::early_alpha(&format!("{v}+build.7")), Some(v));
        assert_eq!(upgrade::early_alpha(&format!("{v}-rc1+build.7")), Some(v));
    }
    for v in [
        "0.0.0",
        "0.1.0",
        "0.1.0-alpha.4",
        "0.1.0-alpha.4-rc1",
        "0.1.0-alpha.10",
        "0.1.0-alpha.30",
        "0.1.0-alpha.3-rc",
        "0.1.0-alpha.3-rcx",
        "0.1.1-alpha.1",
        "1.0.0-alpha.2",
        "",
    ] {
        assert_eq!(upgrade::early_alpha(v), None, "{v}");
    }
}
