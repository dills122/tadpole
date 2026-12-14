//! Skips Apple's `/usr/bin/git` launcher for the Git Tadpole itself spawns.
//!
//! On macOS `/usr/bin/git` is the `xcode-select` launcher: every call first
//! starts an `xcodebuild -license check` child, then runs the real Git inside
//! the developer directory (`xcode-select -p`). Tadpole's clone backend makes
//! about 16 Git calls per created worktree, so the launcher cost adds up.
//!
//! [`resolve_with`] returns the real binary only when every check passes:
//!
//! - the Git to run is literally the launcher path (`/usr/bin/git`), so a
//!   Homebrew or user-chosen Git is never touched;
//! - `DEVELOPER_DIR` is unset (the launcher would honour it; any doubt means
//!   no change);
//! - `xcode-select -p` succeeds and names an absolute Xcode-style developer
//!   directory (`.../Contents/Developer`). The Command Line Tools directory is
//!   left alone;
//! - `<dir>/usr/bin/git` is an executable regular file (symlinks followed) and
//!   is not the launcher itself.
//!
//! Anything else returns the program unchanged. This only picks the Git that
//! Tadpole itself spawns (the clone backend, and the shim's handler for the
//! forms it takes over); it never changes which Git a user's own commands run.
//!
//! The shim's pass-through does **not** use it (#630): the launcher adds
//! `SDKROOT`, `CPATH`, `LIBRARY_PATH` and `MANPATH` to the environment of
//! everything Git starts, so skipping it would change what a user's hooks and
//! aliases see. A known limit remains for the clone path: hooks that the Git
//! calls of a creation fire (`reference-transaction`, and the `post-checkout`
//! the shim runs itself) do not get those four variables.

use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::DEFAULT_GIT_PROGRAM;

/// What the resolver needs to know about the process and `xcode-select`.
/// Files are always read from the real file system.
pub trait Probe {
    /// `DEVELOPER_DIR` from the process environment.
    fn developer_dir_env(&self) -> Option<OsString>;
    /// Output of `xcode-select -p`, or `None` when it is missing or fails.
    fn xcode_select_path(&self) -> Option<PathBuf>;
}

/// The real process: macOS only, `xcode-select` run with a cleared environment.
pub struct SystemProbe;

impl Probe for SystemProbe {
    fn developer_dir_env(&self) -> Option<OsString> {
        std::env::var_os("DEVELOPER_DIR")
    }

    fn xcode_select_path(&self) -> Option<PathBuf> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let out = Command::new("/usr/bin/xcode-select")
            .arg("-p")
            .env_clear()
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8(out.stdout).ok()?;
        let line = text.trim_end_matches('\n');
        (!line.is_empty()).then(|| PathBuf::from(line))
    }
}

/// The Git to spawn instead of `program`, or `program` itself when in doubt.
/// `launcher` is the path that counts as Apple's launcher (`/usr/bin/git`).
pub fn resolve_with(program: &Path, launcher: &Path, probe: &dyn Probe) -> PathBuf {
    resolve_inner(program, launcher, probe).unwrap_or_else(|| program.to_path_buf())
}

fn resolve_inner(program: &Path, launcher: &Path, probe: &dyn Probe) -> Option<PathBuf> {
    if program != launcher || probe.developer_dir_env().is_some() {
        return None;
    }
    let dir = probe.xcode_select_path()?;
    if !dir.is_absolute() || !dir.ends_with("Contents/Developer") {
        return None;
    }
    let candidate = dir.join("usr/bin/git");
    let meta = std::fs::metadata(&candidate).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let launcher_meta = std::fs::metadata(launcher).ok()?;
    if meta.dev() == launcher_meta.dev() && meta.ino() == launcher_meta.ino() {
        return None;
    }
    Some(candidate)
}

/// True when both binaries print the same `--version` line. Run before a
/// resolved path is trusted; a mismatch means keep the launcher.
pub fn same_version(a: &Path, b: &Path) -> bool {
    fn version(p: &Path) -> Option<Vec<u8>> {
        let out = Command::new(p)
            .arg("--version")
            .env_clear()
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }
    matches!((version(a), version(b)), (Some(x), Some(y)) if x == y)
}

/// [`resolve_with`] on the real system, no extra process beyond `xcode-select -p`.
/// For short-lived callers (the shim) that cannot afford more.
pub fn resolve_unverified(program: &Path) -> PathBuf {
    resolve_with(program, Path::new(DEFAULT_GIT_PROGRAM), &SystemProbe)
}

/// [`resolve_unverified`] plus a `--version` equality check against the
/// launcher, computed once per process. The answer for `/usr/bin/git`.
pub fn default_git() -> &'static Path {
    static CACHE: OnceLock<PathBuf> = OnceLock::new();
    CACHE.get_or_init(|| {
        default_git_with(Path::new(DEFAULT_GIT_PROGRAM), &SystemProbe, same_version)
    })
}

fn default_git_with(
    launcher: &Path,
    probe: &dyn Probe,
    same: impl Fn(&Path, &Path) -> bool,
) -> PathBuf {
    let resolved = resolve_with(launcher, launcher, probe);
    if resolved != launcher && !same(launcher, &resolved) {
        return launcher.to_path_buf();
    }
    resolved
}

/// `program` as Tadpole should spawn it: the cached resolution for the
/// default launcher path, `program` unchanged for any other.
pub fn spawn_path(program: &Path) -> &Path {
    spawn_path_choosing(program, || default_git())
}

fn spawn_path_choosing<'a>(program: &'a Path, default: impl FnOnce() -> &'a Path) -> &'a Path {
    if program == Path::new(DEFAULT_GIT_PROGRAM) {
        default()
    } else {
        program
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    struct Fake {
        env: Option<&'static str>,
        select: Option<PathBuf>,
    }

    impl Probe for Fake {
        fn developer_dir_env(&self) -> Option<OsString> {
            self.env.map(OsString::from)
        }
        fn xcode_select_path(&self) -> Option<PathBuf> {
            self.select.clone()
        }
    }

    struct World {
        _tmp: TempDir,
        launcher: PathBuf,
        dev: PathBuf,
    }

    fn exe(path: &Path, mode: u32) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A launcher plus an Xcode-style developer dir holding an executable git.
    fn world() -> World {
        let tmp = TempDir::new().unwrap();
        let launcher = tmp.path().join("usr/bin/git");
        exe(&launcher, 0o755);
        let dev = tmp.path().join("Xcode.app/Contents/Developer");
        exe(&dev.join("usr/bin/git"), 0o755);
        World {
            _tmp: tmp,
            launcher,
            dev,
        }
    }

    fn fake(dir: &Path) -> Fake {
        Fake {
            env: None,
            select: Some(dir.to_path_buf()),
        }
    }

    /// `path` expressed relative to the test process's cwd, climbing to `/` first.
    fn relative_to_cwd(path: &Path) -> PathBuf {
        let cwd = std::env::current_dir().unwrap();
        let mut rel = PathBuf::new();
        for _ in 0..cwd.ancestors().count() - 1 {
            rel.push("..");
        }
        rel.push(path.strip_prefix("/").unwrap());
        rel
    }

    fn script(tmp: &TempDir, name: &str, body: &str) -> PathBuf {
        let p = tmp.path().join(name);
        fs::write(&p, body).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn launcher_present_and_xcode_select_valid_uses_the_real_binary() {
        let w = world();
        let got = resolve_with(&w.launcher, &w.launcher, &fake(&w.dev));
        assert_eq!(got, w.dev.join("usr/bin/git"));
    }

    #[test]
    fn xcode_select_missing_or_failing_keeps_the_launcher() {
        let w = world();
        let probe = Fake {
            env: None,
            select: None,
        };
        assert_eq!(resolve_with(&w.launcher, &w.launcher, &probe), w.launcher);
    }

    #[test]
    fn missing_binary_keeps_the_launcher() {
        let w = world();
        fs::remove_file(w.dev.join("usr/bin/git")).unwrap();
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)),
            w.launcher
        );
    }

    #[test]
    fn non_executable_binary_keeps_the_launcher() {
        let w = world();
        fs::set_permissions(w.dev.join("usr/bin/git"), fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)),
            w.launcher
        );
    }

    #[test]
    fn a_symlink_to_an_executable_is_followed_and_a_dangling_one_is_refused() {
        let w = world();
        let git = w.dev.join("usr/bin/git");
        let real = w.dev.join("usr/bin/git-real");
        fs::rename(&git, &real).unwrap();
        symlink(&real, &git).unwrap();
        assert_eq!(resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)), git);
        fs::remove_file(&real).unwrap();
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)),
            w.launcher
        );
    }

    #[test]
    fn homebrew_or_any_other_program_is_never_touched() {
        let w = world();
        let brew = Path::new("/opt/homebrew/bin/git");
        assert_eq!(resolve_with(brew, &w.launcher, &fake(&w.dev)), brew);
        // A symlink to the launcher is a different path: left alone too.
        let link = w.launcher.with_file_name("git-link");
        symlink(&w.launcher, &link).unwrap();
        assert_eq!(resolve_with(&link, &w.launcher, &fake(&w.dev)), link);
    }

    #[test]
    fn command_line_tools_dir_is_left_alone() {
        let w = world();
        let clt = w.launcher.parent().unwrap().join("CommandLineTools");
        exe(&clt.join("usr/bin/git"), 0o755);
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&clt)),
            w.launcher
        );
    }

    #[test]
    fn developer_dir_env_or_a_relative_dir_means_no_change() {
        let w = world();
        let probe = Fake {
            env: Some("/anywhere"),
            select: Some(w.dev.clone()),
        };
        assert_eq!(resolve_with(&w.launcher, &w.launcher, &probe), w.launcher);
        let rel = Fake {
            env: None,
            select: Some(PathBuf::from("Contents/Developer")),
        };
        assert_eq!(resolve_with(&w.launcher, &w.launcher, &rel), w.launcher);
    }

    #[test]
    fn a_relative_developer_dir_that_exists_is_still_refused() {
        let w = world();
        let rel = relative_to_cwd(&w.dev);
        assert!(!rel.is_absolute());
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&rel)),
            w.launcher
        );
    }

    #[test]
    fn an_absolute_developer_dir_without_contents_is_refused() {
        let w = world();
        let dev = w._tmp.path().join("Developer");
        exe(&dev.join("usr/bin/git"), 0o755);
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&dev)),
            w.launcher
        );
    }

    #[test]
    fn a_directory_named_git_is_refused() {
        let w = world();
        let git = w.dev.join("usr/bin/git");
        fs::remove_file(&git).unwrap();
        fs::create_dir(&git).unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)),
            w.launcher
        );
    }

    #[test]
    fn any_execute_bit_on_the_candidate_is_enough() {
        let w = world();
        let git = w.dev.join("usr/bin/git");
        fs::set_permissions(&git, fs::Permissions::from_mode(0o655)).unwrap();
        assert_eq!(resolve_with(&w.launcher, &w.launcher, &fake(&w.dev)), git);
    }

    #[test]
    fn a_developer_dir_that_resolves_back_to_the_launcher_is_refused() {
        let w = world();
        let dev = w.launcher.parent().unwrap().join("loop/Contents/Developer");
        fs::create_dir_all(dev.join("usr/bin")).unwrap();
        fs::remove_dir(dev.join("usr/bin")).unwrap();
        symlink(w.launcher.parent().unwrap(), dev.join("usr/bin")).unwrap();
        assert_eq!(
            resolve_with(&w.launcher, &w.launcher, &fake(&dev)),
            w.launcher
        );
    }

    #[test]
    fn same_version_compares_the_version_line() {
        let tmp = TempDir::new().unwrap();
        let mk = |name: &str, line: &str| {
            let p = tmp.path().join(name);
            fs::write(&p, format!("#!/bin/sh\necho '{line}'\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let a = mk("a", "git version 2.50.1");
        let b = mk("b", "git version 2.50.1");
        let c = mk("c", "git version 2.51.0");
        assert!(same_version(&a, &b));
        assert!(!same_version(&a, &c));
        assert!(!same_version(&a, &tmp.path().join("missing")));
    }

    #[test]
    fn a_non_zero_exit_is_not_the_same_version() {
        let tmp = TempDir::new().unwrap();
        let ok = script(&tmp, "ok", "#!/bin/sh\necho 'git version 2.50.1'\n");
        let failing = script(
            &tmp,
            "failing",
            "#!/bin/sh\necho 'git version 2.50.1'\nexit 1\n",
        );
        assert!(same_version(&ok, &ok));
        assert!(!same_version(&ok, &failing));
    }

    #[test]
    fn two_silent_successful_scripts_are_not_the_same_version() {
        let tmp = TempDir::new().unwrap();
        let a = script(&tmp, "a", "#!/bin/sh\nexit 0\n");
        let b = script(&tmp, "b", "#!/bin/sh\nexit 0\n");
        assert!(!same_version(&a, &b));
    }

    #[test]
    fn default_git_falls_back_to_the_launcher_when_versions_differ() {
        let w = world();
        let resolved = w.dev.join("usr/bin/git");
        let probe = fake(&w.dev);
        assert_eq!(
            default_git_with(&w.launcher, &probe, |_, _| false),
            w.launcher
        );
        assert_eq!(default_git_with(&w.launcher, &probe, |_, _| true), resolved);
    }

    #[test]
    fn the_default_launcher_path_is_redirected_to_the_resolved_git() {
        let resolved = Path::new("/sentinel/resolved/git");
        assert_eq!(
            spawn_path_choosing(Path::new(DEFAULT_GIT_PROGRAM), || resolved),
            resolved
        );
        let other = Path::new("/opt/x/git");
        assert_eq!(
            spawn_path_choosing(other, || panic!("non-default paths must not resolve")),
            other
        );
    }

    /// On this machine the launcher and the resolved binary print the same
    /// version, and a default `Git` still reports the launcher path.
    #[test]
    fn the_real_resolution_matches_the_launcher_version() {
        let launcher = Path::new(DEFAULT_GIT_PROGRAM);
        let got = default_git();
        assert!(same_version(launcher, got), "{} vs launcher", got.display());
        assert_eq!(spawn_path(Path::new("/opt/x/git")), Path::new("/opt/x/git"));
    }
}
