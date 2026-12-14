//! The opt-in shell view of doctor (#767). A file, a PATH lookup and an observed
//! worktree creation are different facts. This command reports only the first two.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{host, Host, PathRead, RealHost, Scan, CATALOG};
use crate::commands::Output;
use crate::error::CliError;
use crate::setup::{
    path_line::Shell,
    shell_inventory::{self, Profile},
};

#[cfg(test)]
mod tests;

pub(crate) fn run(probe: Option<Shell>) -> Result<Output, CliError> {
    let home = RealHost::PASSIVE.home();
    if !home.is_absolute() {
        return Err(CliError::Usage(
            "Shell diagnostics need an absolute HOME.".into(),
        ));
    }
    let current = match std::env::var("PATH") {
        Ok(value) => PathRead::Entries(value.split(':').map(str::to_owned).collect()),
        Err(_) => PathRead::Unavailable("No readable PATH".into()),
    };
    let mut out = report(
        &RealHost::PASSIVE,
        current,
        shell_inventory::profiles(&home),
        probe,
        &mut std::io::stderr(),
        |program| host::probe_login(program, false),
    )?;
    for (name, file) in [("zsh", "/etc/zprofile"), ("bash", "/etc/profile")] {
        let mentions = mentions_path_helper(Path::new(file));
        out.json["system_profiles"][name] = json!({"file":file, "mentions_path_helper":mentions});
        if mentions == Some(true) {
            out.text.push_str(&format!(
                "\n{file} mentions path_helper. Check Git order after {name} login."
            ));
        }
    }
    Ok(out)
}

fn mentions_path_helper(file: &Path) -> Option<bool> {
    const LIMIT: u64 = 64 * 1024;
    let mut text = String::new();
    std::fs::File::open(file)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > LIMIT {
        return None;
    }
    Some(
        text.lines()
            .any(|l| !l.trim_start().starts_with('#') && l.contains("path_helper")),
    )
}

fn probe_program(host: &dyn Host, shell: Shell) -> Option<&'static Path> {
    // A bare name from PATH or $SHELL is never an instruction to run that program.
    let choices: &[&str] = match shell {
        Shell::Zsh => &["/bin/zsh"],
        Shell::Bash => &["/bin/bash"],
        Shell::Fish => &["/opt/homebrew/bin/fish", "/usr/local/bin/fish"],
    };
    choices.iter().map(Path::new).find(|p| host.executable(p))
}

fn display_path(path: &Path) -> String {
    // Keep literal paths in JSON, but never emit terminal controls from a path.
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

struct GitOrder {
    first: &'static str,
    git: Vec<PathBuf>,
}

impl GitOrder {
    fn read(scan: &Scan<'_>, path: &PathRead) -> Self {
        let mut order = Self {
            first: "unknown",
            git: Vec::new(),
        };
        let PathRead::Entries(entries) = path else {
            return order;
        };
        order.first = "none";
        for entry in entries {
            let dir = Path::new(entry);
            if !dir.is_absolute() {
                // The cwd of another process is unknown. Do not look in this one's cwd.
                if order.git.is_empty() {
                    order.first = "unknown";
                }
                continue;
            }
            let git = dir.join("git");
            if scan.host.executable(&git) && !order.git.contains(&git) {
                if order.first == "none" {
                    order.first = if scan.same_dir(dir, scan.shim_dir()) {
                        "shim_path"
                    } else {
                        "other"
                    };
                }
                order.git.push(git);
            }
        }
        order
    }
    fn json(&self) -> Value {
        json!({"first":self.first,"git":self.git})
    }
    fn describe(&self) -> String {
        let mut detail = match self.first {
            "unknown" if !self.git.is_empty() => {
                "first Git unknown (relative or empty PATH entry)".to_owned()
            }
            "unknown" => "first Git unknown".to_owned(),
            "none" => "no executable Git found".to_owned(),
            "shim_path" => "shim path first".to_owned(),
            _ => "another Git first".to_owned(),
        };
        for git in &self.git {
            detail.push_str(&format!("  {}", display_path(git)));
        }
        detail
    }
}

// No Scan::new here. It runs a login shell. Only aggregate counts leave this function.
fn launcher_counts(scan: &mut Scan<'_>, text: &mut String) -> Vec<Value> {
    scan.procs = scan.host.processes();
    if scan.procs.is_none() {
        text.push_str("Running launcher PATHs unavailable.\n");
        return Vec::new();
    }
    let mut rows = Vec::new();
    for entry in CATALOG
        .iter()
        .filter(|e| e.supported && !e.always_installed)
    {
        let install = scan.detect(entry);
        let inspected = scan.inspected(entry, &install);
        if !install.installed() && inspected.is_empty() {
            continue;
        }
        let (mut readable, mut hits) = (0, 0);
        for process in &inspected {
            let order = GitOrder::read(scan, &scan.host.process_path(process.pid));
            if order.first != "unknown" {
                readable += 1;
                if order.first == "shim_path" {
                    hits += 1;
                }
            }
        }
        let reach = if inspected.is_empty() {
            "unseen"
        } else if readable == 0 {
            "unreadable"
        } else if hits == 0 {
            "none"
        } else if hits == readable {
            "all"
        } else {
            "mixed"
        };
        let unreadable = inspected.len() - readable;
        text.push_str(&format!(
            "  {}  {reach}  {hits}/{readable} readable processes find the shim path first, {unreadable} unknown\n",
            entry.display
        ));
        rows.push(json!({
            "id": entry.id,
            "reach": reach,
            "readable": readable,
            "shim_first": hits,
            "unreadable": unreadable,
        }));
    }
    if rows.is_empty() {
        text.push_str("  No supported launcher found.\n");
    }
    rows
}

fn report(
    host: &dyn Host,
    current: PathRead,
    profiles: Vec<Profile>,
    probe: Option<Shell>,
    warnings: &mut dyn Write,
    launch: impl FnOnce(&Path) -> PathRead,
) -> Result<Output, CliError> {
    let mut scan = Scan::installed_only(host);
    let current = GitOrder::read(&scan, &current);
    let mut text = format!(
        "Current PATH (executable Git in order)  {}\n",
        current.describe()
    );
    let sample = if let Some(shell) = probe {
        let program = probe_program(host, shell).ok_or_else(|| {
            CliError::Usage(format!(
                "Cannot find {} in the supported probe locations. See tadpole doctor --help.",
                shell.name()
            ))
        })?;
        writeln!(
            warnings,
            "Warning: starting {} as a non-interactive login shell. Your startup code may run programs and change files.",
            program.display()
        )
        .and_then(|_| warnings.flush())
        .map_err(|_| CliError::Local("Cannot show the startup warning. No shell started.".into()))?;
        Some((program, GitOrder::read(&scan, &launch(program))))
    } else {
        None
    };
    let mut shells = Vec::new();
    for profile in profiles {
        let name = profile.shell.name();
        let presence = match profile.present {
            Some(true) => "present",
            Some(false) => "absent",
            None => "unknown",
        };
        text.push_str(&format!(
            "  {name}  {}  PATH line {presence}\n",
            display_path(&profile.file)
        ));
        if let Some(reason) = profile.blocker {
            text.push_str(&format!("    {reason}\n"));
        }
        let login = sample.as_ref().filter(|_| probe == Some(profile.shell));
        let mut changed = None;
        if let Some((program, order)) = login {
            text.push_str(&format!(
                "    {} non-interactive login  {}\n",
                program.display(),
                order.describe()
            ));
            if current.first != "unknown" && order.first != "unknown" {
                changed = Some(order.git.first() != current.git.first());
                if changed == Some(true) {
                    text.push_str("    First Git differs from the current PATH.\n");
                }
            }
        } else {
            text.push_str("    Login Git unknown (not probed).\n");
        }
        shells.push(json!({
            "shell": name,
            "file": profile.file.to_string_lossy(),
            "line_present": profile.present,
            "blocker": profile.blocker,
            "login": login.map(|(_,o)|o.json()),
            "probe_executable": login.map(|(program,_)|program),
            "first_git_changed": changed,
        }));
    }
    let note = "macOS path_helper can move system Git ahead of the shim during zsh or bash login. A startup line alone cannot prove Git order.";
    text.push_str(note);
    text.push_str("\nRunning launchers (PATH samples only, not observed worktree creation)\n");
    let launchers = launcher_counts(&mut scan, &mut text);
    if probe.is_none() {
        text.push_str("To sample one login PATH, use doctor --shells --probe-shell zsh, bash or fish. This runs startup code.\n");
    }
    Ok(Output::ok(
        json!({
            "current": current.json(),
            "shells": shells,
            "path_helper": note,
            "processes_available": scan.procs.is_some(),
            "launchers": launchers,
        }),
        text,
    ))
}
