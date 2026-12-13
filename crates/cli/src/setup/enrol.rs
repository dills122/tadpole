//! Steps 7 and 8, `enrol` and `selftest`: put the repositories the user names under Tadpole,
//! after a read-only preview of each, and optionally prove the whole path on a throwaway
//! repository. No repository is found by scanning the home folder: the user names each one with
//! `--repo`, or answers a question about the one they are standing in.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Check, Consent, Ctx, Problem, Step};

/// What a read-only look at a repository found. Nothing here writes to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    /// The top folder of the working copy.
    pub root: PathBuf,
    /// The repository's shared Git folder (`.git`), which is what the service knows it by.
    pub common_dir: PathBuf,
    /// Whether its disk is APFS, or why that could not be told.
    pub apfs: Result<bool, String>,
    pub free_bytes: Option<u64>,
    /// Linked worktrees already there (not counting the main one). They stay as they are.
    pub worktrees: usize,
    pub submodules: bool,
    /// LFS or another filter in `.gitattributes`: Tadpole hands such repositories to plain Git.
    pub filters: bool,
    /// Hooks present (names), which still run.
    pub hooks: Vec<String>,
}

/// The service, Git and the repositories, as the enrol steps see them. The real one is
/// [`RealEnroller`]; tests use a fake so no service or repository of the user's is touched.
pub trait Enroller {
    /// Look at the repository containing `path` with `git`. `Err` when it is not a repository.
    fn inspect(&self, git: &Path, path: &Path) -> Result<RepoFacts, String>;
    /// Does the service know this repository? `None` when the service cannot be asked.
    fn is_enrolled(&self, common_dir: &Path) -> Option<bool>;
    fn enroll(&self, root: &Path) -> Result<(), String>;
    /// Take the repository out of Tadpole (deletes nothing); with `purge` also its state folder.
    #[allow(dead_code)] // `tadpole uninstall` (#339)
    fn release(&self, root: &Path, purge: bool) -> Result<(), String>;
    /// The throwaway end-to-end check. Leaves nothing behind, whatever happens.
    fn selftest(&self, git: &Path, shim: &Path) -> Result<String, String>;
    /// `tadpole doctor`, as text and its exit code.
    fn doctor(&self) -> (String, u8);
}

fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

fn human_bytes(n: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    format!("{:.0} GB", n as f64 / GB)
}

/// The preview of one repository, in plain words.
pub fn preview(f: &RepoFacts) -> String {
    let disk = match (&f.apfs, f.free_bytes) {
        (Ok(true), Some(b)) => format!("APFS, {} free", human_bytes(b)),
        (Ok(true), None) => "APFS (free space unknown)".to_string(),
        (Ok(false), _) => "not APFS: Tadpole cannot use this disk".to_string(),
        (Err(e), _) => format!("unknown ({e})"),
    };
    let worktrees = if f.worktrees == 0 {
        "none yet".to_string()
    } else {
        format!(
            "{} already there; they stay as they are and are not managed by Tadpole",
            f.worktrees
        )
    };
    format!(
        "{root}\n    disk:        {disk}\n    worktrees:   {worktrees}\n    submodules:  {sub}\n    filters:     {fil}\n    hooks:       {hooks}",
        root = f.root.display(),
        sub = if f.submodules {
            "yes: worktrees of this repository go to plain Git"
        } else {
            "none"
        },
        fil = if f.filters {
            "LFS or another filter: worktrees of this repository go to plain Git"
        } else {
            "none"
        },
        hooks = if f.hooks.is_empty() {
            "none".to_string()
        } else {
            format!("{} (they still run)", f.hooks.join(", "))
        },
    )
}

/// What the look at one repository found, as fields (`steps[].data.repos[]` in `--json`), so
/// a program need not read them out of [`preview`]. `apfs` and `free_bytes` are `null` when
/// they could not be told; `enrolled` is `null` when the service could not be asked.
pub(super) fn facts_json(f: &RepoFacts, enrolled: Option<bool>) -> serde_json::Value {
    serde_json::json!({
        "root": f.root.display().to_string(),
        "apfs": f.apfs.as_ref().ok(),
        "free_bytes": f.free_bytes,
        "worktrees": f.worktrees,
        "submodules": f.submodules,
        "filters": f.filters,
        "hooks": f.hooks,
        "enrolled": enrolled,
    })
}

// ---- step: enrol ------------------------------------------------------------------------------

pub struct Enrol;

struct Candidate {
    facts: RepoFacts,
    enrolled: Option<bool>,
}

impl Enrol {
    /// The repositories to look at: each `--repo`, else the one the user is standing in (asked
    /// about, never assumed). `Err` is a refusal, before anything is enrolled.
    fn candidates(ctx: &Ctx<'_>) -> Result<Vec<Candidate>, Problem> {
        let named = !ctx.flags.repos.is_empty();
        let paths: Vec<PathBuf> = if named {
            ctx.flags
                .repos
                .iter()
                .map(|r| {
                    let p = PathBuf::from(r);
                    if p.is_absolute() {
                        p
                    } else {
                        ctx.cwd.clone().unwrap_or_default().join(p)
                    }
                })
                .collect()
        } else {
            ctx.cwd.clone().into_iter().collect()
        };
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let git = super::preflight::find_real_git(ctx)?;
        let mut out: Vec<Candidate> = Vec::new();
        for path in paths {
            let facts = match ctx.enroller.inspect(&git, &path) {
                Ok(f) => f,
                // Standing in a folder that is not a repository is not a mistake.
                Err(_) if !named => continue,
                Err(why) => {
                    return Err(problem(
                        format!("{} is not a Git repository ({why}).", path.display()),
                        "Give the folder of a Git repository, or leave `--repo` out.",
                    ))
                }
            };
            // A disk Tadpole cannot use is a refusal for a repository the user named. The folder
            // setup was merely started in is only an offer: if it is no good, there is no offer.
            match &facts.apfs {
                Ok(true) => {}
                _ if !named => continue,
                Ok(false) => {
                    return Err(problem(
                        format!(
                            "{} is not on an APFS disk, so Tadpole cannot share disk space there.",
                            facts.root.display()
                        ),
                        "Use a repository on the Mac's own APFS disk. Nothing was enrolled.",
                    ))
                }
                Err(why) => {
                    return Err(problem(
                        format!(
                            "Cannot tell what kind of disk {} is on ({why}).",
                            facts.root.display()
                        ),
                        "Run `diskutil info /` to check the disk, then try again. Nothing was enrolled.",
                    ))
                }
            }
            if out.iter().any(|c| c.facts.common_dir == facts.common_dir) {
                continue;
            }
            let enrolled = ctx.enroller.is_enrolled(&facts.common_dir);
            out.push(Candidate { facts, enrolled });
        }
        Ok(out)
    }
}

impl Step for Enrol {
    fn id(&self) -> &'static str {
        "enrol"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        let cands = match Enrol::candidates(ctx) {
            Ok(c) => c,
            Err(p) => return Check::Refuse(p),
        };
        if cands.is_empty() {
            return Check::Skip(
                "no repository chosen. Name one with `--repo <path>` (or run `tadpole enroll` inside it later); setup never searches your folders"
                    .into(),
            );
        }
        let todo: Vec<&Candidate> = cands.iter().filter(|c| c.enrolled != Some(true)).collect();
        if todo.is_empty() {
            let names: Vec<String> = cands
                .iter()
                .map(|c| c.facts.root.display().to_string())
                .collect();
            return Check::Done(format!("already enrolled: {}", names.join(", ")));
        }
        let text: Vec<String> = todo.iter().map(|c| preview(&c.facts)).collect();
        Check::Todo(format!(
            "enrol, after this look (nothing was changed to make it):\n  {}",
            text.join("\n  ")
        ))
    }
    fn data(&self, ctx: &Ctx<'_>) -> Option<serde_json::Value> {
        let cands = Enrol::candidates(ctx).ok().filter(|c| !c.is_empty())?;
        let repos: Vec<_> = cands
            .iter()
            .map(|c| facts_json(&c.facts, c.enrolled))
            .collect();
        Some(serde_json::json!({ "repos": repos }))
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        let named = !ctx.flags.repos.is_empty();
        let previews = Enrol::candidates(ctx)
            .map(|c| {
                c.iter()
                    .filter(|c| c.enrolled != Some(true))
                    .map(|c| preview(&c.facts))
                    .collect::<Vec<_>>()
                    .join("\n  ")
            })
            .unwrap_or_default();
        Consent::Own {
            // `--repo` is the answer for the paths it names. The folder you stand in is asked.
            granted: named,
            question: format!(
                "Put this repository under Tadpole? Worktrees created from now on share disk space with each other (each takes a little longer to create than with plain Git); existing ones are not touched, and `tadpole release` takes it out again.\n  {previews}\nEnrol it? [y/N] "
            ),
            skipped_note: "not enrolled. Name the repository with `tadpole setup --repo <path>` (or run `tadpole enroll` inside it)".into(),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let cands = Enrol::candidates(ctx)?;
        let mut done = Vec::new();
        for c in cands.iter().filter(|c| c.enrolled != Some(true)) {
            ctx.enroller.enroll(&c.facts.root).map_err(|e| {
                problem(
                    e,
                    "If the service is not running, start it with `tadpole service start` and run setup again.",
                )
            })?;
            let key = c.facts.root.display().to_string();
            if !ctx.manifest.repos.contains(&key) {
                ctx.manifest.repos.push(key.clone());
            }
            done.push(key);
        }
        Ok(format!("enrolled {}", done.join(", ")))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        for c in Enrol::candidates(ctx)? {
            if ctx.enroller.is_enrolled(&c.facts.common_dir) != Some(true) {
                return Err(problem(
                    format!(
                        "The service does not list {} after enrolling it.",
                        c.facts.root.display()
                    ),
                    "Run `tadpole inventory` and `tadpole doctor`.",
                ));
            }
        }
        Ok(())
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let repos = std::mem::take(&mut ctx.manifest.repos);
        for r in &repos {
            ctx.enroller
                .release(Path::new(r), false)
                .map_err(|e| problem(e, format!("Run `tadpole release {r}`.")))?;
        }
        Ok(format!(
            "released {} repositories (nothing deleted)",
            repos.len()
        ))
    }
}

// ---- step: selftest ---------------------------------------------------------------------------

pub struct SelfTest;

impl Step for SelfTest {
    fn id(&self) -> &'static str {
        "selftest"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if ctx.flags.no_service {
            return Check::Skip("left out by --no-service (it needs the service)".into());
        }
        Check::Todo(
            "make a throwaway repository in the temporary folder, create one worktree through the shim, check it was made by cloning, then delete everything again"
                .into(),
        )
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        Consent::Own {
            granted: ctx.flags.self_test,
            question: "Run a quick self-test? It makes a throwaway repository in the temporary folder and deletes it again; none of your repositories are touched. [y/N] ".into(),
            skipped_note: "not run. To try the whole path on a throwaway repository, run `tadpole setup --self-test`".into(),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let git = super::preflight::find_real_git(ctx)?;
        let shim = ctx
            .install_dir()
            .map(|d| d.join("shimbin/git"))
            .ok_or_else(|| problem("HOME is not set.", "Run setup from a normal terminal."))?;
        ctx.enroller.selftest(&git, &shim).map_err(|e| {
            problem(
                format!("The self-test did not pass: {e}"),
                "Run `tadpole doctor` and look at the lines it marks.",
            )
        })
    }
    fn verify(&self, _ctx: &Ctx<'_>) -> Result<(), Problem> {
        Ok(())
    }
    fn undo(&self, _ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        Ok("nothing to undo: the self-test cleans up after itself".into())
    }
}

// ---- the throwaway run ------------------------------------------------------------------------

/// What the self-test needs from the service, so its cleanup can be tested with real Git and a
/// fake service.
pub trait SelfTestService {
    fn enroll(&self, repo: &Path) -> Result<(), String>;
    /// `release --purge`, without a question.
    fn release_purge(&self, repo: &Path) -> Result<(), String>;
    fn is_enrolled(&self, repo: &Path) -> Option<bool>;
}

/// Removes the throwaway folder when it goes out of scope, however the run ends.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_git(git: &Path, dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new(git)
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Tadpole self-test",
            "-c",
            "user.email=selftest@invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|e| format!("cannot run Git: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Enrol a throwaway repository, make one worktree through `shim`, expect the explain line,
/// release it with its state folder, delete it. `tmp` is where the throwaway folder goes.
/// Whatever happens, the folder is deleted and the repository is released again.
pub fn selftest_with(
    tmp: &Path,
    git: &Path,
    shim: &Path,
    service: &dyn SelfTestService,
) -> Result<String, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = tmp.join(format!("tadpole-selftest-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&root).map_err(|e| format!("cannot make a temporary folder: {e}"))?;
    let _cleanup = Cleanup(root.clone());
    // Resolve symlinks (the temporary folder is one on macOS) so the service sees the same path.
    let root = root.canonicalize().unwrap_or(root);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).map_err(|e| format!("cannot make the throwaway repository: {e}"))?;
    run_git(git, &repo, &["init", "-q"])?;
    run_git(
        git,
        &repo,
        &["commit", "-q", "--allow-empty", "-m", "self-test"],
    )?;

    service
        .enroll(&repo)
        .map_err(|e| format!("could not enrol the throwaway repository: {e}"))?;
    // From here on the repository must be released again, success or not.
    let outcome = (|| -> Result<String, String> {
        let out = Command::new(shim)
            .current_dir(&repo)
            .args(["worktree", "add", "-q", "../wt"])
            .env("TADPOLE_GIT_SHIM_EXPLAIN", "1")
            .output()
            .map_err(|e| format!("cannot run the shim at {}: {e}", shim.display()))?;
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        if !out.status.success() {
            return Err(format!(
                "the shim's `git worktree add` failed: {}",
                stderr.trim()
            ));
        }
        if !stderr.contains("created through the clone backend") {
            return Err(format!(
                "the worktree was not made by cloning. The shim said: {}",
                if stderr.trim().is_empty() {
                    "nothing"
                } else {
                    stderr.trim()
                }
            ));
        }
        Ok("made a worktree through the shim by cloning".to_string())
    })();
    let released = service.release_purge(&repo);
    let left_behind = service.is_enrolled(&repo) == Some(true);
    match (outcome, released) {
        (Ok(done), Ok(())) if !left_behind => Ok(format!(
            "{done}; the throwaway repository was released and deleted"
        )),
        (Ok(_), Ok(())) => {
            Err("the throwaway repository is still listed after releasing it".into())
        }
        (Ok(_), Err(e)) => Err(format!(
            "the throwaway repository could not be released: {e}"
        )),
        (Err(e), Ok(())) => Err(e),
        (Err(e), Err(r)) => Err(format!(
            "{e} (and releasing the throwaway repository failed too: {r})"
        )),
    }
}

/// What now: six short lines.
pub fn what_now(path_line_added: bool) -> Vec<String> {
    vec![
        if path_line_added {
            "Open a new terminal window: the PATH line only reaches new ones.".to_string()
        } else {
            "Put ~/.tadpole/shimbin and ~/.tadpole/bin first on your PATH (`tadpole setup --add-path-line` does it with one line).".to_string()
        },
        "In an enrolled repository, run `git worktree add ../try`: it is made by cloning, so it shares disk space."
            .to_string(),
        "`tadpole inventory` lists your repositories and worktrees.".to_string(),
        "`tadpole pause` is the off switch: new worktrees use plain Git until `tadpole resume`."
            .to_string(),
        "`tadpole doctor` checks everything when in doubt.".to_string(),
        "`tadpole uninstall` takes Tadpole out again. Guide: https://github.com/dills122/tadpole"
            .to_string(),
    ]
}

// ---- the real thing ---------------------------------------------------------------------------

/// The real service, Git and disk. Only `main.rs` builds it; tests never do.
pub struct RealEnroller<'a> {
    pub client: &'a crate::client::Client,
}

fn git_out(git: &Path, dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new(git)
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|e| format!("cannot run Git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn git_path(git: &Path, dir: &Path, flag: &str) -> Result<PathBuf, String> {
    let mut bytes = git_out(git, dir, &["rev-parse", "--path-format=absolute", flag])?;
    // rev-parse writes the path verbatim followed by one LF. Trimming any
    // more (or replacing undecodable bytes) could select another repository.
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    String::from_utf8(bytes)
        .map(PathBuf::from)
        .map_err(|_| "Git returned a path that is not valid UTF-8".to_string())
}

/// Free bytes on the volume holding `path`, from `df -k` (the "Available" column).
fn free_bytes(path: &Path) -> Option<u64> {
    let out = Command::new("df").arg("-k").arg(path).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text.lines().nth(1)?;
    let avail: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(avail * 1024)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn listed(client: &crate::client::Client, common_dir: &Path) -> Option<bool> {
    let result = client.call("repos.list", serde_json::json!({})).ok()?;
    let repos = result.get("repos")?.as_array()?;
    Some(repos.iter().any(|r| {
        r.get("common_dir")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|c| same_dir(Path::new(c), common_dir))
    }))
}

struct ClientService<'a>(&'a crate::client::Client);

impl SelfTestService for ClientService<'_> {
    fn enroll(&self, repo: &Path) -> Result<(), String> {
        crate::commands::enroll(self.0, Some(&repo.display().to_string()))
            .map(|_| ())
            .map_err(|e| e.human())
    }
    fn release_purge(&self, repo: &Path) -> Result<(), String> {
        crate::commands::release(
            self.0,
            Some(&repo.display().to_string()),
            true,
            true,
            |_| Ok(false),
        )
        .map(|_| ())
        .map_err(|e| e.human())
    }
    fn is_enrolled(&self, repo: &Path) -> Option<bool> {
        listed(self.0, &repo.join(".git"))
    }
}

impl Enroller for RealEnroller<'_> {
    fn inspect(&self, git: &Path, path: &Path) -> Result<RepoFacts, String> {
        use tadpole_core::deps::clone::{FsOps, SysOps};
        // A missing selection must fail at -C, even inside another repository.
        let root = git_path(git, path, "--show-toplevel")?;
        let common = git_path(git, &root, "--git-common-dir")?;
        let worktrees = git_out(git, &root, &["worktree", "list", "--porcelain"])
            .map(|out| {
                out.split(|&b| b == b'\n')
                    .filter(|line| line.starts_with(b"worktree "))
                    .count()
                    .saturating_sub(1)
            })
            .unwrap_or(0);
        let hooks = fs::read_dir(common.join("hooks"))
            .map(|rd| {
                let mut names: Vec<String> = rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| !n.ends_with(".sample"))
                    .collect();
                names.sort();
                names
            })
            .unwrap_or_default();
        Ok(RepoFacts {
            apfs: SysOps
                .volume(&root)
                .map(|v| v.apfs)
                .map_err(|e| e.to_string()),
            free_bytes: free_bytes(&root),
            worktrees,
            submodules: root.join(".gitmodules").is_file(),
            filters: fs::read_to_string(root.join(".gitattributes"))
                .map(|t| t.contains("filter="))
                .unwrap_or(false),
            hooks,
            root,
            common_dir: common,
        })
    }
    fn is_enrolled(&self, common_dir: &Path) -> Option<bool> {
        listed(self.client, common_dir)
    }
    fn enroll(&self, root: &Path) -> Result<(), String> {
        crate::commands::enroll(self.client, Some(&root.display().to_string()))
            .map(|_| ())
            .map_err(|e| e.human())
    }
    fn release(&self, root: &Path, purge: bool) -> Result<(), String> {
        crate::commands::release(
            self.client,
            Some(&root.display().to_string()),
            purge,
            true,
            |_| Ok(false),
        )
        .map(|_| ())
        .map_err(|e| e.human())
    }
    fn selftest(&self, git: &Path, shim: &Path) -> Result<String, String> {
        selftest_with(
            &std::env::temp_dir(),
            git,
            shim,
            &ClientService(self.client),
        )
    }
    fn doctor(&self) -> (String, u8) {
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from);
        let probe = crate::restart::Probe {
            home,
            app_running: &crate::restart::app_running,
        };
        let path = std::env::var_os("PATH");
        match crate::commands::doctor(self.client, path.as_deref(), None, &probe) {
            Ok(out) => (out.text, out.code),
            Err(e) => (e.human(), e.exit_code()),
        }
    }
}
