use super::journal::{Boundary, FAIL};
use super::*;
use crate::setup::manifest::FileEntry;
use crate::setup::shell_inventory::tests::fixture;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::time::UNIX_EPOCH;

fn installed(home: &Path) -> Sources {
    let sources = fixture(home);
    let mut manifest = Manifest::new("reader", UNIX_EPOCH);
    let path = home.join(".tadpole");
    fs::create_dir_all(path.join("shimbin")).unwrap();
    fs::create_dir_all(path.join("bin")).unwrap();
    fs::write(
        path.join("bin/tadpole"),
        b"Tadpole:install.json:shell-records:v2",
    )
    .unwrap();
    let git = home.join("bin/git");
    fs::write(&git, b"fake real git").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    for (name, body) in [
        ("git", "shim".to_string()),
        ("git-shim.conf", format!("real_git = {}\n", git.display())),
    ] {
        let file = path.join("shimbin").join(name);
        fs::write(&file, &body).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        manifest.files.push(FileEntry {
            path: file.display().to_string(),
            sha256: sha256::hex(body.as_bytes()),
        });
    }
    manifest.save(&path.join("install.json")).unwrap();
    sources
}

fn preview(h: &Path, s: &Sources, operation: Operation, selection: Selection) -> Plan {
    Plan::read(h, s, operation, selection).unwrap()
}

fn load(h: &Path) -> Manifest {
    Manifest::load(&h.join(".tadpole/install.json"))
        .unwrap()
        .unwrap()
}

#[test]
fn stale_file_two_or_pin_blocks_the_whole_batch() {
    for change in ["contents", "replace", "pin", "earlier", "parents"] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let s = installed(h);
        fs::write(h.join(".profile"), b"mine").unwrap();
        fs::write(h.join(".zprofile"), b"# before").unwrap();
        let p = preview(h, &s, Operation::Setup, Selection::All);
        match change {
            "contents" => fs::write(h.join(".zprofile"), b"# after").unwrap(),
            "replace" => {
                fs::rename(h.join(".zprofile"), h.join("old")).unwrap();
                fs::write(h.join(".zprofile"), b"# before").unwrap();
            }
            "pin" => fs::write(
                h.join(".tadpole/shimbin/git-shim.conf"),
                b"real_git = /elsewhere",
            )
            .unwrap(),
            "earlier" => fs::write(h.join(".bash_login"), b"").unwrap(),
            _ => symlink("bin", h.join(".config")).unwrap(),
        }
        let before = load(h);
        assert!(
            p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
                .is_err(),
            "{change}"
        );
        assert_eq!(load(h), before);
        assert_eq!(fs::read(h.join(".profile")).unwrap(), b"mine");
        assert!(!h.join(".config/fish/config.fish").exists());
    }
}

#[test]
fn declining_one_does_not_affect_the_other_or_adopt_an_external_marker() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let fish = Shell::Fish.file(h);
    fs::create_dir_all(fish.parent().unwrap()).unwrap();
    let before = format!("{}\n", Shell::Fish.line());
    fs::write(&fish, &before).unwrap();
    let p = preview(
        h,
        &s,
        Operation::Setup,
        Selection::Named(vec![Shell::Zsh, Shell::Bash, Shell::Fish]),
    );
    let mut questions = vec![];
    p.apply(
        h,
        &s,
        Consent::Ask(&mut |q| {
            assert!(q.contains("[y/N]"));
            questions.push(q.to_string());
            Ok(q.contains(".zprofile"))
        }),
    )
    .unwrap();
    assert!(!h.join(".bash_profile").exists());
    assert_eq!(fs::read_to_string(&fish).unwrap(), before);
    assert_eq!(
        fs::read_to_string(h.join(".zprofile")).unwrap(),
        format!("{}\n", Shell::Zsh.line())
    );
    assert_eq!(load(h).shell_records().lines.len(), 1);
    assert!(questions.len() >= 2);
}

#[test]
fn shared_claims_and_separators_survive_scoped_undo() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let original = b"\xff\r\n# mine";
    fs::write(h.join(".zprofile"), original).unwrap();
    let run = |operation, shells| {
        let p = preview(h, &s, operation, Selection::Named(shells));
        p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
            .unwrap();
    };
    run(Operation::Setup, vec![Shell::Fish]);
    run(
        Operation::Launcher("cursor".into(), true),
        vec![Shell::Fish, Shell::Zsh],
    );
    run(
        Operation::Launcher("vscode".into(), false),
        vec![Shell::Zsh],
    );
    run(
        Operation::Undo("cursor".into()),
        vec![Shell::Fish, Shell::Zsh],
    );
    assert!(Shell::Fish.file(h).exists());
    assert!(fs::read(h.join(".zprofile"))
        .unwrap()
        .ends_with(format!("{}\n", Shell::Zsh.line()).as_bytes()));
    run(Operation::Undo("vscode".into()), vec![Shell::Zsh]);
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), original);
    assert!(Shell::Fish.file(h).exists());
    assert!(load(h).shell_records().launchers.is_empty());
}

#[test]
fn disk_full_on_file_two_preserves_first_and_never_resumes_file_three() {
    for boundary in [
        Boundary::Intent,
        Boundary::Synced,
        Boundary::Published,
        Boundary::Committed,
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let s = installed(h);
        let p = preview(h, &s, Operation::Setup, Selection::All);
        FAIL.with(|f| f.set(Some((1, boundary))));
        let mut status = BTreeMap::new();
        assert!(p
            .execute(
                h,
                Consent::Fingerprint(&p.fingerprint),
                || Ok((s.clone(), Operation::Setup)),
                &mut status
            )
            .is_err());
        FAIL.with(|f| f.set(None));
        assert_eq!(status[&Shell::Bash.file(h)], "done");
        assert_eq!(status[&Shell::Fish.file(h)], "review");
        assert_eq!(status[&Shell::Zsh.file(h)], "untouched");
        assert!(Shell::Bash.file(h).exists());
        assert!(!Shell::Zsh.file(h).exists());
        let m = load(h);
        assert!(m
            .shell_records()
            .lines
            .contains_key(Shell::Bash.file(h).to_str().unwrap()));
        let retry = preview(h, &s, Operation::Setup, Selection::All);
        retry
            .apply(h, &s, Consent::Fingerprint(&retry.fingerprint))
            .unwrap();
        assert_eq!(load(h).shell_records().lines.len(), 3);
        for shell in [Shell::Fish, Shell::Zsh, Shell::Bash] {
            assert_eq!(
                fs::read_to_string(shell.file(h)).unwrap(),
                format!("{}\n", shell.line())
            );
        }
    }
}

#[test]
fn bulk_consent_cannot_approve_managed_redirected_linked_or_ambiguous_files() {
    for scenario in [
        "managed",
        "redirect",
        "link",
        "duplicates",
        "hardlink",
        "outside",
        "parent",
        "dangling",
        "wrong-helper",
        "old-install",
    ] {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let h = home.path();
        let mut s = installed(h);
        let rc = h.join(".zprofile");
        let target = h.join("profile");
        fs::write(&target, b"keep").unwrap();
        fs::write(outside.path().join("profile"), b"outside").unwrap();
        match scenario {
            "managed" => fs::write(&rc, b"# Managed by a tool\n").unwrap(),
            "redirect" => s.zdotdir = Some(h.join("worker")),
            "link" => symlink(&target, &rc).unwrap(),
            "duplicates" => fs::write(&rc, format!("{0}\n{0}\n", Shell::Zsh.line())).unwrap(),
            "hardlink" => fs::hard_link(&target, &rc).unwrap(),
            "outside" => symlink(outside.path().join("profile"), &rc).unwrap(),
            "parent" => symlink(outside.path(), h.join(".config")).unwrap(),
            "old-install" => fs::write(h.join(".tadpole/bin/tadpole"), "old").unwrap(),
            "dangling" => symlink("gone", &rc).unwrap(),
            _ => {
                let prior = h.join(".tadpole/previous/old/bin");
                fs::create_dir_all(&prior).unwrap();
                fs::write(prior.join("tadpole"), "older").unwrap();
            }
        }
        let before = fs::read(&rc).ok();
        let m = load(h);
        let p = preview(h, &s, Operation::Setup, Selection::All);
        assert!(
            p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
                .is_err(),
            "{scenario}"
        );
        assert_eq!(fs::read(&rc).ok(), before);
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert_eq!(
            fs::read(outside.path().join("profile")).unwrap(),
            b"outside"
        );
        assert!(!h.join(".bash_profile").exists());
        assert_eq!(load(h), m);
    }
}

#[test]
fn an_in_home_link_needs_a_second_terminal_answer_and_survives_the_edit() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let rc = h.join(".zprofile");
    let actual = h.join("actual");
    fs::write(&actual, "keep").unwrap();
    symlink("actual", &rc).unwrap();
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    for approve in [false, true] {
        let mut n = 0;
        p.apply(
            h,
            &s,
            Consent::Ask(&mut |q| {
                n += 1;
                if n == 1 {
                    assert!(q.contains("actual"));
                }
                Ok(n == 1 || approve)
            }),
        )
        .unwrap();
        assert_eq!(n, 2);
        assert!(rc.is_symlink());
        assert_eq!(
            fs::read_to_string(&actual).unwrap(),
            if approve {
                format!("keep\n{}\n", Shell::Zsh.line())
            } else {
                "keep".into()
            }
        );
    }
}

#[test]
fn a_change_to_a_published_file_requires_manual_review_before_recovery() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let p = preview(h, &s, Operation::Setup, Selection::All);
    FAIL.with(|v| v.set(Some((0, Boundary::Published))));
    assert!(p
        .apply(h, &s, Consent::Fingerprint(&p.fingerprint))
        .is_err());
    FAIL.with(|v| v.set(None));
    let m = load(h);
    fs::write(h.join(".bash_profile"), b"edited").unwrap();
    assert!(Plan::read(h, &s, Operation::Setup, Selection::All).is_err());
    assert_eq!(load(h), m);
    assert_eq!(fs::read(h.join(".bash_profile")).unwrap(), b"edited");
    assert!(!Shell::Fish.file(h).exists());
}

#[test]
fn a_replaced_stage_is_neither_published_nor_cleaned_up_as_ours() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let rc = h.join(".zprofile");
    fs::write(&rc, "original").unwrap();
    let before = Snapshot::read(h, &rc).unwrap();
    let stage = file::Stage::new(h, &rc, &before, Some(b"new")).unwrap();
    let temp = h.join(format!(".tadpole-shell-{}", std::process::id()));
    fs::rename(&temp, h.join("other")).unwrap();
    fs::write(&temp, "replacement").unwrap();
    assert!(stage.publish(h, &rc, &before).is_err());
    assert_eq!(fs::read(rc).unwrap(), b"original");
    assert_eq!(fs::read(temp).unwrap(), b"replacement");
}

#[test]
fn one_selected_link_cannot_also_edit_another_shell_profile() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    fs::write(h.join(".profile"), b"mine").unwrap();
    symlink(".profile", h.join(".zprofile")).unwrap();
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    assert_eq!(p.choices[0].action, "blocked");
    assert!(p
        .apply(h, &s, Consent::Ask(&mut |_| panic!("unsafe link")))
        .unwrap()
        .is_empty());
    assert_eq!(fs::read(h.join(".profile")).unwrap(), b"mine");
}

#[test]
fn interrupted_removal_keeps_pending_proof_and_restores_exact_bytes_on_retry() {
    for at in [Boundary::Intent, Boundary::Published, Boundary::Committed] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let s = installed(h);
        let original = b"one\r\ntwo\n\xfflast";
        let file = h.join(".profile");
        fs::write(&file, original).unwrap();
        let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Bash]));
        p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
            .unwrap();
        let mut m = load(h);
        let actions = removals(h, &m).unwrap();
        FAIL.with(|f| f.set(Some((0, at))));
        assert!(actions[0].run(h, &mut m).is_err());
        FAIL.with(|f| f.set(None));
        let mut m = load(h);
        if m.shell_records().pending.is_some() {
            assert!(removals(h, &m).is_err());
            let records = recover(h, &m).unwrap();
            journal::migrate(h, &mut m, records).unwrap();
        }
        for a in removals(h, &m).unwrap() {
            a.run(h, &mut m).unwrap();
        }
        assert_eq!(fs::read(file).unwrap(), original);
        assert!(load(h).shell_records().lines.is_empty());
    }
}

#[test]
fn a_missing_file_or_line_retires_claims_without_writing() {
    for deleted in [true, false] {
        for uninstall in [true, false] {
            let home = tempfile::tempdir().unwrap();
            let h = home.path();
            let s = installed(h);
            let selection = Selection::Named(vec![Shell::Bash]);
            let p = preview(
                h,
                &s,
                Operation::Launcher("vscode".into(), false),
                selection.clone(),
            );
            p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
                .unwrap();
            let rc = h.join(".bash_profile");
            fs::remove_file(&rc).unwrap();
            if !deleted {
                fs::write(&rc, b"mine").unwrap();
            }
            let before = fs::read(&rc).ok();
            if uninstall {
                let mut m = load(h);
                for action in removals(h, &m).unwrap() {
                    assert!(!action.run(h, &mut m).unwrap());
                }
            } else {
                let p = preview(h, &s, Operation::Undo("vscode".into()), selection);
                assert_eq!(p.choices[0].action, "keep");
                p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
                    .unwrap();
            }
            assert_eq!(before, fs::read(&rc).ok());
            assert!(load(h).shell_records().lines.is_empty());
            assert!(load(h).shell_records().launchers.is_empty());
        }
    }
}

#[test]
fn a_partial_backup_write_is_retryable_and_complete_backups_are_reusable() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let path = h.join(".tadpole/install.json");
    let bytes = fs::read(&path).unwrap();
    let backup = h.join(format!(".tadpole/install.v1-{}.json", sha256::hex(&bytes)));
    let plan = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Bash]));
    FAIL.with(|f| f.set(Some((0, Boundary::Backup))));
    assert!(plan
        .apply(h, &s, Consent::Fingerprint(&plan.fingerprint))
        .is_err());
    FAIL.with(|f| f.set(None));
    assert!(!backup.exists());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!Shell::Bash.file(h).exists());
    plan.apply(h, &s, Consent::Fingerprint(&plan.fingerprint))
        .unwrap();
    assert_eq!(fs::read(&backup).unwrap(), bytes);
    let mut old = Manifest::from_json(std::str::from_utf8(&bytes).unwrap()).unwrap();
    fs::write(&path, &bytes).unwrap();
    journal::migrate(h, &mut old, Records::default()).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), bytes);
}
