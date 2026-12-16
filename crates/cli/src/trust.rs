//! `tadpole trust`: the facts about this Tadpole that a person can check or paste into an issue.
//! Read only. It never starts the service, never changes a file and opens no network connection
//! itself (`spctl --assess`, which it runs on the app, may ask Apple about the notarization).
//!
//! What it prints: the version and build commit; each program's path and SHA-256 (and whether
//! it matches `~/.tadpole/install.json`); the Git shim, its `git-shim.conf` and the real Git it
//! is pinned to; the app's signature checks (`codesign`, `spctl`, `xcrun stapler`, each SKIPped
//! with a reason when the tool or the app is missing); whether the service answers; what Tadpole
//! manages on disk; and the last few actions from the repositories' journals. **No repository
//! path or name is printed unless `--paths` is given**, so a pasted report carries no private
//! names. Paths under the home folder are shown as `~/...`.
//!
//! The pinned Git's version is read by running it, so that happens only when `git-shim.conf`
//! matches the install record and the install folder is private to this account (#633). The
//! report never runs a pin it cannot check.
//!
//! Exit code: 0, or 5 (needs a look) when a program or `git-shim.conf` does not match the install
//! record, the app's signature fails a check, or the install record cannot be read. A service
//! that is not running is a fact in the report, not a failure.
//!
//! # `--json` (layout number 1; keys are only ever added, and `schema` changes if one is removed)
//!
//! ```text
//! { "schema": 1, "paths_included": bool,
//!   "version": str, "build_commit": str|null,
//!   "programs": [ { "name": str, "path": str, "found": bool, "sha256": str|null,
//!                   "matches_install_record": bool|null } ],
//!   "shim": { "installed": bool, "path": str, "real_git": str|null, "real_git_version": str|null,
//!             "conf_matches_install_record": bool|null },
//!   "app": { "found": bool, "path": str|null,
//!            "checks": [ { "tool": str, "status": "pass"|"fail"|"skip", "detail": str } ] },
//!   "service": { "running": bool, "detail": str, "pid": int|null, "started_at": str|null,
//!                "repos_enrolled": int|null },
//!   "manages": { "service_dir": str, "install_record": "found"|"none"|"unreadable",
//!                "install_record_note": str|null, "files": [str], "agents": [ {"label","plist"} ],
//!                "shell_line": { "file": str, "line": str }|null,
//!                "shell_lines": [{ "file": str, "line": str }] },
//!   "last_actions": [ { "time": str, "step": str, "state": str, "repo": str (only with --paths) } ],
//!   "network": { "calls": "none by design", "check": "scripts/audit-no-network.sh" },
//!   "needs_a_look": [str] }
//! ```

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::client::Client;
use crate::commands::Output;
use crate::error::{exit, CliError};

use crate::setup::manifest::rfc3339_utc as rfc3339;
use crate::setup::sha256;

/// How many recent actions to show.
const LAST_ACTIONS: usize = 5;
/// How much of the end of a journal file is read (a journal line is about 60 bytes).
const JOURNAL_TAIL_BYTES: u64 = 16 * 1024;

/// What running a system tool gave.
pub enum ToolRun {
    /// The program is not on this Mac.
    Missing,
    Ran {
        ok: bool,
        /// What it printed (standard error, then standard output), trimmed and capped.
        text: String,
    },
}

/// The only way the report runs another program. Tests use a fake; nothing else is run.
pub trait Tools {
    fn run(&self, program: &str, args: &[&str]) -> ToolRun;
}

/// The real system tools (`codesign`, `spctl`, `xcrun`) and the pinned Git's `--version`.
pub struct RealTools;

impl Tools for RealTools {
    fn run(&self, program: &str, args: &[&str]) -> ToolRun {
        match std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ToolRun::Missing,
            Err(e) => ToolRun::Ran {
                ok: false,
                text: format!("could not run it ({e})"),
            },
            Ok(out) => {
                let both = [out.stderr.as_slice(), out.stdout.as_slice()].concat();
                let text = String::from_utf8_lossy(&both)
                    .trim()
                    .chars()
                    .take(4000)
                    .collect();
                ToolRun::Ran {
                    ok: out.status.success(),
                    text,
                }
            }
        }
    }
}

/// What the report is built from. Real values come from [`Env::real`]; tests pass their own.
pub struct Env {
    pub home: PathBuf,
    /// The running `tadpole` program.
    pub exe: PathBuf,
    pub version: String,
    pub build_commit: Option<String>,
    pub show_paths: bool,
    /// Where the system-wide apps live (`/Applications`). A field so a test can point the
    /// lookup at a temp directory: a host that has the real app installed must not change
    /// the result (#459).
    pub system_apps_dir: PathBuf,
}

impl Env {
    pub fn real(show_paths: bool) -> Result<Env, CliError> {
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| {
                CliError::Usage("HOME is not set, so there is nowhere to look.".into())
            })?;
        let exe = std::env::current_exe()
            .map_err(|e| CliError::Local(format!("cannot find this program: {e}")))?;
        Ok(Env {
            home,
            exe,
            version: env!("CARGO_PKG_VERSION").to_string(),
            build_commit: option_env!("TADPOLE_BUILD_COMMIT")
                .filter(|c| !c.is_empty())
                .map(str::to_string),
            show_paths,
            // `TADPOLE_SYSTEM_APPS_DIR` is for the test harness: the tests run this program with
            // a made-up home and must not find the real app on the host (#459).
            system_apps_dir: std::env::var_os("TADPOLE_SYSTEM_APPS_DIR")
                .filter(|d| !d.is_empty())
                .map_or_else(|| PathBuf::from("/Applications"), PathBuf::from),
        })
    }
}

/// `~/.tadpole/install.json`, read loosely: only what the report needs.
struct InstallRecord {
    files: Vec<(String, String)>,
    agents: Vec<(String, String)>,
    shell_lines: Vec<(String, String)>,
    app_path: Option<String>,
}

enum Record {
    Found(InstallRecord),
    None,
    Unreadable(String),
}

fn read_record(path: &Path) -> Record {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Record::None,
        Err(e) => return Record::Unreadable(format!("it cannot be read ({e})")),
        Ok(m) if m.file_type().is_symlink() => {
            return Record::Unreadable("it is a link to another file".into())
        }
        Ok(m) if !m.is_file() => return Record::Unreadable("it is not a regular file".into()),
        Ok(_) => {}
    }
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return Record::Unreadable(format!("it cannot be read ({e})")),
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        return Record::Unreadable("it is not valid JSON".into());
    };
    if doc["schema"] == 2 {
        let m = match crate::setup::manifest::Manifest::from_json(&text) {
            Ok(m) => m,
            Err(why) => return Record::Unreadable(why),
        };
        return Record::Found(InstallRecord {
            shell_lines: m
                .shell_records()
                .lines
                .into_iter()
                .map(|(file, p)| (file, p.line))
                .collect(),
            files: m.files.into_iter().map(|f| (f.path, f.sha256)).collect(),
            agents: m.agents.into_iter().map(|a| (a.label, a.plist)).collect(),
            app_path: m.app_path,
        });
    }
    if doc.get("schema").and_then(Value::as_u64) != Some(1) {
        return Record::Unreadable("it has a layout this Tadpole does not know".into());
    }
    let pairs = |key: &str, a: &str, b: &str| -> Vec<(String, String)> {
        doc.get(key)
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|v| {
                        Some((
                            v.get(a)?.as_str()?.to_string(),
                            v.get(b)?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let shell_line = doc.get("path_line").and_then(|v| {
        Some((
            v.get("file")?.as_str()?.to_string(),
            v.get("line")?.as_str()?.to_string(),
        ))
    });
    Record::Found(InstallRecord {
        files: pairs("files", "path", "sha256"),
        agents: pairs("agents", "label", "plist"),
        shell_lines: shell_line.into_iter().collect(),
        app_path: doc
            .get("app_path")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// `~/...` for a path under the home folder, so a pasted report does not carry the account name.
fn shown(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// `real_git` from a `git-shim.conf` text (`key = value`, `#` comments), as the shim reads it.
fn conf_real_git(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "real_git" {
                found = Some(v.trim().to_string());
            }
        }
    }
    found.filter(|v| !v.is_empty())
}

struct Program {
    name: &'static str,
    path: PathBuf,
    found: bool,
    sha256: Option<String>,
    matches_record: Option<bool>,
}

fn program(name: &'static str, path: PathBuf, record: &Record) -> Program {
    let bytes = fs::read(&path).ok();
    let sha = bytes.as_deref().map(sha256::hex);
    let found = path.is_file();
    let matches_record = match (&sha, record) {
        (Some(sha), Record::Found(r)) => same_path_entry(&path, r).map(|want| want == *sha),
        _ => None,
    };
    Program {
        name,
        path,
        found,
        sha256: sha,
        matches_record,
    }
}

/// The checksum the install record holds for this path, if it lists it (compared by spelling,
/// then by identity on disk).
fn same_path_entry(path: &Path, record: &InstallRecord) -> Option<String> {
    let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    record
        .files
        .iter()
        .find(|(p, _)| {
            Path::new(p) == path || (id(Path::new(p)).is_some() && id(Path::new(p)) == id(path))
        })
        .map(|(_, sha)| sha.clone())
}

/// The shim's `git-shim.conf`: what the file holds now, and how that compares with the record.
struct Conf {
    path: PathBuf,
    /// Its text, when it can be read.
    text: Option<String>,
    /// Its SHA-256 now (`None` when it cannot be read).
    sha256: Option<String>,
}

impl Conf {
    fn next_to(shim_path: &Path) -> Conf {
        let path = shim_path.with_file_name("git-shim.conf");
        let bytes = fs::read(&path).ok();
        // Hash the bytes, as setup did; only the pin text needs them to be UTF-8.
        let sha256 = bytes.as_deref().map(sha256::hex);
        let text = bytes.and_then(|b| String::from_utf8(b).ok());
        Conf { path, text, sha256 }
    }
}

/// Whether `git-shim.conf` is the one the install record has (#633): `Some(true)` only when the
/// record lists the file and its checksum is unchanged. `None` when there is no record to compare
/// with, or when neither the record nor the disk has an entry (nothing was pinned).
fn conf_matches_record(conf: &Conf, record: &Record) -> Option<bool> {
    let Record::Found(r) = record else {
        return None;
    };
    match (same_path_entry(&conf.path, r), &conf.sha256) {
        (Some(want), Some(now)) => Some(want == *now),
        (Some(_), None) => Some(false),
        (None, Some(_)) => Some(false),
        (None, None) => None,
    }
}

/// The `[look]` line for a config that is not the one the install record has.
fn conf_changed_detail(conf: &Conf, record: &Record, home: &Path) -> String {
    let path = shown(home, &conf.path);
    let recorded = match record {
        Record::Found(r) => same_path_entry(&conf.path, r),
        _ => None,
    };
    match (recorded, &conf.sha256) {
        (Some(want), Some(now)) => format!(
            "{path} changed since setup: the install record has sha256 {want}, the file now has {now}"
        ),
        (Some(want), None) => format!(
            "{path} is gone, but the install record has sha256 {want}, so the pin cannot be checked"
        ),
        (None, Some(now)) => format!(
            "{path} is not in the install record (the file now has sha256 {now}), so a change to it cannot be checked"
        ),
        (None, None) => format!(
            "{path} cannot be read and is not in the install record, so the pin cannot be checked"
        ),
    }
}

struct Check {
    tool: &'static str,
    status: &'static str,
    detail: String,
}

/// One line of what a tool printed, with the home folder shown as `~`: the first line, or the
/// last one for `stapler` (it prints `Processing: <path>` before the result). Never a bare path.
fn detail_line(home: &Path, text: &str, last: bool) -> String {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = if last {
        lines.next_back()
    } else {
        lines.next()
    }
    .unwrap_or("");
    let home = home.display().to_string();
    let line = if home.len() > 1 {
        line.replace(&home, "~")
    } else {
        line.to_string()
    };
    line.chars().take(200).collect()
}

fn check(tool: &'static str, run: ToolRun, pass_text: &str, home: &Path, last_line: bool) -> Check {
    match run {
        ToolRun::Missing => Check {
            tool,
            status: "skip",
            detail: format!("`{tool}` is not on this Mac"),
        },
        ToolRun::Ran { ok, text } => {
            let line = detail_line(home, &text, last_line);
            Check {
                tool,
                status: if ok { "pass" } else { "fail" },
                detail: match (ok, line.is_empty()) {
                    (true, true) => pass_text.to_string(),
                    (false, true) => "it did not accept the app".into(),
                    (_, false) => line,
                },
            }
        }
    }
}

fn app_checks(app: Option<&Path>, tools: &dyn Tools, home: &Path) -> Vec<Check> {
    let names = ["codesign", "spctl", "stapler"];
    let Some(app) = app else {
        return names
            .iter()
            .map(|t| Check {
                tool: t,
                status: "skip",
                detail: "no Tadpole app was found to check".into(),
            })
            .collect();
    };
    let app = app.to_string_lossy();
    vec![
        check(
            "codesign",
            tools.run("codesign", &["--verify", "--strict", &app]),
            "the signature is valid",
            home,
            false,
        ),
        check(
            "spctl",
            tools.run("spctl", &["--assess", "--type", "execute", &app]),
            "macOS accepts the app",
            home,
            false,
        ),
        check(
            "stapler",
            tools.run("xcrun", &["stapler", "validate", &app]),
            "the notarization ticket is attached",
            home,
            true,
        ),
    ]
}

struct Action {
    at: SystemTime,
    step: String,
    state: String,
    repo: String,
}

/// The last lines of `<common_dir>/tadpole/journal.log` (`op TAB step TAB state`), read from the
/// end of the file. The journal has no clock, so the time is when the file was last written.
fn journal_tail(common_dir: &Path) -> Vec<Action> {
    let path = common_dir.join("tadpole").join("journal.log");
    let Ok(mut file) = File::open(&path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let at = meta.modified().unwrap_or(UNIX_EPOCH);
    let start = meta.len().saturating_sub(JOURNAL_TAIL_BYTES);
    let mut text = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut text).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&text);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // cut in the middle of a line
    }
    lines
        .iter()
        .rev()
        .filter_map(|l| {
            let mut it = l.split('\t');
            let _op = it.next()?;
            let step = it.next()?.to_string();
            let state = it.next()?.to_string();
            Some(Action {
                at,
                step,
                state,
                repo: common_dir.display().to_string(),
            })
        })
        .take(LAST_ACTIONS)
        .collect()
}

struct Service {
    running: bool,
    detail: String,
    pid: Option<u64>,
    started_at: Option<String>,
    repos_enrolled: Option<u64>,
    actions: Vec<Action>,
}

fn service(client: &Client) -> Service {
    match client.call("diagnostics.status", json!({})) {
        Ok(status) => {
            let daemon = status.get("daemon");
            let pid = daemon.and_then(|d| d.get("pid")).and_then(Value::as_u64);
            let started_at = daemon
                .and_then(|d| d.get("started_at"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let repos = status.pointer("/counts/repos").and_then(Value::as_u64);
            let mut actions: Vec<Action> = Vec::new();
            if let Ok(listed) = client.call("repos.list", json!({})) {
                for repo in listed
                    .get("repos")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    if let Some(common) = repo.get("common_dir").and_then(Value::as_str) {
                        actions.extend(journal_tail(Path::new(common)));
                    }
                }
            }
            // Newest journals first; each journal's own lines stay newest first.
            actions.sort_by_key(|a| std::cmp::Reverse(a.at));
            actions.truncate(LAST_ACTIONS);
            Service {
                running: true,
                detail: "running".into(),
                pid,
                started_at,
                repos_enrolled: repos,
                actions,
            }
        }
        Err(e @ (CliError::NotRunning { .. } | CliError::SocketDenied { .. })) => {
            let _ = e;
            Service {
                running: false,
                detail: "not running (the shim is still active in enrolled repositories)".into(),
                pid: None,
                started_at: None,
                repos_enrolled: None,
                actions: Vec::new(),
            }
        }
        Err(e) => Service {
            running: false,
            detail: format!("did not answer as expected: {}", e.human()),
            pid: None,
            started_at: None,
            repos_enrolled: None,
            actions: Vec::new(),
        },
    }
}

/// Build the report. Never writes, never starts the service.
pub fn run(client: &Client, env: &Env, tools: &dyn Tools) -> Result<Output, CliError> {
    let home = env.home.as_path();
    let tadpole_dir = home.join(".tadpole");
    let record = read_record(&tadpole_dir.join("install.json"));
    let mut needs_a_look: Vec<String> = Vec::new();

    // Programs: this one and the service next to it; the shim is shown on its own below.
    let exe_dir = env.exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut programs = vec![
        program("tadpole", env.exe.clone(), &record),
        program("tadpoled", exe_dir.join("tadpoled"), &record),
    ];

    // The shim: from the install record when it lists a file called `git`, else the default place.
    let shim_path = match &record {
        Record::Found(r) => r
            .files
            .iter()
            .map(|(p, _)| PathBuf::from(p))
            .find(|p| p.file_name().is_some_and(|n| n == "git"))
            .unwrap_or_else(|| tadpole_dir.join("shimbin").join("git")),
        _ => tadpole_dir.join("shimbin").join("git"),
    };
    let permission_checks = crate::install_permissions::checks(home, Some(&shim_path));
    let safe_install = permission_checks.is_empty();
    needs_a_look.extend(permission_checks.into_iter().map(|c| c.detail));
    let shim = program("git shim", shim_path.clone(), &record);
    let conf = Conf::next_to(&shim_path);
    let real_git = conf.text.as_deref().and_then(conf_real_git);
    let conf_matches = conf_matches_record(&conf, &record);
    // The pin is only run when its config is the one setup recorded and no other account can
    // replace either file. Bytes alone establish nothing on an install that is not private.
    let no_version: Option<&str> = if !safe_install {
        Some("the install folder is not private to this account, so nothing in it was run")
    } else {
        match (&record, conf_matches) {
            (Record::Found(_), Some(true)) => None,
            (Record::Found(_), _) => Some("git-shim.conf does not match the install record"),
            (Record::None, _) => Some("there is no install record to check the pin against"),
            (Record::Unreadable(_), _) => Some("the install record cannot be read"),
        }
    };
    let real_git_version = match (&real_git, no_version) {
        (Some(g), None) => match tools.run(g, &["--version"]) {
            ToolRun::Ran { ok: true, text } => Some(text),
            _ => None,
        },
        _ => None,
    };
    if safe_install && conf_matches == Some(false) {
        needs_a_look.push(conf_changed_detail(&conf, &record, home));
    }
    programs.push(shim);
    for p in &programs {
        if p.matches_record == Some(false) {
            needs_a_look.push(format!(
                "{} does not match the checksum in the install record",
                p.name
            ));
        }
    }

    if !safe_install {
        // Bytes alone cannot establish trust when another account can replace the program.
        for p in &mut programs {
            p.matches_record = None;
        }
    }

    // The app.
    let app_path = {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Record::Found(r) = &record {
            candidates.extend(r.app_path.as_deref().map(PathBuf::from));
        }
        candidates.push(tadpole_dir.join("Tadpole.app"));
        candidates.push(env.system_apps_dir.join("Tadpole.app"));
        candidates.push(home.join("Applications/Tadpole.app"));
        candidates.into_iter().find(|p| p.is_dir())
    };
    let checks = app_checks(app_path.as_deref(), tools, home);
    for c in &checks {
        if c.status == "fail" {
            needs_a_look.push(format!(
                "the app failed the `{}` check: {}",
                c.tool, c.detail
            ));
        }
    }

    let svc = service(client);

    let service_dir = client.socket().parent().map(Path::to_path_buf);
    if let Record::Unreadable(why) = &record {
        needs_a_look.push(format!("the install record cannot be used: {why}"));
    }

    // ---- JSON ----------------------------------------------------------------------------
    let sh = |p: &Path| shown(home, p);
    let (record_state, record_note, files, agents, shell_lines) = match &record {
        Record::Found(r) => (
            "found",
            None,
            r.files
                .iter()
                .map(|(p, _)| sh(Path::new(p)))
                .collect::<Vec<_>>(),
            r.agents
                .iter()
                .map(|(l, p)| json!({"label": l, "plist": sh(Path::new(p))}))
                .collect::<Vec<_>>(),
            r.shell_lines
                .iter()
                .map(|(f, l)| json!({"file": sh(Path::new(f)), "line": l}))
                .collect::<Vec<_>>(),
        ),
        Record::None => (
            "none",
            Some("no install record: Tadpole was not put in place by `tadpole setup`".to_string()),
            vec![],
            vec![],
            vec![],
        ),
        Record::Unreadable(why) => ("unreadable", Some(why.clone()), vec![], vec![], vec![]),
    };
    let actions_json: Vec<Value> = svc
        .actions
        .iter()
        .map(|a| {
            let mut v = json!({
                "time": rfc3339(a.at), "step": a.step, "state": a.state,
            });
            if env.show_paths {
                v["repo"] = json!(a.repo);
            }
            v
        })
        .collect();
    let doc = json!({
        "schema": 1,
        "paths_included": env.show_paths,
        "version": env.version,
        "build_commit": env.build_commit,
        "programs": programs.iter().map(|p| json!({
            "name": p.name, "path": sh(&p.path), "found": p.found,
            "sha256": p.sha256, "matches_install_record": p.matches_record,
        })).collect::<Vec<_>>(),
        "shim": {
            "installed": shim_path.is_file() && shim_path.with_file_name("git-shim.conf").is_file(),
            "path": sh(&shim_path), "real_git": real_git.as_deref().map(|g| sh(Path::new(g))),
            "real_git_version": real_git_version,
            "conf_matches_install_record": conf_matches.filter(|_| safe_install),
        },
        "app": {
            "found": app_path.is_some(),
            "path": app_path.as_deref().map(sh),
            "checks": checks.iter().map(|c| json!({
                "tool": c.tool, "status": c.status, "detail": c.detail,
            })).collect::<Vec<_>>(),
        },
        "service": {
            "running": svc.running, "detail": svc.detail, "pid": svc.pid,
            "started_at": svc.started_at, "repos_enrolled": svc.repos_enrolled,
        },
        "manages": {
            "service_dir": service_dir.as_deref().map(sh),
            "install_record": record_state, "install_record_note": record_note,
            "files": files, "agents": agents, "shell_line": if shell_lines.len()==1 {shell_lines.first()} else {None}, "shell_lines":shell_lines,
        },
        "last_actions": actions_json,
        "network": { "calls": "none by design", "check": "scripts/audit-no-network.sh" },
        "needs_a_look": needs_a_look,
    });

    // ---- text ----------------------------------------------------------------------------
    let mut t: Vec<String> = Vec::new();
    t.push(format!(
        "Tadpole {} (build commit {})",
        env.version,
        env.build_commit
            .as_deref()
            .unwrap_or("not recorded in this build")
    ));
    t.push("programs".into());
    for p in &programs {
        let sum = match &p.sha256 {
            Some(s) => format!("sha256 {s}"),
            None if p.found => "sha256 could not be read".to_string(),
            None => "not found".to_string(),
        };
        let rec = match p.matches_record {
            Some(true) => "  (matches the install record: yes)",
            Some(false) => "  (matches the install record: NO)",
            None => "",
        };
        t.push(format!("  {:<9} {}  {sum}{rec}", p.name, sh(&p.path)));
    }
    match (&real_git, &real_git_version) {
        (Some(g), Some(v)) => t.push(format!(
            "  the shim is pinned to the real Git at {} ({v})",
            sh(Path::new(g))
        )),
        (Some(g), None) => t.push(format!(
            "  the shim is pinned to the real Git at {} (version not read: {})",
            sh(Path::new(g)),
            no_version.unwrap_or("it could not be run")
        )),
        (None, _) => {
            t.push("  no git-shim.conf next to the shim, so no pinned Git is recorded".into())
        }
    }
    t.push("app".into());
    match &app_path {
        Some(p) => t.push(format!("  {}", sh(p))),
        None => {
            t.push("  no Tadpole app found in ~/.tadpole, /Applications or ~/Applications".into())
        }
    }
    for c in &checks {
        let word = match c.status {
            "pass" => "ok",
            "fail" => "FAIL",
            _ => "SKIP",
        };
        t.push(format!("    {word:<4} {}: {}", c.tool, c.detail));
    }
    t.push("service".into());
    t.push(format!(
        "  {}{}{}",
        svc.detail,
        svc.pid
            .map(|p| format!(", process {p}"))
            .unwrap_or_default(),
        svc.started_at
            .as_ref()
            .map(|s| format!(", since {s}"))
            .unwrap_or_default()
    ));
    t.push("manages".into());
    if let Some(d) = &service_dir {
        t.push(format!(
            "  {}  (the service's socket, registry, log)",
            sh(d)
        ));
    }
    match &record {
        Record::Found(_) => {
            for f in &files {
                t.push(format!("  {f}  (from the install record)"));
            }
            for a in &agents {
                t.push(format!(
                    "  login agent {} at {}",
                    a["label"].as_str().unwrap_or(""),
                    a["plist"].as_str().unwrap_or("")
                ));
            }
            for l in &shell_lines {
                t.push(format!(
                    "  one line in {}: {}",
                    l["file"].as_str().unwrap_or(""),
                    l["line"].as_str().unwrap_or("")
                ));
            }
        }
        Record::None => t.push(
            "  no install record (~/.tadpole/install.json): not set up by `tadpole setup`".into(),
        ),
        Record::Unreadable(why) => t.push(format!("  the install record cannot be read: {why}")),
    }
    t.push(match svc.repos_enrolled {
        Some(n) => format!(
            "  {n} repositor{} enrolled",
            if n == 1 { "y" } else { "ies" }
        ),
        None => "  repositories enrolled: unknown (the service is not answering)".into(),
    });
    t.push(if env.show_paths {
        "last actions (the journals have no clock: the time is when each journal was last written)"
            .to_string()
    } else {
        "last actions (no repository paths; add --paths to include them)".to_string()
    });
    if svc.actions.is_empty() {
        t.push(if svc.running {
            "  none recorded".into()
        } else {
            "  unknown: the service is needed to find the repositories".to_string()
        });
    }
    for a in &svc.actions {
        let repo = if env.show_paths {
            format!("  {}", a.repo)
        } else {
            String::new()
        };
        t.push(format!(
            "  {}  {}  {}{repo}",
            rfc3339(a.at),
            a.step,
            a.state
        ));
    }
    t.push("network".into());
    t.push(
        "  Tadpole opens no network connection; macOS's own `spctl` check, which it runs, may ask Apple about the app. Check: scripts/audit-no-network.sh"
            .into(),
    );
    if needs_a_look.is_empty() {
        t.push("Nothing here needs a look.".into());
    } else {
        t.push("Needs a look:".into());
        for n in &needs_a_look {
            t.push(format!("  [look] {n}"));
        }
    }

    Ok(Output {
        code: if needs_a_look.is_empty() {
            exit::OK
        } else {
            exit::ATTENTION
        },
        json: doc,
        text: t.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Scripted answers by program name; records every call so a test can see what ran.
    struct Fake {
        answers: Vec<(&'static str, Option<(bool, &'static str)>)>,
        calls: RefCell<Vec<String>>,
        /// Replaces `ABSPATH` in an answer: the real tools print the app's absolute path.
        abs: String,
    }

    impl Tools for Fake {
        fn run(&self, program: &str, args: &[&str]) -> ToolRun {
            self.calls
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            match self.answers.iter().find(|(p, _)| *p == program) {
                Some((_, Some((ok, text)))) => ToolRun::Ran {
                    ok: *ok,
                    text: text.replace("ABSPATH", &self.abs),
                },
                _ => ToolRun::Missing,
            }
        }
    }

    fn env_with_app(tmp: &Path) -> Env {
        let home = tmp.join("home");
        fs::create_dir_all(home.join(".tadpole/Tadpole.app")).unwrap();
        Env {
            home,
            exe: tmp.join("bin/tadpole"),
            version: "9.9.9".into(),
            build_commit: Some("abc1234".into()),
            show_paths: false,
            // Never the real /Applications: a host with the app installed must not matter.
            system_apps_dir: tmp.join("system-apps"),
        }
    }

    fn run_with(env: &Env, tools: &dyn Tools) -> Output {
        let client = Client::new(env.home.join("none.sock"));
        run(&client, env, tools).unwrap()
    }

    fn sha_of(path: &Path) -> String {
        sha256::hex(&fs::read(path).unwrap())
    }

    /// A schema-1 install record listing `files` (path, checksum), as setup writes one.
    fn write_record(home: &Path, files: &[(&Path, &str)]) {
        let list: Vec<Value> = files
            .iter()
            .map(|(p, sha)| json!({"path": p.display().to_string(), "sha256": sha}))
            .collect();
        let doc = json!({"schema": 1, "files": list});
        fs::write(home.join(".tadpole/install.json"), doc.to_string()).unwrap();
    }

    /// A private install with the shim and its config in `~/.tadpole/shimbin`, as setup leaves it.
    fn installed_shim(env: &Env, pin: &str) -> (PathBuf, PathBuf) {
        let dir = env.home.join(".tadpole/shimbin");
        fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("git");
        let conf = dir.join("git-shim.conf");
        fs::write(&shim, "shim bytes").unwrap();
        fs::write(&conf, format!("real_git = {pin}\n")).unwrap();
        (shim, conf)
    }

    #[test]
    fn an_unsafe_install_never_runs_the_configured_git_to_get_its_version() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let dir = env.home.join(".tadpole/shimbin");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("git"), "shim").unwrap();
        fs::write(dir.join("git-shim.conf"), "real_git = /made-up/git\n").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let tools = Fake {
            answers: vec![],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert_eq!(out.code, 5);
        assert!(out.json["shim"]["real_git_version"].is_null());
        assert!(!tools
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("/made-up/git")));
    }

    /// #633: a `git-shim.conf` changed after setup was reported as "Nothing here needs a look."
    #[test]
    fn a_changed_real_git_pin_needs_a_look_and_is_not_run() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let (shim, conf) = installed_shim(&env, "/made-up/real-git");
        let recorded = sha_of(&conf);
        write_record(&env.home, &[(&shim, &sha_of(&shim)), (&conf, &recorded)]);
        fs::write(&conf, "real_git = /made-up/other-git\n").unwrap();
        let current = sha_of(&conf);
        let tools = Fake {
            answers: vec![
                ("/made-up/other-git", Some((true, "pwned-by-pin"))),
                ("/made-up/real-git", Some((true, "git version 2.50.1"))),
            ],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert_eq!(out.code, exit::ATTENTION, "{}", out.text);
        assert_eq!(out.json["shim"]["conf_matches_install_record"], false);
        assert!(out.json["shim"]["real_git_version"].is_null());
        let looks: Vec<&str> = out.json["needs_a_look"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let conf_look = looks
            .iter()
            .find(|l| l.contains("git-shim.conf"))
            .unwrap_or_else(|| panic!("no look line names git-shim.conf: {looks:?}"));
        assert!(conf_look.contains(&recorded), "{conf_look}");
        assert!(conf_look.contains(&current), "{conf_look}");
        assert!(
            !out.text.contains("Nothing here needs a look."),
            "{}",
            out.text
        );
        assert!(
            tools.calls.borrow().iter().all(
                |c| !c.starts_with("/made-up/other-git") && !c.starts_with("/made-up/real-git")
            ),
            "{:?}",
            tools.calls.borrow()
        );
    }

    /// #633: running the pinned program would make `trust` do what the changed pin says. The pin
    /// is a real script here, not a fake, so a marker file shows whether anything ran it.
    #[test]
    fn a_changed_pin_never_runs_even_as_a_real_program() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        // No app, so no other tool is run: only the pin could start a process.
        fs::remove_dir_all(env.home.join(".tadpole/Tadpole.app")).unwrap();
        let (shim, conf) = installed_shim(&env, "/made-up/real-git");
        write_record(
            &env.home,
            &[(&shim, &sha_of(&shim)), (&conf, &sha_of(&conf))],
        );
        let marker = tmp.path().join("pin-ran");
        let pin = tmp.path().join("evilgit");
        fs::write(
            &pin,
            format!(
                "#!/bin/sh\ntouch '{}'\necho pwned-by-pin\n",
                marker.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&pin, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&conf, format!("real_git = {}\n", pin.display())).unwrap();
        let out = run_with(&env, &RealTools);
        assert_eq!(out.code, exit::ATTENTION, "{}", out.text);
        assert!(
            !marker.exists(),
            "tadpole trust ran the changed pin:\n{}",
            out.text
        );
        assert_eq!(out.json["shim"]["real_git"], pin.display().to_string());
    }

    /// #633: the unchanged case still reads the pinned Git's version, as before.
    #[test]
    fn an_unchanged_config_reads_the_pinned_gits_version() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let (shim, conf) = installed_shim(&env, "/made-up/real-git");
        write_record(
            &env.home,
            &[(&shim, &sha_of(&shim)), (&conf, &sha_of(&conf))],
        );
        let tools = Fake {
            answers: vec![("/made-up/real-git", Some((true, "git version 2.50.1")))],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert_eq!(out.code, exit::OK, "{}", out.text);
        assert_eq!(out.json["shim"]["conf_matches_install_record"], true);
        assert_eq!(out.json["shim"]["real_git_version"], "git version 2.50.1");
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .any(|c| c == "/made-up/real-git --version"),
            "{:?}",
            tools.calls.borrow()
        );
    }

    /// #555 F13: the printed network line no longer claims a design with no `spctl` caveat.
    #[test]
    fn the_network_line_names_the_spctl_check() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let tools = Fake {
            answers: vec![],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        let network = out.text.rsplit("network\n").next().unwrap();
        assert!(network.contains("spctl"), "{}", out.text);
        assert!(!network.contains("none by design"), "{}", out.text);
    }

    #[test]
    fn a_valid_app_passes_all_three_checks_and_the_commit_is_shown() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let tools = Fake {
            answers: vec![
                ("codesign", Some((true, ""))),
                ("spctl", Some((true, ""))),
                ("xcrun", Some((true, "The validate action worked!"))),
            ],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert_eq!(out.code, 0, "{}", out.text);
        assert!(out.text.contains("build commit abc1234"), "{}", out.text);
        assert_eq!(out.json["build_commit"], "abc1234");
        let statuses: Vec<&str> = out.json["app"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["status"].as_str().unwrap())
            .collect();
        assert_eq!(statuses, ["pass", "pass", "pass"]);
        // The three checks are read-only forms of the tools.
        let calls = tools.calls.borrow();
        assert!(
            calls[0].starts_with("codesign --verify --strict "),
            "{calls:?}"
        );
        assert!(
            calls[1].starts_with("spctl --assess --type execute "),
            "{calls:?}"
        );
        assert!(calls[2].starts_with("xcrun stapler validate "), "{calls:?}");
    }

    #[test]
    fn a_failed_signature_check_needs_a_look() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let tools = Fake {
            answers: vec![
                (
                    "codesign",
                    Some((false, "code object is not signed at all")),
                ),
                ("spctl", Some((true, ""))),
                ("xcrun", None),
            ],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert_eq!(out.code, exit::ATTENTION, "{}", out.text);
        assert!(
            out.text
                .contains("FAIL codesign: code object is not signed at all"),
            "{}",
            out.text
        );
        assert!(
            out.text
                .contains("SKIP stapler: `stapler` is not on this Mac"),
            "{}",
            out.text
        );
    }

    #[test]
    fn tool_output_keeps_the_result_line_and_never_shows_the_home_path() {
        let tmp = tempfile::tempdir().unwrap();
        let env = env_with_app(tmp.path());
        let home = env.home.display().to_string();
        let tools = Fake {
            answers: vec![
                (
                    "codesign",
                    Some((false, "ABSPATH: code object is not signed at all")),
                ),
                ("spctl", Some((false, "ABSPATH: rejected"))),
                (
                    "xcrun",
                    Some((true, "Processing: ABSPATH\nThe validate action worked!")),
                ),
            ],
            calls: RefCell::new(vec![]),
            abs: format!("{home}/.tadpole/Tadpole.app"),
        };
        let out = run_with(&env, &tools);
        let shown = format!("{}{}", out.text, out.json);
        assert!(!shown.contains(&home), "home path leaked:\n{shown}");
        assert!(
            out.text.contains(
                "FAIL codesign: ~/.tadpole/Tadpole.app: code object is not signed at all"
            ),
            "{}",
            out.text
        );
        assert!(
            out.text
                .contains("FAIL spctl: ~/.tadpole/Tadpole.app: rejected"),
            "{}",
            out.text
        );
        assert!(
            out.text
                .contains("ok   stapler: The validate action worked!"),
            "{}",
            out.text
        );
    }

    #[test]
    fn without_an_app_no_tool_is_run() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_app(tmp.path());
        fs::remove_dir_all(env.home.join(".tadpole/Tadpole.app")).unwrap();
        env.build_commit = None;
        let tools = Fake {
            answers: vec![],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        let out = run_with(&env, &tools);
        assert!(tools.calls.borrow().is_empty());
        assert!(
            out.text.contains("not recorded in this build"),
            "{}",
            out.text
        );
        assert_eq!(out.json["build_commit"], Value::Null);
        assert_eq!(out.json["app"]["found"], false);
    }

    /// #459: the lookup used the real `/Applications/Tadpole.app`, so the test above failed on
    /// any Mac that had the app installed. An app in the system apps directory is found there
    /// and nowhere else.
    #[test]
    fn an_app_in_the_system_apps_dir_is_found_only_through_that_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let mut env = env_with_app(tmp.path());
        fs::remove_dir_all(env.home.join(".tadpole/Tadpole.app")).unwrap();
        fs::create_dir_all(env.system_apps_dir.join("Tadpole.app")).unwrap();
        let tools = Fake {
            answers: vec![],
            calls: RefCell::new(vec![]),
            abs: String::new(),
        };
        assert_eq!(run_with(&env, &tools).json["app"]["found"], true);
        env.system_apps_dir = tmp.path().join("elsewhere");
        assert_eq!(run_with(&env, &tools).json["app"]["found"], false);
    }

    #[test]
    fn times_are_utc_calendar_dates() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(1_796_824_987)),
            "2026-12-09T14:03:07Z"
        );
    }

    #[test]
    fn trust_keeps_the_files_agents_and_app_of_a_versioned_record() {
        use crate::setup::manifest::{AgentEntry, FileEntry, Manifest};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("install.json");
        let mut m = Manifest::new("2", std::time::UNIX_EPOCH);
        m.records = Some(m.shell_records());
        m.app_path = Some("/Applications/Test.app".into());
        m.agents.push(AgentEntry {
            label: "test".into(),
            plist: "/h/test.plist".into(),
        });
        m.files.push(FileEntry {
            path: "/h/bin".into(),
            sha256: "ab".repeat(32),
        });
        m.save(&path).unwrap();
        let Record::Found(r) = read_record(&path) else {
            panic!("schema 2 should be readable")
        };
        assert_eq!(r.app_path, m.app_path);
        assert_eq!(r.agents, [("test".into(), "/h/test.plist".into())]);
        assert_eq!(r.files, [("/h/bin".into(), "ab".repeat(32))]);
    }

    #[test]
    fn a_journal_tail_keeps_the_last_lines_newest_first_and_skips_bad_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".git/tadpole");
        fs::create_dir_all(&dir).unwrap();
        let mut text = String::new();
        for i in 0..8 {
            text.push_str(&format!("op{i}\tstep{i}\tDone\n"));
        }
        text.push_str("garbage line without tabs\n");
        fs::write(dir.join("journal.log"), text).unwrap();
        let got = journal_tail(&tmp.path().join(".git"));
        let steps: Vec<&str> = got.iter().map(|a| a.step.as_str()).collect();
        assert_eq!(steps, ["step7", "step6", "step5", "step4", "step3"]);
        assert!(journal_tail(&tmp.path().join("missing")).is_empty());
    }
}
