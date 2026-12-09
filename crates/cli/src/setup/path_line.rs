//! Step 5, `path-line`: the one change setup makes to a file the user owns outside `~/.tadpole`.
//! One line in the shell's startup file puts the shim folder and the programs folder first on
//! PATH. It is previewed, asked about (default no), appended once, recorded whole in the
//! manifest, and removed again only if it is still exactly that line.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::manifest::PathLine as Recorded;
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

    /// The startup file for login shells (decision 2 of the install design: zsh `.zprofile`).
    pub fn file(self, home: &Path) -> PathBuf {
        match self {
            Shell::Zsh => home.join(".zprofile"),
            Shell::Bash => home.join(".bash_profile"),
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

/// Does `file` hold `line` as a whole line?
fn has_line(file: &Path, line: &str) -> bool {
    fs::read_to_string(file)
        .map(|t| t.lines().any(|l| l == line))
        .unwrap_or(false)
}

/// Append `line` to `file` (creating it, and its folder, when needed). A file that does not end
/// in a newline gets one first. Writes through a link, which the caller has had confirmed.
pub fn append_line(file: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let existing = fs::read(file).unwrap_or_default();
    let mut out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        out.write_all(b"\n")?;
    }
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    out.sync_all()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    Removed,
    /// The line is not in the file (the user changed or removed it): the file is left alone.
    NotFound,
}

/// Remove `line`, and nothing else, from `file`.
pub fn remove_line(file: &Path, line: &str) -> Result<Removal, String> {
    let text = match fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Removal::NotFound),
        Err(e) => return Err(format!("Cannot read {}: {e}.", file.display())),
    };
    if !text.lines().any(|l| l == line) {
        return Ok(Removal::NotFound);
    }
    let kept: String = text
        .split_inclusive('\n')
        .filter(|piece| piece.trim_end_matches('\n') != line)
        .collect();
    // Write next to the real file (through a link) and rename, keeping its mode.
    let real = file
        .canonicalize()
        .map_err(|e| format!("Cannot resolve {}: {e}.", file.display()))?;
    let mode = fs::metadata(&real)
        .map(|m| m.permissions().mode())
        .unwrap_or(0o644);
    let tmp = real.with_extension(format!("tadpole-tmp-{}", std::process::id()));
    let result = fs::write(&tmp, kept)
        .and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(mode & 0o7777)))
        .and_then(|()| fs::rename(&tmp, &real));
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Cannot update {}: {e}.", real.display()));
    }
    Ok(Removal::Removed)
}

pub struct PathLine;

impl PathLine {
    fn target(ctx: &Ctx<'_>) -> Result<(Shell, PathBuf), String> {
        let shell = detect(ctx)?;
        let home = ctx.home.as_deref().ok_or_else(String::new)?;
        Ok((shell, shell.file(home)))
    }

    fn link_target(file: &Path) -> Option<PathBuf> {
        fs::symlink_metadata(file)
            .ok()
            .filter(|m| m.file_type().is_symlink())
            .map(|_| file.canonicalize().unwrap_or_else(|_| file.to_path_buf()))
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
        let line = shell.line();
        let recorded = ctx.manifest.path_line.as_ref();
        if has_line(&file, line)
            && recorded.is_some_and(|r| r.line == line && Path::new(&r.file) == file)
        {
            return Check::Done(format!("the line is in {}", ctx.tilde(&file)));
        }
        if has_line(&file, line) {
            return Check::Todo(format!(
                "note the line already in {} in the record (nothing is written to it)",
                ctx.tilde(&file)
            ));
        }
        Check::Todo(format!("add one line to {}: {line}", ctx.tilde(&file)))
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        let Ok((shell, file)) = PathLine::target(ctx) else {
            return Consent::Default;
        };
        if has_line(&file, shell.line()) {
            return Consent::Default; // nothing is written to the file
        }
        let shown = ctx.tilde(&file);
        let link = PathLine::link_target(&file);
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
        let (shell, file) = PathLine::target(ctx).map_err(|_| Problem {
            what: "Cannot tell which shell file to edit.".into(),
            fix: "Pass `--shell zsh`, `bash` or `fish`.".into(),
        })?;
        let line = shell.line();
        let wrote = if has_line(&file, line) {
            false
        } else {
            append_line(&file, line).map_err(|e| Problem {
                what: format!("Cannot write {}: {e}.", ctx.tilde(&file)),
                fix: "Check the file's permissions, or add the line yourself.".into(),
            })?;
            true
        };
        ctx.manifest.path_line = Some(Recorded {
            file: file.display().to_string(),
            line: line.to_string(),
        });
        Ok(if wrote {
            format!("added the line to {}", ctx.tilde(&file))
        } else {
            format!("the line was already in {}; noted it", ctx.tilde(&file))
        })
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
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
        match remove_line(Path::new(&r.file), &r.line) {
            Ok(Removal::Removed) => {
                ctx.manifest.path_line = None;
                Ok(format!("removed the line from {}", ctx.tilde(Path::new(&r.file))))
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
