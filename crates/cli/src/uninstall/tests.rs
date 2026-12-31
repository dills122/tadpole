use std::cell::{Cell, RefCell};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};

use super::repos::{gone, release_outcome};
use super::words::{leaves, SHIM_GONE_NOTE};
use super::*;
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::launchd::{APP_LABEL, SERVICE_LABEL};
use crate::setup::manifest::{AgentEntry, FileEntry, Manifest, PathLine};
use crate::setup::{path_line, sha256};

#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
    answering: Cell<bool>,
    refuse: RefCell<Vec<String>>,
    enrolled: Option<Value>,
    fail_agent: Cell<bool>,
    /// A home whose `~/.tadpole` lock is looked at each time a step changes something.
    lock_probe: RefCell<Option<PathBuf>>,
    locked_at: RefCell<Vec<bool>>,
    /// The socket of a stand-in service: repositories are released through the real client.
    service: Option<PathBuf>,
}

impl Fake {
    fn probe(&self) {
        if let Some(home) = self.lock_probe.borrow().as_ref() {
            self.locked_at
                .borrow_mut()
                .push(crate::setup::manifest::is_locked(home));
        }
    }
}

impl Services for Fake {
    fn answers(&self) -> bool {
        self.answering.get()
    }
    fn manual_running(&self) -> bool {
        false
    }
    fn stop_manual(&self) -> Result<(), String> {
        Ok(())
    }
    fn agent_runs(&self, _: &Path) -> bool {
        false
    }
    fn install_agent(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn start_plain(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn app_login_installed(&self, _: &Path) -> bool {
        false
    }
    fn install_app_login(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn uninstall_agent(&self) -> Result<(), String> {
        self.probe();
        self.calls.borrow_mut().push("uninstall_agent".into());
        if self.fail_agent.get() {
            return Err("launchd said no".into());
        }
        Ok(())
    }
    fn stop_service(&self) -> Result<(), String> {
        self.probe();
        self.calls.borrow_mut().push("stop_service".into());
        self.answering.set(false);
        Ok(())
    }
    fn uninstall_app_login(&self) -> Result<(), String> {
        self.calls.borrow_mut().push("uninstall_app_login".into());
        Ok(())
    }
    fn quit_app(&self, app: &Path) -> Result<(), String> {
        self.probe();
        self.calls
            .borrow_mut()
            .push(format!("quit_app {}", app.display()));
        Ok(())
    }
}

impl Purger for Fake {
    fn enrolled(&self) -> Option<Value> {
        self.enrolled.clone()
    }
    fn release_purge(&self, repo: &Path) -> Result<bool, String> {
        if let Some(socket) = &self.service {
            let client = &crate::client::Client::new(socket.clone());
            return RealPurger { client }.release_purge(repo);
        }
        let name = repo.display().to_string();
        if self.refuse.borrow().contains(&name) {
            return Err("unfinished operations are still in it".into());
        }
        self.calls
            .borrow_mut()
            .push(format!("release_purge {name}"));
        Ok(true)
    }
}

/// A scratch home with setup's files placed and recorded.
fn placed(home: &Path) -> Manifest {
    let mut m = Manifest::new("1.0.0", UNIX_EPOCH);
    for (rel, body) in [
        (".tadpole/bin/tadpole", "tadpole"),
        (".tadpole/bin/tadpoled", "tadpoled"),
        (".tadpole/shimbin/git", "shim"),
        (".tadpole/shimbin/git-shim.conf", "real_git = /x"),
    ] {
        let p = home.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        m.files.push(FileEntry {
            path: p.display().to_string(),
            sha256: sha256::hex(body.as_bytes()),
        });
    }
    m.save(&home.join(".tadpole/install.json")).unwrap();
    m
}

fn go(
    home: &Path,
    fake: &Fake,
    opts: Options,
    interactive: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
) -> Output {
    let env = Env {
        home: home.to_path_buf(),
        services: fake,
        purger: fake,
    };
    run(&env, opts, interactive, ask).unwrap()
}

fn uninstall_yes(home: &Path, fake: &Fake) -> Output {
    go(home, fake, yes(), false, &mut |q| panic!("asked: {q}"))
}

fn yes() -> Options {
    Options {
        yes: true,
        ..Options::default()
    }
}

#[test]
fn a_record_a_rollback_left_in_the_older_layout_uninstalls_from_the_newer_version() {
    use crate::setup::manifest::records::{Line, Origin};
    use crate::setup::path_line::Shell;
    // #871: after rollback and an update again, the carrier is this version's record, not
    // an unknown program: uninstall reads it and leaves lines it did not write.
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let mut m = placed(h);
    let fish = Shell::Fish.file(h);
    fs::create_dir_all(fish.parent().unwrap()).unwrap();
    fs::write(&fish, format!("{}\n", Shell::Fish.line())).unwrap();
    let zsh = h.join(".zprofile");
    fs::write(&zsh, format!("# mine\n{}\n", Shell::Zsh.line())).unwrap();
    m.path_line = Some(crate::setup::manifest::PathLine {
        file: fish.display().to_string(),
        line: Shell::Fish.line().into(),
        created: false,
        by_launchers: false,
        added_newline: None,
    });
    let mut records = m.shell_records();
    records.lines.insert(
        zsh.display().to_string(),
        Line {
            shell: Some(Shell::Zsh),
            line: Shell::Zsh.line().into(),
            created: false,
            setup: true,
            origin: Origin::External,
            placement: None,
        },
    );
    m.path_line = None;
    m.records = Some(records);
    m.project_v1().unwrap();
    assert!(m.carried());
    let path = h.join(".tadpole/install.json");
    m.save(&path).unwrap();
    let (fish_before, zsh_before) = (fs::read(&fish).unwrap(), fs::read(&zsh).unwrap());
    let fake = Fake::default();
    let dry = go(
        h,
        &fake,
        Options {
            dry_run: true,
            yes: false,
            purge: false,
        },
        false,
        &mut |_| panic!(),
    );
    assert_eq!(dry.code, exit::OK, "{}", dry.text);
    assert!(dry.text.contains(".zprofile"), "{}", dry.text);
    assert!(!dry.text.contains("newer Tadpole"), "{}", dry.text);
    let out = go(h, &fake, yes(), false, &mut |_| panic!());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!path.exists());
    assert_eq!(fs::read(&fish).unwrap(), fish_before);
    assert_eq!(fs::read(&zsh).unwrap(), zsh_before);
}

#[test]
fn pending_shell_records_block_uninstall_before_any_removal() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    let mut records = m.shell_records();
    records.pending = Some(json!({"unknown": "future operation"}));
    m.records = Some(records);
    let path = home.path().join(".tadpole/install.json");
    m.save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let fake = Fake::default();
    let out = go(home.path(), &fake, yes(), false, &mut |_| panic!());
    assert_eq!(out.code, exit::REFUSED, "{}", out.text);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(fake.calls.borrow().is_empty());
    assert!(home.path().join(".tadpole/shimbin/git").is_file());
}

#[test]
fn agents_are_removed_the_service_stopped_and_the_app_asked_to_quit_in_the_right_order() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.agents.push(AgentEntry {
        label: APP_LABEL.into(),
        plist: "a".into(),
    });
    m.agents.push(AgentEntry {
        label: SERVICE_LABEL.into(),
        plist: "b".into(),
    });
    m.app_path = Some("/Applications/Tadpole.app".into());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake::default();
    fake.answering.set(true);
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(
        *fake.calls.borrow(),
        [
            "uninstall_app_login",
            "quit_app /Applications/Tadpole.app",
            "uninstall_agent",
            "stop_service"
        ]
    );
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn a_login_agent_setup_did_not_install_is_never_removed() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path()); // no agents recorded
    let fake = Fake::default();
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK);
    assert!(fake.calls.borrow().is_empty(), "{:?}", fake.calls.borrow());
}

#[test]
fn a_failure_stops_the_run_keeps_the_record_and_a_second_run_finishes() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.agents.push(AgentEntry {
        label: SERVICE_LABEL.into(),
        plist: "b".into(),
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake::default();
    fake.fail_agent.set(true);
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        out.text.contains("STOPPED at step 1") && out.text.contains("launchd said no"),
        "{}",
        out.text
    );
    // Nothing after the failed step ran, and the record is still there.
    assert!(home.path().join(".tadpole/bin/tadpole").exists());
    assert!(home.path().join(".tadpole/install.json").exists());
    // Next time it works.
    fake.fail_agent.set(false);
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!home.path().join(".tadpole").exists());
}

#[test]
fn a_half_finished_uninstall_is_continued_from_the_record() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    // A first run got as far as removing the shim files (and updating the record).
    let mut m = Manifest::load(&home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    for name in ["git", "git-shim.conf"] {
        fs::remove_file(home.path().join(".tadpole/shimbin").join(name)).unwrap();
    }
    m.files.retain(|f| !f.path.contains("shimbin"));
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(
        !out.text.contains("shim "),
        "no shim step is planned again: {}",
        out.text
    );
    assert!(!home.path().join(".tadpole").exists());
}

fn purge_yes(home: &Path, fake: &Fake) -> Output {
    let opts = Options {
        purge: true,
        ..yes()
    };
    go(home, fake, opts, false, &mut |q| panic!("asked: {q}"))
}

/// Setup's files, its zsh line, the service's state folder and these enrolled repositories.
fn placed_with_repos(home: &Path, repos: &[&str]) -> (PathBuf, PathBuf) {
    use crate::setup::manifest::records::{Line, Origin, Placement};
    use crate::setup::path_line::Shell;
    use std::os::unix::fs::MetadataExt;
    let mut m = placed(home);
    m.repos = repos.iter().map(|r| r.to_string()).collect();
    let zsh = home.join(".zprofile");
    fs::write(&zsh, format!("# mine\n{}\n", Shell::Zsh.line())).unwrap();
    let mut records = m.shell_records();
    records.lines.insert(
        zsh.display().to_string(),
        Line {
            shell: Some(Shell::Zsh),
            line: Shell::Zsh.line().into(),
            created: false,
            setup: true,
            origin: Origin::Tadpole,
            placement: Some(Placement {
                target: zsh.canonicalize().unwrap().display().to_string(),
                device: 1,
                inode: fs::metadata(&zsh).unwrap().ino(),
                separator: false,
                before: "ab".repeat(32),
                after: "cd".repeat(32),
            }),
        },
    );
    m.records = Some(records);
    m.save(&home.join(".tadpole/install.json")).unwrap();
    let support = home.join("Library/Application Support/Tadpole");
    fs::create_dir_all(&support).unwrap();
    fs::write(support.join("registry.db"), "x").unwrap();
    (zsh, support)
}

/// #1041: the state folders and the record are what a retry needs, so a repository that
/// cannot be released stops the run while all of them, and the service, are still there.
#[test]
fn purge_stops_before_anything_else_goes_when_a_repository_refuses_and_can_be_run_again() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (zsh, support) = placed_with_repos(h, &["/r/one", "/r/two"]);
    let line = fs::read(&zsh).unwrap();
    let fake = Fake::default();
    fake.answering.set(true);
    fake.refuse.borrow_mut().push("/r/two".into());

    let out = purge_yes(h, &fake);
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.text);
    assert!(!out.text.contains("Tadpole is uninstalled"), "{}", out.text);
    for said in [
        "/r/two: unfinished operations are still in it",
        "`tadpole uninstall --purge` again",
        "without `--purge`",
    ] {
        assert!(out.text.contains(said), "{said}: {}", out.text);
    }
    assert_eq!(
        *fake.calls.borrow(),
        ["release_purge /r/one"],
        "the service was not stopped"
    );
    assert!(support.join("registry.db").exists());
    assert!(h.join(".tadpole/shimbin/git").exists());
    assert_eq!(fs::read(&zsh).unwrap(), line, "the PATH line stays too");
    let left = Manifest::load(&h.join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert_eq!(
        left.repos,
        ["/r/two"],
        "the released one is not tried again"
    );

    fake.refuse.borrow_mut().clear();
    fake.calls.borrow_mut().clear();
    let out = purge_yes(h, &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(fake.calls.borrow()[0], "release_purge /r/two");
    assert!(!support.exists() && !h.join(".tadpole").exists());
    assert_eq!(fs::read_to_string(&zsh).unwrap(), "# mine\n");
}

/// A repository that is gone could never be released, so stopping for it would stop every
/// run. It may also have been moved, with Tadpole's folder in it, so nothing says it is
/// clean. One on a disk that is not connected is still there.
#[test]
fn purge_goes_on_only_past_a_repository_that_is_gone() {
    for (rel, said) in [
        ("gone", Some("no repository was found at")),
        // The folder is still there, without a repository in it.
        ("emptied", Some("no repository was found at")),
        ("/Volumes/no such disk/repo", None),
        ("refused", None),
        ("refused-bare", None),
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let root = h.join(rel);
        let git = if rel == "refused-bare" {
            root.clone()
        } else {
            root.join(".git")
        };
        if rel == "emptied" {
            fs::create_dir(&root).unwrap();
        }
        if rel.starts_with("re") {
            fs::create_dir_all(git.join("objects")).unwrap();
            fs::create_dir_all(git.join("refs")).unwrap();
            fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        }
        if rel.starts_with("refused") {
            fs::create_dir_all(git.join("tadpole")).unwrap();
        }
        let repo = root.display().to_string();
        let (_, support) = placed_with_repos(h, &[&repo]);
        let fake = Fake::default();
        fake.refuse.borrow_mut().push(repo.clone());
        let out = purge_yes(h, &fake);
        let want = if said.is_some() {
            exit::OK
        } else {
            exit::FAILURE
        };
        assert_eq!(out.code, want, "{rel}: {}", out.text);
        assert_eq!(support.exists(), said.is_none(), "{rel}");
        let line = format!("{} {repo}", said.unwrap_or("not running):"));
        assert!(out.text.contains(&line), "{rel}: {}", out.text);
    }
}

/// The service answers for the repository around a path it does not know, so asking about
/// one that is gone could release another one.
#[test]
fn purge_never_asks_the_service_to_release_a_repository_that_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let outer = h.join("outer").display().to_string();
    let gone = h.join("outer/gone").display().to_string();
    fs::create_dir_all(h.join("outer/.git")).unwrap();
    fs::create_dir(&gone).unwrap();
    placed_with_repos(h, &[&gone]);
    let fake = Fake {
        enrolled: Some(json!({"repos": [{"id": "repo_a", "primary_path": outer}]})),
        ..Fake::default()
    };
    let out = purge_yes(h, &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let said = format!("{outer} is outside the setup record");
    assert!(out.text.contains(&said), "{}", out.text);
    let calls = fake.calls.borrow();
    assert!(!calls.iter().any(|c| c.starts_with("release")), "{calls:?}");
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .env("HOME", dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// A repository at `at` with Tadpole's folder in it.
fn enrolled_repo(at: &Path) {
    fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q"]);
    git(at, &["commit", "-q", "--allow-empty", "-m", "one"]);
    fs::create_dir(at.join(".git/tadpole")).unwrap();
}

/// A service that lists `repos` (id, primary checkout) and answers `repos.remove` with
/// `refusal`, or by releasing. Gives its socket and the ids it was asked to release.
fn service(
    dir: &Path,
    repos: &[(&str, &Path)],
    refusal: Option<&'static str>,
) -> (PathBuf, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let list: Vec<Value> = repos
        .iter()
        .map(|(id, at)| {
            let at = at.canonicalize().unwrap();
            json!({"id": id, "display_name": id, "primary_path": at, "common_dir": at.join(".git")})
        })
        .collect();
    let socket = dir.join("s.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let Ok(call) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let mut reply = json!({"id": call["id"], "result": {"repos": list}});
            if call["method"] == "repos.remove" {
                let id = call["params"]["repo_id"].as_str().unwrap();
                log.lock().unwrap().push(id.to_string());
                reply["result"] = json!({"released_worktrees": 0});
                if let Some(why) = refusal {
                    reply = json!({"id": call["id"], "error": {"message": why}});
                }
            }
            let _ = writeln!(stream, "{reply}");
        }
    });
    (socket, asked)
}

/// The repository around a recorded path is another one: its state is not ours to remove.
#[test]
fn purge_releases_the_recorded_repository_and_never_the_one_around_it() {
    type Setup = fn(&Path, &Path);
    let cases: [(&str, Setup, &[&str], &str); 4] = [
        (
            "a linked worktree of another repository",
            |root, inner| {
                enrolled_repo(&root.join("b"));
                let to = inner.to_str().unwrap();
                git(&root.join("b"), &["worktree", "add", "-q", "--detach", to]);
            },
            &["repo_b"],
            "released 1",
        ),
        (
            "released before",
            |_, inner| {
                enrolled_repo(inner);
                fs::remove_dir(inner.join(".git/tadpole")).unwrap();
            },
            &[],
            "nothing of Tadpole's was left in",
        ),
        (
            "released before, with the folder left",
            |_, inner| enrolled_repo(inner),
            &[],
            "released 1",
        ),
        (
            "deleted with the folder it was in",
            |_, _| {},
            &[],
            "no repository was found at",
        ),
    ];
    for (what, setup, want, said) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (a, inner) = (root.join("a"), root.join("a/x/inner"));
        enrolled_repo(&a);
        setup(&root, &inner);
        let mut listed = vec![("repo_a", a.as_path())];
        let b = root.join("b");
        if b.exists() {
            listed.push(("repo_b", b.as_path()));
        }
        let (socket, asked) = service(&root, &listed, None);
        let home = tempfile::tempdir().unwrap();
        placed_with_repos(home.path(), &[inner.to_str().unwrap()]);
        let fake = Fake {
            service: Some(socket),
            ..Fake::default()
        };
        let out = purge_yes(home.path(), &fake);
        assert_eq!(*asked.lock().unwrap(), want, "{what}: {}", out.text);
        assert_eq!(out.code, exit::OK, "{what}: {}", out.text);
        assert!(out.text.contains(said), "{what}: {}", out.text);
        assert!(a.join(".git/tadpole").is_dir(), "{what}");
        for released in [b.join(".git/tadpole"), inner.join(".git/tadpole")] {
            assert!(!released.exists(), "{what}");
        }
    }
}

/// No Tadpole folder does not mean released: the service still has the repository.
#[test]
fn a_refused_release_stops_purge_when_the_state_folder_is_missing_too() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("r");
    enrolled_repo(&repo);
    fs::remove_dir(repo.join(".git/tadpole")).unwrap();
    let (socket, asked) = service(tmp.path(), &[("repo_a", &repo)], Some("It is busy."));
    let home = tempfile::tempdir().unwrap();
    let (_, support) = placed_with_repos(home.path(), &[repo.to_str().unwrap()]);
    let fake = Fake {
        service: Some(socket),
        ..Fake::default()
    };
    let out = purge_yes(home.path(), &fake);
    assert_eq!(*asked.lock().unwrap(), ["repo_a"], "{}", out.text);
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(out.text.contains("It is busy."), "{}", out.text);
    assert!(support.exists());
    assert!(home.path().join(".tadpole/install.json").exists());
}

/// What is told only once must be told by the run that stops, and by the one that ends.
#[test]
fn a_stopped_purge_still_names_the_repositories_it_did_not_find() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let moved = h.join("moved").display().to_string();
    placed_with_repos(h, &[&moved, "/r/two"]);
    let fake = Fake::default();
    fake.refuse.borrow_mut().push("/r/two".into());
    let said = format!("no repository was found at {moved} (if you moved it");
    for code in [exit::FAILURE, exit::OK] {
        let out = purge_yes(h, &fake);
        assert_eq!(out.code, code, "{}", out.text);
        assert!(out.text.contains(&said), "{}", out.text);
        assert!(out.json.to_string().contains(&said), "{}", out.json);
        fake.refuse.borrow_mut().clear();
    }
}

#[test]
fn a_missing_repository_is_gone_unless_its_disk_may_be_away() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    std::os::unix::fs::symlink("/Volumes/no such disk", h.join("link")).unwrap();
    for (path, want) in [
        (h.join("repo"), true),
        (h.join("batch/of/repos/repo"), true),
        (h.join("link/repo"), false),
        ("/Volumes/no such disk/code/repo".into(), false),
        ("/no such mount/repo".into(), false),
    ] {
        assert_eq!(gone(&path), want, "{path:?}");
    }
}

#[test]
fn a_release_that_left_the_state_folder_gives_that_as_the_reason() {
    let left = "The repository is released, but /r/.git/tadpole was NOT removed: denied";
    let text = format!("Released r: Tadpole no longer manages it.\nNothing was deleted.\n{left}");
    let out = Output {
        json: json!({}),
        text,
        code: exit::FAILURE,
    };
    assert_eq!(release_outcome(Ok(out)), Err(left.to_string()));
}

#[test]
fn without_purge_no_repository_is_released() {
    let home = tempfile::tempdir().unwrap();
    let (_, support) = placed_with_repos(home.path(), &["/r/one"]);
    let fake = Fake::default();
    fake.refuse.borrow_mut().push("/r/one".into());
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(fake.calls.borrow().is_empty());
    assert!(support.exists());
}

#[test]
fn purge_asks_a_second_question_that_names_the_folders_and_a_no_removes_nothing() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let support = home.path().join("Library/Application Support/Tadpole");
    fs::create_dir_all(&support).unwrap();
    let mut questions = Vec::new();
    let out = go(
        home.path(),
        &Fake::default(),
        Options {
            purge: true,
            ..Options::default()
        },
        true,
        &mut |q| {
            questions.push(q.to_string());
            Ok(questions.len() == 1) // yes to the first, no to the second
        },
    );
    assert_eq!(out.code, exit::OK);
    assert_eq!(questions.len(), 2, "{questions:?}");
    assert!(
        questions[1].contains("Application Support/Tadpole")
            && questions[1].contains("Logs/Tadpole"),
        "{}",
        questions[1]
    );
    assert!(
        support.exists() && home.path().join(".tadpole/install.json").exists(),
        "a no to the second question changes nothing"
    );
    assert!(out.text.contains("Nothing was changed"));
}

#[test]
fn the_path_line_is_removed_only_if_it_is_still_exactly_the_line() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    let rc = home.path().join(".zprofile");
    let line = "export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole";
    fs::write(&rc, format!("# mine\n{line}\nalias g=git\n")).unwrap();
    m.appended = true;
    m.path_line = Some(PathLine {
        file: rc.display().to_string(),
        line: line.into(),
        created: false,
        by_launchers: false,
        added_newline: None,
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    uninstall_yes(home.path(), &Fake::default());
    assert_eq!(fs::read_to_string(&rc).unwrap(), "# mine\nalias g=git\n");
}

#[test]
fn the_programs_that_rely_on_the_line_are_named_before_it_goes() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    let rc = home.path().join(".zprofile");
    let line = "export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole";
    fs::write(&rc, format!("{line}\n")).unwrap();
    m.path_line = Some(PathLine {
        file: rc.display().to_string(),
        line: line.into(),
        created: false,
        by_launchers: true,
        added_newline: None,
    });
    m.launchers.insert(
        "claude_desktop".into(),
        crate::setup::manifest::LauncherRecord {
            mechanism: "path_line".into(),
            file: rc.display().to_string(),
            line: line.into(),
            set_up_at: "2027-01-15T08:00:00Z".into(),
            relaunch_required: false,
        },
    );
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let dry = Options {
        dry_run: true,
        ..yes()
    };
    let out = go(home.path(), &Fake::default(), dry, false, &mut |q| {
        panic!("asked: {q}")
    });
    assert!(
        out.text
            .contains("These programs rely on it: Claude (desktop)."),
        "{}",
        out.text
    );
    // #596: never "keeps working until restarted": an open app may hold the shim's path.
    assert!(
        !out.text.contains("once they are restarted"),
        "{}",
        out.text
    );
    assert!(
        out.text
            .contains("If Claude (desktop) is open, quit and reopen it after this"),
        "{}",
        out.text
    );
    uninstall_yes(home.path(), &Fake::default());
    assert_eq!(fs::read_to_string(&rc).unwrap(), "");
}

/// Write a service agent file at the known path, running `program`, carrying our owner line
/// or not.
fn agent_file(home: &Path, program: &Path, ours: bool) -> PathBuf {
    let plist = home
        .join("Library/LaunchAgents")
        .join(format!("{SERVICE_LABEL}.plist"));
    fs::create_dir_all(plist.parent().unwrap()).unwrap();
    let mut text = crate::launchd::service_plist(
        program,
        Path::new("/s.sock"),
        Path::new("/r.db"),
        Path::new("/l.log"),
    );
    if !ours {
        text = text.replace(crate::launchd::OWNER_MARK, "someone else's");
    }
    fs::write(&plist, text).unwrap();
    plist
}

#[test]
fn a_service_agent_left_out_of_the_record_is_removed_only_when_it_runs_the_program_setup_placed() {
    // #518: setup writes the agent file before launchd loads it; a failed load leaves the
    // file but no record. Uninstall removes it only when it is ours and runs exactly the
    // ~/.tadpole/bin/tadpoled that setup placed (and that this uninstall deletes).
    let home = tempfile::tempdir().unwrap();
    placed(home.path()); // no agents recorded
    let daemon = home.path().join(".tadpole/bin/tadpoled");
    agent_file(home.path(), &daemon, true);
    let fake = Fake::default();
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(*fake.calls.borrow(), ["uninstall_agent"], "{}", out.text);

    // Not ours, another program, or a program setup did not place: left alone.
    for case in ["not ours", "another program", "not placed by setup"] {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let daemon = home.path().join(".tadpole/bin/tadpoled");
        match case {
            "not ours" => {
                agent_file(home.path(), &daemon, false);
            }
            "another program" => {
                agent_file(home.path(), Path::new("/opt/tadpole/tadpoled"), true);
            }
            _ => {
                agent_file(home.path(), &daemon, true);
                let key = daemon.display().to_string();
                m.files.retain(|f| f.path != key);
                m.save(&home.path().join(".tadpole/install.json")).unwrap();
            }
        }
        let fake = Fake::default();
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::OK, "{case}: {}", out.text);
        assert!(
            fake.calls.borrow().is_empty(),
            "{case}: {:?}",
            fake.calls.borrow()
        );
    }
}

#[test]
fn the_app_is_asked_to_quit_even_when_setup_installed_no_login_agent() {
    // Review of #424: declining app-at-login leaves no agent, but the app still runs.
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.app_path = Some("/Applications/Tadpole.app".into());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake::default();
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(
        *fake.calls.borrow(),
        ["quit_app /Applications/Tadpole.app"],
        "no agent was installed, so none is removed"
    );
}

#[test]
fn a_failed_purge_keeps_the_record_so_a_retry_finishes_the_job() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let support = home.path().join("Library/Application Support/Tadpole");
    fs::create_dir_all(&support).unwrap();
    fs::write(support.join("registry.db"), "x").unwrap();
    // A folder that cannot be emptied: its parent is not writable.
    fs::set_permissions(&support, fs::Permissions::from_mode(0o500)).unwrap();
    let purge = Options {
        purge: true,
        yes: true,
        ..Options::default()
    };
    let out = go(home.path(), &Fake::default(), purge, false, &mut |q| {
        panic!("asked: {q}")
    });
    fs::set_permissions(&support, fs::Permissions::from_mode(0o700)).unwrap();
    if out.code == exit::OK {
        return; // running as a user who ignores modes (root): nothing to prove
    }
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        home.path().join(".tadpole/install.json").exists(),
        "the record stays until the purge is done"
    );
    // Fixed, the same command finishes it (it does not say there is nothing to do).
    let out = go(home.path(), &Fake::default(), purge, false, &mut |q| {
        panic!("asked: {q}")
    });
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!support.exists() && !home.path().join(".tadpole").exists());
}

#[test]
fn a_release_that_could_not_remove_the_state_folder_is_a_failure_not_a_success() {
    let ok = Output::ok(json!({}), "released".into());
    assert_eq!(release_outcome(Ok(ok)), Ok(()));
    let failed = Output {
        json: json!({"purge_error": "permission denied"}),
        text: "Released acme, but could not remove its state folder: permission denied".into(),
        code: exit::FAILURE,
    };
    let err = release_outcome(Ok(failed)).unwrap_err();
    assert!(err.contains("permission denied"), "{err}");
    assert!(release_outcome(Err(CliError::Local("nope".into()))).is_err());
}

#[test]
fn both_modes_of_leaves_name_the_apps_preferences_and_update_caches() {
    let home = tempfile::tempdir().unwrap();
    for purge in [false, true] {
        let text = leaves(home.path(), purge).join("\n");
        for path in [
            "~/Library/Preferences/io.github.dills122.tadpole.plist",
            "~/Library/Caches",
            "~/Library/HTTPStorages",
        ] {
            assert!(text.contains(path), "purge={purge}: {path}\n{text}");
        }
    }
}

#[test]
fn the_previous_version_an_upgrade_kept_goes_with_the_install() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let prev = home.path().join(".tadpole/previous/0.9.0/bin");
    fs::create_dir_all(&prev).unwrap();
    fs::write(prev.join("tadpole"), "old").unwrap();
    // And the one an update was still making when the Mac lost power (#1084).
    let unfinished = home.path().join(".tadpole/previous.new/1.0.0/state");
    fs::create_dir_all(&unfinished).unwrap();
    fs::create_dir_all(home.path().join(".tadpole/previous.old/0.8.0/state")).unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!home.path().join(".tadpole").exists(), "{}", out.text);
}

#[test]
fn the_hold_a_rollback_wrote_goes_with_the_install() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    fs::write(
        home.path()
            .join(".tadpole")
            .join(crate::setup::upgrade::HOLD_FILE),
        "{\"schema\": 1}\n",
    )
    .unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!home.path().join(".tadpole").exists(), "{}", out.text);
}

#[test]
fn removing_the_shim_tells_open_bash_terminals_to_forget_it() {
    // Audit C F9 [measured]: an open bash keeps the hashed shim path and `git`
    // then fails with 127 until `hash -r`.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(out.text.contains("hash -r"), "{}", out.text);
    assert!(out.text.contains("open a new terminal"), "{}", out.text);
    assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

    // No shim was placed: no such note.
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.files.retain(|f| !f.path.contains("shimbin"));
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(!out.text.contains("hash -r"), "{}", out.text);
    assert!(out.json.get("note").is_none(), "{}", out.json);
}

#[test]
fn a_run_that_stops_after_removing_the_shim_still_says_how_to_forget_it() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    // The binaries step comes after the shim step; a read-only folder fails it.
    let bin = home.path().join(".tadpole/bin");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(bin.join("probe"), "").is_ok() {
        return; // root writes into a read-only folder
    }
    let out = uninstall_yes(home.path(), &Fake::default());
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(out.text.contains("STOPPED"), "{}", out.text);
    assert!(out.text.contains("hash -r"), "{}", out.text);
    assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

    // A dry run removes nothing and says nothing about it.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let dry = go(
        home.path(),
        &Fake::default(),
        Options {
            dry_run: true,
            ..Options::default()
        },
        false,
        &mut |q| panic!("asked: {q}"),
    );
    assert!(!dry.text.contains("hash -r"), "{}", dry.text);
}

// ---- the record lock (#581 item 1, audit G2) ---------------------------------------------

const ZLINE: &str =
    "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole";

/// What `tadpole launchers setup claude_desktop --add-path-line` writes, record first, then
/// the line (`launchers/wire.rs`), done here by hand so the test controls the moment.
fn launchers_setup_by_hand(home: &Path) {
    let path = home.join(".tadpole/install.json");
    let rc = home.join(".zprofile");
    let mut m = Manifest::load(&path).unwrap().unwrap();
    m.path_line = Some(PathLine {
        file: rc.display().to_string(),
        line: ZLINE.into(),
        created: true,
        by_launchers: true,
        added_newline: None,
    });
    m.launchers.insert(
        "claude_desktop".into(),
        crate::setup::manifest::LauncherRecord {
            mechanism: "path_line".into(),
            file: rc.display().to_string(),
            line: ZLINE.into(),
            set_up_at: "2027-01-15T08:00:00Z".into(),
            relaunch_required: false,
        },
    );
    m.save(&path).unwrap();
    fs::write(&rc, format!("{ZLINE}\n")).unwrap();
}

fn assert_untouched_with_the_new_record(home: &Path, out: &Output) {
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert_eq!(out.json["outcome"], "stopped", "{}", out.json);
    assert_eq!(out.json["changed"], false, "{}", out.json);
    assert!(out.text.contains("Nothing was changed"), "{}", out.text);
    // Nothing of setup's went, and the launchers record and its line are both still there:
    // never a line that no record owns.
    assert!(home.join(".tadpole/shimbin/git").exists());
    assert!(home.join(".tadpole/bin/tadpole").exists());
    let m = Manifest::load(&home.join(".tadpole/install.json"))
        .unwrap()
        .expect("the record is kept");
    assert!(m.launchers.contains_key("claude_desktop"), "{m:?}");
    assert!(m.path_line.is_some(), "{m:?}");
    assert_eq!(
        fs::read_to_string(home.join(".zprofile")).unwrap(),
        format!("{ZLINE}\n")
    );
}

#[test]
fn a_launchers_setup_while_uninstall_asks_stops_the_uninstall_and_loses_no_record() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let h = home.path().to_path_buf();
    let out = go(
        home.path(),
        &Fake::default(),
        Options::default(),
        true,
        &mut |_| {
            launchers_setup_by_hand(&h);
            Ok(true)
        },
    );
    assert!(out.text.contains("changed after"), "{}", out.text);
    assert_untouched_with_the_new_record(home.path(), &out);
}

#[test]
fn uninstall_waits_for_a_launchers_change_under_way_and_then_stops_on_its_record() {
    // Two threads: one holds the record lock the way `launchers setup` does while it
    // writes; uninstall is answered during that, so it has to wait for the lock, then see
    // the new record and stop. If the other change took longer than the bounded wait,
    // uninstall stops without the lock instead; either way it changes nothing.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let h = home.path().to_path_buf();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let other = std::thread::spawn(move || {
        let held = crate::setup::manifest::lock(&h).unwrap();
        locked_tx.send(()).unwrap();
        go_rx.recv().unwrap();
        // Uninstall has its answer now; it either waits for this lock or has not reached it
        // yet. Both orders end the same: it reads the new record under the lock and stops.
        launchers_setup_by_hand(&h);
        drop(held);
    });
    locked_rx.recv().unwrap();
    let out = go(
        home.path(),
        &Fake::default(),
        Options::default(),
        true,
        &mut |_| {
            go_tx.send(()).unwrap();
            Ok(true)
        },
    );
    other.join().unwrap();
    assert_untouched_with_the_new_record(home.path(), &out);
}

#[test]
fn uninstall_holds_the_record_lock_while_it_changes_things() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.agents.push(AgentEntry {
        label: SERVICE_LABEL.into(),
        plist: "/x".into(),
    });
    m.app_path = Some("/Applications/Tadpole.app".into());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake::default();
    fake.answering.set(true);
    *fake.lock_probe.borrow_mut() = Some(home.path().to_path_buf());
    let out = uninstall_yes(home.path(), &fake);
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let seen = fake.locked_at.borrow().clone();
    assert_eq!(
        seen,
        vec![true, true, true],
        "quit_app, uninstall_agent, stop_service"
    );
}

#[test]
fn a_launcher_a_newer_tadpole_wired_another_way_is_refused_in_plain_words_not_dropped() {
    // #581 item 3: a later build may add a mechanism without `file`/`line` under layout 1.
    // This build cannot undo it, so it does not remove the record that lists it.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    let path = home.path().join(".tadpole/install.json");
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    doc["launchers"] = json!({"vscode": {"mechanism": "launchctl_setenv", "set_up_at": "x"}});
    fs::write(&path, doc.to_string()).unwrap();
    let before = fs::read(&path).unwrap();
    for opts in [
        yes(),
        Options {
            dry_run: true,
            ..Options::default()
        },
    ] {
        let out = go(home.path(), &Fake::default(), opts, false, &mut |q| {
            panic!("asked: {q}")
        });
        assert_eq!(out.code, exit::REFUSED, "{}", out.text);
        assert_eq!(out.json["outcome"], "refused");
        assert!(
            out.text.contains("VS Code") && out.text.contains("newer Tadpole"),
            "{}",
            out.text
        );
        assert!(out.text.contains("Nothing was changed"), "{}", out.text);
        assert!(!out.text.contains("os error"), "{}", out.text);
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(home.path().join(".tadpole/shimbin/git").exists());
}

/// A record with these launchers wired through the PATH line.
fn wired(home: &Path, ids: &[&str]) {
    let mut m = Manifest::load(&home.join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    let rc = home.join(".zprofile");
    fs::write(&rc, format!("{ZLINE}\n")).unwrap();
    m.path_line = Some(PathLine {
        file: rc.display().to_string(),
        line: ZLINE.into(),
        created: true,
        by_launchers: true,
        added_newline: None,
    });
    for id in ids {
        m.launchers.insert(
            (*id).into(),
            crate::setup::manifest::LauncherRecord {
                mechanism: "path_line".into(),
                file: rc.display().to_string(),
                line: ZLINE.into(),
                set_up_at: "2027-01-15T08:00:00Z".into(),
                relaunch_required: false,
            },
        );
    }
    m.save(&home.join(".tadpole/install.json")).unwrap();
}

#[test]
fn removing_the_shim_names_the_open_apps_that_may_still_use_it_596() {
    // #596 [measured, see the PR]: VS Code finds Git once (`which git`) and then runs that
    // path; once the shim is deleted, that path fails (ENOENT) until VS Code is reopened,
    // while a fresh PATH lookup falls through to the next Git. So the words name the
    // apps wired through the line (not the terminal programs, which look Git up again and
    // are told about `hash -r`), after the shim goes.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    wired(home.path(), &["claude_cli", "cursor", "vscode"]);
    let preview = go(
        home.path(),
        &Fake::default(),
        Options {
            dry_run: true,
            ..Options::default()
        },
        false,
        &mut |q| panic!("asked: {q}"),
    );
    assert!(
        preview
            .text
            .contains("These programs rely on it: Claude Code (terminal), Cursor, VS Code.")
            && preview
                .text
                .contains("If Cursor and VS Code are open, quit and reopen them after this"),
        "{}",
        preview.text
    );
    assert!(preview.json.get("reopen").is_none(), "nothing removed yet");

    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert_eq!(out.json["reopen"], json!(["Cursor", "VS Code"]));
    let note = out.json["reopen_note"].as_str().unwrap();
    assert!(
        note.starts_with("Quit and reopen Cursor and VS Code"),
        "{note}"
    );
    assert!(note.contains("until"), "{note}");
    let shim_at = out.text.find("shimbin").unwrap();
    assert!(
        out.text.rfind(note).unwrap() > shim_at,
        "said after the shim step: {}",
        out.text
    );
    // The terminal note still comes too.
    assert_eq!(out.json["note"], json!(SHIM_GONE_NOTE));

    // Only terminal programs wired: no app to reopen.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    wired(home.path(), &["claude_cli"]);
    let out = uninstall_yes(home.path(), &Fake::default());
    assert!(out.json.get("reopen").is_none(), "{}", out.json);

    // The shim was not removed (it changed since setup placed it): no such note either.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    wired(home.path(), &["vscode"]);
    fs::write(home.path().join(".tadpole/shimbin/git"), "changed").unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert!(home.path().join(".tadpole/shimbin/git").exists());
    assert!(out.json.get("reopen").is_none(), "{}", out.json);
}

#[test]
fn a_run_that_stops_after_the_line_went_keeps_no_launcher_record_of_it_g11() {
    // Audit G11: the launchers that relied on the line go with it, so a stop later in the
    // run never leaves `launchers list` saying "wired" for a line that is gone.
    for line_there in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        m.agents.push(AgentEntry {
            label: SERVICE_LABEL.into(),
            plist: "/x".into(),
        });
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        wired(home.path(), &["vscode", "claude_cli"]);
        if !line_there {
            fs::write(home.path().join(".zprofile"), "# mine\n").unwrap();
        }
        let fake = Fake::default();
        fake.fail_agent.set(true);
        let out = uninstall_yes(home.path(), &fake);
        assert_eq!(out.code, exit::FAILURE, "{}", out.text);
        let m = Manifest::load(&home.path().join(".tadpole/install.json"))
            .unwrap()
            .unwrap();
        assert!(m.path_line.is_none(), "{m:?}");
        assert!(m.launchers.is_empty(), "line there: {line_there}: {m:?}");
    }
}

#[test]
fn uninstall_leaves_a_legacy_link_for_review_without_blocking_other_steps() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    placed(h);
    wired(h, &["vscode"]);
    let file = h.join(".zprofile");
    let real = h.join("actual");
    fs::rename(&file, &real).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    for dry_run in [true, false] {
        let out = go(
            h,
            &Fake::default(),
            Options { dry_run, ..yes() },
            false,
            &mut |_| panic!(),
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert!(out.text.contains("manual review"));
        assert!(file.is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), format!("{ZLINE}\n"));
        assert_eq!(h.join(".tadpole/install.json").exists(), dry_run);
    }
}

#[test]
fn uninstall_does_not_claim_a_marker_merely_noted_in_a_legacy_record() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    let file = home.path().join(".bash_profile");
    let before = format!("# my choice\r\n{ZLINE}\n");
    fs::write(&file, &before).unwrap();
    m.path_line = Some(PathLine {
        file: file.display().to_string(),
        line: ZLINE.into(),
        created: false,
        by_launchers: false,
        added_newline: None,
    });
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let out = go(
        home.path(),
        &Fake::default(),
        yes(),
        false,
        &mut |_| panic!(),
    );
    assert_eq!(out.code, exit::OK);
    assert!(out.text.contains("manual review"));
    assert_eq!(fs::read(&file).unwrap(), before.as_bytes());
}

#[test]
fn an_emptied_bash_profile_that_hides_profile_is_said_and_kept_g9() {
    // Audit G9: alpha.1 always made ~/.bash_profile (#516) and recorded no `created`, so
    // uninstall cannot tell it made the file. It keeps it, and says what it does to bash.
    for (other, expect) in [
        (Some(".profile"), true),
        (Some(".bash_login"), true),
        (None, false),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut m = placed(home.path());
        let rc = home.path().join(".bash_profile");
        fs::write(&rc, format!("{ZLINE}\n")).unwrap();
        if let Some(o) = other {
            fs::write(home.path().join(o), "export A=1\n").unwrap();
        }
        // Proof of adding the line is separate from proof of creating the file.
        m.appended = true;
        m.path_line = Some(PathLine {
            file: rc.display().to_string(),
            line: ZLINE.into(),
            created: false,
            by_launchers: false,
            added_newline: None,
        });
        m.save(&home.path().join(".tadpole/install.json")).unwrap();
        let out = uninstall_yes(home.path(), &Fake::default());
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(fs::read(&rc).unwrap(), b"", "kept, never deleted");
        let said = out.text.contains("~/.bash_profile is empty now")
            && out.text.contains(&format!(
                "bash login shells do not read ~/{}",
                other.unwrap_or(".profile")
            ));
        assert_eq!(said, expect, "{other:?}: {}", out.text);
    }
}

#[test]
fn a_line_still_there_after_the_rewrite_is_a_failure_and_its_record_is_kept_g3() {
    // Audit G3: the read-back after the rewrite (#582) is what stops uninstall from saying
    // "removed" and dropping the record of a line that is still in the file. The fault seam
    // writes the file back unchanged, as a rewrite that did not take would leave it.
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    wired(home.path(), &["vscode"]);
    let rc = home.path().join(".zprofile");
    fs::write(&rc, format!("# mine\n{ZLINE}\n")).unwrap();
    path_line::REWRITE_KEEPS_LINE.with(|c| c.set(true));
    let out = uninstall_yes(home.path(), &Fake::default());
    path_line::REWRITE_KEEPS_LINE.with(|c| c.set(false));
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(out.text.contains("still in"), "{}", out.text);
    let m = Manifest::load(&home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap();
    assert!(m.path_line.is_some(), "{m:?}");
    assert!(m.launchers.contains_key("vscode"), "{m:?}");
    assert!(fs::read_to_string(&rc).unwrap().contains(ZLINE));
}

#[test]
fn purge_names_each_enrollment_outside_setup_without_releasing_it() {
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.repos.push("/r/setup".into());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake {
        enrolled: Some(json!({"repos":[
            {"primary_path":"/r/setup","id":"repo_a"},
            {"primary_path":"/r/user's project","id":"repo_b"},
            {"primary_path":"/r/other","id":"repo_c"}
        ]})),
        ..Fake::default()
    };
    for dry_run in [true, false] {
        let out = go(
            home.path(),
            &fake,
            Options {
                purge: true,
                dry_run,
                yes: true,
            },
            false,
            &mut |q| panic!("asked: {q}"),
        );
        assert_eq!(out.code, exit::OK, "{}", out.text);
        let left = out.json["left"].as_array().unwrap();
        for (name, id) in [("/r/user's project", "repo_b"), ("/r/other", "repo_c")] {
            let cmd = format!("tadpole release --purge {id}");
            assert!(
                out.text.contains(name) && out.text.contains(&cmd),
                "{}",
                out.text
            );
            assert!(left.iter().any(|l| l
                .as_str()
                .is_some_and(|s| s.contains(name) && s.contains(&cmd))));
        }
        assert!(!out.text.contains("release --purge repo_a"));
        if dry_run {
            assert!(fake.calls.borrow().is_empty());
        }
    }
    assert_eq!(*fake.calls.borrow(), ["release_purge /r/setup"]);
}

/// A scratch Git repository and a linked worktree of it. Returns the main checkout, the
/// linked worktree path, and the root Git reports from inside the worktree, which is what
/// setup records in `install.json` (#836).
fn repo_with_linked_worktree(tmp: &Path) -> (PathBuf, PathBuf, String) {
    let main = tmp.join("main");
    let linked = tmp.join("linked");
    fs::create_dir_all(&main).unwrap();
    let git = |dir: &Path, args: &[&str]| -> String {
        let out = std::process::Command::new("git")
            .env("HOME", tmp)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&main, &["init", "-q"]);
    git(
        &main,
        &[
            "-c",
            "user.name=Tadpole test",
            "-c",
            "user.email=test@invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "one",
        ],
    );
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ],
    );
    let recorded = git(&linked, &["rev-parse", "--show-toplevel"]);
    (main, linked, recorded)
}

#[test]
fn purge_preview_does_not_flag_a_repo_setup_enrolled_from_a_linked_worktree() {
    // #836: setup records the Git top level of the folder it enrolled, so a repository
    // enrolled from inside a linked worktree is recorded by the worktree path. The preview
    // must still recognise the enrolled repository (its primary checkout) as in the record,
    // while a repository that really is outside it is still named.
    let scratch = tempfile::tempdir().unwrap();
    let (main, _linked, recorded) = repo_with_linked_worktree(scratch.path());
    let main = main.canonicalize().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut m = placed(home.path());
    m.repos.push(recorded.clone());
    m.save(&home.path().join(".tadpole/install.json")).unwrap();
    let fake = Fake {
        enrolled: Some(json!({"repos":[
            {
                "primary_path": main.display().to_string(),
                "common_dir": main.join(".git").display().to_string(),
                "id": "repo_a"
            },
            {"primary_path": "/r/outside", "id": "repo_b"}
        ]})),
        ..Fake::default()
    };
    let out = go(
        home.path(),
        &fake,
        Options {
            purge: true,
            dry_run: true,
            yes: true,
        },
        false,
        &mut |q| panic!("asked: {q}"),
    );
    assert_eq!(out.code, exit::OK, "{}", out.text);
    assert!(
        !out.text.contains("release --purge repo_a") && !out.text.contains(&recorded),
        "the linked worktree's repository is in the record: {}",
        out.text
    );
    assert!(
        out.text.contains("/r/outside is outside the setup record")
            && out.text.contains("tadpole release --purge repo_b"),
        "the control repository is still named: {}",
        out.text
    );
    assert!(fake.calls.borrow().is_empty(), "preview changes nothing");
}

#[test]
fn uninstall_reports_a_failed_shell_rewrite_in_plain_words_and_keeps_the_record() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    wired(home.path(), &["vscode"]);
    let rc = home.path().join(".zprofile");
    let body = format!("# mine\n{ZLINE}\n");
    fs::write(&rc, &body).unwrap();
    let occupied = rc.with_extension(format!("tadpole-tmp-{}", std::process::id()));
    fs::write(&occupied, "keep").unwrap();
    let out = uninstall_yes(home.path(), &Fake::default());
    assert_eq!(out.code, exit::FAILURE, "{}", out.text);
    assert!(
        !out.text.contains("os error") && !out.json.to_string().contains("os error"),
        "{}",
        out.text
    );
    assert!(out.text.contains(".zprofile"));
    assert_eq!(fs::read_to_string(&rc).unwrap(), body);
    assert_eq!(fs::read_to_string(&occupied).unwrap(), "keep");
    assert!(Manifest::load(&home.path().join(".tadpole/install.json"))
        .unwrap()
        .unwrap()
        .path_line
        .is_some());
}

#[test]
fn purge_warns_when_the_service_cannot_give_a_complete_list() {
    let home = tempfile::tempdir().unwrap();
    placed(home.path());
    for enrolled in [
        None,
        Some(json!({"repos":[{"primary_path":"/r/not safe","id":"repo_a;echo"}]})),
    ] {
        let fake = Fake {
            enrolled,
            ..Fake::default()
        };
        let dry = go(
            home.path(),
            &fake,
            Options {
                dry_run: true,
                purge: true,
                ..yes()
            },
            false,
            &mut |_| unreachable!(),
        );
        assert!(
            dry.text
                .contains("could not check all enrolled repositories"),
            "{}",
            dry.text
        );
        assert!(!dry.text.contains("repo_a;echo"));
        assert!(fake.calls.borrow().is_empty());
    }
}
