//! Step 1, `preflight`: reads only. Says whether this Mac and this account can take Tadpole,
//! and when not, what is wrong and how to fix it, before anything is written.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{Check, Ctx, Problem, Step};

/// What the machine says. The real one runs system programs; tests use a fake.
pub trait SetupHost {
    fn is_macos(&self) -> bool;
    /// `sw_vers -productVersion`, for example `15.5`.
    fn macos_version(&self) -> Option<String>;
    /// The processor family, for example `aarch64`.
    fn arch(&self) -> String;
    fn uid(&self) -> Option<u32>;
    /// Whether the volume holding `path` (which must exist) is APFS.
    fn is_apfs(&self, path: &Path) -> Result<bool, String>;
    /// Whether Apple's command line tools (or Xcode) are selected: `xcode-select -p` succeeds.
    fn command_line_tools(&self) -> bool;
    /// The first line of `<git> --version`, for example `git version 2.50.1`.
    fn git_version(&self, git: &Path) -> Option<String>;
}

/// This machine. Only `main.rs` builds it; tests never do.
pub struct RealHost;

impl SetupHost for RealHost {
    fn is_macos(&self) -> bool {
        cfg!(target_os = "macos")
    }
    fn macos_version(&self) -> Option<String> {
        let out = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !v.is_empty()).then_some(v)
    }
    fn arch(&self) -> String {
        std::env::consts::ARCH.to_string()
    }
    fn uid(&self) -> Option<u32> {
        let out = std::process::Command::new("id").arg("-u").output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
    fn is_apfs(&self, path: &Path) -> Result<bool, String> {
        use tadpole_core::deps::clone::{FsOps, SysOps};
        SysOps
            .volume(path)
            .map(|v| v.apfs)
            .map_err(|e| e.to_string())
    }
    fn command_line_tools(&self) -> bool {
        std::process::Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    fn git_version(&self, git: &Path) -> Option<String> {
        let out = std::process::Command::new(git)
            .arg("--version")
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().next()?.trim().to_string();
        (out.status.success() && !line.is_empty()).then_some(line)
    }
}

/// The shipped stub: running it without the command line tools opens Apple's installer dialog.
const APPLE_GIT_STUB: &str = "/usr/bin/git";

fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Can this account create files in `dir`? Read from the owner and mode bits, so nothing is
/// created to find out.
fn can_write(dir: &Path, uid: u32) -> bool {
    match fs::metadata(dir) {
        Ok(m) if m.is_dir() => {
            let mode = m.permissions().mode();
            if m.uid() == uid {
                mode & 0o200 != 0
            } else {
                mode & 0o002 != 0 || mode & 0o020 != 0
            }
        }
        _ => false,
    }
}

/// The first real Git on PATH. It skips folders that hold a Tadpole shim (that `git` is not the
/// real one), and it never picks or runs Apple's stub when the command line tools are missing.
pub(super) fn find_real_git(ctx: &Ctx<'_>) -> Result<PathBuf, Problem> {
    if let Some(given) = &ctx.flags.git {
        let git = PathBuf::from(given);
        let usable = git.is_absolute()
            && is_executable_file(&git)
            && !git
                .parent()
                .is_some_and(|d| d.join("git-shim.conf").is_file())
            && !(git == Path::new(APPLE_GIT_STUB) && !ctx.host.command_line_tools());
        return if usable {
            Ok(git)
        } else {
            Err(problem(
                format!("`--git {given}` is not a Git program setup can use (it must be an absolute path to a real, executable Git, not a Tadpole shim)."),
                "Give the full path of the Git you want, for example the one `which -a git` lists, or leave `--git` out.",
            ))
        };
    }
    let own_shims = ctx.install_dir().map(|d| d.join("shimbin"));
    let dirs = ctx
        .path_env
        .as_deref()
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|d| d.is_absolute());
    for dir in dirs {
        if own_shims.as_deref() == Some(dir.as_path()) || dir.join("git-shim.conf").is_file() {
            continue;
        }
        let git = dir.join("git");
        if !is_executable_file(&git) {
            continue;
        }
        if git == Path::new(APPLE_GIT_STUB) && !ctx.host.command_line_tools() {
            continue;
        }
        return Ok(git);
    }
    Err(problem(
        "Git is not installed. (The `git` that comes with macOS only works once Apple's command line tools are installed, and Tadpole will not start their installer for you.)",
        "Install Git, for example with `xcode-select --install` or Homebrew's `brew install git`, then run `tadpole setup` again.",
    ))
}

pub struct Preflight;

impl Preflight {
    fn run(ctx: &Ctx<'_>) -> Result<String, Problem> {
        let host = ctx.host;
        if !host.is_macos() {
            return Err(problem(
                "Tadpole only runs on macOS.",
                "Run setup on a Mac with macOS 14 or later.",
            ));
        }
        let version = host.macos_version().ok_or_else(|| {
            problem(
                "Cannot tell which version of macOS this is (`sw_vers` gave no answer).",
                "Run `sw_vers -productVersion` in a terminal; setup needs macOS 14 or later.",
            )
        })?;
        let major: u32 = version
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(0);
        if major < 14 {
            return Err(problem(
                format!("Tadpole needs macOS 14 or later; this Mac has macOS {version}."),
                "Update macOS (System Settings, General, Software Update), then run setup again.",
            ));
        }
        let arch = host.arch();
        if arch != "aarch64" {
            return Err(problem(
                format!("Tadpole is built for Macs with Apple silicon; this one reports {arch}."),
                "Use a Mac with Apple silicon. There is no build for other Macs.",
            ));
        }
        let uid = host.uid().ok_or_else(|| {
            problem(
                "Cannot tell which user this is (`id -u` failed).",
                "Run setup from a normal terminal window as your own user.",
            )
        })?;
        if uid == 0 {
            return Err(problem(
                "Setup is running as root (or with sudo). Tadpole installs into your own home folder and never needs it.",
                "Run `tadpole setup` again as yourself, without sudo.",
            ));
        }
        let home = ctx.home.as_deref().ok_or_else(|| {
            problem(
                "HOME is not set, so there is no home folder to install into.",
                "Run setup from a normal terminal window, or set HOME to your home folder.",
            )
        })?;
        if !home.is_absolute() || !can_write(home, uid) {
            return Err(problem(
                format!(
                    "Your home folder ({}) is not a folder this account can write to.",
                    home.display()
                ),
                "Check the folder's owner and permissions, then run setup again.",
            ));
        }
        // The nearest folder that exists under the install folder: ~/.tadpole itself may not yet.
        let install = home.join(".tadpole");
        let probe = if install.exists() {
            install
        } else {
            home.to_path_buf()
        };
        match host.is_apfs(&probe) {
            Ok(true) => {}
            Ok(false) => {
                return Err(problem(
                    format!(
                        "{} is not on an APFS disk. Tadpole shares disk space by cloning files, which only works on APFS.",
                        probe.display()
                    ),
                    "Use a home folder on the Mac's own (APFS) disk, then run setup again.",
                ))
            }
            Err(e) => {
                return Err(problem(
                    format!(
                        "Cannot tell what kind of disk {} is on ({e}).",
                        probe.display()
                    ),
                    "Run `diskutil info /` to check the disk, then run setup again.",
                ))
            }
        }
        let git = find_real_git(ctx)?;
        let git_text = ctx
            .host
            .git_version(&git)
            .map(|v| v.trim_start_matches("git version ").to_string())
            .unwrap_or_else(|| "version unknown".into());
        Ok(format!(
            "macOS {version}, Apple silicon, APFS, Git {git_text} at {}",
            git.display()
        ))
    }
}

impl Step for Preflight {
    fn id(&self) -> &'static str {
        "preflight"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        match Preflight::run(ctx) {
            Ok(summary) => Check::Ok(summary),
            Err(p) => Check::Refuse(p),
        }
    }
    fn apply(&self, _ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        Ok("nothing to change".into())
    }
    fn verify(&self, _ctx: &Ctx<'_>) -> Result<(), Problem> {
        Ok(())
    }
    fn undo(&self, _ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        Ok("nothing to undo".into())
    }
}
