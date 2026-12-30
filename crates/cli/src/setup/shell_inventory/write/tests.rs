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

// ---- #871: a kept 0.1.0-alpha.2/alpha.3 helper (owner decision 2026-12-15, option B) -------

const KEEPER: &[u8] =
    b"...lists programs that a newer Tadpole set up in a way this version does not know: ...";

/// A version-1 install as 0.1.0-alpha.3 left it: the fish line in `path_line`, Terminal and
/// Codex relying on it, and that version kept for rollback with the given program bytes.
fn alpha3_install(h: &Path, kept_program: &[u8]) -> (Sources, Value, Vec<u8>) {
    let s = installed(h);
    let fish = Shell::Fish.file(h);
    fs::create_dir_all(fish.parent().unwrap()).unwrap();
    fs::write(&fish, format!("set -x EDITOR vi\n{}\n", Shell::Fish.line())).unwrap();
    let path = h.join(".tadpole/install.json");
    let mut m = load(h);
    m.path_line = Some(manifest::PathLine {
        file: fish.display().to_string(),
        line: Shell::Fish.line().into(),
        created: false,
        by_launchers: false,
        added_newline: None,
    });
    for id in ["terminal", "codex_desktop"] {
        m.launchers.insert(
            id.into(),
            manifest::LauncherRecord {
                mechanism: "path_line".into(),
                file: fish.display().to_string(),
                line: Shell::Fish.line().into(),
                set_up_at: "2026-12-10T08:00:00Z".into(),
                relaunch_required: false,
            },
        );
    }
    m.save(&path).unwrap();
    let kept = h.join(".tadpole/previous/0.1.0-alpha.3/bin");
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join("tadpole"), kept_program).unwrap();
    // No trailing newline: the exact-byte undo must also take back the separator.
    let zprofile = b"export EDITOR=vi".to_vec();
    fs::write(h.join(".zprofile"), &zprofile).unwrap();
    (s, load(h).to_json(), zprofile)
}

fn add_zsh_for_codex(h: &Path, s: &Sources) -> Result<Vec<String>, String> {
    let p = preview(
        h,
        s,
        Operation::Launcher("codex_desktop".into(), false),
        Selection::Named(vec![Shell::Zsh]),
    );
    p.apply(h, s, Consent::Fingerprint(&p.fingerprint))
}

fn alpha3_reads(h: &Path) -> manifest::alpha3_codec::Manifest {
    let text = fs::read_to_string(h.join(".tadpole/install.json")).unwrap();
    let old = manifest::alpha3_codec::Manifest::from_json(&text).unwrap();
    // alpha.3 writes back exactly what it read: the carrier survives its saves.
    assert_eq!(old.to_json(), serde_json::from_str::<Value>(&text).unwrap());
    old
}

#[test]
fn alpha3_kept_allows_the_zsh_line_and_rollback_forward_and_uninstall_keep_every_byte() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (s, v1, zprofile) = alpha3_install(h, KEEPER);
    let fish_before = fs::read(Shell::Fish.file(h)).unwrap();
    // Red before #871: refused with "Keep the current install record until a compatible
    // rollback version is available".
    assert_eq!(add_zsh_for_codex(h, &s).unwrap(), ["zsh"]);
    let added = fs::read(h.join(".zprofile")).unwrap();
    assert_eq!(
        added,
        format!("export EDITOR=vi\n{}\n", Shell::Zsh.line()).as_bytes()
    );
    let m = load(h);
    assert!(m.records.is_some() && !m.carried());
    let records = m.shell_records();
    let zsh = h.join(".zprofile").display().to_string();
    let fish = Shell::Fish.file(h).display().to_string();
    assert_eq!(records.lines[&zsh].origin, Origin::Tadpole);
    assert_eq!(records.lines[&fish].origin, Origin::Legacy);
    assert_eq!(records.launchers["codex_desktop"].files.len(), 2);

    // What `setup --rollback` writes before it puts alpha.3 back.
    let mut m = load(h);
    m.project_v1().unwrap();
    assert!(m.carried());
    m.save(&h.join(".tadpole/install.json")).unwrap();
    let doc = load(h).to_json();
    assert_eq!(doc["schema"], 1);
    // alpha.3's own record comes back as it wrote it: its line and Terminal's reliance on it.
    assert_eq!(doc["path_line"], v1["path_line"]);
    assert_eq!(doc["launchers"]["terminal"], v1["launchers"]["terminal"]);
    let carrier = &doc["launchers"][manifest::CARRIER_ID];
    assert_eq!(carrier["mechanism"], manifest::CARRIER_MECHANISM);
    assert!(carrier["records"]["lines"].get(&zsh).is_some());
    assert!(carrier["records"]["launchers"]
        .get("codex_desktop")
        .is_some());
    let old = alpha3_reads(h);
    assert_eq!(
        old.foreign_launchers().collect::<Vec<_>>(),
        [manifest::CARRIER_ID]
    );
    assert_eq!(old.path_line.as_ref().unwrap().file, fish);
    assert!(old.launchers.contains_key("terminal"));
    assert!(!old.launchers.contains_key("codex_desktop"));
    // The lines stay where they are, still recorded.
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), added);
    assert_eq!(fs::read(Shell::Fish.file(h)).unwrap(), fish_before);

    // alpha.3 saves the record (setup moves `version`); then the user updates again.
    let mut back = old.clone();
    back.version = "0.1.0-alpha.3".into();
    fs::write(
        h.join(".tadpole/install.json"),
        serde_json::to_string_pretty(&back.to_json()).unwrap(),
    )
    .unwrap();
    let forward = load(h);
    assert!(forward.carried());
    assert_eq!(forward.shell_records(), records);
    // A save of unrelated state keeps the older layout.
    let mut again = forward.clone();
    again.version = "0.1.0-alpha.4".into();
    again.save(&h.join(".tadpole/install.json")).unwrap();
    assert!(load(h).carried());
    alpha3_reads(h);

    // Uninstall from the newer version removes exactly its zsh bytes and leaves the earlier
    // fish line for review (#869).
    let mut m = load(h);
    for r in removals(h, &m).unwrap() {
        r.run(h, &mut m).unwrap();
    }
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
    assert_eq!(fs::read(Shell::Fish.file(h)).unwrap(), fish_before);
    let after = load(h);
    assert!(!after.carried());
    assert!(!after.shell_records().lines.contains_key(&zsh));
    assert!(fs::read_dir(h.join(".tadpole"))
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("install.v1-")));
}

#[test]
fn removing_the_added_lines_before_rollback_hands_alpha3_its_plain_record() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (s, v1, zprofile) = alpha3_install(h, KEEPER);
    add_zsh_for_codex(h, &s).unwrap();
    let mut m = load(h);
    let zsh = h.join(".zprofile").display().to_string();
    for r in retractions(h, &m, std::slice::from_ref(&zsh)).unwrap() {
        r.run(h, &mut m).unwrap();
    }
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
    m.project_v1().unwrap();
    assert!(!m.carried() && m.records.is_none());
    m.save(&h.join(".tadpole/install.json")).unwrap();
    let doc = load(h).to_json();
    for key in ["schema", "path_line", "launchers"] {
        assert_eq!(doc[key], v1[key], "{key}");
    }
    let old = alpha3_reads(h);
    assert_eq!(old.foreign_launchers().count(), 0);
    assert_eq!(old.launchers.len(), 2);
    // Only lines Tadpole wrote: an external or earlier line is never removed this way.
    let m = load(h);
    let fish = Shell::Fish.file(h).display().to_string();
    assert!(retractions(h, &m, &[fish]).is_err());
}

#[test]
fn an_alpha1_kept_version_still_blocks_and_names_the_retire_step() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (s, v1, zprofile) = alpha3_install(h, b"0.1.0-alpha.1 drops what it does not know");
    let err = add_zsh_for_codex(h, &s).unwrap_err();
    assert!(err.contains("--retire-rollback"), "{err}");
    assert_eq!(load(h).to_json(), v1);
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
}

/// #871 review: alpha.3 without any PATH line (shell setup declined), zsh added for Codex by
/// the newer version, then rollback. alpha.3's own `setup --shell zsh` finds the line and
/// records it in `path_line` (`PathLine::apply` at the alpha.3 tag: `by_launchers: false`),
/// keeping the carrier. The newer version must still read that record.
#[test]
fn alpha3_setup_noting_a_carried_line_is_read_as_its_setup_claim() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let kept = h.join(".tadpole/previous/0.1.0-alpha.3/bin");
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join("tadpole"), KEEPER).unwrap();
    let zprofile = b"export EDITOR=vi\n".to_vec();
    fs::write(h.join(".zprofile"), &zprofile).unwrap();
    add_zsh_for_codex(h, &s).unwrap();
    let zsh = h.join(".zprofile").display().to_string();
    let before = load(h).shell_records();
    assert!(!before.lines[&zsh].setup);
    let mut m = load(h);
    m.project_v1().unwrap();
    m.save(&h.join(".tadpole/install.json")).unwrap();
    assert!(load(h).to_json()["path_line"].is_null());
    let older = |by_launchers: bool, line: &str, created: bool| {
        let mut old = alpha3_reads(h);
        old.path_line = Some(manifest::alpha3_codec::PathLine {
            file: zsh.clone(),
            line: line.into(),
            created,
            by_launchers,
        });
        serde_json::to_string_pretty(&old.to_json()).unwrap()
    };
    // What alpha.3's setup saves: read, with the carried evidence and a setup claim.
    let noted = older(false, Shell::Zsh.line(), false);
    let carried = fs::read(h.join(".tadpole/install.json")).unwrap();
    fs::write(h.join(".tadpole/install.json"), &noted).unwrap();
    let forward = load(h);
    assert!(forward.carried());
    let records = forward.shell_records();
    let line = &records.lines[&zsh];
    assert!(line.setup);
    assert_eq!(line.origin, Origin::Tadpole);
    assert_eq!(line.placement, before.lines[&zsh].placement);
    assert_eq!(records.launchers, before.launchers);
    // An unrelated save writes the older fields back exactly as alpha.3 left them.
    forward.save(&h.join(".tadpole/install.json")).unwrap();
    assert_eq!(load(h), forward);
    assert_eq!(
        fs::read_to_string(h.join(".tadpole/install.json"))
            .unwrap()
            .trim(),
        noted.trim()
    );
    alpha3_reads(h);
    // Uninstall from the newer version still removes exactly the zsh bytes.
    let mut m = load(h);
    for r in removals(h, &m).unwrap() {
        r.run(h, &mut m).unwrap();
    }
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
    // Anything else on the carried file is not the older setup's write: review.
    for (by_launchers, line) in [
        (true, Shell::Zsh.line()),
        (false, "export PATH=x # added by Tadpole"),
    ] {
        fs::write(h.join(".tadpole/install.json"), &carried).unwrap();
        fs::write(
            h.join(".tadpole/install.json"),
            older(by_launchers, line, false),
        )
        .unwrap();
        let err = Manifest::load(&h.join(".tadpole/install.json")).unwrap_err();
        assert!(err.contains("need review"), "{err}");
    }
}

/// #871 review: alpha.3's `setup --shell zsh` replaces its single `path_line` (fish, which
/// Terminal relies on) with the zsh line it finds, which the carrier records with Codex's
/// dependency on both files. The fish record must survive that replacement.
#[test]
fn alpha3_setup_replacing_its_single_line_keeps_the_earlier_record() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (s, _, zprofile) = alpha3_install(h, KEEPER);
    let fish_before = fs::read(Shell::Fish.file(h)).unwrap();
    add_zsh_for_codex(h, &s).unwrap();
    let before = load(h).shell_records();
    let mut m = load(h);
    m.project_v1().unwrap();
    m.save(&h.join(".tadpole/install.json")).unwrap();
    let rolled = fs::read(h.join(".tadpole/install.json")).unwrap();
    let zsh = h.join(".zprofile").display().to_string();
    let fish = Shell::Fish.file(h).display().to_string();
    let bash = h.join(".bash_profile").display().to_string();
    let replaced = |file: &str, line: &str| {
        fs::write(h.join(".tadpole/install.json"), &rolled).unwrap();
        let mut old = alpha3_reads(h);
        old.path_line = Some(manifest::alpha3_codec::PathLine {
            file: file.into(),
            line: line.into(),
            created: false,
            by_launchers: false,
        });
        fs::write(
            h.join(".tadpole/install.json"),
            serde_json::to_string_pretty(&old.to_json()).unwrap(),
        )
        .unwrap();
        Manifest::load(&h.join(".tadpole/install.json"))
    };
    // It noted the carried zsh line: fish, Terminal and Codex are all still recorded.
    let m = replaced(&zsh, Shell::Zsh.line()).unwrap().unwrap();
    let records = m.shell_records();
    assert_eq!(records.lines[&fish], before.lines[&fish]);
    assert_eq!(records.launchers, before.launchers);
    assert!(records.lines[&zsh].setup);
    assert_eq!(records.lines[&zsh].placement, before.lines[&zsh].placement);
    let mut m = load(h);
    for r in removals(h, &m).unwrap() {
        r.run(h, &mut m).unwrap();
    }
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
    assert_eq!(fs::read(Shell::Fish.file(h)).unwrap(), fish_before);
    // It added a line in another file: kept as an earlier-style line beside fish, and a
    // second rollback refuses rather than choose which one alpha.3 keeps.
    fs::write(
        h.join(".zprofile"),
        format!("export EDITOR=vi\n{}\n", Shell::Zsh.line()),
    )
    .unwrap();
    let m = replaced(&bash, Shell::Bash.line()).unwrap().unwrap();
    let records = m.shell_records();
    assert_eq!(records.lines[&fish], before.lines[&fish]);
    assert_eq!(records.lines[&bash].origin, Origin::Legacy);
    assert!(m.clone().project_v1().is_err());
    // Nothing else alpha.3 can write: a launcher-owned replacement needs review.
    fs::write(h.join(".tadpole/install.json"), &rolled).unwrap();
    let mut old = alpha3_reads(h);
    old.path_line.as_mut().unwrap().by_launchers = true;
    old.path_line.as_mut().unwrap().file = bash.clone();
    old.path_line.as_mut().unwrap().line = Shell::Bash.line().into();
    fs::write(h.join(".tadpole/install.json"), old.to_json().to_string()).unwrap();
    assert!(Manifest::load(&h.join(".tadpole/install.json")).is_err());
}

// ---- #889: a session that sets ZDOTDIR (the Orchestrator shape) --------------------------------

/// A runtime folder like Orchestrator's: its `.zprofile` sources the user's `~/.zprofile`
/// and then pins only its own folder on PATH.
fn orchestrator_zdotdir(h: &Path, s: &Sources) -> Sources {
    let runtime = h.join("runtime/login-shell");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(
        runtime.join(".zprofile"),
        "_ao_zdotdir=\"$ZDOTDIR\"\nZDOTDIR=\"${AO_USER_ZDOTDIR:-$HOME}\"\n[[ -r \"$ZDOTDIR/.zprofile\" ]] && source \"$ZDOTDIR/.zprofile\"\nZDOTDIR=\"$_ao_zdotdir\"\n",
    )
    .unwrap();
    let mut redirected = s.clone();
    redirected.zdotdir = Some(runtime);
    redirected
}

#[test]
fn a_zdotdir_session_neither_flags_nor_blocks_the_recorded_zsh_line_and_still_blocks_adding() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let zprofile = b"export EDITOR=vi\n".to_vec();
    fs::write(h.join(".zprofile"), &zprofile).unwrap();
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
        .unwrap();
    let ao = orchestrator_zdotdir(h, &s);
    // Ordinary doctor: nothing about zsh (redirects are for `doctor --shells`).
    let details: Vec<String> = doctor_with(h, ao.clone())
        .into_iter()
        .map(|c| c.detail)
        .collect();
    assert!(details.iter().all(|d| !d.contains("zsh")), "{details:?}");
    // Adding a line in that session is still refused: the session may read another file.
    let fresh = tempfile::tempdir().unwrap();
    let f = fresh.path();
    let fs_ = installed(f);
    let fao = orchestrator_zdotdir(f, &fs_);
    let add = preview(
        f,
        &fao,
        Operation::Setup,
        Selection::Named(vec![Shell::Zsh]),
    );
    assert_eq!(add.choices[0].action, "blocked");
    assert!(add.choices[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("Redirected"));
    // Undo and uninstall: the exact recorded line is still removable from that session.
    let m = load(h);
    let records = m.shell_records();
    let zsh = h.join(".zprofile");
    for op in [
        Operation::Undo("all".into()),
        Operation::Uninstall("all".into()),
    ] {
        let c = choice(h, &ao, Shell::Zsh, zsh.clone(), true, &records, &op);
        assert!(c.reason.is_none(), "{op:?}: {:?}", c.reason);
    }
    let c = choice(
        h,
        &ao,
        Shell::Zsh,
        zsh.clone(),
        true,
        &records,
        &Operation::Uninstall("all".into()),
    );
    assert_eq!(c.action, "remove");
    let mut m = load(h);
    journal::apply(h, &mut m, &c, &Operation::Uninstall("all".into()), 0).unwrap();
    assert_eq!(fs::read(&zsh).unwrap(), zprofile);
    // The earlier single-line record is removable from that session as well.
    fs::write(&zsh, format!("export EDITOR=vi\n{}\n", Shell::Zsh.line())).unwrap();
    assert!(legacy_removal(h, &zsh, Shell::Zsh.line())
        .unwrap()
        .is_some());
}

// ---- #876: a line Tadpole cannot prove it wrote does not block uninstall ---------------------

#[test]
fn uninstall_skips_an_unproven_line_that_needs_review_but_never_a_blocked_owned_line() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let fish = Shell::Fish.file(h);
    fs::create_dir_all(fish.parent().unwrap()).unwrap();
    let fish_body = format!(
        "fish_add_path --prepend $HOME/.tadpole/shimbin # tadpole-shim\n{}\n",
        Shell::Fish.line()
    );
    fs::write(&fish, &fish_body).unwrap();
    let mut m = load(h);
    m.path_line = Some(manifest::PathLine {
        file: fish.display().to_string(),
        line: Shell::Fish.line().into(),
        created: false,
        by_launchers: false,
        added_newline: None,
    });
    m.save(&h.join(".tadpole/install.json")).unwrap();
    let zprofile = b"export EDITOR=vi\n".to_vec();
    fs::write(h.join(".zprofile"), &zprofile).unwrap();
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
        .unwrap();
    let m = load(h);
    let plan = removals(h, &m).unwrap();
    let skipped: Vec<_> = plan.iter().filter(|r| r.skip).collect();
    assert_eq!(skipped.len(), 1);
    assert!(
        skipped[0].detail.contains("origin legacy"),
        "{}",
        skipped[0].detail
    );
    assert!(skipped[0]
        .detail
        .contains("Review existing Tadpole references"));
    let mut m = load(h);
    let mut removed = 0;
    for r in plan {
        removed += usize::from(r.run(h, &mut m).unwrap());
    }
    assert_eq!(removed, 1);
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), zprofile);
    assert_eq!(fs::read_to_string(&fish).unwrap(), fish_body);
    // A blocked line Tadpole wrote still stops uninstall: its undo record must not be lost.
    let other = tempfile::tempdir().unwrap();
    let o = other.path();
    let os = installed(o);
    fs::write(o.join(".zprofile"), b"").unwrap();
    let p = preview(o, &os, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    p.apply(o, &os, Consent::Fingerprint(&p.fingerprint))
        .unwrap();
    let mut body = fs::read_to_string(o.join(".zprofile")).unwrap();
    body.push_str("export PATH=\"$HOME/.tadpole/shimbin:$PATH\"\n");
    fs::write(o.join(".zprofile"), body).unwrap();
    let err = removals(o, &load(o))
        .err()
        .expect("an owned blocked line refuses");
    assert!(err.contains("Review"), "{err}");
}

// ---- #1058: a restart or an editor's save does not make a recorded line unremovable ----------

/// Setup's line in a `~/.zprofile` that already had `body`.
fn with_zsh_line(h: &Path, body: &[u8]) -> Sources {
    let s = installed(h);
    fs::write(h.join(".zprofile"), body).unwrap();
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
        .unwrap();
    s
}

/// The record as it reads after a restart: macOS numbered the volume differently.
fn renumber_volume(h: &Path) {
    let mut m = load(h);
    for line in m.records.as_mut().unwrap().lines.values_mut() {
        if let Some(p) = line.placement.as_mut() {
            p.device += 2;
        }
    }
    m.save(&h.join(".tadpole/install.json")).unwrap();
}

fn remove_all(h: &Path) {
    let mut m = load(h);
    for r in removals(h, &m).unwrap_or_else(|why| panic!("refused: {why}")) {
        assert!(r.run(h, &mut m).unwrap());
    }
}

#[test]
fn a_recorded_line_is_removed_exactly_after_the_volume_got_another_device_number() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let original = b"export EDITOR=vi\n# no newline at the end";
    let s = with_zsh_line(h, original);
    renumber_volume(h);
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    assert_eq!(
        (p.choices[0].action, p.choices[0].reason.as_deref()),
        ("unchanged", None),
        "doctor and setup see nothing to review"
    );
    remove_all(h);
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), original);
    assert!(load(h).shell_records().lines.is_empty());
}

/// Puts `body` in a new file at `~/.zprofile`, as many editors and dotfile tools save.
fn replace_zprofile(h: &Path, body: &str) {
    fs::write(h.join(".zprofile.new"), body).unwrap();
    fs::rename(h.join(".zprofile.new"), h.join(".zprofile")).unwrap();
}

/// A replaced file that holds the line may hold it as something else, so a person has to look.
#[test]
fn a_recorded_line_leaves_a_replaced_file_only_when_a_person_confirms() {
    let line = Shell::Zsh.line();
    for body in [
        format!("# mine\nexport EDITOR=vi\n{line}\nalias g=git\n"),
        format!("cat > /dev/null <<'END'\n{line}\nEND\n"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let s = with_zsh_line(h, b"export EDITOR=vi\n");
        replace_zprofile(h, &body);
        let read = || fs::read_to_string(h.join(".zprofile")).unwrap();

        let of = |m: &Manifest| removals(h, m).unwrap_or_else(|why| panic!("refused: {why}"));
        let r = &of(&load(h))[0];
        assert!(r.confirm, "uninstall asks first");
        assert!(r.detail.contains("was replaced"), "{}", r.detail);
        let why = retractions(h, &load(h), &[h.join(".zprofile").display().to_string()]);
        assert!(why.err().unwrap().contains("was replaced"));
        let all = Operation::Uninstall("all".into());
        let p = preview(h, &s, all, Selection::Named(vec![Shell::Zsh]));
        assert!(p
            .apply(h, &s, Consent::Fingerprint(&p.fingerprint))
            .is_err());
        let mut asked = Vec::new();
        let mut ask = |q: &str| {
            asked.push(q.to_string());
            Ok(asked.len() == 1)
        };
        assert_eq!(p.apply(h, &s, Consent::Ask(&mut ask)), Ok(vec![]));
        assert!(
            asked.len() == 2 && asked[1].contains("was replaced"),
            "{asked:?}"
        );
        assert_eq!(read(), body, "nothing was confirmed");

        remove_all(h);
        assert_eq!(read(), body.replace(&format!("{line}\n"), ""));
    }
}

/// The same bytes setup wrote, in another file: a copy, as after moving to another Mac. The
/// line can go without a question, but the file is not the one setup made.
#[test]
fn a_copy_of_the_file_setup_made_loses_the_line_and_stays() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let s = installed(h);
    let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
    p.apply(h, &s, Consent::Fingerprint(&p.fingerprint))
        .unwrap();
    let made = fs::read_to_string(h.join(".zprofile")).unwrap();
    replace_zprofile(h, &made);
    assert!(!removals(h, &load(h)).unwrap()[0].confirm);
    remove_all(h);
    assert_eq!(fs::read(h.join(".zprofile")).unwrap(), b"");
}

/// What still stops: the path now leads to another file, or the line is not there exactly once.
#[test]
fn a_recorded_line_still_needs_review_when_the_target_or_the_line_itself_changed() {
    type Change<'a> = (&'a str, &'a dyn Fn(&Path));
    let line = Shell::Zsh.line();
    let cases: [Change; 3] = [
        ("another target", &|h| {
            fs::rename(h.join(".zprofile"), h.join("dotfiles-zprofile")).unwrap();
            symlink("dotfiles-zprofile", h.join(".zprofile")).unwrap();
        }),
        ("twice", &|h| {
            fs::write(h.join(".zprofile"), format!("{line}\n{line}\n")).unwrap();
        }),
        ("edited", &|h| {
            let edited = line.replace("$HOME/.tadpole/bin:", "");
            fs::write(h.join(".zprofile"), format!("{edited}\n")).unwrap();
        }),
    ];
    for (what, change) in cases {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        with_zsh_line(h, b"export EDITOR=vi\n");
        change(h);
        let bytes = fs::read(h.join(".zprofile")).unwrap();
        let why = removals(h, &load(h)).err().expect(what);
        assert!(why.contains("Review"), "{what}: {why}");
        assert_eq!(fs::read(h.join(".zprofile")).unwrap(), bytes, "{what}");
    }
}

/// A power loss is what interrupts a write, and the restart after it renumbers the volume.
#[test]
fn an_interrupted_change_is_settled_after_the_volume_got_another_device_number() {
    for at in [Boundary::Intent, Boundary::Published] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let s = installed(h);
        fs::write(h.join(".zprofile"), b"export EDITOR=vi\n").unwrap();
        let p = preview(h, &s, Operation::Setup, Selection::Named(vec![Shell::Zsh]));
        FAIL.with(|f| f.set(Some((0, at))));
        assert!(p
            .apply(h, &s, Consent::Fingerprint(&p.fingerprint))
            .is_err());
        FAIL.with(|f| f.set(None));
        let mut m = load(h);
        let pending = m.records.as_mut().unwrap().pending.as_mut().unwrap();
        for side in ["before", "after"] {
            let device = pending[side][0][0].as_u64().unwrap();
            pending[side][0][0] = json!(device + 2);
        }
        let settled = recover(h, &m).unwrap_or_else(|why| panic!("refused: {why}"));
        assert!(settled.pending.is_none());
        assert_eq!(settled.lines.len(), usize::from(at == Boundary::Published));
        // Another file in its place is still not ours to judge.
        fs::write(h.join("other"), fs::read(h.join(".zprofile")).unwrap()).unwrap();
        fs::rename(h.join("other"), h.join(".zprofile")).unwrap();
        assert!(recover(h, &m).is_err());
    }
}
