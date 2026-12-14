use super::*;
use crate::launchers::tests::Fake;

const SHIM: &str = "/Users/t/.tadpole/shimbin";
fn path(entries: &[&str]) -> PathRead {
    PathRead::Entries(entries.iter().map(|s| s.to_string()).collect())
}

fn profile(shell: Shell, present: Option<bool>) -> Profile {
    Profile {
        shell,
        file: PathBuf::from(match shell {
            Shell::Fish => "/Users/t/.config/fish/config.fish",
            Shell::Bash => "/Users/t/.bash_profile",
            Shell::Zsh => "/Users/t/.zprofile",
        }),
        present,
        blocker: None,
    }
}

#[test]
fn terminal_output_escapes_control_characters_without_changing_json_paths() {
    let mut zsh = profile(Shell::Zsh, None);
    let file = "/Users/t\n\x1b[31m/.zprofile";
    zsh.file = file.into();
    let out = report(
        &Fake::new(),
        path(&[SHIM]),
        vec![zsh],
        None,
        &mut Vec::new(),
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(out.json["shells"][0]["file"], file);
    assert!(!out.text.contains('\x1b'));
    assert!(!out.text.contains("/Users/t\n"));
}

#[test]
fn passive_report_separates_current_path_files_and_mixed_process_reach() {
    let exe = "/Applications/ChatGPT.app/Contents/Helpers/worker";
    let fake = Fake::new()
        .app("/Applications/ChatGPT.app", Some("com.openai.codex"))
        .proc(1, exe, path(&[SHIM, "/usr/bin"]))
        .proc(2, exe, path(&["/usr/bin", SHIM]))
        .proc(3, exe, PathRead::Unavailable("private reason".into()));
    let mut warnings = Vec::new();
    let out = report(
        &fake,
        path(&["/private/no-git", SHIM, "/usr/bin", SHIM]),
        vec![
            profile(Shell::Fish, Some(true)),
            profile(Shell::Zsh, Some(false)),
        ],
        None,
        &mut warnings,
        |_| panic!("passive mode started a shell"),
    )
    .unwrap();
    assert!(warnings.is_empty());
    assert_eq!(out.code, 0);
    assert_eq!(
        out.json["current"]["git"],
        json!([format!("{SHIM}/git"), "/usr/bin/git"])
    );
    assert_eq!(out.json["shells"][0]["line_present"], true);
    assert_eq!(out.json["shells"][1]["line_present"], false);
    assert!(out.json["shells"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["login"].is_null()));
    let app = &out.json["launchers"][0];
    assert_eq!(app["id"], "codex_desktop");
    assert_eq!(app["reach"], "mixed");
    assert_eq!(app["readable"], 2);
    assert_eq!(app["shim_first"], 1);
    assert_eq!(app["unreadable"], 1);
    for rendered in [&out.text, &out.json.to_string()] {
        assert!(!rendered.contains("private"));
        assert!(rendered.contains("mixed"));
        assert!(rendered.contains("path_helper"));
    }
}

#[test]
fn probe_is_explicit_scoped_and_warns_about_startup_code() {
    let fake = Fake::new().file("/bin/zsh");
    let mut warnings = Vec::new();
    let out = report(
        &fake,
        path(&[SHIM, "/usr/bin"]),
        vec![profile(Shell::Bash, None), profile(Shell::Zsh, Some(true))],
        Some(Shell::Zsh),
        &mut warnings,
        |program| {
            assert_eq!(program, Path::new("/bin/zsh"));
            path(&["/usr/bin", SHIM])
        },
    )
    .unwrap();
    assert!(String::from_utf8(warnings).unwrap().contains("startup"));
    assert!(out.json["shells"][0]["login"].is_null());
    let zsh = &out.json["shells"][1];
    assert_eq!(zsh["login"]["git"][0], "/usr/bin/git");
    assert_eq!(zsh["first_git_changed"], true);
    assert!(out.text.contains("non-interactive login"));
}

#[test]
fn unavailable_probe_or_ambiguous_path_cannot_confirm_the_shim() {
    let fake = Fake::new().file("/bin/bash");
    let out = report(
        &fake,
        path(&[".", SHIM]),
        vec![profile(Shell::Bash, None)],
        Some(Shell::Bash),
        &mut Vec::new(),
        |_| PathRead::Unavailable("hidden".into()),
    )
    .unwrap();
    assert_eq!(out.json["current"]["first"], "unknown");
    assert_eq!(out.json["shells"][0]["login"]["first"], "unknown");
    assert!(out.json["shells"][0]["first_git_changed"].is_null());
    assert!(!out.text.contains("hidden"));
}

#[test]
fn empty_entries_leave_first_git_unknown_in_login_and_process_samples() {
    let fake = Fake::new();
    let scan = Scan::installed_only(&fake);
    for entries in [
        host::path_from_marked(&format!("TADPOLEPATH<:{SHIM}>")).unwrap(),
        host::path_from_ps_env(&format!("test PATH=:{SHIM}")).unwrap(),
    ] {
        assert_eq!(
            GitOrder::read(&scan, &PathRead::Entries(entries)).first,
            "unknown"
        );
    }
}

#[test]
fn no_probe_when_executable_or_warning_is_unavailable() {
    for fake in [
        Fake::new().file("/random/zsh"),
        Fake::new().file("/bin/zsh"),
    ] {
        let mut closed = &mut [][..];
        assert!(report(
            &fake,
            path(&[SHIM]),
            vec![],
            Some(Shell::Zsh),
            &mut closed,
            |_| panic!("probe must not run")
        )
        .is_err());
    }
}

#[test]
fn system_profile_evidence_is_bounded_and_does_not_run_the_file() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("profile");
    assert_eq!(mentions_path_helper(&file), None);
    std::fs::write(&file, "# /usr/libexec/path_helper\n").unwrap();
    assert_eq!(mentions_path_helper(&file), Some(false));
    std::fs::write(&file, "eval /usr/libexec/path_helper -s\n").unwrap();
    assert_eq!(mentions_path_helper(&file), Some(true));
    std::fs::write(&file, vec![b'a'; 128 * 1024]).unwrap();
    assert_eq!(mentions_path_helper(&file), None);
}

#[test]
fn process_counts_distinguish_unseen_unreadable_all_and_none() {
    for (reach, sample) in [
        ("unseen", None),
        ("unreadable", Some(PathRead::Unavailable("hidden".into()))),
        ("all", Some(path(&[SHIM]))),
        ("none", Some(path(&["/usr/bin"]))),
    ] {
        let mut fake = Fake::new().file("/opt/homebrew/bin/codex");
        if let Some(sample) = sample {
            fake = fake.proc(99, "/opt/homebrew/bin/codex", sample);
        }
        let mut scan = Scan::installed_only(&fake);
        let results = launcher_counts(&mut scan, &mut String::new());
        let row = results.iter().find(|r| r["id"] == "codex_cli").unwrap();
        assert_eq!(row["reach"], reach);
    }
}
