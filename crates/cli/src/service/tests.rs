//! Tests of the service commands, with a temporary home and a fake `launchctl`, never the real
//! ones. A test that binds a socket or starts a process takes `serial()` first.

use std::fs;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::login_agent::{install, uninstall};
use super::paths::{resolve_dir_with, Paths};
use super::probe::{agent_for, clean_stale};
use super::start_stop::{start, stop};
use super::status::status;
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::launchd::{self, AgentEnv, SERVICE_LABEL};

#[test]
fn paths_all_live_in_one_directory() {
    let p = Paths::new("/t/x".into());
    for f in [&p.socket, &p.db, &p.log, &p.pid] {
        assert_eq!(f.parent().unwrap(), Path::new("/t/x"));
    }
}

#[test]
fn default_dir_is_the_per_user_location_the_cli_and_app_use() {
    let home = PathBuf::from("/Users/a");
    let d = resolve_dir_with(None, Some(home.clone())).unwrap();
    assert_eq!(d, home.join("Library/Application Support/Tadpole"));
    // The socket the service opens is the one `default_socket` in main.rs looks for.
    assert_eq!(
        Paths::new(d).socket,
        home.join("Library/Application Support/Tadpole/tadpole.sock")
    );
}

#[test]
fn default_dir_without_home_asks_for_dir() {
    let err = resolve_dir_with(None, None).unwrap_err();
    assert!(format!("{err:?}").contains("--dir"), "{err:?}");
}

#[test]
fn explicit_dir_still_wins() {
    let d = resolve_dir_with(Some("/t/x"), Some("/Users/a".into())).unwrap();
    assert_eq!(d, Path::new("/t/x"));
}

// ---- launchd agent and stale state: a temporary home and a fake launchctl, never the real ones

use crate::launchd::testing::*;
use std::os::unix::net::UnixListener;

struct Fixture {
    home: tempfile::TempDir,
    dir: PathBuf,
    daemon: PathBuf,
    host: FakeHost,
}

fn fixture() -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("svc");
    let daemon = home.path().join("bin/tadpoled");
    fs::create_dir_all(daemon.parent().unwrap()).unwrap();
    fs::write(&daemon, "#!/bin/sh\n").unwrap();
    Fixture {
        home,
        dir,
        daemon,
        host: FakeHost::default(),
    }
}

impl Fixture {
    fn env(&self) -> AgentEnv<'_> {
        env_in(self.home.path(), &self.host)
    }
    fn plist(&self) -> PathBuf {
        self.home
            .path()
            .join(format!("Library/LaunchAgents/{SERVICE_LABEL}.plist"))
    }
    fn install(&self) -> Result<Output, CliError> {
        install(&self.env(), self.dir.to_str(), self.daemon.to_str())
    }
}

fn record_daemon(f: &Fixture) -> PathBuf {
    use crate::setup::manifest::{FileEntry, Manifest};
    let pinned = f.home.path().join(".tadpole/bin/tadpoled");
    fs::create_dir_all(pinned.parent().unwrap()).unwrap();
    fs::write(&pinned, "#!/bin/sh\n").unwrap();
    let mut record = Manifest::new("test", std::time::SystemTime::UNIX_EPOCH);
    record.files.push(FileEntry {
        path: pinned.display().to_string(),
        sha256: "fake".into(),
    });
    record
        .save(&f.home.path().join(".tadpole/install.json"))
        .unwrap();
    pinned
}

#[test]
fn default_install_uses_the_recorded_copy_with_fake_launchctl() {
    let f = fixture();
    let pinned = record_daemon(&f);
    let out = install(&f.env(), f.dir.to_str(), None).unwrap();
    assert_eq!(out.json["binary"], pinned.display().to_string());
    assert_eq!(
        launchd::program_arguments(&fs::read_to_string(f.plist()).unwrap())[0],
        pinned.display().to_string()
    );
    assert_eq!(
        f.host.calls(),
        vec![format!("bootstrap gui/501 {}", f.plist().display())]
    );
}

#[test]
fn install_refuses_a_bundle_path_without_changing_the_agent() {
    let f = fixture();
    let bundle = f
        .home
        .path()
        .join("Applications/Tadpole.app/Contents/Helpers/tadpoled");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    fs::write(&bundle, "#!/bin/sh\n").unwrap();
    let error = install(&f.env(), f.dir.to_str(), bundle.to_str())
        .unwrap_err()
        .human();
    assert!(error.contains("tadpole setup"), "{error}");
    assert!(!f.plist().exists());
    assert!(f.host.calls().is_empty());
}

#[test]
fn default_install_refuses_an_unusable_record_without_launchctl() {
    for state in ["absent", "broken", "unrecorded", "missing"] {
        let f = fixture();
        let pinned = record_daemon(&f);
        let record = f.home.path().join(".tadpole/install.json");
        match state {
            "absent" => fs::remove_file(&record).unwrap(),
            "broken" => fs::write(&record, "not json").unwrap(),
            "unrecorded" => {
                let mut m = crate::setup::manifest::Manifest::load(&record)
                    .unwrap()
                    .unwrap();
                m.files.clear();
                m.save(&record).unwrap();
            }
            "missing" => fs::remove_file(pinned).unwrap(),
            _ => unreachable!(),
        }
        let before = fs::read(&record).ok();
        let error = install(&f.env(), f.dir.to_str(), None).unwrap_err().human();
        assert!(error.contains("tadpole setup"), "{state}: {error}");
        assert!(!f.plist().exists());
        assert!(f.host.calls().is_empty());
        assert_eq!(fs::read(&record).ok(), before);
    }
}

#[test]
fn install_refuses_a_symlink_into_a_bundle_even_at_the_recorded_location() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let pinned = record_daemon(&f);
    let bundle = f
        .home
        .path()
        .join("Apps/Tadpole.app/Contents/Helpers/tadpoled");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    fs::rename(&pinned, &bundle).unwrap();
    symlink(&bundle, &pinned).unwrap();
    for daemon in [None, pinned.to_str()] {
        let error = install(&f.env(), f.dir.to_str(), daemon)
            .unwrap_err()
            .human();
        assert!(error.contains("inside an app bundle"), "{error}");
        assert!(!f.plist().exists());
        assert!(f.host.calls().is_empty());
    }
}

#[test]
fn install_writes_the_plist_loads_it_and_a_second_install_changes_nothing() {
    let f = fixture();
    let out = f.install().unwrap();
    assert_eq!(out.json["state"], "installed_not_answering", "{}", out.text);
    let text = fs::read_to_string(f.plist()).unwrap();
    assert!(text.contains(&format!("<string>{}</string>", f.daemon.display())));
    assert!(text.contains(&format!(
        "<string>{}</string>",
        f.dir.join("tadpole.sock").display()
    )));
    assert!(text.contains("Library/Logs/Tadpole/service.log"));
    assert!(f.home.path().join("Library/Logs/Tadpole").is_dir());
    assert_eq!(
        f.host.calls(),
        vec![format!("bootstrap gui/501 {}", f.plist().display())]
    );
    // Again: no new launchctl call, plain message.
    let again = f.install().unwrap();
    assert_eq!(again.json["state"], "already_installed");
    assert!(again.text.contains("already installed"), "{}", again.text);
    assert_eq!(f.host.calls().len(), 1);
}

#[test]
fn install_with_a_different_binary_reloads_the_agent() {
    let f = fixture();
    f.install().unwrap();
    let other = f.home.path().join("bin/other-tadpoled");
    fs::write(&other, "#!/bin/sh\n").unwrap();
    install(&f.env(), f.dir.to_str(), other.to_str()).unwrap();
    let calls = f.host.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(calls[1], format!("bootout gui/501/{SERVICE_LABEL}"));
    assert!(fs::read_to_string(f.plist())
        .unwrap()
        .contains("other-tadpoled"));
}

#[test]
fn install_refuses_root_other_platforms_and_a_missing_binary_changing_nothing() {
    let f = fixture();
    let mut env = f.env();
    env.uid = Some(0);
    assert!(install(&env, f.dir.to_str(), f.daemon.to_str())
        .unwrap_err()
        .human()
        .contains("root"));
    env.uid = Some(501);
    env.is_macos = false;
    assert!(install(&env, f.dir.to_str(), f.daemon.to_str())
        .unwrap_err()
        .human()
        .contains("macOS"));
    env.is_macos = true;
    let err = install(&env, f.dir.to_str(), Some("/nonexistent/tadpoled"))
        .unwrap_err()
        .human();
    assert!(
        err.contains("There is no `tadpoled` at /nonexistent/tadpoled"),
        "{err}"
    );
    assert!(!f.home.path().join("Library").exists());
    assert!(f.host.calls().is_empty());
}

#[test]
fn install_leaves_a_plist_it_did_not_write_alone() {
    let f = fixture();
    fs::create_dir_all(f.plist().parent().unwrap()).unwrap();
    fs::write(f.plist(), "<plist>mine</plist>").unwrap();
    assert!(f.install().is_err());
    assert_eq!(
        fs::read_to_string(f.plist()).unwrap(),
        "<plist>mine</plist>"
    );
    assert!(f.host.calls().is_empty());
}

#[test]
fn install_refuses_while_a_manual_service_holds_the_socket() {
    let _serial = serial();
    let f = fixture();
    fs::create_dir_all(&f.dir).unwrap();
    let _live = UnixListener::bind(f.dir.join("tadpole.sock")).unwrap();
    let err = f.install().unwrap_err().human();
    assert!(err.contains("tadpole service stop"), "{err}");
    assert!(!f.plist().exists());
    assert!(f.host.calls().is_empty());
}

#[test]
fn uninstall_unloads_removes_only_its_plist_and_says_what_stays() {
    let f = fixture();
    f.install().unwrap();
    // Something else in the same folder must survive.
    let neighbour = f.plist().with_file_name("com.example.other.plist");
    fs::write(&neighbour, "x").unwrap();
    let out = uninstall(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(out.json["state"], "uninstalled");
    assert!(!f.plist().exists());
    assert!(neighbour.exists());
    assert_eq!(
        f.host.calls().last().unwrap(),
        &format!("bootout gui/501/{SERVICE_LABEL}")
    );
    for word in [
        "registry",
        "service.log",
        "git shim",
        "repositories",
        "tadpole service start",
    ] {
        assert!(out.text.contains(word), "{word}: {}", out.text);
    }
    // Nothing installed any more: a clear no-op, no launchctl call.
    let calls = f.host.calls().len();
    let again = uninstall(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(again.json["state"], "not_installed");
    assert_eq!(f.host.calls().len(), calls);
}

#[test]
fn uninstall_refuses_root_and_a_plist_that_is_not_ours() {
    let f = fixture();
    let mut env = f.env();
    env.uid = Some(0);
    assert!(uninstall(&env, f.dir.to_str()).is_err());
    fs::create_dir_all(f.plist().parent().unwrap()).unwrap();
    fs::write(f.plist(), "<plist>mine</plist>").unwrap();
    assert!(uninstall(&f.env(), f.dir.to_str()).is_err());
    assert!(f.plist().exists());
}

#[test]
fn with_the_agent_installed_start_and_stop_go_through_launchd_and_say_so() {
    let f = fixture();
    f.install().unwrap();
    // After `install` + a manual stop the job is not loaded.
    f.host.loaded.borrow_mut().clear();
    f.host.calls.borrow_mut().clear();
    let out = start(&f.env(), f.dir.to_str(), f.daemon.to_str()).unwrap();
    assert_eq!(out.json["how"], "launchd_agent");
    assert!(out.text.contains("launchd agent"), "{}", out.text);
    assert_eq!(
        f.host.calls(),
        vec![
            format!("bootstrap gui/501 {}", f.plist().display()),
            format!("kickstart gui/501/{SERVICE_LABEL}")
        ]
    );
    // Loaded and running: start is a no-op that says so.
    f.host.calls.borrow_mut().clear();
    f.host.load(SERVICE_LABEL, Some(777));
    let again = start(&f.env(), f.dir.to_str(), f.daemon.to_str()).unwrap();
    assert_eq!(again.json["state"], "already_running");
    assert!(f.host.calls().is_empty());
    // Stop goes through launchctl and keeps the agent installed.
    let stop = stop(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(stop.json["how"], "launchd_agent");
    assert!(stop.text.contains("agent stays installed"), "{}", stop.text);
    assert_eq!(
        f.host.calls(),
        vec![format!("bootout gui/501/{SERVICE_LABEL}")]
    );
    assert!(f.plist().exists());
}

#[test]
fn the_agent_is_only_used_for_the_directory_it_was_installed_for() {
    let f = fixture();
    f.install().unwrap();
    let elsewhere = f.home.path().join("other");
    assert!(agent_for(&f.env(), &Paths::new(elsewhere)).is_none());
    assert!(agent_for(&f.env(), &Paths::new(f.dir.clone())).is_some());
    let mut root = f.env();
    root.uid = Some(0);
    assert!(agent_for(&root, &Paths::new(f.dir.clone())).is_none());
}

#[test]
fn status_says_how_it_runs_and_since_when() {
    let _serial = serial();
    let f = fixture();
    // Not running, no agent.
    let out = status(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(out.code, exit::NOT_RUNNING);
    assert_eq!(out.json["running"], false);
    assert!(out.text.contains("not installed"), "{}", out.text);
    // Agent installed and running.
    f.install().unwrap();
    f.host.load(SERVICE_LABEL, Some(4242));
    let out = status(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(out.code, 0);
    assert_eq!(out.json["how"], "launchd_agent");
    assert_eq!(out.json["pid"], 4242);
    assert!(
        out.text
            .contains("the launchd agent, process 4242, since started-for-4242"),
        "{}",
        out.text
    );
    // Agent installed but not loaded.
    f.host.loaded.borrow_mut().clear();
    let out = status(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(out.code, exit::NOT_RUNNING);
    assert!(
        out.text.contains("installed but not loaded"),
        "{}",
        out.text
    );
    // Something answers that this command did not start.
    fs::create_dir_all(&f.dir).unwrap();
    let _live = UnixListener::bind(f.dir.join("tadpole.sock")).unwrap();
    let out = status(&f.env(), f.dir.to_str()).unwrap();
    assert_eq!(out.json["how"], "unknown");
}

// ---- stale state

/// A process spawned while another test holds a listening socket briefly shares that socket
/// (until it execs), which would make a dead socket look live. Tests that bind a socket or
/// spawn a process take this lock.
static SPAWN_AND_SOCKET: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SPAWN_AND_SOCKET.lock().unwrap_or_else(|e| e.into_inner())
}

fn paths_in(dir: &Path) -> Paths {
    fs::create_dir_all(dir).unwrap();
    Paths::new(dir.to_path_buf())
}

/// Leave a socket file that nobody answers on. macOS has no atomic close-on-exec for
/// sockets: a process another test thread forks between a listener's `socket()` and its
/// close-on-exec flag keeps the descriptor, so a dropped listener can still answer (#533).
/// Connect after the drop; only a refused connection counts as stale, otherwise the
/// file is replaced with a fresh socket (which no other fork can have inherited yet).
fn settle_stale_socket(path: &Path) {
    const ATTEMPTS: usize = 100;
    for _ in 0..ATTEMPTS {
        drop(UnixListener::bind(path).unwrap());
        match UnixStream::connect(path) {
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return,
            _ => fs::remove_file(path).unwrap(),
        }
    }
    panic!("no stale socket after {ATTEMPTS} tries: every listener was still held open");
}

#[test]
fn a_socket_nobody_listens_on_is_removed_with_a_note() {
    let _serial = serial();
    let t = tempfile::tempdir().unwrap();
    let p = paths_in(t.path());
    settle_stale_socket(&p.socket);
    assert!(p.socket.exists());
    let cleaned = clean_stale(&p).unwrap();
    assert!(!p.socket.exists());
    assert_eq!(cleaned.len(), 1);
    assert!(cleaned[0].contains("stale socket"), "{cleaned:?}");
}

#[test]
fn a_live_socket_is_never_removed() {
    let _serial = serial();
    let t = tempfile::tempdir().unwrap();
    let p = paths_in(t.path());
    let _live = UnixListener::bind(&p.socket).unwrap();
    assert!(clean_stale(&p).unwrap().is_empty());
    assert!(p.socket.exists());
}

#[test]
fn a_path_that_is_not_a_socket_is_refused_and_untouched() {
    let _serial = serial();
    let t = tempfile::tempdir().unwrap();
    let p = paths_in(t.path());
    fs::write(&p.socket, "precious").unwrap();
    let err = clean_stale(&p).unwrap_err().human();
    assert!(err.contains("not a socket"), "{err}");
    assert_eq!(fs::read_to_string(&p.socket).unwrap(), "precious");
}

#[test]
fn a_pid_file_for_a_dead_or_foreign_process_is_removed_a_live_daemons_is_kept() {
    let _serial = serial();
    let t = tempfile::tempdir().unwrap();
    let p = paths_in(t.path());
    // A process that ended.
    let mut child = Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    fs::write(&p.pid, format!("{dead}\n")).unwrap();
    let cleaned = clean_stale(&p).unwrap();
    assert!(!p.pid.exists());
    assert!(cleaned[0].contains("stale pid file"), "{cleaned:?}");
    // This test process is alive but is not a `tadpoled`: the file is stale, the process
    // is left alone (nothing is signalled).
    fs::write(&p.pid, format!("{}\n", std::process::id())).unwrap();
    clean_stale(&p).unwrap();
    assert!(!p.pid.exists());
    // Junk.
    fs::write(&p.pid, "not a number").unwrap();
    assert!(clean_stale(&p).unwrap()[0].contains("no process number"));
    // A live `tadpoled`: a script named tadpoled waiting on our input pipe.
    let bin = t.path().join("tadpoled");
    fs::write(&bin, "#!/bin/sh\nread line\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let live = crate::test_child::TestChild::spawn(Command::new(&bin).stdin(Stdio::piped()));
    fs::write(&p.pid, format!("{}\n", live.id())).unwrap();
    let cleaned = clean_stale(&p).unwrap();
    drop(live);
    assert!(cleaned.is_empty(), "{cleaned:?}");
    assert!(p.pid.exists());
}

#[test]
fn nothing_to_clean_is_a_quiet_no_op() {
    let t = tempfile::tempdir().unwrap();
    assert!(clean_stale(&paths_in(t.path())).unwrap().is_empty());
}
