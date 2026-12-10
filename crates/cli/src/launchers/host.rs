//! The only way launcher detection looks at this Mac. Tests use a fake; nothing here writes.
//!
//! Every method is a read: list a folder, read one plist key, list processes, read one
//! variable of a process or of the login shell. A process environment and a shell environment
//! are read **in memory** and only the `PATH` entries leave this module; nothing else is kept,
//! logged or returned ([design 5](../../../../docs/design/launcher-setup.md), tier 2).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One running process: its id and its executable's full path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub exe: String,
}

/// What a read of a `PATH` gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathRead {
    /// The entries, in order.
    Entries(Vec<String>),
    /// The read could not be made, and why, in plain words.
    Unavailable(String),
}

pub trait Host {
    fn home(&self) -> PathBuf;
    /// The `.app` folders directly inside `/Applications` and `~/Applications`.
    fn app_bundles(&self) -> Vec<PathBuf>;
    /// `CFBundleIdentifier` of the app at this path, read from its `Info.plist`.
    fn bundle_id(&self, app: &Path) -> Option<String>;
    /// The folders a command is looked up in: `$PATH`, then the usual places.
    fn lookup_dirs(&self) -> Vec<PathBuf>;
    /// Whether `path` is a file (or a link to one) the user could run.
    fn is_file(&self, path: &Path) -> bool;
    /// The path with its symlinks resolved, or `None` when it cannot be.
    fn resolve(&self, path: &Path) -> Option<PathBuf>;
    /// Every process of this user, or `None` when the list cannot be read.
    fn processes(&self) -> Option<Vec<Proc>>;
    /// The `PATH` of one running process.
    fn process_path(&self, pid: u32) -> PathRead;
    /// The `PATH` the user's login shell builds. `interactive` adds `-i`.
    fn login_shell_path(&self, interactive: bool) -> PathRead;
}

/// The real Mac.
pub struct RealHost;

const SHELL_TIMEOUT: Duration = Duration::from_secs(5);
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);
/// What is read from a tool's output, at most.
const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const MARK_OPEN: &str = "TADPOLEPATH<";

impl Host for RealHost {
    fn home(&self) -> PathBuf {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .unwrap_or_default()
    }

    fn app_bundles(&self) -> Vec<PathBuf> {
        let home = self.home();
        let mut dirs = vec![PathBuf::from("/Applications")];
        if !home.as_os_str().is_empty() {
            dirs.push(home.join("Applications"));
        }
        let mut out = Vec::new();
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut apps: Vec<PathBuf> = rd
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "app"))
                .collect();
            apps.sort();
            out.extend(apps);
        }
        out
    }

    fn bundle_id(&self, app: &Path) -> Option<String> {
        let plist = app.join("Contents/Info.plist");
        // Not Spotlight: `mdls` answered `(null)` for an installed app. `plutil` reads either
        // plist form.
        let out = capture(
            "/usr/bin/plutil",
            &[
                "-extract".as_ref(),
                "CFBundleIdentifier".as_ref(),
                "raw".as_ref(),
                "-o".as_ref(),
                "-".as_ref(),
                plist.as_os_str(),
            ],
            TOOL_TIMEOUT,
        )?;
        let id = String::from_utf8_lossy(&out).trim().to_owned();
        (!id.is_empty()).then_some(id)
    }

    fn lookup_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let home = self.home();
        let mut usual = vec![
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ];
        if !home.as_os_str().is_empty() {
            usual.insert(0, home.join(".local/bin"));
        }
        for d in usual {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        dirs
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok()
    }

    fn processes(&self) -> Option<Vec<Proc>> {
        let out = capture(
            "/bin/ps",
            &["-axo".as_ref(), "pid=,comm=".as_ref()],
            TOOL_TIMEOUT,
        )?;
        Some(parse_ps_list(&String::from_utf8_lossy(&out)))
    }

    fn process_path(&self, pid: u32) -> PathRead {
        let pid = pid.to_string();
        let Some(out) = capture(
            "/bin/ps",
            &["eww".as_ref(), "-p".as_ref(), pid.as_ref()],
            TOOL_TIMEOUT,
        ) else {
            return PathRead::Unavailable("the process list would not answer".into());
        };
        // Everything but the PATH is dropped here.
        match path_from_ps_env(&String::from_utf8_lossy(&out)) {
            Some(entries) => PathRead::Entries(entries),
            None => PathRead::Unavailable(
                "the process's environment could not be read (it may have exited)".into(),
            ),
        }
    }

    fn login_shell_path(&self, interactive: bool) -> PathRead {
        let Some(shell) = std::env::var_os("SHELL")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
        else {
            return PathRead::Unavailable("$SHELL is not set".into());
        };
        let name = shell
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        if !matches!(
            name.as_str(),
            "zsh" | "bash" | "fish" | "sh" | "dash" | "ksh"
        ) {
            return PathRead::Unavailable(format!(
                "the login shell `{name}` is not one Tadpole knows how to ask"
            ));
        }
        // One variable only, between marks, so a prompt or a message the shell prints does not
        // matter. `"$PATH"` is colon-joined in fish as well.
        let script = format!("printf '%s' '{MARK_OPEN}'\"$PATH\"'>'");
        let mut args: Vec<&std::ffi::OsStr> = vec!["-l".as_ref()];
        if interactive {
            args.push("-i".as_ref());
        }
        args.push("-c".as_ref());
        args.push(script.as_ref());
        let Some(out) = capture_path(&shell, &args, SHELL_TIMEOUT) else {
            return PathRead::Unavailable(format!(
                "the login shell `{name}` did not answer within {} seconds",
                SHELL_TIMEOUT.as_secs()
            ));
        };
        match path_from_marked(&String::from_utf8_lossy(&out)) {
            Some(entries) => PathRead::Entries(entries),
            None => PathRead::Unavailable(format!("the login shell `{name}` printed no PATH")),
        }
    }
}

fn capture(program: &str, args: &[&std::ffi::OsStr], timeout: Duration) -> Option<Vec<u8>> {
    capture_path(Path::new(program), args, timeout)
}

/// Run a program with no input, collect its standard output (capped), drop its standard error,
/// and kill it at `timeout`. `None` when it cannot start, fails, or is killed.
fn capture_path(program: &Path, args: &[&std::ffi::OsStr], timeout: Duration) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(MAX_OUTPUT).read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break None,
        }
    };
    let out = reader.join().ok()?;
    status.filter(|s| s.success()).map(|_| out)
}

/// `ps -axo pid=,comm=` rows: a process id, then the executable's path (which may hold spaces).
pub fn parse_ps_list(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let exe = rest.trim();
            if exe.is_empty() {
                return None;
            }
            Some(Proc {
                pid: pid.parse().ok()?,
                exe: exe.to_owned(),
            })
        })
        .collect()
}

/// The entries of `PATH` in `ps eww` output (the command line, then `NAME=value` words
/// separated by spaces). The value ends at the next ` NAME=` word, so an entry with a space in
/// it (`/Applications/Visual Studio Code.app/...`) stays whole. `None` when there is no `PATH`.
pub fn path_from_ps_env(text: &str) -> Option<Vec<String>> {
    let start = text.find(" PATH=")? + " PATH=".len();
    let rest = text[start..].trim_end();
    let mut end = rest.len();
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b' ' {
            // A new variable starts: ` [A-Za-z_][A-Za-z0-9_]*=`.
            let mut j = i + 1;
            if j < bytes.len() && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'=' {
                    end = i;
                    break;
                }
            }
        }
        i += 1;
    }
    Some(split_path(&rest[..end]))
}

/// The entries between `TADPOLEPATH<` and the next `>` in what a shell printed.
pub fn path_from_marked(text: &str) -> Option<Vec<String>> {
    let start = text.find(MARK_OPEN)? + MARK_OPEN.len();
    let end = text[start..].find('>')? + start;
    Some(split_path(&text[start..end]))
}

fn split_path(value: &str) -> Vec<String> {
    value
        .split(':')
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect()
}
