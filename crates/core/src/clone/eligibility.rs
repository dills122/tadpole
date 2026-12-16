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
//! - An enabled `post-checkout` hook, unless the caller runs it itself
//!   ([`RepoFacts::post_checkout_by_caller`], see
//!   [`crate::clone::post_checkout`]). The clone flow registers the worktree
//!   with `--no-checkout`, and Git skips that hook then (checked by a test), so
//!   the backend alone could not preserve it; by default it never starts user
//!   code and hands such a repository to plain Git. Other hooks either do not
//!   run on `worktree add` or run through Git's own ref and index updates.
//!   Where the hook lives is read from disk, not from the commit: see
//!   [`enabled_hooks`].
//!
//! # The clone set
//!
//! Regular files (`100644`, `100755`) of the commit, with the blob id the clone
//! must match. Symlinks are left to Git, and submodules make the whole request
//! ineligible.
//!
//! # The invoking directory
//!
//! `repo_dir` of [`gather_facts`] is the directory `git worktree add` would run
//! in. Git resolves a relative `core.hooksPath` from the top of that worktree,
//! not from the new one (E26, [measured] in `docs/gates/evidence/e26.md`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::git::{
    Attr, AttrEntry, AttrSource, EffectiveConfig, Git, GitError, ObjectKind, TreeEntry,
};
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
    /// The caller resolved the `post-checkout` hook itself, before creating, and
    /// runs it afterwards ([`crate::clone::post_checkout`]). Then neither a
    /// `post-checkout` hook nor an unresolved hooks directory delegates here.
    pub post_checkout_by_caller: bool,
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
            post_checkout_by_caller: false,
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

impl DelegateReason {
    /// The payload-free reason the storage contract reports for this one. Counts
    /// and the config kind stay here (the census reads them from [`decide`]).
    pub fn kind(&self) -> crate::types::DelegateReason {
        use crate::types::DelegateReason as Kind;
        match self {
            Self::StaleFacts => Kind::StaleFacts,
            Self::ForceFlag => Kind::ForceFlag,
            Self::ResetBranchFlag => Kind::ResetBranchFlag,
            Self::OrphanFlag => Kind::OrphanFlag,
            Self::NoCheckoutFlag => Kind::NoCheckoutFlag,
            Self::SparseCheckout => Kind::SparseCheckout,
            Self::PartialClone => Kind::PartialClone,
            Self::Submodules { .. } => Kind::Submodules,
            Self::TransformingAttributes { .. } => Kind::TransformingAttributes,
            Self::TransformingConfig(_) => Kind::TransformingConfig,
            Self::PostCheckoutHook => Kind::PostCheckoutHook,
            Self::HooksUnresolved => Kind::HooksUnresolved,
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
    if !repo.post_checkout_by_caller {
        if repo.enabled_hooks.iter().any(|h| h == POST_CHECKOUT) {
            return delegate(DelegateReason::PostCheckoutHook);
        }
        if repo.hooks_unresolved {
            return delegate(DelegateReason::HooksUnresolved);
        }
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
    for e in &tree {
        match (e.kind, e.mode) {
            (ObjectKind::Blob, 0o100644) => files.push(clone_entry(e, FileMode::Regular)),
            (ObjectKind::Blob, 0o100755) => files.push(clone_entry(e, FileMode::Executable)),
            (ObjectKind::Commit, _) => submodules.push(e.path.clone()),
            // Symlinks are written by Git itself.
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
    let transformed = transformed_paths(&answers);
    let transforming_paths = files
        .iter()
        .filter(|f| transformed.contains(&f.path))
        .map(|f| f.path.clone())
        .collect();

    let (enabled_hooks, hooks_unresolved) =
        enabled_hooks(git, &config, &paths.common_dir, paths.toplevel.as_deref());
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
        post_checkout_by_caller: false,
    })
}

const POST_CHECKOUT: &str = "post-checkout";

/// Attributes that can change the bytes a checkout writes. The one definition:
/// creation, its recovery and re-share all ask Git for exactly these.
pub(crate) const CHECKOUT_ATTRS: [&str; 5] =
    ["text", "eol", "filter", "ident", "working-tree-encoding"];

fn clone_entry(e: &TreeEntry, mode: FileMode) -> CloneEntry {
    CloneEntry {
        path: e.path.clone(),
        mode,
        blob: e.oid.clone(),
    }
}

/// Paths among `attrs` whose checkout is transformed (see
/// [`PathAttrs::transforms`]). The one copy of this rule: eligibility, creation
/// recovery and re-share all use it, so they cannot drift apart.
pub(crate) fn transformed_paths(attrs: &[AttrEntry]) -> HashSet<PathBuf> {
    let mut by_path: HashMap<&Path, PathAttrs> = HashMap::new();
    for a in attrs {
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
    by_path
        .into_iter()
        .filter(|(_, a)| a.transforms())
        .map(|(p, _)| p.to_path_buf())
        .collect()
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

/// Hooks that plain `git worktree add` would find enabled, and whether the
/// answer is unknown. A hook is enabled when it is an executable regular file
/// (after symlinks) outside `*.sample`; a dangling link is not.
///
/// `core.hooksPath` unset: the shared `hooks` directory. Absolute (or `~/`):
/// that directory. Relative: Git resolves it from the top of the worktree it
/// is invoked in, not from the new one, and `..` is followed [measured, Apple
/// Git 2.50.1, `docs/gates/evidence/e26.md`]. So the directory is read on disk
/// there, whether or not its files are tracked (husky v9 generates an ignored
/// `.husky/_`). A request does not name its invoking worktree, so `top` (the
/// top of `repo_dir`'s worktree) and every other registered worktree whose
/// directory exists are all read, and a hook found in any of them counts. That
/// over-delegates when only another worktree holds the hook, and never skips a
/// hook Git would run. No worktree to read (a bare repository) or a worktree
/// list that cannot be read is unknown. Anything else unresolvable is unknown.
fn enabled_hooks(
    git: &Git,
    config: &EffectiveConfig,
    common_dir: &Path,
    top: Option<&Path>,
) -> (Vec<String>, bool) {
    let unknown = (Vec::new(), true);
    let dir = match config.get_str("core.hooksPath") {
        None => common_dir.join("hooks"),
        Some("") => return unknown,
        Some(p) => {
            let expanded = if p == "~" || p.starts_with("~/") {
                match std::env::var_os("HOME") {
                    Some(home) => {
                        PathBuf::from(home).join(p.trim_start_matches('~').trim_start_matches('/'))
                    }
                    None => return unknown,
                }
            } else if p.starts_with('~') {
                return unknown;
            } else {
                PathBuf::from(p)
            };
            if expanded.is_absolute() {
                expanded
            } else {
                return enabled_hooks_relative(git, &expanded, top);
            }
        }
    };
    match scan_hooks_dir(&dir) {
        Some(names) => (names, false),
        None => unknown,
    }
}

/// A relative `core.hooksPath`, read in every worktree that could be the one
/// `git worktree add` is run from. See [`enabled_hooks`].
fn enabled_hooks_relative(git: &Git, rel: &Path, top: Option<&Path>) -> (Vec<String>, bool) {
    let Some(top) = top else {
        return (Vec::new(), true);
    };
    let mut tops: Vec<PathBuf> = vec![top.to_path_buf()];
    match git.worktree_list(top) {
        Ok(listed) => {
            for w in listed {
                let bare = matches!(w.head, crate::git::WorktreeHead::Bare);
                if !bare && w.path.is_dir() && !tops.contains(&w.path) {
                    tops.push(w.path);
                }
            }
        }
        Err(_) => return (Vec::new(), true),
    }
    let mut names: Vec<String> = Vec::new();
    for t in &tops {
        match scan_hooks_dir(&t.join(rel)) {
            Some(found) => names.extend(found),
            None => return (Vec::new(), true),
        }
    }
    names.sort();
    names.dedup();
    (names, false)
}

/// Names of the enabled hooks in `dir`, sorted. A missing directory holds none.
/// `None` when the directory or an entry cannot be read, so hooks are unknown.
fn scan_hooks_dir(dir: &Path) -> Option<Vec<String>> {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let mut names = Vec::new();
    for entry in rd {
        let entry = entry.ok()?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".sample") {
            continue;
        }
        match fs::metadata(entry.path()) {
            Ok(m) if m.is_file() && m.permissions().mode() & 0o111 != 0 => names.push(name),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // dangling link
            Err(_) => return None,
        }
    }
    names.sort();
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::RepoId;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU64, Ordering};

    // ---- fixtures: tiny repositories built with raw git in disposable dirs ----

    use crate::git::testutil::{git_raw_undated as raw, Scratch};

    /// Distinct names for the throwaway worktrees the oracle tests create.
    static N: AtomicU64 = AtomicU64::new(0);

    struct Repo {
        s: Scratch,
        dir: PathBuf,
    }

    impl Repo {
        /// Commit with `README`, `src/lib.rs`, an executable `bin/run.sh` and a symlink.
        fn new(label: &str) -> Self {
            let s = Scratch::new(label);
            let dir = s.path().join("repo");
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
                worktree_path: self.s.path().join("new-wt"),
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
        let sub_origin = r.s.path().join("sub-origin");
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
        let clone = origin.s.path().join("filtered");
        let url = format!("file://{}", origin.dir.display());
        raw(
            &origin.s.home(),
            origin.s.path(),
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
        let mark = r.s.path().join("ran");
        let h = r.dir.join(".git/hooks/post-checkout");
        fs::write(&h, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
        fs::set_permissions(&h, fs::Permissions::from_mode(0o755)).unwrap();
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            "--no-checkout",
            r.s.path().join("w1").to_str().unwrap(),
        ]);
        assert!(!mark.exists(), "--no-checkout skips post-checkout");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            r.s.path().join("w2").to_str().unwrap(),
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
        let other = r.s.path().join("shared hooks");
        fs::create_dir_all(&other).unwrap();
        r.g(&["config", "core.hooksPath", other.to_str().unwrap()]);
        assert!(
            matches!(r.decision(), Decision::Eligible { .. }),
            "default dir no longer used"
        );
        hook(&other.join("post-checkout"), true);
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));
    }

    /// A hook that appends one line to `mark` when Git runs it.
    fn marking_hook(path: &Path, exec: bool, mark: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            format!("#!/bin/sh\necho ran >> '{}'\n", mark.display()),
        )
        .unwrap();
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }),
        )
        .unwrap();
    }

    /// Plain `git worktree add` from `from`, then whether the marker hook ran.
    /// This is the oracle the engine's answer must equal. Consumes the repo's
    /// state, so call it last.
    fn plain_git_runs_the_hook(r: &Repo, from: &Path, mark: &Path) -> bool {
        let _ = fs::remove_file(mark);
        raw(
            &r.s.home(),
            from,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                r.s.path()
                    .join(format!("oracle-wt-{}", N.fetch_add(1, Ordering::Relaxed)))
                    .to_str()
                    .unwrap(),
            ],
        );
        mark.exists()
    }

    /// The engine asked from `from` must say Delegate exactly when plain Git,
    /// run from `from`, runs the hook.
    fn assert_engine_equals_plain_git(r: &Repo, from: &Path, mark: &Path) {
        let facts = gather_facts(&r.git(), from, &r.head(), AddFlags::default()).unwrap();
        let engine = decide(&r.request(), &facts);
        let git_ran = plain_git_runs_the_hook(r, from, mark);
        match (&engine, git_ran) {
            (Decision::Delegate { reason }, true) => {
                assert_eq!(*reason, DelegateReason::PostCheckoutHook)
            }
            (Decision::Eligible { .. }, false) => {}
            _ => panic!("engine said {engine:?}, plain Git ran the hook: {git_ran}"),
        }
    }

    #[test]
    fn premise_relative_hooks_path_is_resolved_from_the_invoking_worktree_top() {
        // [measured] on Apple Git 2.50.1, see docs/gates/evidence/e26.md.
        // Husky v9: generated, ignored hooks directory in the invoking worktree.
        let r = Repo::new("hook-premise-rel");
        let mark = r.s.path().join("ran");
        marking_hook(&r.dir.join(".husky/_/post-checkout"), true, &mark);
        r.write(".husky/pre-commit", "npm test\n");
        r.write(".husky/_/.gitignore", "*\n");
        r.commit("husky");
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        assert!(!r.g(&["ls-files", ".husky"]).contains("post-checkout"));
        // From the top and from a subdirectory: the hook of the invoking
        // worktree runs, though the new worktree has no such file.
        assert!(plain_git_runs_the_hook(&r, &r.dir, &mark));
        assert!(plain_git_runs_the_hook(&r, &r.dir.join("src"), &mark));
        // From a linked worktree that has no such directory: nothing runs.
        let linked = r.s.path().join("linked");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ]);
        assert!(!linked.join(".husky/_/post-checkout").exists());
        assert!(!plain_git_runs_the_hook(&r, &linked, &mark));
        // A hook tracked in the target commit but absent from the invoking
        // worktree does not run either.
        let t = Repo::new("hook-premise-tracked-absent");
        let tmark = t.s.path().join("ran");
        marking_hook(&t.dir.join("githooks/post-checkout"), true, &tmark);
        t.commit("hooks");
        t.g(&["config", "core.hooksPath", "githooks"]);
        fs::remove_file(t.dir.join("githooks/post-checkout")).unwrap();
        assert!(!plain_git_runs_the_hook(&t, &t.dir, &tmark));
    }

    #[test]
    fn husky_v9_generated_ignored_hooks_dir_delegates() {
        let r = Repo::new("hook-husky-v9");
        let mark = r.s.path().join("ran");
        // Tracked user hooks live in .husky/; the stubs in .husky/_ are
        // generated and ignored by their own `.gitignore`.
        r.write(".husky/pre-commit", "npm test\n");
        r.write(".husky/_/.gitignore", "*\n");
        r.commit("husky");
        marking_hook(&r.dir.join(".husky/_/post-checkout"), true, &mark);
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        assert_eq!(r.g(&["status", "--short"]), "", "stubs are ignored");
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));
        assert_eq!(r.facts().enabled_hooks, vec!["post-checkout".to_string()]);
        assert_engine_equals_plain_git(&r, &r.dir, &mark);
    }

    #[test]
    fn relative_hooks_path_variants_equal_plain_git() {
        // (config value, directory holding the hook, executable?, git runs it)
        let cases: [(&str, &str, bool, bool); 8] = [
            ("githooks", "githooks", true, true),
            ("./githooks", "githooks", true, true),
            ("githooks/", "githooks", true, true),
            ("a/b/hooks", "a/b/hooks", true, true),
            ("githooks", "githooks", false, false), // present, not executable
            ("githooks", "other", true, false),     // wrong directory
            ("no-such-dir", "githooks", true, false), // directory missing
            ("../outside-hooks", "../outside-hooks", true, true), // leaves the worktree
        ];
        for (i, (cfg, dir, exec, runs)) in cases.iter().enumerate() {
            let r = Repo::new(&format!("hook-rel-{i}"));
            let mark = r.s.path().join("ran");
            marking_hook(&r.dir.join(dir).join("post-checkout"), *exec, &mark);
            r.g(&["config", "core.hooksPath", cfg]);
            // Untracked, as husky v9 leaves it; committed state is unchanged.
            assert_engine_equals_plain_git(&r, &r.dir, &mark);
            assert_eq!(
                r.s.path().join("ran").exists(),
                *runs,
                "case {i}: core.hooksPath={cfg} dir={dir} exec={exec}"
            );
        }
    }

    #[test]
    fn relative_hooks_path_with_tracked_hook_delegates_and_non_hooks_do_not() {
        let t = Repo::new("hook-rel-tracked");
        let mark = t.s.path().join("ran");
        marking_hook(&t.dir.join("githooks/post-checkout"), true, &mark);
        t.commit("hooks");
        t.g(&["config", "core.hooksPath", "./githooks"]);
        assert_eq!(t.decision(), delegate(DelegateReason::PostCheckoutHook));
        assert_engine_equals_plain_git(&t, &t.dir, &mark);

        // Other hooks and `.sample` files are not post-checkout.
        let o = Repo::new("hook-rel-others");
        hook(&o.dir.join("githooks/pre-commit"), true);
        hook(&o.dir.join("githooks/post-checkout.sample"), true);
        o.g(&["config", "core.hooksPath", "githooks"]);
        assert!(matches!(o.decision(), Decision::Eligible { .. }));
        assert_eq!(o.facts().enabled_hooks, vec!["pre-commit".to_string()]);
    }

    #[test]
    fn relative_hooks_path_is_read_from_the_invoking_directory_not_the_new_worktree() {
        let r = Repo::new("hook-rel-invoker");
        let mark = r.s.path().join("ran");
        r.write(".husky/pre-commit", "npm test\n");
        r.write(".husky/_/.gitignore", "*\n");
        r.commit("husky");
        marking_hook(&r.dir.join(".husky/_/post-checkout"), true, &mark);
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        // From a subdirectory of the invoking worktree.
        let sub = r.dir.join("src");
        assert_engine_equals_plain_git(&r, &sub, &mark);
        // From a linked worktree without the generated directory: plain Git
        // runs nothing, and the engine, asked from there, says Eligible when
        // no other registered worktree would run it. The main worktree does,
        // and the request cannot name the invoker, so the engine delegates.
        let linked = r.s.path().join("linked");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ]);
        let f = gather_facts(&r.git(), &linked, &r.head(), AddFlags::default()).unwrap();
        assert_eq!(
            decide(&r.request(), &f),
            delegate(DelegateReason::PostCheckoutHook)
        );
    }

    #[test]
    fn any_registered_worktree_that_would_run_the_hook_makes_the_request_delegate() {
        // The request does not carry the invoking directory, so a relative
        // path is checked in every registered worktree that exists. Here only
        // a linked worktree holds the generated directory.
        let r = Repo::new("hook-rel-any");
        let mark = r.s.path().join("ran");
        let linked = r.s.path().join("linked");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ]);
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        assert!(matches!(r.decision(), Decision::Eligible { .. }));
        marking_hook(&linked.join(".husky/_/post-checkout"), true, &mark);
        assert_eq!(r.decision(), delegate(DelegateReason::PostCheckoutHook));
        // Asked from the main worktree: plain Git runs nothing there, so this
        // is a deliberate over-delegation, never the reverse.
        assert!(!plain_git_runs_the_hook(&r, &r.dir, &mark));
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

        // [measured] Git does not run a dangling link, and the engine reads the
        // directory on disk, so it is not a hook. Neither is a `.sample` link.
        let d = Repo::new("hook-symlink-dangling");
        fs::create_dir_all(d.dir.join(".githooks")).unwrap();
        symlink("nowhere", d.dir.join(".githooks/post-checkout")).unwrap();
        d.commit("dangling");
        d.g(&["config", "core.hooksPath", ".githooks"]);
        assert!(matches!(d.decision(), Decision::Eligible { .. }));
        let s = Repo::new("hook-symlink-sample");
        fs::create_dir_all(s.dir.join(".githooks")).unwrap();
        symlink("nowhere", s.dir.join(".githooks/post-checkout.sample")).unwrap();
        s.commit("sample");
        s.g(&["config", "core.hooksPath", ".githooks"]);
        assert!(matches!(s.decision(), Decision::Eligible { .. }));
    }

    #[test]
    fn hooks_that_cannot_be_resolved_delegate() {
        // An empty value is Git's own "no hooks directory": not decidable here.
        let r = Repo::new("hook-unresolved");
        r.g(&["config", "core.hooksPath", ""]);
        assert_eq!(r.decision(), delegate(DelegateReason::HooksUnresolved));
        // A relative path with no worktree to resolve it from (a bare
        // repository) is unknown, not "no hooks".
        let b = Repo::new("hook-unresolved-bare");
        let bare = b.s.path().join("bare.git");
        b.g(&[
            "clone",
            "-q",
            "--bare",
            b.dir.to_str().unwrap(),
            bare.to_str().unwrap(),
        ]);
        raw(
            &b.s.home(),
            &bare,
            &["config", "core.hooksPath", "hooks-rel"],
        );
        let f = gather_facts(&b.git(), &bare, &b.head(), AddFlags::default()).unwrap();
        assert!(f.hooks_unresolved);
        assert_eq!(
            decide(&b.request(), &f),
            delegate(DelegateReason::HooksUnresolved)
        );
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
        let w = r.s.path().join("linked");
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
            s.path(),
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

    // ---- the caller runs post-checkout (docs/design/git-hooks.md) ----

    #[test]
    fn a_caller_that_runs_post_checkout_is_not_delegated_for_it() {
        let (req, mut f) = plain_facts();
        f.enabled_hooks = vec!["post-checkout".into()];
        f.hooks_unresolved = true;
        assert_eq!(decide(&req, &f), delegate(DelegateReason::PostCheckoutHook));
        f.post_checkout_by_caller = true;
        assert!(matches!(decide(&req, &f), Decision::Eligible { .. }));
        // Everything else still delegates.
        f.sparse_checkout = true;
        assert_eq!(decide(&req, &f), delegate(DelegateReason::SparseCheckout));
    }

    use crate::clone::post_checkout::{resolve, HookLookup};

    /// What `resolve` says from `from` must be `Found(<the marker hook>)`
    /// exactly when plain Git, run from `from`, runs the hook. Returns the
    /// lookup so a test can add its own expectations.
    fn assert_resolver_equals_plain_git(
        r: &Repo,
        git: &Git,
        from: &Path,
        mark: &Path,
        extra: &[&str],
    ) -> HookLookup {
        let lookup = resolve(git, from);
        let _ = fs::remove_file(mark);
        let mut args: Vec<String> = extra.iter().map(|s| (*s).to_string()).collect();
        args.extend(["worktree", "add", "-q", "--detach"].map(String::from));
        args.push(
            r.s.path()
                .join(format!("oracle-wt-{}", N.fetch_add(1, Ordering::Relaxed)))
                .to_str()
                .unwrap()
                .into(),
        );
        raw(&r.s.home(), from, &args);
        let git_ran = mark.exists();
        match (&lookup, git_ran) {
            (HookLookup::Found(_), true)
            | (HookLookup::Absent | HookLookup::Disabled { .. }, false) => {}
            // Never a wrong claim: plain Git does the add.
            (HookLookup::Unknown, _) => {}
            _ => panic!("resolver said {lookup:?}, plain Git ran the hook: {git_ran}"),
        }
        lookup
    }

    #[test]
    fn resolver_equals_plain_git_for_every_hooks_path_form() {
        // (config value or None, directory holding the hook, executable?)
        let cases: [(Option<&str>, &str, bool); 11] = [
            (None, ".git/hooks", true),
            (None, ".git/hooks", false),
            (Some("githooks"), "githooks", true),
            (Some("./githooks"), "githooks", true),
            (Some("githooks/"), "githooks", true),
            (Some("a/b/hooks"), "a/b/hooks", true),
            (Some("githooks"), "githooks", false),
            (Some("githooks"), "other", true),
            (Some("no-such-dir"), "githooks", true),
            (Some("../outside-hooks"), "../outside-hooks", true),
            (Some(".husky/_"), ".husky/_", true),
        ];
        for (i, (cfg, dir, exec)) in cases.iter().enumerate() {
            let r = Repo::new(&format!("resolve-rel-{i}"));
            let mark = r.s.path().join("ran");
            marking_hook(&r.dir.join(dir).join("post-checkout"), *exec, &mark);
            if let Some(c) = cfg {
                r.g(&["config", "core.hooksPath", c]);
            }
            let git = r.git();
            for from in [r.dir.clone(), r.dir.join("src")] {
                let l = assert_resolver_equals_plain_git(&r, &git, &from, &mark, &[]);
                match l {
                    HookLookup::Found(p) => assert!(p.is_absolute(), "case {i}: {p:?}"),
                    // Only a present, non-executable file may be a doubt.
                    HookLookup::Unknown => assert!(!exec, "case {i}"),
                    HookLookup::Disabled { .. } => panic!("case {i} had no hook opt-out"),
                    HookLookup::Absent => {}
                }
            }
        }
    }

    #[test]
    fn resolver_follows_absolute_home_and_dash_c_paths_like_plain_git() {
        let r = Repo::new("resolve-abs");
        let mark = r.s.path().join("ran");
        let git = r.git();
        // Absolute, in the config.
        let abs = r.s.path().join("abs hooks");
        marking_hook(&abs.join("post-checkout"), true, &mark);
        r.g(&["config", "core.hooksPath", abs.to_str().unwrap()]);
        assert!(matches!(
            assert_resolver_equals_plain_git(&r, &git, &r.dir, &mark, &[]),
            HookLookup::Found(_)
        ));
        // A hooks path that does not hold the hook, overridden with -c.
        r.g(&["config", "core.hooksPath", "nowhere"]);
        let dash_c = format!("core.hooksPath={}", abs.display());
        let git_c = git
            .clone()
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "core.hooksPath")
            .env("GIT_CONFIG_VALUE_0", abs.to_str().unwrap());
        assert!(matches!(
            assert_resolver_equals_plain_git(&r, &git_c, &r.dir, &mark, &["-c", &dash_c]),
            HookLookup::Found(_)
        ));
        // `~/`: the scrubbed handle and plain Git both use this HOME.
        let home_hooks = r.s.home().join("hk");
        marking_hook(&home_hooks.join("post-checkout"), true, &mark);
        r.g(&["config", "core.hooksPath", "~/hk"]);
        assert!(matches!(
            assert_resolver_equals_plain_git(&r, &git, &r.dir, &mark, &[]),
            HookLookup::Found(_)
        ));
    }

    #[test]
    fn resolver_uses_the_invoking_worktree_not_the_others() {
        let r = Repo::new("resolve-invoker");
        let mark = r.s.path().join("ran");
        r.write(".husky/pre-commit", "npm test\n");
        r.write(".husky/_/.gitignore", "*\n");
        r.commit("husky");
        marking_hook(&r.dir.join(".husky/_/post-checkout"), true, &mark);
        r.g(&["config", "core.hooksPath", ".husky/_"]);
        let linked = r.s.path().join("linked");
        r.g(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ]);
        let git = r.git();
        // From the main worktree the hook is there; from the linked one it is not.
        assert!(matches!(
            assert_resolver_equals_plain_git(&r, &git, &r.dir, &mark, &[]),
            HookLookup::Found(_)
        ));
        assert_eq!(
            assert_resolver_equals_plain_git(&r, &git, &linked, &mark, &[]),
            HookLookup::Absent
        );
        // And with the directory in the linked worktree too.
        marking_hook(&linked.join(".husky/_/post-checkout"), true, &mark);
        assert!(matches!(
            assert_resolver_equals_plain_git(&r, &git, &linked, &mark, &[]),
            HookLookup::Found(_)
        ));
    }

    #[test]
    fn resolver_only_treats_exact_dev_null_as_disabled() {
        let r = Repo::new("resolve-disabled");
        let mark = r.s.path().join("ran");
        marking_hook(&r.dir.join(".git/hooks/post-checkout"), true, &mark);
        let git = r.git();
        let command = |key: &str, value: &str| {
            git.clone()
                .env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", key)
                .env("GIT_CONFIG_VALUE_0", value)
        };
        let disabled = command("core.hooksPath", "/dev/null");
        assert_eq!(
            assert_resolver_equals_plain_git(
                &r,
                &disabled,
                &r.dir,
                &mark,
                &["-c", "core.hooksPath=/dev/null"]
            ),
            HookLookup::Disabled {
                registration_root: None
            }
        );
        r.g(&["config", "core.hooksPath", "/dev/null"]);
        assert_eq!(resolve(&git, &r.dir), HookLookup::Unknown);
        // The final override wins even when the repository disables hooks.
        let override_git = command("core.hooksPath", ".git/hooks");
        assert!(matches!(
            assert_resolver_equals_plain_git(
                &r,
                &override_git,
                &r.dir,
                &mark,
                &["-c", "core.hooksPath=.git/hooks"]
            ),
            HookLookup::Found(_)
        ));
        for path in ["/dev/null/", "/dev//null", "/dev/null/other"] {
            assert_eq!(
                resolve(&command("core.hooksPath", path), &r.dir),
                HookLookup::Unknown,
                "{path}"
            );
        }
        let included = r.s.path().join("extra.config");
        fs::write(&included, "[core]\n hooksPath = /dev/null\n").unwrap();
        let include = command("include.path", included.to_str().unwrap());
        assert_eq!(resolve(&include, &r.dir), HookLookup::Unknown);
        // Even a main caller cannot see configured hooks in an interrupted
        // worktree's config.worktree when the shim settles it before the add.
        r.g(&["config", "extensions.worktreeConfig", "true"]);
        assert!(matches!(
            resolve(&disabled, &r.dir),
            HookLookup::Disabled {
                registration_root: Some(_)
            }
        ));
        r.write(".git/config.worktree", "[core]\n fsmonitor = false\n");
        assert_eq!(resolve(&disabled, &r.dir), HookLookup::Unknown);
        r.g(&["config", "--unset", "extensions.worktreeConfig"]);
        r.g(&["config", "hook.mine.event", "post-checkout"]);
        assert_eq!(resolve(&disabled, &r.dir), HookLookup::Unknown);
    }

    #[test]
    fn resolver_doubts_hand_the_request_to_plain_git() {
        let git_of = |r: &Repo| r.git();
        // Empty core.hooksPath.
        let r = Repo::new("resolve-empty");
        r.g(&["config", "core.hooksPath", ""]);
        assert_eq!(resolve(&git_of(&r), &r.dir), HookLookup::Unknown);
        // A config-defined hook (newer Git runs these too).
        let r = Repo::new("resolve-confighook");
        r.g(&["config", "hook.mine.event", "post-checkout"]);
        assert_eq!(resolve(&git_of(&r), &r.dir), HookLookup::Unknown);
        // A directory where the file should be.
        let r = Repo::new("resolve-dir");
        fs::create_dir_all(r.dir.join(".git/hooks/post-checkout")).unwrap();
        assert_eq!(resolve(&git_of(&r), &r.dir), HookLookup::Unknown);
        // A hooks directory that cannot be listed.
        let r = Repo::new("resolve-unreadable");
        let hooks = r.dir.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        fs::set_permissions(&hooks, fs::Permissions::from_mode(0o000)).unwrap();
        let l = resolve(&git_of(&r), &r.dir);
        fs::set_permissions(&hooks, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(l, HookLookup::Unknown);
        // Not a repository.
        let n = Scratch::new("resolve-none");
        assert_eq!(
            resolve(&Git::new().scrubbed(n.home()), n.path()),
            HookLookup::Unknown
        );
    }
}
