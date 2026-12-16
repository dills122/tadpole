//! `tadpole trust`: every field is present, a pasted report carries no repository path unless
//! `--paths` is given, nothing is changed, and the service is never started. The home folder is a
//! temporary one with made-up files; the daemon is the golden-replay fake; no app bundle is there,
//! so `codesign` and the others are SKIPped, and the pinned `/usr/bin/git` is the only program
//! run (for its version).

mod support;

use std::fs;
use std::path::Path;

use serde_json::json;
use support::{tadpole_with, Daemon};

/// SHA-256 of the three bytes "abc" (FIPS 180-4 test vector).
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
/// SHA-256 of the fixture's `git-shim.conf`, `real_git = /usr/bin/git\n`, as setup would record it.
const CONF: &str = "ebb1db1f1dba5270c460aa5c541b9da208b1d135649a1dfbd0f1977c51890468";

/// A fake home with a shim whose checksum the install record states, and one repository whose
/// journal has two entries. The repository's folder name is the made-up secret the report must
/// not show without `--paths`.
fn fake_home(home: &Path, repo: &Path, record_sha: &str) {
    let shimbin = home.join(".tadpole/shimbin");
    fs::create_dir_all(&shimbin).unwrap();
    fs::write(shimbin.join("git"), "abc").unwrap();
    fs::write(shimbin.join("git-shim.conf"), "real_git = /usr/bin/git\n").unwrap();
    let record = json!({
        "schema": 1, "version": "0.0.0", "created_at": "2026-12-09T00:00:00Z",
        "created_by": "tadpole setup 0.0.0",
        "files": [{"path": shimbin.join("git").display().to_string(), "sha256": record_sha},
                  {"path": shimbin.join("git-shim.conf").display().to_string(),
                   "sha256": CONF}],
        "path_line": {"file": home.join(".zshrc").display().to_string(),
                      "line": "export PATH=\"$HOME/.tadpole/shimbin:$PATH\""},
        "agents": [{"label": "io.example.tadpole.service",
                    "plist": home.join("Library/LaunchAgents/x.plist").display().to_string()}],
        "app_path": null,
    });
    fs::write(
        home.join(".tadpole/install.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    let journal = repo.join(".git/tadpole");
    fs::create_dir_all(&journal).unwrap();
    fs::write(
        journal.join("journal.log"),
        "op1\tregister\tIntent\nop1\tregister\tDone\n",
    )
    .unwrap();
}

fn daemon_for(repo: &Path) -> Daemon {
    let d = Daemon::start();
    d.override_result(
        "repos.list",
        json!({"repos": [{"id": "repo_a", "display_name": "secret-project-name",
                          "common_dir": repo.join(".git").display().to_string(),
                          "primary_path": repo.display().to_string()}]}),
    );
    d
}

#[test]
fn every_field_is_there_and_no_repository_path_leaks_by_default() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("secret-project-name");
    fs::create_dir_all(&home).unwrap();
    fake_home(&home, &repo, ABC);
    let d = daemon_for(&repo);

    let run = tadpole_with(
        &d.socket,
        &["trust"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let out = &run.stdout;
    for needle in [
        "Tadpole ",
        "programs",
        "tadpole ",
        "tadpoled ",
        "git shim ",
        "pinned to the real Git at /usr/bin/git",
        "app",
        "SKIP codesign",
        "SKIP spctl",
        "SKIP stapler",
        "service",
        "running",
        "manages",
        "2 repositories enrolled",
        "last actions",
        "register  Done",
        "audit-no-network.sh",
        "Nothing here needs a look.",
    ] {
        assert!(out.contains(needle), "missing {needle:?} in:\n{out}");
    }
    assert!(out.contains(&format!("sha256 {ABC}")), "{out}");
    assert!(out.contains("(matches the install record: yes)"), "{out}");
    // Paths under the home folder are shown as ~/..., and no repository name or path is shown.
    assert!(out.contains("~/.tadpole/shimbin/git"), "{out}");
    assert!(
        !out.contains(home.to_str().unwrap()),
        "home path leaked:\n{out}"
    );
    assert!(
        !out.contains("secret-project-name"),
        "repo name leaked:\n{out}"
    );
    assert!(!run.stderr.contains("secret-project-name"));
}

#[test]
fn paths_are_shown_only_with_the_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("secret-project-name");
    fs::create_dir_all(&home).unwrap();
    fake_home(&home, &repo, ABC);
    let d = daemon_for(&repo);
    let run = tadpole_with(
        &d.socket,
        &["trust", "--paths"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("secret-project-name"), "{}", run.stdout);
}

#[test]
fn json_has_a_stable_documented_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("secret-project-name");
    fs::create_dir_all(&home).unwrap();
    fake_home(&home, &repo, ABC);
    let d = daemon_for(&repo);
    let run = tadpole_with(
        &d.socket,
        &["--json", "trust"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let doc = run.json();
    assert_eq!(doc["schema"], 1);
    assert_eq!(doc["paths_included"], false);
    assert!(doc["version"].is_string());
    assert!(doc.get("build_commit").is_some());
    let names: Vec<&str> = doc["programs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["tadpole", "tadpoled", "git shim"]);
    let shim = &doc["programs"][2];
    assert_eq!(shim["sha256"], ABC);
    assert_eq!(shim["matches_install_record"], true);
    assert_eq!(doc["shim"]["installed"], true);
    assert_eq!(doc["shim"]["real_git"], "/usr/bin/git");
    assert_eq!(doc["shim"]["conf_matches_install_record"], true);
    assert_eq!(doc["app"]["found"], false);
    assert_eq!(doc["app"]["checks"][0]["status"], "skip");
    assert_eq!(doc["service"]["running"], true);
    assert_eq!(doc["service"]["repos_enrolled"], 2);
    assert_eq!(doc["manages"]["install_record"], "found");
    assert_eq!(doc["manages"]["files"][0], "~/.tadpole/shimbin/git");
    assert_eq!(doc["last_actions"][0]["step"], "register");
    assert!(doc["last_actions"][0].get("repo").is_none());
    assert_eq!(doc["network"]["check"], "scripts/audit-no-network.sh");
    assert_eq!(doc["needs_a_look"], json!([]));
    assert!(!run.stdout.contains("secret-project-name"));
}

#[test]
fn a_program_that_does_not_match_the_install_record_needs_a_look() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("r");
    fs::create_dir_all(&home).unwrap();
    fake_home(&home, &repo, &"0".repeat(64));
    let d = daemon_for(&repo);
    let run = tadpole_with(
        &d.socket,
        &["trust"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 5, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("(matches the install record: NO)"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("git shim does not match the checksum"),
        "{}",
        run.stdout
    );
}

#[test]
fn an_unreadable_install_record_is_reported_not_guessed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(home.join(".tadpole")).unwrap();
    fs::write(home.join(".tadpole/install.json"), "not json").unwrap();
    let d = Daemon::start();
    let run = tadpole_with(
        &d.socket,
        &["trust"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 5, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("install record cannot be"),
        "{}",
        run.stdout
    );
}

#[test]
fn no_service_is_a_fact_not_a_failure_and_the_service_is_not_started() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let socket = tmp.path().join("none.sock");
    let run = tadpole_with(
        &socket,
        &["trust"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("not running"), "{}", run.stdout);
    // #790/#869: the shim stays active in enrolled repositories, so do not claim plain Git.
    assert!(
        !run.stdout.contains("plain Git keeps working"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("the shim is still active in enrolled repositories"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("no install record"), "{}", run.stdout);
    assert!(!socket.exists(), "the report must not start a service");
}

#[test]
fn it_changes_nothing_in_the_home_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let repo = tmp.path().join("r");
    fs::create_dir_all(&home).unwrap();
    fake_home(&home, &repo, ABC);
    let snapshot = |root: &Path| -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push((p.display().to_string(), fs::read(&p).unwrap()));
                }
            }
        }
        out.sort();
        out
    };
    let before = (snapshot(&home), snapshot(&repo));
    let d = daemon_for(&repo);
    let run = tadpole_with(
        &d.socket,
        &["trust", "--paths"],
        None,
        &[("HOME", home.as_os_str())],
        None,
    );
    assert_eq!(run.code, 0);
    assert_eq!((snapshot(&home), snapshot(&repo)), before);
    // Only reads: the fake service saw the two read-only calls and nothing else.
    assert_eq!(d.seen_methods(), ["diagnostics.status", "repos.list"]);
}

#[test]
fn trust_takes_no_arguments_but_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let d = Daemon::start();
    let run = tadpole_with(
        &d.socket,
        &["trust", "extra"],
        None,
        &[("HOME", tmp.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 2);
    let run = tadpole_with(
        &d.socket,
        &["status", "--paths"],
        None,
        &[("HOME", tmp.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 2, "--paths belongs to trust only");
}
