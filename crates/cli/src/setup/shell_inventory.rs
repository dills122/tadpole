//! Passive shell discovery (#767). A preview is never input to the single-file writer.
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, OsStr};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::path_line::Shell;
use crate::commands::Output;
use crate::error::CliError;

pub(crate) mod write;
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Selection {
    All,
    Detected,
    Named(Vec<Shell>),
}

#[derive(Clone)]
struct Sources {
    account: Option<PathBuf>,
    inherited: Option<PathBuf>,
    allowed: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    zdotdir: Option<PathBuf>,
    xdg: Option<PathBuf>,
}

fn account_shell() -> Option<PathBuf> {
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0u8; 16384];
    let mut result = std::ptr::null_mut();
    // SAFETY: the writable passwd, scratch buffer and result pointer live through the call.
    // On success with a non-null result, pw_shell points to a C string in that buffer.
    unsafe {
        if libc::getpwuid_r(
            libc::geteuid(),
            entry.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        ) != 0
            || result.is_null()
            || (*result).pw_shell.is_null()
        {
            return None;
        }
        let bytes = CStr::from_ptr((*result).pw_shell).to_bytes();
        Some(PathBuf::from(OsStr::from_bytes(bytes)))
    }
}

impl Sources {
    fn current() -> Self {
        // Unit tests use fake homes. Redirect scenarios supply their own Sources.
        #[cfg(test)]
        let env_path = |_: &str| None::<PathBuf>;
        #[cfg(not(test))]
        let env_path = |key| {
            std::env::var_os(key)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        };
        let allowed = fs::read_to_string("/etc/shells")
            .unwrap_or_default()
            .lines()
            .map(|s| PathBuf::from(s.split('#').next().unwrap_or("").trim()))
            .filter(|p| p.is_absolute())
            .collect();
        let mut dirs: Vec<_> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .collect();
        dirs.extend(
            [
                "/bin",
                "/usr/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/opt/local/bin",
            ]
            .map(PathBuf::from),
        );
        Self {
            account: account_shell().filter(|p| p.is_absolute()),
            inherited: env_path("SHELL"),
            allowed,
            dirs,
            zdotdir: env_path("ZDOTDIR"),
            xdg: env_path("XDG_CONFIG_HOME"),
        }
    }
}

pub(crate) fn executable(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_file() {
        return false;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the NUL-terminated path lives through access, which retains no pointer.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

#[derive(Default)]
struct Evidence {
    facts: BTreeSet<String>,
    binaries: BTreeSet<PathBuf>,
}

impl Evidence {
    fn observe(&mut self, path: &Path, source: &str) {
        self.facts.insert(format!("{source} {}", path.display()));
        if executable(path) {
            self.binaries.insert(path.to_owned());
        }
    }
}

fn candidates(s: &Sources) -> BTreeMap<String, Evidence> {
    let mut found = BTreeMap::<String, Evidence>::new();
    for (source, paths) in [
        ("account", s.account.as_slice()),
        ("$SHELL", s.inherited.as_slice()),
        ("/etc/shells", s.allowed.as_slice()),
    ] {
        for path in paths {
            if let Some(name) = path.file_name().and_then(OsStr::to_str) {
                found.entry(name.into()).or_default().observe(path, source);
            }
        }
    }
    for name in [
        "zsh", "bash", "fish", "sh", "csh", "tcsh", "dash", "ksh", "nu", "xonsh", "pwsh", "elvish",
    ] {
        let e = found.entry(name.into()).or_default();
        for dir in &s.dirs {
            let path = dir.join(name);
            if executable(&path) {
                e.facts.insert(format!("executable {}", path.display()));
                e.binaries.insert(path);
            }
        }
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Create,
    Append,
    Present,
    Blocked(&'static str),
    Manual,
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Append => "append",
            Self::Present => "present",
            Self::Blocked(_) => "blocked",
            Self::Manual => "manual",
        }
    }
    fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Blocked(reason) => Some(reason),
            Self::Manual => Some("Unsupported shell. Configure manually."),
            _ => None,
        }
    }
}

struct Row {
    name: String,
    evidence: Evidence,
    recommendation: Option<&'static str>,
    file: Option<PathBuf>,
    line: Option<&'static str>,
    action: Action,
}

impl Row {
    fn json(&self) -> Value {
        let executables: Vec<_> = self
            .evidence
            .binaries
            .iter()
            .map(|p| p.to_string_lossy())
            .collect();
        json!({
            "shell": self.name,
            "detected": !executables.is_empty(),
            "executables": executables,
            "evidence": self.evidence.facts,
            "recommended": self.recommendation.is_some(),
            "reason": self.recommendation,
            "selected": false,
            "file": self.file.as_ref().map(|p| p.to_string_lossy()),
            "line": self.line,
            "action": self.action.name(),
            "blocker": self.action.reason(),
        })
    }
}

// Inspect each component below HOME before reading, including fish's parent directories.
// Links get advice only. Never open a pipe or follow a final symlink on a raced replacement.
fn inspect(home: &Path, file: &Path, line: &str, evidence: &mut Evidence) -> Action {
    let mut path = home.to_owned();
    for component in file
        .strip_prefix(home)
        .expect("shell file under home")
        .components()
    {
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Action::Create,
            Err(_) => return Action::Blocked("Cannot inspect the startup path."),
        };
        if meta.is_symlink() {
            if let Ok(target) = fs::read_link(&path) {
                evidence
                    .facts
                    .insert(format!("link {} -> {}", path.display(), target.display()));
            }
            return Action::Blocked(
                "Linked path. Only a safe in-home target can be confirmed in a terminal.",
            );
        }
        // SAFETY: geteuid takes no arguments.
        if meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o622 != 0o600
            || (meta.is_dir() && meta.mode() & 0o100 == 0)
        {
            return Action::Blocked("Review ownership and permissions.");
        }
        if path != file && !meta.is_dir() {
            return Action::Blocked("A parent is not a directory.");
        }
        if path == file && (!meta.is_file() || meta.nlink() != 1) {
            return Action::Blocked("Not a single regular file.");
        }
    }
    let mut bytes = Vec::new();
    const LIMIT: u64 = 1024 * 1024;
    let read = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes));
    if read.is_err() || bytes.len() as u64 > LIMIT {
        return Action::Blocked("File unreadable or larger than 1 MiB.");
    }
    classify(&bytes, line)
}

fn classify(bytes: &[u8], line: &str) -> Action {
    // A header is a reason to stop, never proof that the remaining files are unmanaged.
    for part in bytes.split(|b| *b == b'\n').take(20) {
        let header = String::from_utf8_lossy(part).to_ascii_lowercase();
        if header.trim_start().starts_with('#')
            && [
                "managed by",
                "generated by",
                "do not edit",
                "automatically generated",
            ]
            .iter()
            .any(|marker| header.contains(marker))
        {
            return Action::Blocked("Possibly managed. Edit the source configuration manually.");
        }
    }
    let mut matches = 0;
    let mut conflict = false;
    for part in bytes.split(|b| *b == b'\n') {
        if part.strip_suffix(b"\r").unwrap_or(part) == line.as_bytes() {
            matches += 1;
        } else if part
            .windows(b"added by Tadpole".len())
            .any(|p| p == b"added by Tadpole")
            || part
                .windows(b".tadpole/shimbin".len())
                .any(|p| p == b".tadpole/shimbin")
        {
            conflict = true;
        }
    }
    match matches {
        1 if !conflict => Action::Present,
        0 if !conflict => Action::Append,
        _ => Action::Blocked("Review existing Tadpole references."),
    }
}

fn rows(home: &Path, sources: &Sources, selection: &Selection) -> Vec<Row> {
    let login = sources
        .account
        .as_ref()
        .or(sources.inherited.as_ref())
        .and_then(|p| p.file_name());
    let mut rows = Vec::new();
    for (name, mut evidence) in candidates(sources) {
        let shell = Shell::from_name(&name);
        let detected = !evidence.binaries.is_empty();
        match selection {
            Selection::Detected if !detected => continue,
            Selection::Named(names) if !shell.is_some_and(|s| names.contains(&s)) => continue,
            _ => {}
        }
        let Some(shell) = shell else {
            if !evidence.facts.is_empty() {
                rows.push(Row {
                    name,
                    evidence,
                    recommendation: None,
                    file: None,
                    line: None,
                    action: Action::Manual,
                });
            }
            continue;
        };
        let (profiles, redirect): (&[&str], _) = match shell {
            Shell::Zsh => (
                &[".zprofile", ".zshrc", ".zshenv", ".zlogin"],
                sources
                    .zdotdir
                    .as_ref()
                    .filter(|p| p.as_path() != home)
                    .map(|_| "ZDOTDIR redirects zsh. Review manually."),
            ),
            Shell::Bash => (&[".bash_profile", ".bash_login", ".bashrc"], None),
            Shell::Fish => (
                &[".config/fish/config.fish"],
                sources
                    .xdg
                    .as_ref()
                    .filter(|p| **p != home.join(".config"))
                    .map(|_| "XDG_CONFIG_HOME redirects fish. Review manually."),
            ),
        };
        let file = shell.file(home);
        let mut specific = false;
        if redirect.is_none() {
            for profile in profiles {
                if shell == Shell::Fish
                    && [".config", ".config/fish"]
                        .iter()
                        .any(|p| home.join(p).is_symlink())
                {
                    break;
                }
                if fs::symlink_metadata(home.join(profile)).is_ok_and(|m| m.is_file()) {
                    specific = true;
                    evidence.facts.insert(format!("startup ~/{profile}"));
                }
            }
            if shell == Shell::Bash && file.ends_with(".profile") {
                evidence.facts.insert("shared ~/.profile".into());
            }
        }
        let recommendation = if !detected {
            None
        } else if login == Some(OsStr::new(&name)) {
            Some(if sources.account.is_some() {
                "account login shell"
            } else {
                "$SHELL fallback"
            })
        } else if shell == Shell::Zsh {
            Some("macOS apps may start login zsh")
        } else if specific {
            Some("shell-specific startup file")
        } else {
            None
        };
        let action = if let Some(reason) = redirect {
            Action::Blocked(reason)
        } else if !detected {
            Action::Blocked("No executable found.")
        } else {
            inspect(home, &file, shell.line(), &mut evidence)
        };
        rows.push(Row {
            name,
            evidence,
            recommendation,
            file: Some(file),
            line: Some(shell.line()),
            action,
        });
    }
    rows
}

/// The facts doctor needs, without implying that an existing line is owned by setup.
pub(crate) struct Profile {
    pub shell: Shell,
    pub file: PathBuf,
    pub present: Option<bool>,
    pub blocker: Option<&'static str>,
}

pub(crate) fn profiles(home: &Path) -> Vec<Profile> {
    profiles_from(home, &Sources::current())
}

fn profiles_from(home: &Path, sources: &Sources) -> Vec<Profile> {
    // zsh reads its startup files from $ZDOTDIR when set, so label the file it reads (#869).
    let zsh_dir = sources.zdotdir.as_ref().filter(|p| p.as_path() != home);
    rows(home, sources, &Selection::All)
        .into_iter()
        .filter_map(|row| {
            let shell = Shell::from_name(&row.name)?;
            let file = match (shell, zsh_dir) {
                (Shell::Zsh, Some(dir)) => dir.join(".zprofile"),
                _ => row.file?,
            };
            Some(Profile {
                shell,
                file,
                present: match row.action {
                    Action::Present => Some(true),
                    Action::Create | Action::Append => Some(false),
                    Action::Blocked(_) | Action::Manual => None,
                },
                blocker: row.action.reason(),
            })
        })
        .collect()
}

fn render(out: &mut Output, rows: &[Row]) {
    out.text.push_str(
        "\nShell inventory (read-only, nothing selected). Review managed files manually.\n",
    );
    let safe = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect::<String>()
    };
    for row in rows {
        out.text
            .push_str(&format!("  {}  {}", safe(&row.name), row.action.name()));
        if let Some(file) = &row.file {
            out.text
                .push_str(&format!(" {}", safe(&file.to_string_lossy())));
        }
        if let Some(reason) = row.recommendation {
            out.text
                .push_str(&format!(" (recommended for review: {reason})"));
        }
        out.text.push('\n');
        if let Some(reason) = row.action.reason() {
            out.text.push_str(&format!("    {reason}\n"));
        }
        if let Some(line) = row.line {
            out.text.push_str(&format!("    {line}\n"));
        }
        for fact in &row.evidence.facts {
            out.text.push_str(&format!("    {}\n", safe(fact)));
        }
    }
    out.json["shell_plan_version"] = json!(1);
    out.json["shell_inventory"] = Value::Array(rows.iter().map(Row::json).collect());
}

fn ownership(out: &mut Output, home: &Path) {
    let records = match super::manifest::Manifest::load(&home.join(".tadpole/install.json")) {
        Ok(Some(m)) => m.shell_records(),
        Ok(None) => return,
        Err(_) => {
            out.text.push_str(
                "Cannot verify who added the PATH lines. Review the install record first.\n",
            );
            out.json["ownership_unknown"] = json!(true);
            return;
        }
    };
    if let Some(rows) = out.json["shell_inventory"].as_array_mut() {
        for row in rows {
            let Some(file) = row["file"].as_str() else {
                continue;
            };
            let Some(p) = records.lines.get(file) else {
                continue;
            };
            if row["line"] == p.line {
                row["ownership"] = json!({"origin": p.origin.name(), "setup":p.setup, "launchers":records.dependants(file)});
            }
        }
    }
    if records
        .lines
        .values()
        .any(|p| p.origin == super::manifest::records::Origin::Legacy)
    {
        out.text.push_str(
            "An older record cannot prove who added the line. Review it before removal.\n",
        );
    }
}

pub(crate) fn append(out: &mut Output, home: &Path, shell: Option<&str>) {
    let selection = shell
        .and_then(Shell::from_name)
        .map_or(Selection::All, |s| Selection::Named(vec![s]));
    render(out, &rows(home, &Sources::current(), &selection));
    ownership(out, home);
}

pub(crate) fn preview(selection: &Selection) -> Result<Output, CliError> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| CliError::Usage("Shell inventory needs an absolute HOME.".into()))?;
    let mut out = Output::ok(
        json!({"dry_run":true,"changed":false,"outcome":"preview","steps":[]}),
        String::new(),
    );
    render(&mut out, &rows(&home, &Sources::current(), selection));
    ownership(&mut out, &home);
    out.text.push_str("Nothing was changed.");
    Ok(out)
}

#[cfg(test)]
mod tests;
