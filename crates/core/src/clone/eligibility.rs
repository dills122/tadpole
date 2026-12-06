//! Eligibility engine (backlog item 1.4): may this worktree be built by cloning
//! files, or must plain Git do the whole job?
//!
//! [`decide`] is a pure function of the request and a [`RepoFacts`] snapshot.
//! [`gather_facts`] fills the snapshot through the Git inspector (item 1.3).
//! The answer is conservative: every doubt is a [`Decision::Delegate`] with a
//! typed [`DelegateReason`], and delegating means Git runs unchanged. Nothing
//! here mutates a repository.
//!
//! # What makes a worktree ineligible
//!
//! - The invocation asked for something we do not reproduce: `--force`, `-B`,
//!   `--orphan`, `--no-checkout` ([`AddFlags`]).
//! - The repository is sparse or a partial clone, or has submodules.
//! - A file the checkout would write is transformed on the way out: a `filter`,
//!   `ident`, `working-tree-encoding`, or CRLF output (`eol=crlf`, or
//!   `core.autocrlf=true` / `core.eol=crlf`). `text=auto` with LF output is a
//!   no-op on checkout and stays eligible. `core.filemode=false` is refused
//!   too: Git then ignores the executable bit while the clone would keep it.
//! - An enabled `post-checkout` hook. The clone flow registers the worktree with
//!   `--no-checkout`, and Git skips that hook then (checked by a test), so it
//!   could not be preserved. Other hooks either do not run on `worktree add` or
//!   run through Git's own ref and index updates.
//!
//! # The clone set
//!
//! Regular files (`100644`, `100755`) of the commit, with the blob id the clone
//! must match. Symlinks are left to Git, and submodules make the whole request
//! ineligible.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use crate::git::{Attr, AttrSource, EffectiveConfig, Git, GitError, ObjectKind, TreeEntry};
use crate::types::{CommitId, CreateRequest, Target};

/// Options of the original `git worktree add` that the clone flow does not
/// reproduce. Filled by whoever parsed the command line; default is "none".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AddFlags {
    /// `--force` (`-f`).
    pub force: bool,
    /// `-B <branch>`: create or reset a branch.
    pub reset_branch: bool,
    /// `--orphan`.
    pub orphan: bool,
    /// `--no-checkout`.
    pub no_checkout: bool,
}

/// Executable bit of a cloned file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// `100644`.
    Regular,
    /// `100755`.
    Executable,
}

/// One file the clone flow will copy, with the blob it must equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneEntry {
    /// Path relative to the worktree root.
    pub path: PathBuf,
    pub mode: FileMode,
    /// Expected blob id, the full hex string Git prints.
    pub blob: String,
}

/// Config that transforms files on checkout for the whole repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigTransform {
    /// `core.autocrlf=true`.
    AutoCrlf,
    /// `core.eol=crlf`.
    EolCrlf,
    /// `core.filemode=false`.
    FileModeIgnored,
}

/// Everything [`decide`] needs to know about a repository at one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    /// The commit these facts describe. A request for another commit is refused.
    pub commit: CommitId,
    pub add_flags: AddFlags,
    /// Regular files at `commit`, sorted by path.
    pub files: Vec<CloneEntry>,
    /// Gitlink paths at `commit`.
    pub submodules: Vec<PathBuf>,
    /// Files whose checkout is transformed by attributes.
    pub transforming_paths: Vec<PathBuf>,
    pub config_transforms: Vec<ConfigTransform>,
    pub sparse_checkout: bool,
    pub partial_clone: bool,
    /// Names of hooks that would be enabled in the new worktree.
    pub enabled_hooks: Vec<String>,
    /// The hooks directory could not be resolved or read, so hooks are unknown.
    pub hooks_unresolved: bool,
}

impl RepoFacts {
    /// Facts for a plain repository: nothing blocks, no files.
    pub fn new(commit: CommitId) -> Self {
        Self {
            commit,
            add_flags: AddFlags::default(),
            files: Vec::new(),
            submodules: Vec::new(),
            transforming_paths: Vec::new(),
            config_transforms: Vec::new(),
            sparse_checkout: false,
            partial_clone: false,
            enabled_hooks: Vec::new(),
            hooks_unresolved: false,
        }
    }
}

/// Why a request goes to plain Git. Typed, so callers and logs never parse text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DelegateReason {
    /// The facts describe a different commit than the request names.
    StaleFacts,
    ForceFlag,
    ResetBranchFlag,
    OrphanFlag,
    NoCheckoutFlag,
    SparseCheckout,
    PartialClone,
    Submodules {
        count: usize,
    },
    TransformingAttributes {
        paths: usize,
    },
    TransformingConfig(ConfigTransform),
    /// An enabled `post-checkout` hook, which `--no-checkout` registration skips.
    PostCheckoutHook,
    /// Hooks could not be listed, so an enabled `post-checkout` cannot be ruled out.
    HooksUnresolved,
}

impl std::fmt::Display for DelegateReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleFacts => f.write_str("facts describe another commit"),
            Self::ForceFlag => f.write_str("--force requested"),
            Self::ResetBranchFlag => f.write_str("-B requested"),
            Self::OrphanFlag => f.write_str("--orphan requested"),
            Self::NoCheckoutFlag => f.write_str("--no-checkout requested"),
            Self::SparseCheckout => f.write_str("sparse checkout enabled"),
            Self::PartialClone => f.write_str("partial clone"),
            Self::Submodules { count } => write!(f, "{count} submodule(s) in the tree"),
            Self::TransformingAttributes { paths } => {
                write!(f, "{paths} path(s) transformed by attributes on checkout")
            }
            Self::TransformingConfig(c) => write!(f, "config transforms checkout: {c:?}"),
            Self::PostCheckoutHook => f.write_str("post-checkout hook is enabled"),
            Self::HooksUnresolved => f.write_str("hooks directory could not be resolved"),
        }
    }
}

/// Result of [`decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Clone these files; Git fills the rest.
    Eligible { clone_set: Vec<CloneEntry> },
    /// Let plain Git do all of it.
    Delegate { reason: DelegateReason },
}

/// Decides whether `req` can use the clone flow. Pure. The first matching reason
/// wins, in the order of [`DelegateReason`]'s declaration.
pub fn decide(req: &CreateRequest, repo: &RepoFacts) -> Decision {
    let target = match &req.target {
        Target::Detached(c) => c,
        Target::NewBranch { at, .. } => at,
    };
    let delegate = |reason| Decision::Delegate { reason };
    if *target != repo.commit {
        return delegate(DelegateReason::StaleFacts);
    }
    let flags = repo.add_flags;
    if flags.force {
        return delegate(DelegateReason::ForceFlag);
    }
    if flags.reset_branch {
        return delegate(DelegateReason::ResetBranchFlag);
    }
    if flags.orphan {
        return delegate(DelegateReason::OrphanFlag);
    }
    if flags.no_checkout {
        return delegate(DelegateReason::NoCheckoutFlag);
    }
    if repo.sparse_checkout {
        return delegate(DelegateReason::SparseCheckout);
    }
    if repo.partial_clone {
        return delegate(DelegateReason::PartialClone);
    }
    if !repo.submodules.is_empty() {
        return delegate(DelegateReason::Submodules {
            count: repo.submodules.len(),
        });
    }
    if !repo.transforming_paths.is_empty() {
        return delegate(DelegateReason::TransformingAttributes {
            paths: repo.transforming_paths.len(),
        });
    }
    if let Some(c) = repo.config_transforms.first() {
        return delegate(DelegateReason::TransformingConfig(*c));
    }
    if repo.enabled_hooks.iter().any(|h| h == POST_CHECKOUT) {
        return delegate(DelegateReason::PostCheckoutHook);
    }
    if repo.hooks_unresolved {
        return delegate(DelegateReason::HooksUnresolved);
    }
    Decision::Eligible {
        clone_set: repo.files.clone(),
    }
}

/// Reads the facts for `commit` from the repository around `repo_dir` (any
/// worktree of it). Read-only. An error means the facts are unknown, which the
/// caller must treat as "delegate".
pub fn gather_facts(
    git: &Git,
    repo_dir: &Path,
    commit: &CommitId,
    flags: AddFlags,
) -> Result<RepoFacts, GitError> {
    let tree = git.ls_tree(repo_dir, commit.as_str())?;
    let config = git.effective_config(repo_dir)?;
    let paths = git.repo_paths(repo_dir)?;

    let mut files: Vec<CloneEntry> = Vec::new();
    let mut submodules: Vec<PathBuf> = Vec::new();
    let mut symlinks: Vec<PathBuf> = Vec::new();
    for e in &tree {
        match (e.kind, e.mode) {
            (ObjectKind::Blob, 0o100644) => files.push(clone_entry(e, FileMode::Regular)),
            (ObjectKind::Blob, 0o100755) => files.push(clone_entry(e, FileMode::Executable)),
            (ObjectKind::Commit, _) => submodules.push(e.path.clone()),
            // Git writes symlinks itself. Kept only to see symlinked hooks.
            (ObjectKind::Blob, 0o120000) => symlinks.push(e.path.clone()),
            _ => {}
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    submodules.sort();

    // Path arguments are relative to the directory Git runs in: use the root.
    let attr_cwd = paths.toplevel.as_deref().unwrap_or(repo_dir);
    let file_paths: Vec<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
    let answers = git.check_attr(
        attr_cwd,
        &AttrSource::Tree(commit.as_str().to_string()),
        &CHECKOUT_ATTRS,
        &file_paths,
    )?;
    let mut by_path: HashMap<&Path, PathAttrs> = HashMap::new();
    for a in &answers {
        let slot = by_path
            .entry(a.path.as_path())
            .or_insert_with(PathAttrs::new);
        match a.attr.as_str() {
            "text" => slot.text = a.value.clone(),
            "eol" => slot.eol = a.value.clone(),
            "filter" => slot.filter = a.value.clone(),
            "ident" => slot.ident = a.value.clone(),
            "working-tree-encoding" => slot.encoding = a.value.clone(),
            _ => {}
        }
    }
    let transforming_paths = files
        .iter()
        .filter(|f| {
            by_path
                .get(f.path.as_path())
                .is_some_and(PathAttrs::transforms)
        })
        .map(|f| f.path.clone())
        .collect();

    let (enabled_hooks, hooks_unresolved) =
        enabled_hooks(&config, &paths.common_dir, &files, &symlinks);
    Ok(RepoFacts {
        commit: commit.clone(),
        add_flags: flags,
        files,
        submodules,
        transforming_paths,
        config_transforms: config_transforms(&config),
        sparse_checkout: config.get_bool("core.sparseCheckout") == Some(true),
        partial_clone: is_partial_clone(&config, &paths.common_dir),
        enabled_hooks,
        hooks_unresolved,
    })
}

const POST_CHECKOUT: &str = "post-checkout";

/// Attributes that can change the bytes a checkout writes.
const CHECKOUT_ATTRS: [&str; 5] = ["text", "eol", "filter", "ident", "working-tree-encoding"];

fn clone_entry(e: &TreeEntry, mode: FileMode) -> CloneEntry {
    CloneEntry {
        path: e.path.clone(),
        mode,
        blob: e.oid.clone(),
    }
}

/// The checkout-relevant attributes of one path.
struct PathAttrs {
    text: Attr,
    eol: Attr,
    filter: Attr,
    ident: Attr,
    encoding: Attr,
}

impl PathAttrs {
    fn new() -> Self {
        Self {
            text: Attr::Unspecified,
            eol: Attr::Unspecified,
            filter: Attr::Unspecified,
            ident: Attr::Unspecified,
            encoding: Attr::Unspecified,
        }
    }

    /// Would a checkout write different bytes than the blob holds?
    ///
    /// - a `filter` driver (set, or named) runs its smudge command;
    /// - `ident` rewrites `$Id$`;
    /// - `working-tree-encoding` re-encodes;
    /// - an `eol` other than `lf` converts line endings, unless `-text` marks
    ///   the file binary. `eol=lf` and plain `text` / `text=auto` write the blob
    ///   unchanged (they only normalise on the way *in*), which matters because
    ///   `* text=auto` is common and must stay eligible.
    fn transforms(&self) -> bool {
        let filter = matches!(self.filter, Attr::Set | Attr::Value(_));
        let ident = self.ident == Attr::Set;
        let encoding = matches!(self.encoding, Attr::Set | Attr::Value(_));
        let eol = match &self.eol {
            Attr::Value(v) => v != "lf" && self.text != Attr::Unset,
            Attr::Set => self.text != Attr::Unset,
            Attr::Unset | Attr::Unspecified => false,
        };
        filter || ident || encoding || eol
    }
}

fn config_transforms(config: &EffectiveConfig) -> Vec<ConfigTransform> {
    let mut out = Vec::new();
    if config.get_bool("core.autocrlf") == Some(true) {
        out.push(ConfigTransform::AutoCrlf);
    }
    if config
        .get_str("core.eol")
        .is_some_and(|v| v.eq_ignore_ascii_case("crlf"))
    {
        out.push(ConfigTransform::EolCrlf);
    }
    if config.get_bool("core.filemode") == Some(false) {
        out.push(ConfigTransform::FileModeIgnored);
    }
    out
}

/// A partial clone leaves objects on a remote, so a checkout would fetch them.
fn is_partial_clone(config: &EffectiveConfig, common_dir: &Path) -> bool {
    let by_config = config.entries.iter().any(|e| {
        e.key == "extensions.partialclone"
            || (e.key.starts_with("remote.")
                && (e.key.ends_with(".partialclonefilter")
                    || (e.key.ends_with(".promisor")
                        && matches!(
                            e.value.as_deref().map(str::to_ascii_lowercase).as_deref(),
                            None | Some("true" | "yes" | "on" | "1")
                        ))))
    });
    by_config
        || fs::read_dir(common_dir.join("objects/pack")).is_ok_and(|rd| {
            rd.flatten()
                .any(|f| f.path().extension().is_some_and(|x| x == "promisor"))
        })
}

/// Hooks a new worktree of this repository would have enabled, and whether the
/// answer is unknown. A hook is enabled when it is an executable regular file
/// (after symlinks) outside `*.sample`.
///
/// `core.hooksPath` unset: the shared `hooks` directory. Absolute (or `~/`):
/// that directory. Relative: Git resolves it from the new worktree's root, so
/// only executable files and symlinks tracked at the commit exist there. A
/// symlink counts as enabled without resolving it: Git follows the link and
/// runs the target, and a dangling or non-executable target is cheap to
/// over-delegate. Anything else is unknown.
fn enabled_hooks(
    config: &EffectiveConfig,
    common_dir: &Path,
    files: &[CloneEntry],
    symlinks: &[PathBuf],
) -> (Vec<String>, bool) {
    let dir = match config.get_str("core.hooksPath") {
        None => common_dir.join("hooks"),
        Some("") => return (Vec::new(), true),
        Some(p) => {
            let expanded = if p == "~" || p.starts_with("~/") {
                match std::env::var_os("HOME") {
                    Some(home) => {
                        PathBuf::from(home).join(p.trim_start_matches('~').trim_start_matches('/'))
                    }
                    None => return (Vec::new(), true),
                }
            } else if p.starts_with('~') {
                return (Vec::new(), true);
            } else {
                PathBuf::from(p)
            };
            if expanded.is_absolute() {
                expanded
            } else {
                let mut rel = PathBuf::new();
                for c in expanded.components() {
                    match c {
                        Component::CurDir => {}
                        Component::Normal(n) => rel.push(n),
                        // `..` leaves the worktree: not decidable from the tree.
                        _ => return (Vec::new(), true),
                    }
                }
                let in_dir = |p: &Path| p.parent() == Some(rel.as_path());
                let names = files
                    .iter()
                    .filter(|f| f.mode == FileMode::Executable)
                    .map(|f| &f.path)
                    .chain(symlinks.iter())
                    .filter(|p| in_dir(p))
                    .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
                    .filter(|n| !n.ends_with(".sample"))
                    .collect();
                return (names, false);
            }
        }
    };
    let rd = match fs::read_dir(&dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), false),
        Err(_) => return (Vec::new(), true),
    };
    let mut names = Vec::new();
    for entry in rd {
        let Ok(entry) = entry else {
            return (Vec::new(), true);
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".sample") {
            continue;
        }
        match fs::metadata(entry.path()) {
            Ok(m) if m.is_file() && m.permissions().mode() & 0o111 != 0 => names.push(name),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // dangling link
            Err(_) => return (Vec::new(), true),
        }
    }
    names.sort();
    (names, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RepoId;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    // ---- fixtures: tiny repositories built with raw git in disposable dirs ----

    static N: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(label: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "treepool-elig-{label}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(p.join("home")).unwrap();
            Self(p.canonicalize().unwrap())
        }
        fn home(&self) -> PathBuf {
            self.0.join("home")
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct Repo {
        s: Scratch,
        dir: PathBuf,
    }

    fn raw<S: AsRef<OsStr>>(home: &Path, cwd: &Path, args: &[S]) -> String {
        let out = Command::new("/usr/bin/git")
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "T")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args.iter()
                .map(|a| a.as_ref().to_string_lossy())
                .collect::<Vec<_>>(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }

    impl Repo {
        /// Commit with `README`, `src/lib.rs`, an executable `bin/run.sh` and a symlink.
        fn new(label: &str) -> Self {
            let s = Scratch::new(label);
            let dir = s.0.join("repo");
            fs::create_dir(&dir).unwrap();
            raw(&s.home(), &dir, &["init", "-q", "-b", "main"]);
            let r = Self { s, dir };
            r.write("README", "readme\n");
            r.write("src/lib.rs", "fn main() {}\n");
            r.write("sp ace/ü.txt", "u\n");
            r.write("bin/run.sh", "#!/bin/sh\n");
            fs::set_permissions(r.dir.join("bin/run.sh"), fs::Permissions::from_mode(0o755))
                .unwrap();
            symlink("README", r.dir.join("link")).unwrap();
            r.commit("base");
            r
        }
        fn g<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
            raw(&self.s.home(), &self.dir, args)
        }
        fn write(&self, rel: &str, content: &str) {
            let p = self.dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, content).unwrap();
        }
        fn commit(&self, msg: &str) -> CommitId {
            self.g(&["add", "-A"]);
            self.g(&["commit", "-q", "-m", msg]);
            self.head()
        }
        fn head(&self) -> CommitId {
            CommitId::new(self.g(&["rev-parse", "HEAD"]))
        }
        fn git(&self) -> Git {
            Git::new().scrubbed(self.s.home())
        }
        fn facts(&self) -> RepoFacts {
            self.facts_with(AddFlags::default())
        }
        fn facts_with(&self, flags: AddFlags) -> RepoFacts {
            gather_facts(&self.git(), &self.dir, &self.head(), flags).unwrap()
        }
        fn request(&self) -> CreateRequest {
            CreateRequest {
                repo: RepoId::new("r"),
                worktree_path: self.s.0.join("new-wt"),
                target: Target::Detached(self.head()),
            }
        }
        fn decision(&self) -> Decision {
            decide(&self.request(), &self.facts())
        }
    }

    fn delegate(reason: DelegateReason) -> Decision {
        Decision::Delegate { reason }
    }

    fn eligible_paths(d: &Decision) -> Vec<String> {
        match d {
            Decision::Eligible { clone_set } => clone_set
                .iter()
                .map(|e| e.path.to_str().unwrap().to_string())
                .collect(),
            other => panic!("expected Eligible, got {other:?}"),
        }
    }

    // ---- decide: pure ----

    fn plain_facts() -> (CreateRequest, RepoFacts) {
        let c = CommitId::new("a".repeat(40));
        let req = CreateRequest {
            repo: RepoId::new("r"),
            worktree_path: "/tmp/never-created".into(),
            target: Target::NewBranch {
                name: "feat".into(),
                at: c.clone(),
            },
        };
        let mut f = RepoFacts::new(c);
        f.files.push(CloneEntry {
            path: "a".into(),
            mode: FileMode::Regular,
            blob: "b".repeat(40),
        });
        (req, f)
    }

    #[test]
    fn plain_facts_are_eligible_for_detached_and_new_branch() {
        let (req, f) = plain_facts();
        assert_eq!(
            decide(&req, &f),
            Decision::Eligible {
                clone_set: f.files.clone()
            }
        );
        let detached = CreateRequest {
            target: Target::Detached(f.commit.clone()),
            ..req
        };
        assert!(matches!(decide(&detached, &f), Decision::Eligible { .. }));
    }

    #[test]
    fn each_invocation_flag_delegates_with_its_own_reason() {
        let (req, base) = plain_facts();
        let cases: [(AddFlags, DelegateReason); 4] = [
            (
                AddFlags {
                    force: true,
                    ..Default::default()
                },
                DelegateReason::ForceFlag,
            ),
            (
                AddFlags {
                    reset_branch: true,
                    ..Default::default()
                },
                DelegateReason::ResetBranchFlag,
            ),
            (
                AddFlags {
                    orphan: true,
                    ..Default::default()
                },
                DelegateReason::OrphanFlag,
            ),
            (
                AddFlags {
                    no_checkout: true,
                    ..Default::default()
                },
                DelegateReason::NoCheckoutFlag,
            ),
        ];
        for (flags, reason) in cases {
            let f = RepoFacts {
                add_flags: flags,
                ..base.clone()
            };
            assert_eq!(decide(&req, &f), delegate(reason));
        }
    }

    #[test]
    fn each_repository_property_delegates_with_its_own_reason() {
        let (req, base) = plain_facts();
        let with = |f: &dyn Fn(&mut RepoFacts)| {
            let mut x = base.clone();
            f(&mut x);
            decide(&req, &x)
        };
        assert_eq!(
            with(&|f| f.sparse_checkout = true),
            delegate(DelegateReason::SparseCheckout)
        );
        assert_eq!(
            with(&|f| f.partial_clone = true),
            delegate(DelegateReason::PartialClone)
        );
        assert_eq!(
            with(&|f| f.submodules = vec!["a".into(), "b".into()]),
            delegate(DelegateReason::Submodules { count: 2 })
        );
        assert_eq!(
            with(&|f| f.transforming_paths = vec!["x.rot".into()]),
            delegate(DelegateReason::TransformingAttributes { paths: 1 })
        );
        for c in [
            ConfigTransform::AutoCrlf,
            ConfigTransform::EolCrlf,
            ConfigTransform::FileModeIgnored,
        ] {
            assert_eq!(
                with(&|f| f.config_transforms = vec![c]),
                delegate(DelegateReason::TransformingConfig(c))
            );
        }
        assert_eq!(
            with(&|f| f.enabled_hooks = vec!["pre-commit".into(), "post-checkout".into()]),
            delegate(DelegateReason::PostCheckoutHook)
        );
        assert!(matches!(
            with(&|f| f.enabled_hooks = vec!["pre-commit".into(), "commit-msg".into()]),
            Decision::Eligible { .. }
        ));
        assert_eq!(
            with(&|f| f.hooks_unresolved = true),
            delegate(DelegateReason::HooksUnresolved)
        );
    }

    #[test]
    fn facts_for_another_commit_are_stale_and_win_over_everything() {
        let (mut req, mut f) = plain_facts();
        f.sparse_checkout = true;
        f.add_flags.force = true;
        req.target = Target::Detached(CommitId::new("c".repeat(40)));
        assert_eq!(decide(&req, &f), delegate(DelegateReason::StaleFacts));
    }

    #[test]
    fn reasons_are_reported_in_declaration_order() {
        let (req, mut f) = plain_facts();
        f.add_flags = AddFlags {
            force: true,
            orphan: true,
            ..Default::default()
        };
        f.sparse_checkout = true;
        f.enabled_hooks = vec!["post-checkout".into()];
        assert_eq!(decide(&req, &f), delegate(DelegateReason::ForceFlag));
        f.add_flags = AddFlags::default();
        assert_eq!(decide(&req, &f), delegate(DelegateReason::SparseCheckout));
        f.sparse_checkout = false;
        assert_eq!(decide(&req, &f), delegate(DelegateReason::PostCheckoutHook));
    }

    #[test]
    fn reasons_display_without_file_contents() {
        assert_eq!(
            DelegateReason::Submodules { count: 3 }.to_string(),
            "3 submodule(s) in the tree"
        );
        assert_eq!(
            DelegateReason::NoCheckoutFlag.to_string(),
            "--no-checkout requested"
        );
    }

    // ---- gather_facts + decide against real repositories ----

    #[test]
    fn plain_repository_is_eligible_and_clone_set_is_regular_files_with_blob_ids() {
        let r = Repo::new("plain");
        let d = r.decision();
        assert_eq!(
            eligible_paths(&d),
            vec!["README", "bin/run.sh", "sp ace/ü.txt", "src/lib.rs"],
            "symlinks are left to Git; paths are sorted"
        );
        let Decision::Eligible { clone_set } = d else {
            unreachable!()
        };
        let run = clone_set
            .iter()
            .find(|e| e.path == Path::new("bin/run.sh"))
            .unwrap();
        assert_eq!(run.mode, FileMode::Executable);
        assert_eq!(run.blob, r.g(&["rev-parse", "HEAD:bin/run.sh"]));
        let readme = clone_set
            .iter()
            .find(|e| e.path == Path::new("README"))
            .unwrap();
        assert_eq!(readme.mode, FileMode::Regular);
        assert_eq!(readme.blob, r.g(&["rev-parse", "HEAD:README"]));
    }

    #[test]
    fn gather_describes_the_requested_commit_not_the_checkout() {
        let r = Repo::new("gather-commit");
        let old = r.head();
        r.write("later.txt", "later\n");
        r.commit("later");
        r.write("README", "dirty\n"); // unstaged edit must not matter
        let f = gather_facts(&r.git(), &r.dir, &old, AddFlags::default()).unwrap();
        assert_eq!(f.commit, old);
        assert!(f.files.iter().all(|e| e.path != Path::new("later.txt")));
        let req = CreateRequest {
            target: Target::Detached(old),
            ..r.request()
        };
        assert!(matches!(decide(&req, &f), Decision::Eligible { .. }));
        assert_eq!(
            decide(&r.request(), &f),
            delegate(DelegateReason::StaleFacts)
        );
    }

    #[test]
    fn invocation_flags_flow_through_gather() {
        let r = Repo::new("flags");
        for (flags, reason) in [
            (
                AddFlags {
                    force: true,
                    ..Default::default()
                },
                DelegateReason::ForceFlag,
            ),
            (
                AddFlags {
                    reset_branch: true,
                    ..Default::default()
                },
                DelegateReason::ResetBranchFlag,
            ),
            (
                AddFlags {
                    orphan: true,
                    ..Default::default()
                },
                DelegateReason::OrphanFlag,
            ),
            (
                AddFlags {
                    no_checkout: true,
                    ..Default::default()
                },
                DelegateReason::NoCheckoutFlag,
            ),
        ] {
            assert_eq!(decide(&r.request(), &r.facts_with(flags)), delegate(reason));
        }
    }

    /// The `Transforming` fixture of crates/conformance, rebuilt here (core cannot
    /// depend on conformance without a cycle).
    fn make_transforming(r: &Repo) {
        r.g(&["config", "filter.rot13.clean", "tr 'A-Za-z' 'N-ZA-Mn-za-m'"]);
        r.g(&[
            "config",
            "filter.rot13.smudge",
            "tr 'A-Za-z' 'N-ZA-Mn-za-m'",
        ]);
        r.g(&["config", "filter.rot13.required", "true"]);
        r.write(
            ".gitattributes",
            "*.crlf.txt text eol=crlf\n*.sh text eol=lf\n*.rot eol=lf filter=rot13\nident.txt ident\nversion.txt export-subst\n",
        );
        r.write("notes/a.crlf.txt", "a\r\nb\r\n");
        r.write("data/words.rot", "uryyb\n");
        r.write("ident.txt", "$Id$\nx\n");
        r.write("version.txt", "$Format:%H$\n");
        r.commit("transforming attributes");
    }

    #[test]
    fn transforming_fixture_delegates_and_names_only_the_transformed_paths() {
        let r = Repo::new("transforming");
        make_transforming(&r);
        let f = r.facts();
        let mut got: Vec<&str> = f
            .transforming_paths
            .iter()
            .map(|p| p.to_str().unwrap())
            .collect();
        got.sort_unstable();
        // eol=lf and export-subst do not change what checkout writes.
        assert_eq!(got, vec!["data/words.rot", "ident.txt", "notes/a.crlf.txt"]);
        assert_eq!(
            decide(&r.request(), &f),
            delegate(DelegateReason::TransformingAttributes { paths: 3 })
        );
    }

    #[test]
    fn each_transforming_attribute_is_recognised_on_its_own() {
        for (rules, hit) in [
            ("*.txt filter=lfs\n", true),
            ("*.txt filter\n", true),
            ("*.txt -filter\n", false),
            ("*.txt ident\n", true),
            ("*.txt eol=crlf\n", true),
            ("*.txt text eol=crlf\n", true),
            ("*.txt -text eol=crlf\n", false),
            ("*.txt text=auto eol=crlf\n", true),
            ("*.txt text=auto\n", false),
            ("*.txt text\n", false),
            ("*.txt text eol=lf\n", false),
            ("*.txt -text\n", false),
            ("*.txt working-tree-encoding=ISO-8859-1\n", true),
            ("*.txt export-subst export-ignore\n", false),
        ] {
            let r = Repo::new("attr-each");
            r.write(".gitattributes", rules);
            r.write("a.txt", "x\n");
            r.commit("attrs");
            let eligible = matches!(r.decision(), Decision::Eligible { .. });
            assert_eq!(!eligible, hit, "rules {rules:?}");
        }
    }

    #[test]
    fn text_auto_everywhere_stays_eligible() {
        let r = Repo::new("text-auto");
        r.write(".gitattributes", "* text=auto\n*.png binary\n");
        r.commit("gitattributes");
        assert!(matches!(r.decision(), Decision::Eligible { .. }));
    }

    #[test]
    fn attributes_from_the_commit_not_the_working_tree_decide() {
        let r = Repo::new("attr-tree");
        r.write(".gitattributes", "*.txt filter=lfs\n");
        r.write("a.txt", "x\n");
        let with = r.commit("with filter");
        r.write(".gitattributes", "*.md text\n");
        r.commit("without");
        let old = gather_facts(&r.git(), &r.dir, &with, AddFlags::default()).unwrap();
        assert_eq!(
            old.transforming_paths,
            vec![PathBuf::from("a.txt"), PathBuf::from("sp ace/ü.txt")]
        );
        assert!(r.facts().transforming_paths.is_empty());
    }

    #[test]
    fn info_attributes_are_honoured() {
        let r = Repo::new("info-attr");
        fs::create_dir_all(r.dir.join(".git/info")).unwrap();
        fs::write(r.dir.join(".git/info/attributes"), "README filter=zzz\n").unwrap();
        assert_eq!(
            r.decision(),
            delegate(DelegateReason::TransformingAttributes { paths: 1 })
        );
    }

    #[test]
    fn checkout_transforming_config_delegates() {
        for (key, value, reason) in [
            ("core.autocrlf", "true", ConfigTransform::AutoCrlf),
            ("core.eol", "crlf", ConfigTransform::EolCrlf),
            ("core.filemode", "false", ConfigTransform::FileModeIgnored),
        ] {
            let r = Repo::new("cfg-transform");
            r.g(&["config", key, value]);
            assert_eq!(
                r.decision(),
                delegate(DelegateReason::TransformingConfig(reason)),
                "{key}"
            );
        }
        // These do not change checkout output.
        for (key, value) in [
            ("core.autocrlf", "input"),
            ("core.autocrlf", "false"),
            ("core.eol", "lf"),
        ] {
            let r = Repo::new("cfg-harmless");
            r.g(&["config", key, value]);
            assert!(
                matches!(r.decision(), Decision::Eligible { .. }),
                "{key}={value}"
            );
        }
    }

    #[test]
    fn submodule_fixture_delegates() {
        let r = Repo::new("submodule");
        let sub_origin = r.s.0.join("sub-origin");
        fs::create_dir(&sub_origin).unwrap();
        raw(&r.s.home(), &sub_origin, &["init", "-q", "-b", "main"]);
        fs::write(sub_origin.join("lib.txt"), "lib\n").unwrap();
        raw(&r.s.home(), &sub_origin, &["add", "-A"]);
        raw(&r.s.home(), &sub_origin, &["commit", "-q", "-m", "dep"]);
        r.g(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            "../sub-origin",
            "vendor/lib",
        ]);
        r.commit("add submodule");
        let f = r.facts();
        assert_eq!(f.submodules, vec![PathBuf::from("vendor/lib")]);
        assert!(f.files.iter().all(|e| !e.path.starts_with("vendor/lib")));
        assert_eq!(
            r.decision(),
            delegate(DelegateReason::Submodules { count: 1 })
        );
    }

    #[test]
    fn sparse_repository_delegates() {
        let r = Repo::new("sparse");
        r.g(&["sparse-checkout", "init", "--cone"]);
        r.g(&["sparse-checkout", "set", "src"]);
        assert_eq!(r.decision(), delegate(DelegateReason::SparseCheckout));
    }

    #[test]
    fn partial_clone_delegates_by_config_and_by_a_real_filtered_clone() {
        let r = Repo::new("partial-cfg");
        r.g(&["config", "extensions.partialclone", "origin"]);
        r.g(&["config", "remote.origin.promisor", "true"]);
        assert_eq!(r.decision(), delegate(DelegateReason::PartialClone));

        let origin = Repo::new("partial-origin");
        origin.g(&["config", "uploadpack.allowFilter", "true"]);
        let clone = origin.s.0.join("filtered");
        let url = format!("file://{}", origin.dir.display());
        raw(
            &origin.s.home(),
            &origin.s.0,
            &[
                "clone",
                "-q",
                "--no-local",
                "--filter=blob:none",
                "--no-checkout",
                url.as_str(),
                clone.to_str().unwrap(),
            ],
        );
        let f = gather_facts(&origin.git(), &clone, &origin.head(), AddFlags::default()).unwrap();
        assert!(f.partial_clone);
    }

    #[test]
    fn promisor_pack_marker_alone_counts_as_partial() {
        let r = Repo::new("partial-pack");
        let pack_dir = r.dir.join(".git/objects/pack");
        fs::create_dir_all(&pack_dir).unwrap();
        fs::write(pack_dir.join("pack-deadbeef.promisor"), "").unwrap();
        assert_eq!(r.decision(), delegate(DelegateReason::PartialClone));
    }

    // ---- hooks ----

    fn hook(path: &Path, exec: bool) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }),
        )
        .unwrap();
    }

    #[test]
    fn premise_post_checkout_runs_on_add_but_not_with_no_checkout() {
        let r = Repo::new("hook-premise");
        let mark = r.s.0.join("ran");
        let h = r.dir.join(".git/hooks/post-checkout");
        fs::write(&h, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
        fs::set_permissions(&h, fs::Permissions::from_mode(0o755)).unwrap();
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            "--no-checkout",
            r.s.0.join("w1").to_str().unwrap(),
        ]);
        assert!(!mark.exists(), "--no-checkout skips post-checkout");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            r.s.0.join("w2").to_str().unwrap(),
        ]);
        assert!(mark.exists(), "a plain add runs post-checkout");
    }

    #[test]
    fn enabled_post_checkout_hook_delegates_other_hooks_do_not() {
        let r = Repo::new("hook-default");
        let hooks = r.dir.join(".git/hooks");
        hook(&hooks.join("pre-commit"), true);
        hook(&hooks.join("post-checkout.sample"), true);
        hook(&hooks.join("post-checkout"), false); // not executable: Git skips it
        assert!(matches!(r.decision(), Decision::Eligible { .. }));
        assert_eq!(r.facts().enabled_hooks, vec!["pre-commit".to_string()]);
        hook(&hooks.join("post-checkout"), true);
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));
    }

    #[test]
    fn hooks_path_absolute_is_followed_and_replaces_the_default_dir() {
        let r = Repo::new("hook-abs");
        hook(&r.dir.join(".git/hooks/post-checkout"), true);
        let other = r.s.0.join("shared hooks");
        fs::create_dir_all(&other).unwrap();
        r.g(&["config", "core.hooksPath", other.to_str().unwrap()]);
        assert!(
            matches!(r.decision(), Decision::Eligible { .. }),
            "default dir no longer used"
        );
        hook(&other.join("post-checkout"), true);
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));
    }

    #[test]
    fn relative_hooks_path_counts_only_hooks_tracked_in_the_commit() {
        // Husky style: the directory is generated and untracked, so a new
        // worktree has no hook there.
        let r = Repo::new("hook-rel-untracked");
        hook(&r.dir.join(".husky/_/post-checkout"), true);
        r.write(".gitignore", ".husky/_/\n");
        r.commit("ignore");
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        assert!(matches!(r.decision(), Decision::Eligible { .. }));

        // Tracked and executable: the checkout would create it and run it.
        let t = Repo::new("hook-rel-tracked");
        hook(&t.dir.join("githooks/post-checkout"), true);
        t.commit("hooks");
        t.g(&["config", "core.hooksPath", "./githooks"]);
        assert_eq!(t.decision(), delegate(DelegateReason::PostCheckoutHook));

        // Tracked but not executable: Git would skip it.
        let n = Repo::new("hook-rel-noexec");
        hook(&n.dir.join("githooks/post-checkout"), false);
        n.commit("hooks");
        n.g(&["config", "core.hooksPath", "githooks"]);
        assert!(matches!(n.decision(), Decision::Eligible { .. }));
    }

    #[test]
    fn tracked_symlink_hook_under_a_relative_hooks_path_delegates() {
        let r = Repo::new("hook-symlink");
        hook(&r.dir.join("scripts/post-checkout.sh"), true);
        fs::create_dir_all(r.dir.join(".githooks")).unwrap();
        symlink(
            "../scripts/post-checkout.sh",
            r.dir.join(".githooks/post-checkout"),
        )
        .unwrap();
        r.commit("symlinked hook");
        r.g(&["config", "core.hooksPath", ".githooks"]);
        // Plain `git worktree add` follows the link and runs it, so we must not skip it.
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));

        // Over-delegating on a dangling link is deliberate; a `.sample` link is not a hook.
        let d = Repo::new("hook-symlink-dangling");
        fs::create_dir_all(d.dir.join(".githooks")).unwrap();
        symlink("nowhere", d.dir.join(".githooks/post-checkout")).unwrap();
        d.commit("dangling");
        d.g(&["config", "core.hooksPath", ".githooks"]);
        assert_eq!(d.decision(), delegate(DelegateReason::PostCheckoutHook));
        let s = Repo::new("hook-symlink-sample");
        fs::create_dir_all(s.dir.join(".githooks")).unwrap();
        symlink("nowhere", s.dir.join(".githooks/post-checkout.sample")).unwrap();
        s.commit("sample");
        s.g(&["config", "core.hooksPath", ".githooks"]);
        assert!(matches!(s.decision(), Decision::Eligible { .. }));
    }

    #[test]
    fn hooks_that_cannot_be_resolved_delegate() {
        let r = Repo::new("hook-unresolved");
        r.g(&["config", "core.hooksPath", "../outside"]);
        assert_eq!(r.decision(), delegate(DelegateReason::HooksUnresolved));
        // `~user` is rejected by Git itself, so the facts cannot be gathered at all;
        // callers delegate on any gather error.
        let u = Repo::new("hook-tilde-user");
        u.g(&["config", "core.hooksPath", "~someone-else/hooks"]);
        assert!(gather_facts(&u.git(), &u.dir, &u.head(), AddFlags::default()).is_err());
        // An unreadable hooks directory is unknown, not "no hooks".
        let r = Repo::new("hook-unreadable");
        let dir = r.dir.join(".git/hooks");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        let d = r.decision();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(d, delegate(DelegateReason::HooksUnresolved));
        // A missing hooks directory is simply no hooks.
        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(r.decision(), Decision::Eligible { .. }));
    }

    #[test]
    fn linked_worktree_as_the_source_uses_the_shared_hooks_dir() {
        let r = Repo::new("hook-linked");
        hook(&r.dir.join(".git/hooks/post-checkout"), true);
        let w = r.s.0.join("linked");
        r.g(&["worktree", "add", "-q", "--detach", w.to_str().unwrap()]);
        let f = gather_facts(&r.git(), &w, &r.head(), AddFlags::default()).unwrap();
        assert_eq!(
            decide(&r.request(), &f),
            delegate(DelegateReason::PostCheckoutHook)
        );
    }

    #[test]
    fn unreadable_repository_is_an_error_not_an_eligible_answer() {
        let s = Scratch::new("none");
        let err = gather_facts(
            &Git::new().scrubbed(s.home()),
            &s.0,
            &CommitId::new("a".repeat(40)),
            AddFlags::default(),
        );
        assert!(err.is_err());
        let r = Repo::new("bad-commit");
        assert!(gather_facts(
            &r.git(),
            &r.dir,
            &CommitId::new("f".repeat(40)),
            AddFlags::default()
        )
        .is_err());
    }
}
