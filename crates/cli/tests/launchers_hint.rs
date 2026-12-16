//! #867: the mixed-reach / unobserved-misses hint must print a command that works from a
//! fish-recorded state, where `launchers setup ... --shell zsh --dry-run` is refused.

mod support;

use std::ffi::OsStr;
use std::path::Path;

use serde_json::json;

fn fake_chatgpt_app(home: &Path) {
    let app = home.join("Applications/ChatGPT.app/Contents");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("Info.plist"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.openai.codex</string></dict></plist>\n",
    )
    .unwrap();
}

/// A login shell that answers with the scratch home's shim folder first.
fn fake_login_shell(home: &Path, bin: &Path) -> std::path::PathBuf {
    let shim = home.join(".tadpole/shimbin");
    let script = format!(
        "#!/bin/sh\nprintf '%s' 'TADPOLEPATH<{}:/usr/bin:/bin>'\n",
        shim.display()
    );
    let shell = bin.join("zsh");
    support::executable(&shell, &script);
    shell
}

#[test]
fn the_misses_hint_from_a_fish_recorded_state_prints_a_command_that_previews_a_plan() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("home");
    let stubs = scratch.path().join("stubs");
    let bin = scratch.path().join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    support::stand_in_programs(&stubs);
    fake_chatgpt_app(&home);
    let shell = fake_login_shell(&home, &bin);

    // `tadpole setup` records the PATH line in the fish startup file.
    let fish = home.join(".config/fish/config.fish");
    std::fs::create_dir_all(fish.parent().unwrap()).unwrap();
    std::fs::write(&fish, "# mine\n").unwrap();
    let setup = support::tadpole_with(
        &scratch.path().join("unused.sock"),
        &[
            "setup",
            "--from",
            stubs.to_str().unwrap(),
            "--no-service",
            "--yes",
            "--add-path-line",
            "--shell",
            "fish",
        ],
        None,
        &[
            ("HOME", home.as_os_str()),
            ("XDG_CONFIG_HOME", home.join(".config").as_os_str()),
        ],
        None,
    );
    assert_eq!(setup.code, 0, "{}{}", setup.stdout, setup.stderr);
    let record = home.join(".tadpole/install.json");
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert!(
        doc["path_line"]["file"]
            .as_str()
            .unwrap()
            .ends_with(".config/fish/config.fish"),
        "{doc}"
    );

    let daemon = support::Daemon::start();
    let mut status = support::golden("diagnostics.status.response")["result"].clone();
    status["counts"]["missed"] = json!(5);
    status["launchers"] = json!([]);
    daemon.override_result("diagnostics.status", status);

    let config_home = home.join(".config");
    let env: Vec<(&str, &OsStr)> = vec![
        ("HOME", home.as_os_str()),
        ("SHELL", shell.as_os_str()),
        ("ZDOTDIR", home.as_os_str()),
        ("XDG_CONFIG_HOME", config_home.as_os_str()),
    ];
    let verify = support::tadpole_with(
        &daemon.socket,
        &[
            "launchers",
            "verify",
            "codex_desktop",
            "--probe-login-shell",
        ],
        None,
        &env,
        None,
    );
    let line = verify
        .stdout
        .lines()
        .find(|l| l.contains("Preview"))
        .unwrap_or_else(|| panic!("no preview hint in\n{}{}", verify.stdout, verify.stderr));
    let start = line
        .find("tadpole ")
        .unwrap_or_else(|| panic!("no tadpole command in {line:?}"));
    let command = line[start..].trim();
    let args: Vec<&str> = command.split_whitespace().skip(1).collect();

    let record_before = std::fs::read(&record).unwrap();
    let fish_before = std::fs::read(&fish).unwrap();
    let hint = support::tadpole_with(&daemon.socket, &args, None, &env, None);
    assert_eq!(
        hint.code, 0,
        "printed hint `{command}` failed:\n{}{}",
        hint.stdout, hint.stderr
    );
    assert!(
        hint.stdout.contains("Shell plan for this account")
            && hint.stdout.contains("--apply-shell-plan"),
        "printed hint `{command}` did not produce a plan:\n{}{}",
        hint.stdout,
        hint.stderr
    );
    // Preview only: no file changed and no zsh profile was made.
    assert_eq!(std::fs::read(&record).unwrap(), record_before);
    assert_eq!(std::fs::read(&fish).unwrap(), fish_before);
    assert!(!home.join(".zprofile").exists());
}
