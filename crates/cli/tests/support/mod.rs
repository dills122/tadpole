//! A golden-replay daemon for CLI tests, on a temporary socket.
//!
//! It answers each request with `api/golden/<method>.response.json` (id replaced), unless
//! a test installs a result override or a forced error golden for the method. It records
//! every request so tests can compare what the CLI sent with the golden request.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

pub fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../api/golden")
}

/// Write `text` to `path` (parents created) and make it executable.
pub fn executable(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Keep the disposable HOME and the programs copied by setup alive together.
pub struct Home {
    dir: tempfile::TempDir,
    pub stubs: tempfile::TempDir,
}

impl Home {
    pub fn empty() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            stubs: tempfile::tempdir().unwrap(),
        }
    }

    pub fn with_programs() -> Self {
        let home = Self::empty();
        stand_in_programs(home.stubs.path());
        home
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn tadpole(&self, line: &[&str]) -> Run {
        self.tadpole_at(&self.path().join("none.sock"), line)
    }

    pub fn tadpole_at(&self, socket: &Path, line: &[&str]) -> Run {
        tadpole_with(
            socket,
            line,
            Some(self.path()),
            &[("HOME", self.path().as_os_str())],
            None,
        )
    }
}

/// Executable stand-ins for the three programs `setup --from <dir>` copies.
pub fn stand_in_programs(dir: &Path) {
    for name in ["tadpole", "tadpoled", "tadpole-git-shim"] {
        executable(&dir.join(name), &format!("#!/bin/sh\n# stand-in {name}\n"));
    }
}

/// Every path under `root` with its bytes (directories end in `/`, links read `<link>`).
pub fn listing(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(&path, root, out);
            } else if meta.is_file() {
                out.insert(rel, std::fs::read(&path).unwrap());
            } else {
                out.insert(rel, b"<link>".to_vec());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

pub fn golden(name: &str) -> Value {
    let text = std::fs::read_to_string(golden_dir().join(format!("{name}.json")))
        .unwrap_or_else(|e| panic!("golden {name}: {e}"));
    serde_json::from_str(&text).unwrap()
}

#[derive(Default)]
struct Script {
    /// method -> result to send instead of the golden response
    results: HashMap<String, Value>,
    /// method -> error golden name, for example `repos.remove.error.busy`
    errors: HashMap<String, String>,
    /// method -> raw line to send back instead of any JSON
    raw: HashMap<String, String>,
    track_enrollments: bool,
    seen: Vec<Value>,
}

pub struct Daemon {
    pub socket: PathBuf,
    script: Arc<Mutex<Script>>,
    _dir: tempfile::TempDir,
}

impl Daemon {
    pub fn start() -> Daemon {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("t.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let script = Arc::new(Mutex::new(Script::default()));
        let shared = Arc::clone(&script);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || serve(stream, shared));
            }
        });
        Daemon {
            socket,
            script,
            _dir: dir,
        }
    }

    pub fn override_result(&self, method: &str, result: Value) {
        self.script
            .lock()
            .unwrap()
            .results
            .insert(method.into(), result);
    }

    /// For setup tests using ordinary repositories with a .git directory.
    pub fn track_enrollments(&self) {
        self.override_result("repos.list", json!({"repos": []}));
        self.script.lock().unwrap().track_enrollments = true;
    }

    pub fn force_error(&self, method: &str, golden_name: &str) {
        self.script
            .lock()
            .unwrap()
            .errors
            .insert(method.into(), golden_name.into());
    }

    pub fn reply_raw(&self, method: &str, line: &str) {
        self.script
            .lock()
            .unwrap()
            .raw
            .insert(method.into(), line.into());
    }

    /// Every request received, in order.
    pub fn seen(&self) -> Vec<Value> {
        self.script.lock().unwrap().seen.clone()
    }

    pub fn seen_methods(&self) -> Vec<String> {
        self.seen()
            .iter()
            .map(|r| r["method"].as_str().unwrap().to_string())
            .collect()
    }

    pub fn params_of(&self, method: &str) -> Value {
        self.seen()
            .iter()
            .find(|r| r["method"] == method)
            .unwrap_or_else(|| panic!("no {method} request seen"))["params"]
            .clone()
    }
}

fn serve(stream: UnixStream, script: Arc<Mutex<Script>>) {
    let mut write_half = stream.try_clone().unwrap();
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        let req: Value = serde_json::from_str(&line).unwrap();
        let method = req["method"].as_str().unwrap().to_string();
        let id = req["id"].clone();
        let mut s = script.lock().unwrap();
        if s.track_enrollments && method == "repos.enroll" {
            let root = Path::new(req["params"]["path"].as_str().unwrap());
            s.results.get_mut("repos.list").unwrap()["repos"]
                .as_array_mut()
                .unwrap()
                .push(json!({"common_dir": root.join(".git")}));
        }
        s.seen.push(req);
        let reply = if let Some(raw) = s.raw.get(&method) {
            raw.clone()
        } else {
            let mut doc = if let Some(name) = s.errors.get(&method) {
                golden(name)
            } else if let Some(result) = s.results.get(&method) {
                json!({"jsonrpc": "2.0", "id": null, "result": result})
            } else {
                golden(&format!("{method}.response"))
            };
            doc["id"] = id;
            doc.to_string()
        };
        drop(s);
        if writeln!(write_half, "{reply}").is_err() {
            return;
        }
    }
}

pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {}", self.stdout))
    }
}

/// Run the `tadpole` binary against `socket` with `args`, in `cwd` if given.
pub fn tadpole(socket: &Path, args: &[&str], cwd: Option<&Path>) -> Run {
    tadpole_with(socket, args, cwd, &[], None)
}

/// Like [`tadpole`], with extra environment variables (the child only) and optional
/// standard input. Without `stdin` the child reads from /dev/null, as it would in a script.
pub fn tadpole_with(
    socket: &Path,
    args: &[&str],
    cwd: Option<&Path>,
    env: &[(&str, &std::ffi::OsStr)],
    stdin: Option<&str>,
) -> Run {
    use std::io::Write as _;
    use std::process::Stdio;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tadpole"));
    cmd.arg("--socket").arg(socket).args(args);
    cmd.env_remove("TADPOLE_SOCKET");
    // A redirected startup file outside the disposable HOME is never a test fixture.
    // Individual tests can opt into a redirect below, using another scratch directory.
    cmd.env_remove("ZDOTDIR").env_remove("XDG_CONFIG_HOME");
    // The child never reads the real home (its launchd agents, shim and state) unless a test
    // hands it one: an empty folder per run.
    let fake_home = tempfile::tempdir().unwrap();
    cmd.env("HOME", fake_home.path());
    // Nor the real /Applications: a Mac with Tadpole installed must give the same answers (#459).
    cmd.env(
        "TADPOLE_SYSTEM_APPS_DIR",
        fake_home.path().join("system-apps"),
    );
    for (k, v) in env {
        cmd.env(k, v);
    }
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(text) = stdin {
        let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
    }
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    Run {
        code: status.code().unwrap(),
        stdout: String::from_utf8(stdout).unwrap(),
        stderr: String::from_utf8(stderr).unwrap(),
    }
}
