//! A separate shell-only operation. Discovery and ordinary updates never enter the writer.
use super::*;
use crate::error::exit;
use crate::setup::{
    manifest::{
        self,
        records::{Origin, Records},
        Manifest,
    },
    sha256, steps_files,
};
use file::Snapshot;
use journal::{allowed, recover};
mod file;
#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_DIR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
mod journal;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(crate) enum Operation {
    Setup,
    Launcher(String, bool),
    Undo(String),
    Uninstall(String),
}

impl Operation {
    fn adding(&self) -> bool {
        matches!(self, Self::Setup | Self::Launcher(..))
    }
}

enum Consent<'a> {
    Ask(&'a mut dyn FnMut(&str) -> Result<bool, CliError>),
    Fingerprint(&'a str),
}

pub(crate) struct Choice {
    shell: Shell,
    file: PathBuf,
    snapshot: Option<Snapshot>,
    action: &'static str,
    reason: Option<String>,
    /// A line is to go from a file that took the place of the one it was written to
    /// ([`journal::replaced`]).
    replaced: bool,
}

const REPLACED: &str = "This file was replaced after the line was added (an editor or a dotfile tool may do that). Check that the line in it is still Tadpole's, or say no and delete it yourself.";

impl Choice {
    /// Only a person who looked at the file may agree to this edit.
    fn needs_a_look(&self) -> bool {
        self.replaced || self.snapshot.as_ref().is_some_and(|s| s.linked)
    }

    fn json(&self, records: &Records) -> Value {
        let name = self.file.to_string_lossy();
        let claim = records.lines.get(name.as_ref());
        let linked = self.snapshot.as_ref().is_some_and(|s| s.linked);
        json!({"shell":self.shell.name(),"file":name,"line":self.shell.line(),"action":self.action,
            "target":self.snapshot.as_ref().map(|s|&s.target),"is_symlink":linked,
            "scope":match self.shell {Shell::Bash=>"Login bash and other programs reading this profile",Shell::Zsh=>"Login zsh after system initialization",Shell::Fish=>"Fish sessions reading config.fish"},
            "origin":claim.map(|p|p.origin.name()).unwrap_or(if self.action=="reuse" {"external"} else {"none"}),
            "setup":claim.is_some_and(|p|p.setup),"launchers":records.dependants(name.as_ref()),
            "blocker":self.reason,"selected":false})
    }

    fn actionable(&self) -> bool {
        !matches!(self.action, "blocked" | "unavailable" | "unchanged")
    }

    fn describe(&self, op: &Operation, records: &Records) -> String {
        let j = self.json(records);
        let undo=match op {
            Operation::Setup=>"Setup keeps its claim until uninstall. Only an exact line Tadpole wrote can be removed.".to_string(),
            Operation::Launcher(id,_)=>format!("Record a dependency for {id}. Undo with tadpole launchers undo {id}. Shared and setup lines stay. Relaunch it yourself."),
            _=>"Drop the selected claims. Remove only an exact owned line with no remaining claims.".into()
        };
        let target = j["target"].as_str().unwrap_or("unknown");
        let shown = self.file.to_string_lossy().replace(['\r', '\n'], "�");
        format!(
            "{} — {} {} (target {})\n  {}\n  {}. Origin {}. Setup claim {}. Launchers {}. {} {}{}",
            self.shell.name(),
            self.action,
            shown,
            target,
            self.shell.line(),
            j["scope"].as_str().unwrap_or_default(),
            j["origin"].as_str().unwrap_or_default(),
            j["setup"],
            j["launchers"],
            undo,
            self.reason.as_deref().unwrap_or_default(),
            if self.replaced { REPLACED } else { "" }
        )
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' {
                '�'
            } else {
                c
            }
        })
        .collect()
    }
}

struct Plan {
    operation: Operation,
    selection: Selection,
    manifest: Manifest,
    records: Records,
    choices: Vec<Choice>,
    fingerprint: String,
}

fn checked_shim(home: &Path, m: &Manifest) -> Result<(), String> {
    let dir = home.join(".tadpole");
    let conf = dir.join("shimbin/git-shim.conf");
    let shim = dir.join("shimbin/git");
    let why = "Run tadpole setup to repair the installed shim and real Git pin first.";
    for file in [&shim, &conf] {
        crate::install_permissions::validate(home, file)?;
        if crate::install_permissions::needs_tightening(home, file)
            || !fs::symlink_metadata(file).is_ok_and(|v| v.is_file() && v.nlink() == 1)
        {
            return Err(why.into());
        }
    }
    let pin = fs::read_to_string(&conf)
        .ok()
        .and_then(|v| steps_files::conf_pin(&v))
        .map(PathBuf::from)
        .ok_or(why)?;
    if !crate::setup::path_line::shim_placed(&dir, m)
        || !m.files.iter().any(|v| {
            Path::new(&v.path) == conf && Some(v.sha256.clone()) == steps_files::sha_of(&conf)
        })
        || !pin.is_absolute()
        || !executable(&pin)
        || pin
            .parent()
            .is_none_or(|p| p.join("git-shim.conf").exists())
        || steps_files::sha_of(&pin).is_none_or(|hash| Some(hash) == steps_files::sha_of(&shim))
    {
        return Err(why.into());
    }
    Ok(())
}

/// A shell-record write must not cost the person their rollback (owner Q6). A kept helper
/// that reads version 2, or that keeps unknown launcher entries (0.1.0-alpha.2 and later),
/// is fine: `setup --rollback` hands the latter a version-1 record with a carrier (#871).
fn compatible(home: &Path) -> Result<(), String> {
    let previous = home.join(".tadpole/previous");
    let why="The version kept for rollback in ~/.tadpole/previous cannot keep the new shell records. To add the line, first stop keeping that version with `tadpole setup --retire-rollback` (you can then no longer roll back to it), or add the line manually.";
    let installed = home.join(".tadpole/bin/tadpole");
    crate::install_permissions::validate(home, &installed)?;
    if !manifest::reads_shell_records(&installed) {
        return Err("Update the installed Tadpole helper before changing the shell record.".into());
    }
    match fs::symlink_metadata(&previous) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_dir() => {}
        _ => return Err(why.into()),
    }
    for entry in fs::read_dir(previous).map_err(|_| why)? {
        let p = entry.map_err(|_| why)?.path().join("bin/tadpole");
        crate::install_permissions::validate(home, &p)?;
        if !manifest::reads_shell_records(&p) && !manifest::keeps_newer_entries(&p) {
            return Err(why.into());
        }
    }
    Ok(())
}

fn redirected(home: &Path, s: &Sources, shell: Shell) -> bool {
    (shell == Shell::Zsh && s.zdotdir.as_ref().is_some_and(|p| p != home))
        || (shell == Shell::Fish && s.xdg.as_ref().is_some_and(|p| *p != home.join(".config")))
}

fn choice(
    home: &Path,
    s: &Sources,
    shell: Shell,
    file: PathBuf,
    detected: bool,
    records: &Records,
    op: &Operation,
) -> Choice {
    let mut choice = Choice {
        shell,
        file,
        snapshot: None,
        action: "blocked",
        reason: None,
        replaced: false,
    };
    let check = || -> Result<(&'static str, Option<Snapshot>), String> {
        let file = &choice.file;
        let name = file.to_str().ok_or("Review non-UTF-8 paths manually.")?;
        if !allowed(home, file) || name.chars().any(char::is_control) {
            return Err("Unexpected startup file. Review it manually.".into());
        }
        let claim = records.lines.get(name);
        if claim.is_some_and(|p| p.shell != Some(shell) || p.line != shell.line()) {
            return Err("Conflicting record. Review it manually.".into());
        }
        if op.adding() && !detected {
            return Ok(("unavailable", None));
        }
        // A redirect (ZDOTDIR, XDG_CONFIG_HOME) decides which file this session's shell
        // reads, so it matters only when choosing a file to add a line to. Removing an exact
        // recorded line is guarded by its target path and the line itself, wherever the caller
        // runs (#889: an Orchestrator session sets ZDOTDIR to a wrapper that still sources
        // ~/.zprofile).
        if op.adding() && redirected(home, s, shell) {
            return Err(
                "Redirected startup file. Copy the line manually in the intended environment."
                    .into(),
            );
        }
        if shell == Shell::Bash && op.adding() {
            for rel in [".bash_profile", ".bash_login", ".profile"] {
                if home.join(rel) == *file {
                    break;
                }
                if !matches!(fs::symlink_metadata(home.join(rel)),Err(e) if e.kind()==io::ErrorKind::NotFound)
                {
                    return Err("An earlier bash profile needs review.".into());
                }
            }
        }
        let snapshot = Snapshot::read(home, file)?;
        if snapshot.linked
            && allowed(
                &home.canonicalize().map_err(|_| "Cannot resolve HOME.")?,
                &snapshot.target,
            )
        {
            return Err("This link points to another startup file. Review it manually.".into());
        }
        let action = if snapshot.identity.is_none() {
            Action::Create
        } else {
            classify(&snapshot.body, shell.line())
        };
        if let Action::Blocked(why) = action {
            return Err(why.into());
        }
        // Deleting the line or its file by hand has already accomplished
        // the file part of undo. Retire only the requested claims.
        if !op.adding() && matches!(action, Action::Append | Action::Create) {
            return Ok(("keep", Some(snapshot)));
        }
        // The path must still lead to the same file name. Another file there, as an editor that
        // saves by renaming leaves, does not stop this, but the line only goes from it when a
        // person agrees (`replaced` below, #1058).
        if claim
            .and_then(|c| c.placement.as_ref())
            .is_some_and(|p| Path::new(&p.target) != snapshot.target)
        {
            return Err("The recorded target changed. Review it manually.".into());
        }
        if claim.is_some() && action != Action::Present {
            return Err("A recorded PATH line changed. Review it manually.".into());
        }
        let dependants = records.dependants(name);
        let action = match op {
            Operation::Setup if claim.is_some_and(|c| c.setup) => "unchanged",
            Operation::Launcher(id, _) if dependants.contains(&id.as_str()) => "unchanged",
            Operation::Setup | Operation::Launcher(..) => {
                if action == Action::Present {
                    "reuse"
                } else {
                    action.name()
                }
            }
            Operation::Undo(id)
                if claim.is_some_and(|c| c.setup)
                    || (id != "all" && dependants.iter().any(|d| d != id)) =>
            {
                "keep"
            }
            _ if claim.is_some_and(|c| c.origin == Origin::Tadpole) => "remove",
            _ => "keep",
        };
        Ok((action, Some(snapshot)))
    };
    match check() {
        Ok((action, snapshot)) => {
            choice.action = action;
            choice.snapshot = snapshot;
            let claim = records.lines.get(choice.file.to_string_lossy().as_ref());
            choice.replaced = action == "remove"
                && claim
                    .and_then(|c| c.placement.as_ref())
                    .zip(choice.snapshot.as_ref())
                    .is_some_and(|(p, now)| journal::replaced(now, p));
        }
        Err(why) => choice.reason = Some(why),
    }
    choice
}

impl Plan {
    fn read(
        home: &Path,
        s: &Sources,
        operation: Operation,
        selection: Selection,
    ) -> Result<Self, String> {
        let path = home.join(".tadpole/install.json");
        crate::install_permissions::validate(home, &path)?;
        if crate::install_permissions::needs_tightening(home, &path) {
            return Err("Run setup to repair the install record permissions first.".into());
        }
        let manifest = Manifest::load(&path)?
            .ok_or("Run tadpole setup first, then preview the shell files again.")?;
        if manifest.foreign_launchers().next().is_some() {
            return Err("Use the newer Tadpole that set up these programs.".into());
        }
        let records = recover(home, &manifest)?;
        if records.launchers.values().any(|d| d.unresolved.is_some()) {
            return Err("An earlier launcher reference needs review.".into());
        }
        let mut choices = Vec::new();
        let mut evidence = Vec::new();
        if operation.adding() {
            for row in rows(home, s, &selection) {
                let Some(shell) = Shell::from_name(&row.name) else {
                    continue;
                };
                evidence.push(row.json());
                if let Some(file) = row.file {
                    choices.push(choice(
                        home,
                        s,
                        shell,
                        file,
                        !row.evidence.binaries.is_empty(),
                        &records,
                        &operation,
                    ));
                }
            }
        } else {
            for (name, line) in &records.lines {
                let shell = line
                    .shell
                    .ok_or("An earlier shell file needs manual review.")?;
                if matches!(&selection,Selection::Named(names) if !names.contains(&shell)) {
                    continue;
                }
                if let Operation::Undo(id) = &operation {
                    if !records
                        .dependants(name)
                        .iter()
                        .any(|d| id == "all" || d == id)
                    {
                        continue;
                    }
                }
                choices.push(choice(
                    home,
                    s,
                    shell,
                    name.into(),
                    true,
                    &records,
                    &operation,
                ));
            }
        }
        let mut seen = BTreeSet::new();
        for c in &choices {
            if let Some(snap) = &c.snapshot {
                if !seen.insert(&snap.target)
                    || records.lines.iter().any(|(n, l)| {
                        Path::new(n) != c.file
                            && l.placement
                                .as_ref()
                                .is_some_and(|p| Path::new(&p.target) == snap.target)
                    })
                {
                    return Err("Two startup paths share a target. Review them manually.".into());
                }
            }
        }
        let state = choices
            .iter()
            .map(|c| {
                json!([
                    c.json(&records),
                    c.snapshot.as_ref().map(Snapshot::signature)
                ])
            })
            .collect::<Vec<_>>();
        let revision = steps_files::sha_of(&path).ok_or("Cannot read the install record.")?;
        // SAFETY: geteuid takes no arguments.
        let uid = unsafe { libc::geteuid() };
        let fingerprint = sha256::hex(
            json!([
                format!("{operation:?}"),
                format!("{selection:?}"),
                home,
                uid,
                s.account,
                s.inherited,
                s.zdotdir,
                s.xdg,
                revision,
                evidence,
                state
            ])
            .to_string()
            .as_bytes(),
        );
        Ok(Self {
            operation,
            selection,
            manifest,
            records,
            choices,
            fingerprint,
        })
    }

    #[cfg(test)]
    fn apply(&self, home: &Path, s: &Sources, consent: Consent<'_>) -> Result<Vec<String>, String> {
        self.execute(
            home,
            consent,
            || Ok((s.clone(), self.operation.clone())),
            &mut BTreeMap::new(),
        )
    }

    fn execute(
        &self,
        home: &Path,
        consent: Consent<'_>,
        refresh: impl FnOnce() -> Result<(Sources, Operation), String>,
        status: &mut BTreeMap<PathBuf, &'static str>,
    ) -> Result<Vec<String>, String> {
        for c in &self.choices {
            status.insert(
                c.file.clone(),
                if c.actionable() {
                    "untouched"
                } else {
                    c.action
                },
            );
        }
        let mut accepted = Vec::new();
        match consent {
            Consent::Fingerprint(fp) => {
                if fp != self.fingerprint {
                    return Err("The shell plan changed. Preview it again.".into());
                }
                if self.choices.iter().any(|c| {
                    c.action == "blocked"
                        || (c.action == "unavailable"
                            && matches!(self.selection, Selection::Named(_)))
                        || c.needs_a_look()
                }) {
                    return Err("A target needs review. Select safe files separately and confirm links and replaced files in a terminal.".into());
                }
                accepted.extend(self.choices.iter().filter(|c| c.actionable()));
            }
            Consent::Ask(ask) => {
                for c in self.choices.iter().filter(|c| c.actionable()) {
                    status.insert(c.file.clone(), "declined");
                    if ask(&format!(
                        "{}\nProceed with this file? [y/N] ",
                        c.describe(&self.operation, &self.records)
                    ))
                    .map_err(|e| e.human())?
                    {
                        let mut agreed = true;
                        if c.snapshot.as_ref().is_some_and(|v| v.linked) {
                            agreed = ask("Edit the resolved link target shown above? [y/N] ")
                                .map_err(|e| e.human())?;
                        }
                        if agreed && c.replaced {
                            agreed = ask(&format!("{REPLACED} Remove it? [y/N] "))
                                .map_err(|e| e.human())?;
                        }
                        if !agreed {
                            continue;
                        }
                        status.insert(c.file.clone(), "untouched");
                        accepted.push(c);
                    }
                }
            }
        }
        if accepted.is_empty()
            && self
                .manifest
                .records
                .as_ref()
                .is_none_or(|v| v.pending.is_none())
        {
            return Ok(vec![]);
        }
        let _lock = manifest::lock(home)?;
        let (current_sources, operation) = refresh()?;
        let current = Self::read(home, &current_sources, operation, self.selection.clone())?;
        if current.fingerprint != self.fingerprint || current.manifest != self.manifest {
            return Err("The plan changed. Review the new preview.".into());
        }
        if self.operation.adding() {
            checked_shim(home, &self.manifest)?;
        }
        compatible(home)?;
        let mut m = current.manifest;
        journal::migrate(home, &mut m, current.records)?;
        let mut done = Vec::new();
        for (i, c) in accepted.iter().enumerate() {
            let result = if self.operation.adding() {
                if c.shell.file(home) != c.file {
                    Err("Another profile takes precedence. Preview the plan again.".into())
                } else {
                    checked_shim(home, &m)
                }
            } else {
                Ok(())
            }
            .and_then(|_| journal::apply(home, &mut m, c, &self.operation, i));
            if let Err(reason) = result {
                status.insert(c.file.clone(), "review");
                let untouched = accepted[i + 1..]
                    .iter()
                    .map(|r| r.shell.name())
                    .collect::<Vec<_>>();
                return Err(format!("Completed {done:?}. Check {} before retrying. {reason} Untouched {untouched:?}.",c.shell.name()));
            }
            status.insert(c.file.clone(), "done");
            done.push(c.shell.name().to_owned());
        }
        Ok(done)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub selection: Selection,
    pub launcher: Option<String>,
    pub undo: bool,
    pub fingerprint: Option<String>,
    pub prompt: bool,
    pub grant_single: bool,
}

impl Request {
    pub fn run(
        &self,
        interactive: bool,
        ask: &mut dyn FnMut(&str) -> Result<bool, CliError>,
    ) -> Result<Output, CliError> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| CliError::Usage("Shell plans need an absolute HOME.".into()))?;
        let s = Sources::current();
        let resolve = || match &self.launcher {
            Some(id) => crate::launchers::shell_operation(
                &crate::launchers::RealHost::PASSIVE,
                id,
                self.undo,
            ),
            None => Ok((Operation::Setup, String::new())),
        };
        let (operation, note) = resolve()?;
        let prompt = self.prompt && interactive;
        let mut out = if self.undo {
            Output::ok(
                json!({"outcome":"preview","steps":[],"changed":false,"dry_run":true}),
                String::new(),
            )
        } else {
            preview(&self.selection)?
        };
        out.json["shell_plan_version"] = json!(1);
        let plan = match Plan::read(&home, &s, operation, self.selection.clone()) {
            Ok(p) => p,
            Err(why) => {
                out.json["blocker"] = json!(why);
                out.text.push_str(&format!("\n{why}"));
                if self.fingerprint.is_some() || prompt || self.undo || self.grant_single {
                    out.code = exit::REFUSED;
                    out.json["outcome"] = json!("refused");
                }
                return Ok(out);
            }
        };
        let details = plan
            .choices
            .iter()
            .map(|c| c.describe(&plan.operation, &plan.records))
            .collect::<Vec<_>>()
            .join("\n");
        let plan_text=format!("Shell plan for this account\n{details}\n{note}\nApply with the same selection and --apply-shell-plan {}. Older helpers cannot change the new record.\n",plan.fingerprint);
        out.json["shell_plan"] = json!({"fingerprint":plan.fingerprint,"rows":plan.choices.iter().map(|c|c.json(&plan.records)).collect::<Vec<_>>(),"relaunch":note});
        if let Some(text) = out.text.strip_suffix("Nothing was changed.") {
            out.text = text.to_owned();
        }
        out.text.push_str(&plan_text);
        let consent = if let Some(fp) = &self.fingerprint {
            Consent::Fingerprint(fp)
        } else if self.grant_single && plan.choices.len() == 1 {
            // Only the single-file routes grant this. execute still rejects links
            // and blocked choices, and rechecks the exact plan under the lock.
            Consent::Fingerprint(&plan.fingerprint)
        } else if prompt {
            eprintln!("{plan_text}");
            Consent::Ask(ask)
        } else {
            out.text.push_str("Nothing was changed.");
            return Ok(out);
        };
        out.json["dry_run"] = json!(false);
        let mut status = BTreeMap::new();
        let result = plan.execute(
            &home,
            consent,
            || Ok((Sources::current(), resolve().map_err(|e| e.human())?.0)),
            &mut status,
        );
        out.json["results"] =
            json!(plan.choices.iter().map(|c|json!({
            "shell":c.shell.name(), "file":c.file, "action":c.action, "status":status[&c.file]
        })).collect::<Vec<_>>());
        match result {
            Ok(done) => {
                out.json["changed"] = json!(
                    !done.is_empty()
                        || plan
                            .manifest
                            .records
                            .as_ref()
                            .is_some_and(|m| m.pending.is_some())
                );
                out.json["outcome"] = json!(if done.is_empty() {
                    "nothing_to_do"
                } else {
                    "done"
                });
                out.json["completed"] = json!(done);
                out.text
                    .push_str(&format!("Completed: {}.", done.join(", ")));
            }
            Err(why) => {
                out.code = exit::REFUSED;
                out.text.push_str(&why);
                out.json["reason"] = json!(why);
                out.json["changed"] = json!(
                    Manifest::load(&home.join(".tadpole/install.json"))
                        .ok()
                        .flatten()
                        .as_ref()
                        != Some(&plan.manifest)
                );
                out.json["outcome"] = json!("stopped");
            }
        }
        Ok(out)
    }
}

pub(crate) struct Removal {
    choice: Choice,
    pub detail: String,
    /// The file is a link or was replaced: never edited without a person's answer.
    pub confirm: bool,
    /// A line Tadpole cannot prove it wrote, in a file that needs review (#876). Uninstall
    /// never removes such a line, so it is reported with a manual step and left alone, file
    /// and record both, instead of stopping the whole uninstall.
    skip: bool,
}

impl Removal {
    pub fn run(&self, home: &Path, m: &mut Manifest) -> Result<bool, String> {
        if self.skip {
            return Ok(false);
        }
        journal::apply(
            home,
            m,
            &self.choice,
            &Operation::Uninstall("all".into()),
            0,
        )?;
        Ok(self.choice.action == "remove")
    }
}

pub(crate) fn removals(home: &Path, m: &Manifest) -> Result<Vec<Removal>, String> {
    crate::install_permissions::validate(home, &home.join(".tadpole/install.json"))?;
    let records = m.records.as_ref().ok_or("No shell records.")?;
    if records.pending.is_some() || records.launchers.values().any(|d| d.unresolved.is_some()) {
        return Err("A PATH change needs review. Preview the shell plan and resolve it before uninstalling.".into());
    }
    let sources = Sources::current();
    let op = Operation::Uninstall("all".into());
    let mut result = Vec::new();
    for (file, line) in records.lines.iter().rev() {
        let checked = match line.shell {
            None => Err("Its line is not one this version writes.".to_string()),
            Some(shell) => {
                let c = choice(home, &sources, shell, file.into(), true, records, &op);
                match c.reason.clone() {
                    Some(why) => Err(why),
                    None => Ok(c),
                }
            }
        };
        let c = match checked {
            Ok(c) => c,
            // A line Tadpole wrote must be removed exactly, or its undo record would be lost
            // with install.json (owner Q6): stop and say why.
            Err(why) if line.origin == Origin::Tadpole => {
                return Err(format!("Review {file} first. {why}"))
            }
            // Tadpole never removes a line it cannot prove it wrote, so a problem in that file
            // need not stop the rest of the uninstall (#876): say what to do by hand.
            Err(why) => {
                let shown: String = file
                    .chars()
                    .map(|c| if c.is_control() { '\u{fffd}' } else { c })
                    .collect();
                result.push(Removal {
                    detail: format!(
                        "Leave {shown} for you to review. Tadpole cannot prove it wrote the PATH line recorded there (origin {}): {why} To remove Tadpole's PATH lines yourself, delete the lines ending in `# added by Tadpole` or `# tadpole-shim` from that file.",
                        line.origin.name()
                    ),
                    choice: Choice {
                        shell: line.shell.unwrap_or(Shell::Zsh),
                        file: file.into(),
                        snapshot: None,
                        action: "keep",
                        reason: Some(why),
                        replaced: false,
                    },
                    confirm: false,
                    skip: true,
                });
                continue;
            }
        };
        let confirm = c.needs_a_look() && c.action == "remove";
        let detail = c.describe(&op, records);
        result.push(Removal {
            choice: c,
            detail,
            confirm,
            skip: false,
        });
    }
    Ok(result)
}

/// `setup --rollback --remove-added-shell-lines` (#871): drop every claim on these files and
/// remove each exact line Tadpole wrote. Other recorded files are not looked at, so an
/// earlier line that needs review elsewhere does not block this. Links are refused here:
/// confirm those with `tadpole uninstall` in a terminal.
pub(crate) fn retractions(
    home: &Path,
    m: &Manifest,
    files: &[String],
) -> Result<Vec<Removal>, String> {
    crate::install_permissions::validate(home, &home.join(".tadpole/install.json"))?;
    let records = m.records.as_ref().ok_or("No shell records.")?;
    if records.pending.is_some() || records.launchers.values().any(|d| d.unresolved.is_some()) {
        return Err(
            "A PATH change needs review. Preview the shell plan and resolve it first.".into(),
        );
    }
    let sources = Sources::current();
    let op = Operation::Uninstall("all".into());
    let mut result = Vec::new();
    for file in files {
        let line = records
            .lines
            .get(file)
            .filter(|l| l.origin == Origin::Tadpole)
            .ok_or(
                "The recorded PATH lines changed. Run the rollback again to see the new plan.",
            )?;
        let shell = line
            .shell
            .ok_or("An old PATH line needs manual review first.")?;
        let c = choice(home, &sources, shell, file.into(), true, records, &op);
        if let Some(why) = &c.reason {
            return Err(format!("Review {file} first. {why}"));
        }
        if c.snapshot.as_ref().is_some_and(|p| p.linked) && c.action == "remove" {
            return Err(format!(
                "{file} is a link. Remove that line with `tadpole uninstall` in a terminal instead."
            ));
        }
        if c.replaced {
            return Err(format!(
                "{file} was replaced after the line was added. Remove that line with `tadpole uninstall` in a terminal instead."
            ));
        }
        let detail = c.describe(&op, records);
        result.push(Removal {
            choice: c,
            detail,
            confirm: false,
            skip: false,
        });
    }
    Ok(result)
}

/// An older record has no target identity. Do not follow a link to undo it.
pub(crate) fn legacy_removal(
    home: &Path,
    file: &Path,
    line: &str,
) -> Result<Option<String>, String> {
    let shell = if file == home.join(".zprofile") {
        Shell::Zsh
    } else if file == home.join(".config/fish/config.fish") {
        Shell::Fish
    } else {
        Shell::Bash
    };
    const OLD_POSIX: &str = r#"export PATH="$HOME/.tadpole/shimbin:$PATH" # added by Tadpole"#;
    if !allowed(home, file) || (line != shell.line() && (shell == Shell::Fish || line != OLD_POSIX))
    {
        return Err("Review this earlier shell record manually.".into());
    }
    let snapshot = Snapshot::read(home, file)?;
    if !snapshot
        .body
        .split(|b| *b == b'\n')
        .any(|l| l.strip_suffix(b"\r").unwrap_or(l) == line.as_bytes())
    {
        return Ok(None);
    }
    // The caller's ZDOTDIR or XDG_CONFIG_HOME does not change which file holds this
    // recorded line (#889); a link or any other Tadpole reference still needs review.
    if snapshot.linked || classify(&snapshot.body, line) != Action::Present {
        return Err("Review this earlier PATH line manually before removing it.".into());
    }
    Ok(Some(sha256::hex(
        snapshot.signature().to_string().as_bytes(),
    )))
}

/// Only recorded selections are actionable in ordinary doctor. No shells run.
pub(crate) fn doctor(home: &Path) -> Vec<crate::commands::Check> {
    doctor_with(home, Sources::current())
}

/// Ordinary doctor judges each recorded line and its file, not the caller's environment: a
/// `ZDOTDIR` or `XDG_CONFIG_HOME` redirect is reported only by `doctor --shells` (owner
/// decision Q7, 2026-12-13; #889).
fn doctor_with(home: &Path, mut sources: Sources) -> Vec<crate::commands::Check> {
    use crate::commands::Check;
    sources.zdotdir = None;
    sources.xdg = None;
    let Ok(Some(m)) = Manifest::load(&home.join(".tadpole/install.json")) else {
        return vec![];
    };
    let records = m.shell_records();
    let mut checks = Vec::new();
    if records.pending.is_some() {
        checks.push(Check::warn(
            "shell-file",
            "An interrupted PATH change needs review. Run tadpole setup --shells all.".into(),
        ));
    }
    for (file, line) in &records.lines {
        let Some(shell) = line.shell else { continue };
        let c = choice(
            home,
            &sources,
            shell,
            file.into(),
            true,
            &records,
            &Operation::Setup,
        );
        if c.reason.is_some() || shell.file(home) != Path::new(file) {
            checks.push(Check::warn("shell-file",format!("Review the recorded {} PATH line. {} Run tadpole setup --shell-plan --shell {}.",shell.name(),c.reason.as_deref().unwrap_or("Another login profile takes precedence."),shell.name())));
        }
    }
    checks
}

/// The normal setup engine already owns the manifest lock. Never take it twice.
pub(crate) fn single(home: &Path, m: &Manifest, shell: Shell) -> Result<Choice, String> {
    if m.foreign_launchers().next().is_some()
        || m.records.as_ref().is_some_and(|r| {
            r.pending.is_some() || r.launchers.values().any(|v| v.unresolved.is_some())
        })
    {
        return Err("An earlier PATH change needs review. Preview the shell plan first.".into());
    }
    // The legacy path checks its singleton record separately. It must also
    // support retry after the old launcher saved its claim before appending.
    let records = m.records.clone().unwrap_or_default();
    let c = choice(
        home,
        &Sources::current(),
        shell,
        shell.file(home),
        true,
        &records,
        &Operation::Setup,
    );
    if let Some(why) = c.reason {
        return Err(why);
    }
    Ok(c)
}

/// Both manifest versions must put exactly the same bytes on disk.
fn with_line(before: &[u8], line: &str) -> (Vec<u8>, bool) {
    let mut body = before.to_vec();
    let separator = !body.is_empty() && !body.ends_with(b"\n");
    if separator {
        body.push(b'\n');
    }
    body.extend_from_slice(line.as_bytes());
    body.push(b'\n');
    (body, separator)
}

/// A single-file change for a schema-1 installation. The caller saves the
/// ownership record before publishing the already flushed sibling.
pub(crate) struct Append<'a> {
    pub record: manifest::PathLine,
    stage: file::Stage,
    before: &'a Snapshot,
}

impl Append<'_> {
    pub(crate) fn publish(self, home: &Path) -> Result<(), (String, bool)> {
        let file = Path::new(&self.record.file);
        self.stage.publish_tracked(home, file, self.before)?;
        if !crate::setup::path_line::has_line(file, &self.record.line) {
            return Err((
                format!("The line does not read back from {}.", file.display()),
                true,
            ));
        }
        Ok(())
    }
}

impl Choice {
    pub(crate) fn stage_line(&self, home: &Path, by_launchers: bool) -> Result<Append<'_>, String> {
        let before = self
            .snapshot
            .as_ref()
            .ok_or("Review the startup file again.")?;
        if !matches!(self.action, "append" | "create") {
            return Err("The startup file changed. Review it again.".into());
        }
        let line = self.shell.line();
        let (body, separator) = with_line(&before.body, line);
        if body.len() > 1024 * 1024 {
            return Err("The startup file would be too large to check. Review it manually.".into());
        }
        let stage = file::Stage::new(home, &self.file, before, Some(&body))?;
        Ok(Append {
            record: manifest::PathLine {
                file: self.file.display().to_string(),
                line: line.into(),
                created: before.identity.is_none(),
                by_launchers,
                added_newline: separator.then(|| sha256::hex(&before.body)),
            },
            before,
            stage,
        })
    }

    pub(crate) fn review(&self) -> Value {
        let snapshot = self.snapshot.as_ref().expect("reviewed choice");
        json!({"file":self.file,"line":self.shell.line(),"shell":self.shell.name(),
            "is_symlink":snapshot.linked,"link_target":snapshot.linked.then_some(&snapshot.target),
            "present":matches!(self.action,"reuse"|"unchanged"),
            "review":sha256::hex(snapshot.signature().to_string().as_bytes())})
    }

    pub(crate) fn check_step(&self, add: bool) -> crate::setup::Check {
        use crate::setup::Check;
        let detail=format!("{} {} in {}. This affects every program reading the file. Uninstall removes only Tadpole's own line.",self.action,self.shell.line(),self.file.display());
        if self.action == "unchanged" {
            Check::Done(detail)
        } else if !add {
            Check::Skip(detail)
        } else {
            Check::Todo(detail)
        }
    }

    pub(crate) fn apply_step(&self, home: &Path, m: &mut Manifest) -> Result<String, String> {
        checked_shim(home, m)?;
        compatible(home)?;
        journal::apply(home, m, self, &Operation::Setup, 0)?;
        Ok(format!(
            "Recorded the {} PATH line in {}.",
            self.shell.name(),
            self.file.display()
        ))
    }
}
