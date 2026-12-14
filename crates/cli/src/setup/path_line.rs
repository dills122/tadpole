//! Step 5, `path-line`: the one change setup makes to a file the user owns outside `~/.tadpole`.
//! One line in the shell's startup file puts the shim folder and the programs folder first on
//! PATH. It is previewed, asked about (default no), appended once, recorded whole in the
//! manifest, and removed again only if it is still exactly that line.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::manifest::{plain, PathLine as Recorded};
use super::shell_inventory::write::single;
use super::steps_files;
use super::{Check, Consent, Ctx, Problem, Step};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
}

impl Shell {
    pub fn from_name(name: &str) -> Option<Shell> {
        match name {
            "zsh" => Some(Shell::Zsh),
            "bash" => Some(Shell::Bash),
            "fish" => Some(Shell::Fish),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Shell::Zsh => "zsh",
            Shell::Bash => "bash",
            Shell::Fish => "fish",
        }
    }

    /// The startup file for login shells (decision 2 of the install design: zsh `.zprofile`).
    /// For bash, the one bash already reads: a bash login shell reads only the first of
    /// `.bash_profile`, `.bash_login` and `.profile` that exists, so creating `.bash_profile`
    /// next to a user's `.profile` would hide all of it (#516). `.bash_profile` is created only
    /// when none of the three exists.
    pub fn file(self, home: &Path) -> PathBuf {
        match self {
            Shell::Zsh => home.join(".zprofile"),
            Shell::Bash => [".bash_profile", ".bash_login", ".profile"]
                .iter()
                .map(|n| home.join(n))
                .find(|p| fs::symlink_metadata(p).is_ok())
                .unwrap_or_else(|| home.join(".bash_profile")),
            Shell::Fish => home.join(".config/fish/config.fish"),
        }
    }

    /// The exact line. The shim folder comes first so `git` is the shim.
    pub fn line(self) -> &'static str {
        match self {
            Shell::Zsh | Shell::Bash => {
                "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole"
            }
            Shell::Fish => {
                "fish_add_path --global --move --prepend $HOME/.tadpole/shimbin $HOME/.tadpole/bin # added by Tadpole"
            }
        }
    }
}

/// The shell to write for: `--shell`, else the name in `$SHELL`. `Err` carries the name seen.
fn detect(ctx: &Ctx<'_>) -> Result<Shell, String> {
    let name = match (&ctx.flags.shell, &ctx.shell_env) {
        (Some(s), _) => s.clone(),
        (None, Some(path)) => Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        (None, None) => String::new(),
    };
    Shell::from_name(&name).ok_or(name)
}

/// The lines of `bytes` as `str::lines` splits them (on `\n`, a final `\r` dropped), but on
/// bytes: a shell file is not always UTF-8, and one Latin-1 byte must not hide the line (#517).
fn lines_of(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
}

/// Does `file` hold `line` as a whole line? Whatever the file's encoding.
pub(crate) fn has_line(file: &Path, line: &str) -> bool {
    fs::read(file)
        .map(|t| lines_of(&t).any(|l| l == line.as_bytes()))
        .unwrap_or(false)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    Removed,
    /// The line was removed, and the file with it: setup had created the file for the line,
    /// and nothing else is in it (#516).
    RemovedFile,
    /// The line is not in the file (the user changed or removed it): the file is left alone.
    NotFound,
}

/// Remove `line`, and nothing else, from `file`. When setup `created` the file and nothing is
/// left in it without the line, the file goes too, so a created `~/.bash_profile` does not go
/// on hiding `~/.profile` after uninstall (#516). Works on bytes, whatever the encoding (#517).
pub fn remove_line(
    file: &Path,
    line: &str,
    created: bool,
    added_newline: Option<&str>,
) -> Result<Removal, String> {
    let bytes = match fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Removal::NotFound),
        Err(e) => return Err(format!("Cannot read {} ({}).", file.display(), plain(&e))),
    };
    if lines_of(&bytes).filter(|l| *l == line.as_bytes()).count() != 1 {
        return Ok(Removal::NotFound);
    }
    let mut kept: Vec<u8> = bytes
        .split_inclusive(|b| *b == b'\n')
        // The same rule `lines_of` matches by: the piece without its `\n` and then its `\r`, so a
        // CRLF file, a last line without a newline and mixed endings all lose the line (#582).
        .filter(|piece| {
            let l = piece.strip_suffix(b"\n").unwrap_or(piece);
            l.strip_suffix(b"\r").unwrap_or(l) != line.as_bytes()
        })
        .flatten()
        .copied()
        .collect();
    // Drop only our separator, and only if the file still ends with the
    // exact append and the prefix is byte-for-byte the one we started with.
    if let Some(digest) = added_newline {
        if let Some(original) = bytes.strip_suffix(format!("\n{line}\n").as_bytes()) {
            if super::sha256::hex(original) == digest {
                kept.pop();
            }
        }
    }
    let is_plain_file = fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_file());
    if created && kept.is_empty() && is_plain_file {
        fs::remove_file(file)
            .map_err(|e| format!("Cannot remove {} ({}).", file.display(), plain(&e)))?;
        if let Some(dir) = file.parent() {
            // The removal itself reaches the disk (best effort: the line is already gone).
            let _ = fs::File::open(dir).and_then(|d| d.sync_all());
        }
        return Ok(Removal::RemovedFile);
    }
    // Write next to the real file (through a link), flushed to disk, and rename it over the
    // file, keeping its mode; then flush the folder (#519: a power loss must not leave the
    // user's startup file empty or half written).
    let real = file
        .canonicalize()
        .map_err(|e| format!("Cannot resolve {} ({}).", file.display(), plain(&e)))?;
    let mode = fs::metadata(&real)
        .map_err(|e| format!("Cannot check {} ({}).", file.display(), plain(&e)))?
        .permissions()
        .mode();
    let tmp = real.with_extension(format!("tadpole-tmp-{}", std::process::id()));
    let update_error = |e| {
        format!(
            "Cannot update {} ({}). Check the file and its folder, then try again.",
            file.display(),
            plain(&e)
        )
    };
    crate::durable::write_synced(&tmp, rewritten(&kept, &bytes), mode & 0o7777)
        .map_err(update_error)?;
    if let Err(e) = crate::durable::rename_synced(&tmp, &real) {
        let _ = fs::remove_file(&tmp);
        return Err(update_error(e));
    }
    // Read it back: "removed" is said only when the line is really gone, so a caller never drops
    // its record of a line that is still there (#582).
    if has_line(file, line) {
        return Err(format!(
            "The line is still in {} after it was taken out.",
            file.display()
        ));
    }
    Ok(Removal::Removed)
}

#[cfg(test)]
thread_local! {
    /// Test builds only: the rewrite in [`remove_line`] writes the file back unchanged, as a
    /// rewrite that did not take would leave it, so its read-back is tested (audit G3).
    pub(crate) static REWRITE_KEEPS_LINE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// The bytes [`remove_line`] writes: the file without the line, or, under the test seam, the
/// file as it was. A real build always writes `kept`.
fn rewritten<'a>(kept: &'a [u8], _original: &'a [u8]) -> &'a [u8] {
    #[cfg(test)]
    if REWRITE_KEEPS_LINE.with(std::cell::Cell::get) {
        return _original;
    }
    kept
}

/// The line puts `~/.tadpole/shimbin` first on PATH, so it goes in only over a shim that reads
/// back as the one setup placed and recorded: a non-empty, executable regular file with the
/// recorded checksum (#515). An empty `git` there would run as an empty shell script, so every
/// `git` command would exit 0 and do nothing; a missing one would leave Git to the next folder
/// on PATH without the user knowing why Tadpole does nothing.
fn shim_in_place(ctx: &Ctx<'_>) -> Result<(), Problem> {
    let Some(dir) = ctx.install_dir() else {
        return Err(Problem {
            what: "HOME is not set.".into(),
            fix: "Run setup from a normal terminal window.".into(),
        });
    };
    if shim_placed(&dir, &ctx.manifest) {
        return Ok(());
    }
    Err(Problem {
        what: format!(
            "The Git shim at {} is missing, empty or not the one setup placed, so the line that would put it first on PATH was not added.",
            ctx.tilde(&dir.join("shimbin/git"))
        ),
        fix: "Run `tadpole setup` again: it puts the shim back before it adds the line.".into(),
    })
}

/// Whether `<install_dir>/shimbin/git` reads back as the shim setup placed and recorded in
/// `manifest`: a non-empty, executable regular file with the recorded checksum (#515). Also
/// used by `tadpole launchers setup`, which adds the same line under the same rule.
pub(crate) fn shim_placed(install_dir: &Path, manifest: &super::manifest::Manifest) -> bool {
    let shim = install_dir.join("shimbin/git");
    let file_ok = fs::symlink_metadata(&shim)
        .is_ok_and(|m| m.is_file() && m.len() > 0 && m.permissions().mode() & 0o111 != 0);
    let sha = steps_files::sha_of(&shim);
    let key = shim.display().to_string();
    let recorded = manifest
        .files
        .iter()
        .find(|f| f.path == key)
        .map(|f| f.sha256.as_str());
    file_ok && sha.is_some() && recorded == sha.as_deref()
}

pub struct PathLine;

impl PathLine {
    fn target(ctx: &Ctx<'_>) -> Result<(Shell, PathBuf), String> {
        let shell = detect(ctx)?;
        let home = ctx.home.as_deref().ok_or_else(String::new)?;
        Ok((shell, shell.file(home)))
    }
}

impl Step for PathLine {
    fn id(&self) -> &'static str {
        "path-line"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let (shell, file) = match PathLine::target(ctx) {
            Ok(t) => t,
            Err(name) => {
                let seen = if name.is_empty() {
                    "setup cannot tell which shell you use".to_string()
                } else {
                    format!("your shell ({name}) is not one setup edits")
                };
                return Check::Skip(format!(
                    "{seen}, so it changes no shell file. To put Tadpole's Git first on PATH, add this line to your shell's startup file yourself: {}",
                    Shell::Zsh.line()
                ));
            }
        };
        let home = ctx.home.as_deref().expect("target needs HOME");
        let review = match single(home, &ctx.manifest, shell) {
            Ok(c) if ctx.manifest.records.is_some() => {
                return c.check_step(ctx.flags.add_path_line)
            }
            Ok(c) => c.review(),
            Err(what) if ctx.flags.add_path_line => {
                return Check::Refuse(Problem {
                    what,
                    fix: "Review the shell files manually.".into(),
                })
            }
            Err(why) => return Check::Skip(why),
        };
        let line = shell.line();
        let recorded = ctx.manifest.path_line.as_ref();
        if recorded.is_some_and(|r| r.line != line || Path::new(&r.file) != file) {
            let note="A different PATH line is recorded. Use setup --shell-plan with the intended --shell to keep the earlier undo record.";
            return if ctx.flags.add_path_line {
                Check::Refuse(Problem {
                    what: note.into(),
                    fix: "Preview the shell plan before applying it.".into(),
                })
            } else {
                Check::Skip(note.into())
            };
        }
        if review["present"] == true
            && recorded.is_some_and(|r| r.line == line && Path::new(&r.file) == file)
        {
            // `tadpole launchers setup` added it, and the person now asks setup for it too
            // (audit G8): setup takes it as its own, so `tadpole launchers undo` leaves it.
            if ctx.flags.add_path_line && recorded.is_some_and(|r| r.by_launchers) {
                return Check::Todo(format!(
                    "keep the line in {} as setup's own: `tadpole launchers setup` added it, and `tadpole launchers undo` would take it out (nothing is written to the file)",
                    ctx.tilde(&file)
                ));
            }
            return Check::Done(format!("the line is in {}", ctx.tilde(&file)));
        }
        if review["present"] == true {
            return Check::Todo(format!(
                "note the line already in {} in the record (nothing is written to it)",
                ctx.tilde(&file)
            ));
        }
        Check::Todo(format!("add one line to {}: {line}", ctx.tilde(&file)))
    }
    fn data(&self, ctx: &Ctx<'_>) -> Option<serde_json::Value> {
        let (shell, _) = PathLine::target(ctx).ok()?;
        Some(
            single(ctx.home.as_deref()?, &ctx.manifest, shell)
                .ok()?
                .review(),
        )
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        let Ok((shell, file)) = PathLine::target(ctx) else {
            return Consent::Default;
        };
        let Some(review) = self.data(ctx) else {
            return Consent::Default;
        };
        if review["present"] == true {
            return Consent::Default; // nothing is written to the file
        }
        let shown = ctx.tilde(&file);
        let link = review["link_target"].as_str().map(PathBuf::from);
        let link_note = link
            .as_ref()
            .map(|t| {
                format!(
                    "\n{shown} is a link to {}; the line would be added there.",
                    t.display()
                )
            })
            .unwrap_or_default();
        Consent::Own {
            // A link is edited only after it is shown and confirmed: the flag alone is not enough.
            granted: ctx.flags.add_path_line && link.is_none(),
            question: format!(
                "Add this one line to {shown}?\n  {}\nIt is the only change setup makes to your shell files, and `tadpole uninstall` removes exactly this line.{link_note}\nAdd it? [y/N] ",
                shell.line()
            ),
            skipped_note: format!(
                "not added. Setup would add this one line to {shown}: {}  To add it, run `tadpole setup --add-path-line`{}.",
                shell.line(),
                if link.is_some() { " in a terminal (the file is a link, so it asks first)" } else { "" }
            ),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        self.apply_reviewed(ctx, self.data(ctx).as_ref(), &mut false)
    }
    fn apply_reviewed(
        &self,
        ctx: &mut Ctx<'_>,
        data: Option<&serde_json::Value>,
        run_changed: &mut bool,
    ) -> Result<String, Problem> {
        let (shell, file) = PathLine::target(ctx).map_err(|_| Problem {
            what: "Cannot tell which shell file to edit.".into(),
            fix: "Pass `--shell zsh`, `bash` or `fish`.".into(),
        })?;
        let home = ctx.home.as_deref().expect("target needs HOME");
        let changed = || Problem {
            what: "The shell target changed since preview.".into(),
            fix: "Review the shell plan again.".into(),
        };
        let choice = single(home, &ctx.manifest, shell).map_err(|_| changed())?;
        let review = choice.review();
        if data != Some(&review) || review["file"].as_str() != file.to_str() {
            return Err(changed());
        }
        if ctx.manifest.records.is_some() {
            return choice
                .apply_step(home, &mut ctx.manifest)
                .map_err(|what| Problem {
                    what,
                    fix: "Review the shell plan again.".into(),
                });
        }
        let problem = |what: String| Problem {
            what,
            fix: "Check the file and its permissions, then run setup again.".into(),
        };
        let mut next = ctx.manifest.clone();
        let append = if review["present"] == true {
            // Taking over a launcher line preserves both forms of ownership.
            let previous = next
                .path_line
                .as_ref()
                .filter(|p| p.line == shell.line() && Path::new(&p.file) == file);
            next.appended = previous.is_some_and(|p| next.appended || p.by_launchers);
            next.path_line = Some(Recorded {
                file: file.display().to_string(),
                line: shell.line().into(),
                created: previous.is_some_and(|p| p.created),
                by_launchers: false,
                added_newline: previous.and_then(|p| p.added_newline.clone()),
            });
            None
        } else {
            shim_in_place(ctx)?;
            let staged = choice.stage_line(home, false).map_err(problem)?;
            next.appended = true;
            next.path_line = Some(staged.record.clone());
            Some(staged)
        };
        // Like launchers setup, save first. After an interruption a record
        // without its line can be retried, or settled by uninstall.
        let path = home.join(".tadpole/install.json");
        next.save(&path).map_err(|e| {
            problem(format!(
                "Cannot update ~/.tadpole/install.json ({}).",
                plain(&e)
            ))
        })?;
        let wrote = append.is_some();
        if let Some(staged) = append {
            if let Err((why, published)) = staged.publish(home) {
                if published {
                    *run_changed = true;
                    ctx.manifest = next;
                    return Err(problem(format!(
                        "{why} The startup file changed. Tadpole kept the undo record."
                    )));
                }
                ctx.manifest.save(&path).map_err(|e| {
                    problem(format!(
                        "Cannot restore ~/.tadpole/install.json ({}).",
                        plain(&e)
                    ))
                })?;
                return Err(problem(why));
            }
            *run_changed = true;
        }
        ctx.manifest = next;
        Ok(if wrote {
            format!("added the line to {}", ctx.tilde(&file))
        } else if ctx.manifest.path_line.as_ref().is_some_and(|p| p.created) {
            format!(
                "the line is in {}; setup keeps it as its own now",
                ctx.tilde(&file)
            )
        } else {
            format!("the line was already in {}; noted it", ctx.tilde(&file))
        })
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        if ctx.manifest.records.is_some() {
            return Ok(()); // journal::apply checked both the resulting file and the saved record
        }
        match &ctx.manifest.path_line {
            Some(r) if has_line(Path::new(&r.file), &r.line) => Ok(()),
            _ => Err(Problem {
                what: "The line is not in the shell file after writing it.".into(),
                fix: "Run setup again, or add the line yourself.".into(),
            }),
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let Some(r) = ctx.manifest.path_line.clone() else {
            return Ok("setup added no line".into());
        };
        match remove_line(Path::new(&r.file), &r.line, r.created, r.added_newline.as_deref()) {
            Ok(Removal::Removed) => {
                ctx.manifest.path_line = None;
                Ok(format!("removed the line from {}", ctx.tilde(Path::new(&r.file))))
            }
            Ok(Removal::RemovedFile) => {
                ctx.manifest.path_line = None;
                Ok(format!(
                    "removed the line and {}, which setup had created for it and which held nothing else",
                    ctx.tilde(Path::new(&r.file))
                ))
            }
            Ok(Removal::NotFound) => Ok(format!(
                "left {} alone: the line setup added is no longer in it exactly as written. If you want it gone, look for `# added by Tadpole` there.",
                ctx.tilde(Path::new(&r.file))
            )),
            Err(what) => Err(Problem {
                what,
                fix: "Remove the line yourself (it ends with `# added by Tadpole`).".into(),
            }),
        }
    }
}
