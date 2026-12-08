//! After a restart: the doctor's ordered "After a restart" section, the refusals of the launchd
//! commands, and stale-state cleanup in `service start`.
//!
//! SAFETY: every test runs the real `treepool` binary with HOME pointing into a temporary
//! directory, and only on paths that refuse or only read before any launchctl call. Nothing
//! here installs an agent or talks to the real launchd, and nothing reads the real
//! LaunchAgents folder.

mod support;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::json;
use support::{golden, treepool, treepool_with, Daemon};

fn executable(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A temporary home with a Tadpole shim folder (`git` and `git-shim.conf`) and a tray bundle.
struct Home {
    t: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let t = tempfile::tempdir().unwrap();
        let h = Home { t };
        executable(&h.shimbin().join("git"), "#!/bin/sh\n");
        fs::write(
            h.shimbin().join("git-shim.conf"),
            "real_git = /usr/bin/git\n",
        )
        .unwrap();
        fs::create_dir_all(h.bundle()).unwrap();
        h
    }
    fn path(&self) -> &Path {
        self.t.path()
    }
    fn shimbin(&self) -> PathBuf {
        self.path().join(".tadpole/shimbin")
    }
    fn bundle(&self) -> PathBuf {
        self.path().join(".tadpole/Tadpole.app")
    }
    /// A PATH with the shim first (`true`) or without it.
    fn path_var(&self, shim_first: bool) -> OsString {
        let mut dirs: Vec<PathBuf> = vec![];
        if shim_first {
            dirs.push(self.shimbin());
        }
        dirs.push("/usr/bin".into());
        dirs.push("/bin".into());
        std::env::join_paths(dirs).unwrap()
    }
    fn doctor(&self, socket: &Path, shim_first: bool, json_out: bool) -> support::Run {
        let path = self.path_var(shim_first);
        let mut args = vec![];
        if json_out {
            args.push("--json");
        }
        args.push("doctor");
        treepool_with(
            socket,
            &args,
            None,
            &[("PATH", &path), ("HOME", self.path().as_os_str())],
            None,
        )
    }
    /// A running process whose command line names the bundle's executable (a script that waits
    /// to be told to stop; a copy of a system binary would be killed by code signing).
    fn run_the_tray(&self) -> Child {
        let exe = self.bundle().join("Contents/MacOS/TreepoolMenuBar");
        executable(
            &exe,
            "#!/bin/sh\nsleep 30 &\npid=$!\ntrap 'kill $pid 2>/dev/null; exit 0' TERM\nwait\n",
        );
        let child = Command::new(&exe).stdin(Stdio::null()).spawn().unwrap();
        // pgrep reads the command line; give the exec a moment.
        std::thread::sleep(std::time::Duration::from_millis(200));
        child
    }
}

struct Kill(Option<Child>);
impl Drop for Kill {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            // TERM, so the script's trap also ends its sleep.
            let _ = Command::new("kill").arg(c.id().to_string()).status();
            let _ = c.wait();
        }
    }
}

/// A healthy daemon: no attention items, one online volume, one repository whose marker matches.
fn healthy(d: &Daemon, home: &Home) {
    let mut status = golden("diagnostics.status.response")["result"].clone();
    status["attention"] = json!([]);
    status["volumes"] = json!([status["volumes"][0].clone()]);
    d.override_result("diagnostics.status", status);
    let common = home.path().join("repo/.git");
    fs::create_dir_all(common.join("treepool")).unwrap();
    fs::write(common.join("treepool/enabled"), "enabled\n").unwrap();
    let mut list = golden("repos.list.response")["result"].clone();
    let mut repo = list["repos"][0].clone();
    repo["common_dir"] = json!(common.display().to_string());
    repo["management"] = json!("enabled");
    repo["availability"] = json!("available");
    list["repos"] = json!([repo]);
    d.override_result("repos.list", list);
}

#[test]
fn after_a_simulated_reboot_doctor_lists_the_three_things_in_order_and_exits_non_zero() {
    let home = Home::new();
    let none = home.path().join("none.sock");
    let run = home.doctor(&none, false, false);
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    let out = &run.stdout;
    let at = |needle: &str| {
        out.find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in\n{out}"))
    };
    assert!(at("After a restart, in this order:") < at("1. The Tadpole service is not running"));
    assert!(at("1. The Tadpole service") < at("2. The shim is not first"));
    assert!(at("2. The shim") < at("3. The Tadpole tray app is not running"));
    assert!(out.contains("Run: treepool service start"), "{out}");
    assert!(out.contains("treepool service install"), "{out}");
    let shimbin = home.shimbin();
    assert!(
        out.contains(&format!(
            "Run: export PATH='{}':\"$PATH\"",
            shimbin.display()
        )),
        "{out}"
    );
    assert!(out.contains("~/.zshrc"), "{out}");
    assert!(
        out.contains(&format!(
            "fish_add_path --global --move --prepend '{}'",
            shimbin.display()
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!("Run: open '{}'", home.bundle().display())),
        "{out}"
    );
    assert!(out.contains("treepool app install-login"), "{out}");
    assert!(out.contains("Already automatic"), "{out}");
    // The same, as JSON.
    let doc = home.doctor(&none, false, true).json();
    let ids: Vec<&str> = doc["after_restart"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["service", "shim", "app"]);
    assert_eq!(doc["ok"], false);
    // Nothing was written outside the temporary home's own files, and no launchd agent made.
    assert!(!home.path().join("Library").exists());
}

#[test]
fn with_everything_fixed_doctor_says_nothing_is_missing_and_exits_zero() {
    let home = Home::new();
    let d = Daemon::start();
    healthy(&d, &home);
    let tray = Kill(Some(home.run_the_tray()));
    let run = home.doctor(&d.socket, true, false);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout.contains("After a restart: nothing is missing."),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("Everything checks out."),
        "{}",
        run.stdout
    );
    // The fake `git` and `git-shim.conf` here are not a real shim install, so look only at our
    // section: no step in the JSON.
    let doc = home.doctor(&d.socket, true, true).json();
    assert_eq!(doc["after_restart"]["steps"], json!([]));
    assert_eq!(doc["ok"], true, "{doc}");
    drop(tray);
}

#[test]
fn a_tray_that_is_not_running_is_the_only_step_when_the_rest_is_fine() {
    let home = Home::new();
    let d = Daemon::start();
    healthy(&d, &home);
    let doc = home.doctor(&d.socket, true, true).json();
    let steps = doc["after_restart"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0]["id"], "app");
    assert_eq!(steps[0]["order"], 1);
    assert_eq!(doc["ok"], false);
}

#[test]
fn a_shim_that_is_not_first_on_path_is_the_only_step_when_the_rest_is_fine() {
    let home = Home::new();
    let d = Daemon::start();
    healthy(&d, &home);
    let _tray = Kill(Some(home.run_the_tray()));
    let run = home.doctor(&d.socket, false, false);
    assert_eq!(run.code, 5, "{}", run.stdout);
    assert!(
        run.stdout.contains("1. The shim is not first"),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("2. "), "{}", run.stdout);
}

#[test]
fn no_tray_bundle_and_no_shim_is_not_a_restart_problem() {
    let t = tempfile::tempdir().unwrap();
    let d = Daemon::start();
    let run = treepool_with(
        &d.socket,
        &["doctor"],
        None,
        &[
            ("PATH", OsString::from("/usr/bin:/bin").as_os_str()),
            ("HOME", t.path().as_os_str()),
        ],
        None,
    );
    assert!(
        run.stdout.contains("After a restart: nothing is missing."),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("no tray app bundle yet"),
        "{}",
        run.stdout
    );
}

// ---- refusals: nothing is written, no launchctl is reached ------------------------------------

#[test]
fn service_install_refuses_when_the_binary_is_missing_and_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let run = treepool_with(
        &t.path().join("x.sock"),
        &[
            "service",
            "install",
            "--dir",
            "/tmp/tadpole-restart-test-never-created",
            "--daemon",
            "/nonexistent/treepoold",
        ],
        None,
        &[("HOME", t.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr
            .contains("There is no `treepoold` at /nonexistent/treepoold"),
        "{}",
        run.stderr
    );
    assert!(!t.path().join("Library").exists());
}

#[test]
fn app_install_login_refuses_without_the_bundle_and_says_how_to_build_it() {
    let t = tempfile::tempdir().unwrap();
    let run = treepool_with(
        &t.path().join("x.sock"),
        &["app", "install-login"],
        None,
        &[("HOME", t.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stderr.contains("scripts/make-app-bundle.sh"),
        "{}",
        run.stderr
    );
    assert!(!t.path().join("Library").exists());
}

#[test]
fn service_status_with_nothing_running_exits_3_and_says_the_agent_is_not_installed() {
    let t = tempfile::tempdir().unwrap();
    let run = treepool_with(
        &t.path().join("x.sock"),
        &[
            "service",
            "status",
            "--dir",
            t.path().join("svc").to_str().unwrap(),
        ],
        None,
        &[("HOME", t.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 3, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("not running"), "{}", run.stdout);
    assert!(run.stdout.contains("not installed"), "{}", run.stdout);
}

// ---- stale state in `service start` ------------------------------------------------------------

/// A fake `treepoold`: records its arguments, then waits to be told to stop.
const FAKE_DAEMON: &str = "#!/bin/sh\n\
    echo \"$@\" > \"$(dirname \"$0\")/args\"\n\
    sleep 60 &\n\
    pid=$!\n\
    trap 'kill $pid 2>/dev/null; exit 0' TERM\n\
    wait\n";

struct StopOnDrop(PathBuf);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let _ = treepool(
            &self.0.join("none.sock"),
            &["service", "stop", "--dir", self.0.to_str().unwrap()],
            None,
        );
    }
}

fn pretend_to_listen(bin_dir: &Path, socket: PathBuf) {
    let args = bin_dir.join("args");
    std::thread::spawn(move || {
        for _ in 0..400 {
            if args.exists() {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if let Ok(listener) = std::os::unix::net::UnixListener::bind(&socket) {
                    for _stream in listener.incoming() {}
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
}

#[test]
fn service_start_removes_a_dead_sockets_and_a_stale_pid_file_and_says_so() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    executable(&bin.join("treepoold"), FAKE_DAEMON);
    let dir = t.path().join("svc");
    let _guard = StopOnDrop(dir.clone());
    fs::create_dir_all(&dir).unwrap();
    // What a restart leaves: a socket file nobody listens on and a pid file of a gone process.
    drop(std::os::unix::net::UnixListener::bind(dir.join("treepool.sock")).unwrap());
    let mut gone = Command::new("true").spawn().unwrap();
    let gone_pid = gone.id();
    gone.wait().unwrap();
    fs::write(dir.join("treepoold.pid"), format!("{gone_pid}\n")).unwrap();
    pretend_to_listen(&bin, dir.join("treepool.sock"));

    let run = treepool_with(
        &t.path().join("none.sock"),
        &[
            "service",
            "start",
            "--dir",
            dir.to_str().unwrap(),
            "--daemon",
            bin.join("treepoold").to_str().unwrap(),
        ],
        None,
        &[("HOME", t.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("removed the stale socket"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("removed the stale pid file"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("Started the Tadpole service"),
        "{}",
        run.stdout
    );
    let new_pid: u32 = fs::read_to_string(dir.join("treepoold.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_ne!(new_pid, gone_pid);
}

#[test]
fn service_start_leaves_a_file_that_is_not_a_socket_alone() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    executable(&bin.join("treepoold"), FAKE_DAEMON);
    let dir = t.path().join("svc");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("treepool.sock"), "precious").unwrap();
    let run = treepool_with(
        &t.path().join("none.sock"),
        &[
            "service",
            "start",
            "--dir",
            dir.to_str().unwrap(),
            "--daemon",
            bin.join("treepoold").to_str().unwrap(),
        ],
        None,
        &[("HOME", t.path().as_os_str())],
        None,
    );
    assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("not a socket"), "{}", run.stderr);
    assert_eq!(
        fs::read_to_string(dir.join("treepool.sock")).unwrap(),
        "precious"
    );
    assert!(!bin.join("args").exists(), "no daemon was started");
}
