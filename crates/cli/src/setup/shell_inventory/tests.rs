use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

pub(super) fn fixture(home: &Path) -> Sources {
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    for name in ["fish", "zsh", "bash", "nu"] {
        let file = bin.join(name);
        fs::write(&file, b"#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    Sources {
        account: Some(bin.join("fish")),
        inherited: Some(bin.join("bash")),
        allowed: vec![bin.join("zsh"), bin.join("absent")],
        dirs: vec![bin.clone(), bin],
        zdotdir: None,
        xdg: None,
    }
}

fn row(home: &Path, s: &Sources, shell: Shell) -> Row {
    rows(home, s, &Selection::Named(vec![shell])).pop().unwrap()
}

#[test]
fn shell_doctor_distinguishes_missing_lines_from_redirected_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut sources = fixture(home);
    let file = home.join(".zprofile");
    fs::write(&file, Shell::Zsh.line()).unwrap();
    let profiles = profiles_from(home, &sources);
    assert_eq!(profiles.len(), 3);
    for profile in profiles {
        assert_eq!(profile.present, Some(profile.shell == Shell::Zsh));
        assert_eq!(profile.blocker, None);
    }
    sources.zdotdir = Some(home.join("alternate"));
    sources.xdg = Some(home.join("other"));
    for profile in profiles_from(home, &sources) {
        let redirect = match profile.shell {
            Shell::Zsh => "ZDOTDIR",
            Shell::Fish => "XDG_CONFIG_HOME",
            Shell::Bash => continue,
        };
        assert_eq!(profile.present, None);
        assert!(profile.blocker.unwrap().contains(redirect));
        if profile.shell == Shell::Zsh {
            assert_eq!(profile.file, home.join("alternate/.zprofile"));
        }
    }
    assert_eq!(fs::read_to_string(file).unwrap(), Shell::Zsh.line());
}

#[test]
fn account_wins_and_only_specific_files_recommend_bash() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let mut s = fixture(h);
    fs::write(h.join(".profile"), b"# shared").unwrap();
    let bash = row(h, &s, Shell::Bash);
    assert_eq!(bash.file, Some(h.join(".profile")));
    assert_eq!(bash.action, Action::Append);
    assert_eq!(bash.recommendation, None);
    assert_eq!(
        row(h, &s, Shell::Fish).recommendation,
        Some("account login shell")
    );
    assert_eq!(row(h, &s, Shell::Zsh).action, Action::Create);
    assert!(row(h, &s, Shell::Zsh).recommendation.is_some());
    for name in [".bash_login", ".bash_profile"] {
        fs::write(h.join(name), b"").unwrap();
        let bash = row(h, &s, Shell::Bash);
        assert_eq!(bash.file, Some(h.join(name)));
        assert!(bash.recommendation.is_some());
    }
    s.account = None;
    assert_eq!(
        row(h, &s, Shell::Bash).recommendation,
        Some("$SHELL fallback")
    );
}

#[test]
fn stale_entries_are_not_detection_or_permission_to_edit() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let mut s = fixture(h);
    fs::remove_file(h.join("bin/zsh")).unwrap();
    fs::write(h.join(".zshrc"), b"").unwrap();
    let all = rows(h, &s, &Selection::All);
    let zsh = all.iter().find(|r| r.name == "zsh").unwrap();
    assert!(matches!(zsh.action, Action::Blocked(_)));
    assert_eq!(zsh.recommendation, None);
    assert!(all
        .iter()
        .any(|r| r.name == "nu" && r.action == Action::Manual && r.file.is_none()));
    s.allowed.push(h.join("bin/nu"));
    let detected = rows(h, &s, &Selection::Detected);
    assert!(detected.iter().all(|r| r.evidence.binaries.len() == 1));
    assert_eq!(detected.len(), 3);
}

#[test]
fn links_redirects_and_special_files_get_no_append_advice() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let mut s = fixture(h);
    symlink("missing", h.join(".config")).unwrap();
    symlink("missing", h.join(".bash_profile")).unwrap();
    fs::create_dir(h.join(".zprofile")).unwrap();
    for shell in [Shell::Zsh, Shell::Bash, Shell::Fish] {
        assert!(matches!(row(h, &s, shell).action, Action::Blocked(_)));
    }
    let fish = row(h, &s, Shell::Fish);
    assert!(fish
        .evidence
        .facts
        .iter()
        .any(|f| f.ends_with(".config -> missing")));
    s.zdotdir = Some(h.join("alternate"));
    s.xdg = Some(h.join("other"));
    assert!(row(h, &s, Shell::Zsh)
        .action
        .reason()
        .unwrap()
        .contains("ZDOTDIR"));
    assert!(row(h, &s, Shell::Fish)
        .action
        .reason()
        .unwrap()
        .contains("XDG_CONFIG_HOME"));
}

#[test]
fn exact_line_is_recognized_without_exposing_file_contents() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let s = fixture(h);
    let line = Shell::Zsh.line();
    let file = h.join(".zprofile");
    let mut bytes = b"# private \xff\r\n".to_vec();
    bytes.extend_from_slice(format!("{line}\r\n").as_bytes());
    fs::write(&file, &bytes).unwrap();
    let r = row(h, &s, Shell::Zsh);
    assert_eq!(r.action, Action::Present);
    assert!(!r.json().to_string().contains("private"));
    for body in [
        format!("{line}\n{line}"),
        format!("{line} edited"),
        "# Managed by chezmoi".into(),
    ] {
        fs::write(&file, &body).unwrap();
        assert!(matches!(row(h, &s, Shell::Zsh).action, Action::Blocked(_)));
    }
    fs::write(&file, "").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(matches!(row(h, &s, Shell::Zsh).action, Action::Blocked(_)));
}

#[test]
fn an_exact_line_does_not_hide_a_conflicting_reference_in_either_preview() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let sources = fixture(home);
    let file = home.join(".zprofile");
    let line = Shell::Zsh.line();
    for body in [
        format!("{line}\nexport PATH=\"/usr/bin:$PATH\" # added by Tadpole\n"),
        format!("export PATH=\"$HOME/.tadpole/shimbin:$PATH\"\r\n{line}"),
    ] {
        fs::write(&file, &body).unwrap();
        let mut out = Output::ok(json!({}), String::new());
        render(&mut out, &[row(home, &sources, Shell::Zsh)]);
        let preview = &out.json["shell_inventory"][0];
        assert_eq!(preview["action"], "blocked");
        let warning = preview["blocker"].as_str().unwrap();
        assert!(warning.contains("existing Tadpole references"));
        assert!(out.text.contains(warning));
        assert_eq!(fs::read_to_string(&file).unwrap(), body);
    }
}
