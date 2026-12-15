//! Merge target and ancestry (backlog item 4.3, first-release spec [S46] [S47]).
//!
//! Answers one question for a branch or commit: is it *included* in the
//! repository's merge target? Three verdicts, no more:
//!
//! - [`MergeVerdict::Included`] ("Included in target"): ancestry is positive.
//! - [`MergeVerdict::NotConfirmed`] ("Not confirmed"): ancestry is negative on
//!   complete, fresh history. A squash or rebase changes commit identity, so
//!   this is *not* "not merged": the screen says so ([`Note::IdentityMayChange`]).
//! - [`MergeVerdict::Unknown`] ("Unknown"): the check cannot answer. A missing
//!   target, a missing head, shallow history that could hide the answer, a
//!   target not fetched recently, or a Git failure.
//!
//! The target and its freshness are always returned, with a [`Note`] for every
//! caveat, so a caller can show them. Nothing here ever mutates the repository.
//!
//! # Why a positive answer survives bad history, a negative one does not
//!
//! History only grows, so "reachable in the history we can see" is true in the
//! full history too. That holds for a shallow repository and for a target that
//! has not been fetched lately (barring a force push to the target, which the
//! next fetch reveals). "Not reachable in the history we can see" proves
//! nothing: the missing part of the graph may contain the link. So `Included`
//! is reported with an informational note, and `NotConfirmed` is downgraded to
//! `Unknown` whenever history is shallow or the target's freshness is stale or
//! unknown.
//!
//! # Squash and rebase merges: the gone-upstream rule (opt-in)
//!
//! Ancestry cannot see a squash or rebase merge, which is how most hosted merges end. A
//! request made with [`MergeRequest::with_gone_upstream_evidence`] also reports
//! `Included` (with [`Note::IntegratedAfterUpstreamGone`]) when the answer would
//! otherwise be `NotConfirmed` on fresh history, and both of these hold: the local
//! branch's upstream is gone (`git branch -vv` shows `: gone]`, the remote branch was
//! deleted and a fetch with prune saw it), and merging the branch into the target would
//! change nothing (`git merge-tree` writes the target's own tree), or every commit has a
//! patch-id twin in the target (`git cherry`, no merge commits). A commit that was never
//! pushed and is not in the target fails the second test, so it stays `NotConfirmed`. Any
//! doubt (stale or unknown freshness, shallow history, a Git failure) keeps the old
//! answer. The caller adds the rule that the worktree is clean.
//!
//! # Inclusion is not completion
//!
//! A branch created at an old commit and never touched is an ancestor of the
//! target. [`BranchHistory`] reports whether the branch ever moved after it was
//! created (from its reflog), so classification (4.5) can refuse to treat an
//! untouched branch as finished work. When the reflog is missing the answer is
//! `Unknown`, and the caller must treat it like "not proven advanced".
//!
//! # Freshness [inferred]
//!
//! For a remote-tracking target, freshness is the newer of the `FETCH_HEAD`
//! modification time (Git rewrites it on every fetch, including one that finds
//! nothing new; it is repository-wide, so a fetch of another remote also bumps
//! it) and the time of the newest reflog entry of the target ref or of its
//! remote's `HEAD`, read from the entry's own timestamp (never the commit's
//! date, which is old in a quiet repository). A clone has no `FETCH_HEAD` until
//! its first fetch, so the clone's `refs/remotes/<remote>/HEAD` entry is the
//! only evidence then.
//! No evidence means [`Freshness::Unknown`], which counts as stale for the
//! downgrade above.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use crate::git::Git;
use crate::types::CommitId;

/// How long a remote-tracking target may go without a fetch before a negative
/// ancestry answer is no longer trusted. A proposal, not an owner decision.
pub const DEFAULT_STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Candidates tried in order when no target is configured.
const AUTO_TARGETS: &[&str] = &[
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/heads/main",
    "refs/heads/master",
];

/// Which merge target to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetSpec {
    /// The remote's default branch (`refs/remotes/origin/HEAD`), else `origin/main`,
    /// `origin/master`, `main`, `master`, first that exists.
    Auto,
    /// A configured revision, for example `origin/release` or `main`.
    Ref(String),
}

/// One merge-target question.
#[derive(Debug, Clone)]
pub struct MergeRequest<'a> {
    /// Any directory inside the repository (a worktree or the main checkout).
    pub repo: &'a Path,
    /// Branch name, full ref, commit id or `HEAD`.
    pub head: &'a str,
    pub target: TargetSpec,
    /// The clock, injected so tests and callers agree on "now".
    pub now: SystemTime,
    pub stale_after: Duration,
    /// Accept "the branch's upstream is gone and its content is already in the target" as
    /// integration for squash and rebase merges. See [`assess`]. Off by default.
    pub gone_upstream_evidence: bool,
}

impl<'a> MergeRequest<'a> {
    /// Automatic target, system clock, [`DEFAULT_STALE_AFTER`].
    pub fn new(repo: &'a Path, head: &'a str) -> Self {
        Self {
            repo,
            head,
            target: TargetSpec::Auto,
            now: SystemTime::now(),
            stale_after: DEFAULT_STALE_AFTER,
            gone_upstream_evidence: false,
        }
    }

    /// Turn on the gone-upstream rule (see [`assess`]).
    pub fn with_gone_upstream_evidence(mut self, on: bool) -> Self {
        self.gone_upstream_evidence = on;
        self
    }

    pub fn with_target(mut self, target: TargetSpec) -> Self {
        self.target = target;
        self
    }

    pub fn with_now(mut self, now: SystemTime) -> Self {
        self.now = now;
        self
    }
}

/// The three states the repository screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeVerdict {
    Included,
    NotConfirmed,
    Unknown,
}

impl MergeVerdict {
    /// The label from the first-release spec.
    pub fn label(self) -> &'static str {
        match self {
            Self::Included => "Included in target",
            Self::NotConfirmed => "Not confirmed",
            Self::Unknown => "Unknown",
        }
    }
}

/// What kind of ref the target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// `refs/remotes/...`. Only as current as the last fetch.
    RemoteTracking,
    /// `refs/heads/...`. May lag the remote.
    LocalBranch,
    /// A tag or a bare commit id.
    Other,
}

/// How current the target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Not a remote-tracking ref: there is no fetch to age.
    NotApplicable,
    /// Last fetch evidence, and how old it is at the request's `now`.
    Fetched { at: SystemTime, age: Duration },
    /// No evidence of any fetch.
    Unknown,
}

/// The resolved merge target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetInfo {
    /// Full ref name when Git knows one (`refs/remotes/origin/main`), else the
    /// revision as given.
    pub reference: String,
    pub commit: CommitId,
    pub kind: TargetKind,
    pub freshness: Freshness,
}

/// Whether the branch ever moved after it was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchHistory {
    /// Every reflog entry names the same commit: created and never advanced.
    NeverAdvanced,
    /// The branch pointed at more than one commit.
    Advanced,
    /// Not a local branch, or no reflog. Do not assume either way.
    Unknown,
}

/// A caveat or explanation attached to a verdict. Every one has plain text via
/// [`Note::explain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// No target was configured and none of the usual names exists.
    NoTarget,
    /// The configured target does not name a commit.
    TargetMissing { reference: String },
    /// The head does not name a commit.
    HeadMissing { reference: String },
    /// The repository has a `shallow` file, so history is cut.
    ShallowHistory,
    /// Target last fetched longer ago than the request allows.
    StaleTarget { age: Duration },
    /// No evidence the remote-tracking target was ever fetched.
    FreshnessUnknown,
    /// Target is a local branch; the remote may be ahead of it.
    LocalTarget,
    /// Ancestry is negative, but squash or rebase merges change commit ids.
    IdentityMayChange,
    /// Counted as included without ancestry: the branch's upstream branch is gone after a
    /// fetch with prune (the usual end of a squash or rebase merge) and merging the branch
    /// into the target would change nothing, so its content is already there.
    IntegratedAfterUpstreamGone,
    /// Git failed. Carries Git's own truncated message, never file contents.
    GitFailed { detail: String },
}

impl Note {
    pub fn explain(&self) -> String {
        match self {
            Self::NoTarget => {
                "No merge target found. Set one for this repository (for example origin/main)."
                    .into()
            }
            Self::TargetMissing { reference } => {
                format!("The merge target '{reference}' does not exist in this repository.")
            }
            Self::HeadMissing { reference } => {
                format!("'{reference}' does not name a commit in this repository.")
            }
            Self::ShallowHistory => {
                "This repository has shallow history, so a missing link cannot be ruled out. \
                 Fetch the full history to check."
                    .into()
            }
            Self::StaleTarget { age } => format!(
                "The target was last fetched {} ago. Fetch to refresh it.",
                human_age(*age)
            ),
            Self::FreshnessUnknown => {
                "There is no record of the target ever being fetched. Fetch to refresh it.".into()
            }
            Self::LocalTarget => {
                "The target is a local branch; the remote may already be ahead of it.".into()
            }
            Self::IdentityMayChange => {
                "A squash or rebase merge changes commit ids, so the work may be merged even \
                 though the commits are not in the target."
                    .into()
            }
            Self::IntegratedAfterUpstreamGone => {
                "The branch's remote branch was deleted and the target already holds its \
                 changes, as after a squash or rebase merge."
                    .into()
            }
            Self::GitFailed { detail } => format!("Git could not answer: {detail}"),
        }
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.explain())
    }
}

/// Verdict plus everything needed to show it honestly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAssessment {
    pub verdict: MergeVerdict,
    /// `None` only when no target could be resolved.
    pub target: Option<TargetInfo>,
    /// The head commit, when it resolved.
    pub head: Option<CommitId>,
    pub branch_history: BranchHistory,
    pub notes: Vec<Note>,
}

/// Assesses whether `req.head` is included in the merge target. Never fails:
/// every failure becomes [`MergeVerdict::Unknown`] with a [`Note`].
pub fn assess(git: &Git, req: &MergeRequest<'_>) -> MergeAssessment {
    let mut a = MergeAssessment {
        verdict: MergeVerdict::Unknown,
        target: None,
        head: None,
        branch_history: BranchHistory::Unknown,
        notes: Vec::new(),
    };

    let target = match resolve_target(git, req) {
        Ok(t) => t,
        Err(note) => {
            a.notes.push(note);
            return a;
        }
    };
    a.target = Some(target.clone());

    let head = match git.rev_parse(req.repo, req.head) {
        Ok(Some(id)) => id,
        Ok(None) => {
            a.notes.push(Note::HeadMissing {
                reference: req.head.to_string(),
            });
            return a;
        }
        Err(e) => {
            a.notes.push(git_failed(&e));
            return a;
        }
    };
    a.head = Some(head.clone());

    let included = match git.merge_base_is_ancestor(req.repo, head.as_str(), target.commit.as_str())
    {
        Ok(b) => b,
        Err(e) => {
            a.notes.push(git_failed(&e));
            return a;
        }
    };

    let shallow = is_shallow(git, req.repo);
    let stale_note = match target.freshness {
        Freshness::Fetched { age, .. } if age > req.stale_after => Some(Note::StaleTarget { age }),
        Freshness::Unknown => Some(Note::FreshnessUnknown),
        _ => None,
    };

    if included {
        a.verdict = MergeVerdict::Included;
        a.branch_history = branch_history(git, req.repo, req.head, &head);
        // Positive answers hold in the full history; the notes are information.
        a.notes.extend(stale_note);
    } else if shallow || stale_note.is_some() {
        a.verdict = MergeVerdict::Unknown;
        if shallow {
            a.notes.push(Note::ShallowHistory);
        }
        a.notes.extend(stale_note);
    } else if req.gone_upstream_evidence
        && integrated_after_upstream_gone(git, req.repo, req.head, &head, &target)
    {
        a.verdict = MergeVerdict::Included;
        a.branch_history = branch_history(git, req.repo, req.head, &head);
        a.notes.push(Note::IntegratedAfterUpstreamGone);
    } else {
        a.verdict = MergeVerdict::NotConfirmed;
        a.notes.push(Note::IdentityMayChange);
        if target.kind == TargetKind::LocalBranch {
            a.notes.push(Note::LocalTarget);
        }
    }
    a
}

/// The squash and rebase case, where ancestry is negative because commit ids changed.
/// All of these must hold, else the answer stays "not confirmed":
///
/// 1. `rev` is a local branch whose upstream branch is gone (`git branch -vv` shows
///    `: gone]`: the remote-tracking ref is missing after a fetch with prune). A branch
///    that was never pushed has no upstream and never qualifies.
/// 2. Merging the head into the target changes nothing (`git merge-tree` writes the
///    target's own tree), or every commit since the merge base has a patch-id twin in the
///    target (`git cherry` shows no `+`, and the range has no merge commits). Either way
///    the branch holds nothing the target lacks. A commit added after the last push is
///    such a difference, so it keeps the branch unconfirmed.
///
/// The caller has already required fresh target history (a stale target never gets here).
fn integrated_after_upstream_gone(
    git: &Git,
    cwd: &Path,
    rev: &str,
    head: &CommitId,
    target: &TargetInfo,
) -> bool {
    let Some(name) = full_name(git, cwd, rev).filter(|n| n.starts_with("refs/heads/")) else {
        return false;
    };
    let gone = run(
        git,
        cwd,
        &[
            "for-each-ref",
            "--format=%(upstream)%09%(upstream:track)",
            "--end-of-options",
            &name,
        ],
    )
    .ok()
    .filter(|o| o.code == Some(0))
    .is_some_and(|o| {
        let text = String::from_utf8_lossy(&o.stdout);
        matches!(text.trim().split_once('\t'), Some((up, "[gone]")) if !up.is_empty())
    });
    gone && content_already_in(git, cwd, head, &target.commit)
}

/// Whether the changes of `head` are already in `target`, though `head` is not an ancestor.
fn content_already_in(git: &Git, cwd: &Path, head: &CommitId, target: &CommitId) -> bool {
    let (head, target) = (head.as_str(), target.as_str());
    // Merging changes nothing: the merged tree is the target's own tree.
    let merged = run(
        git,
        cwd,
        &["merge-tree", "--write-tree", "--no-messages", target, head],
    )
    .ok()
    .filter(|o| o.code == Some(0))
    .map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .to_owned()
    });
    if let Some(tree) = merged.filter(|t| !t.is_empty()) {
        let own = run(
            git,
            cwd,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{target}^{{tree}}"),
            ],
        )
        .ok()
        .filter(|o| o.code == Some(0))
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        if own.as_deref() == Some(tree.as_str()) {
            return true;
        }
    }
    // Rebase merge: every commit has a patch-id twin in the target.
    let range = format!("{target}..{head}");
    let merges = run(git, cwd, &["rev-list", "--merges", "--count", &range])
        .ok()
        .filter(|o| o.code == Some(0))
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    if merges.as_deref() != Some("0") {
        return false;
    }
    run(git, cwd, &["cherry", target, head])
        .ok()
        .filter(|o| o.code == Some(0))
        .is_some_and(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            let mut lines = text.lines().filter(|l| !l.is_empty()).peekable();
            lines.peek().is_some() && lines.all(|l| l.starts_with('-'))
        })
}

fn resolve_target(git: &Git, req: &MergeRequest<'_>) -> Result<TargetInfo, Note> {
    let candidates: Vec<String> = match &req.target {
        TargetSpec::Ref(r) => vec![r.clone()],
        TargetSpec::Auto => {
            let mut v = Vec::new();
            if let Some(origin_head) = symbolic_target(git, req.repo, "refs/remotes/origin/HEAD") {
                v.push(origin_head);
            }
            v.extend(AUTO_TARGETS.iter().map(|s| s.to_string()));
            v
        }
    };
    for cand in &candidates {
        match git.rev_parse(req.repo, cand) {
            Ok(Some(commit)) => {
                let reference = full_name(git, req.repo, cand).unwrap_or_else(|| cand.clone());
                let kind = if reference.starts_with("refs/remotes/") {
                    TargetKind::RemoteTracking
                } else if reference.starts_with("refs/heads/") {
                    TargetKind::LocalBranch
                } else {
                    TargetKind::Other
                };
                let freshness = if kind == TargetKind::RemoteTracking {
                    freshness(git, req.repo, &reference, req.now)
                } else {
                    Freshness::NotApplicable
                };
                return Ok(TargetInfo {
                    reference,
                    commit,
                    kind,
                    freshness,
                });
            }
            Ok(None) => {}
            Err(e) => return Err(git_failed(&e)),
        }
    }
    Err(match &req.target {
        TargetSpec::Ref(r) => Note::TargetMissing {
            reference: r.clone(),
        },
        TargetSpec::Auto => Note::NoTarget,
    })
}

/// Target of a symbolic ref such as `refs/remotes/origin/HEAD`, if it is one.
fn symbolic_target(git: &Git, cwd: &Path, name: &str) -> Option<String> {
    let out = run(git, cwd, &["symbolic-ref", "--quiet", name]).ok()?;
    if out.code != Some(0) {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Full ref name for `rev` (`refs/heads/x`, `refs/remotes/o/x`), or `None` for
/// a bare commit id, `HEAD` while detached, or anything Git cannot name.
fn full_name(git: &Git, cwd: &Path, rev: &str) -> Option<String> {
    if rev.is_empty() || rev.starts_with('-') {
        return None;
    }
    let out = run(
        git,
        cwd,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--symbolic-full-name",
            "--end-of-options",
            rev,
        ],
    )
    .ok()?;
    if out.code != Some(0) {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    s.starts_with("refs/").then_some(s)
}

fn is_shallow(git: &Git, cwd: &Path) -> bool {
    // A failure to ask is treated as "maybe shallow": the safe direction.
    match run(git, cwd, &["rev-parse", "--is-shallow-repository"]) {
        Ok(out) if out.code == Some(0) => String::from_utf8_lossy(&out.stdout).trim() != "false",
        _ => true,
    }
}

fn freshness(git: &Git, cwd: &Path, reference: &str, now: SystemTime) -> Freshness {
    let fetch_head = git
        .repo_paths(cwd)
        .ok()
        .and_then(|p| std::fs::metadata(p.common_dir.join("FETCH_HEAD")).ok())
        .and_then(|m| m.modified().ok());
    // The time a ref was last *updated here*: the reflog entry's own timestamp,
    // not the date of the commit it points at (`%ct`), which is old for a quiet
    // repository. A clone logs only `refs/remotes/<remote>/HEAD`, so that ref is
    // evidence too.
    let mut evidence = vec![reference.to_string()];
    if let Some(rest) = reference.strip_prefix("refs/remotes/") {
        if let Some((remote, _)) = rest.split_once('/') {
            evidence.push(format!("refs/remotes/{remote}/HEAD"));
        }
    }
    let reflog = evidence
        .iter()
        .filter_map(|r| reflog_time(git, cwd, r))
        .max();
    match fetch_head.into_iter().chain(reflog).max() {
        // A clock that ran backwards gives age zero, not a panic.
        Some(at) => Freshness::Fetched {
            at,
            age: now.duration_since(at).unwrap_or(Duration::ZERO),
        },
        None => Freshness::Unknown,
    }
}

/// Time of the newest reflog entry of `reference`, from the entry's own
/// selector (`<ref>@{<unix-seconds>}`). `None` when there is no reflog.
fn reflog_time(git: &Git, cwd: &Path, reference: &str) -> Option<SystemTime> {
    let out = run(
        git,
        cwd,
        &[
            "reflog",
            "show",
            "--date=unix",
            "-1",
            "--format=%gd",
            "--end-of-options",
            reference,
        ],
    )
    .ok()
    .filter(|o| o.code == Some(0))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let inner = text.trim().rsplit_once("@{")?.1.strip_suffix('}')?;
    let secs: u64 = inner.parse().ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
}

/// Reads the reflog of the local branch `rev` names; `Unknown` for anything else.
fn branch_history(git: &Git, cwd: &Path, rev: &str, tip: &CommitId) -> BranchHistory {
    let Some(name) = full_name(git, cwd, rev).filter(|n| n.starts_with("refs/heads/")) else {
        return BranchHistory::Unknown;
    };
    let Ok(out) = run(
        git,
        cwd,
        &["reflog", "show", "--format=%H", "--end-of-options", &name],
    ) else {
        return BranchHistory::Unknown;
    };
    if out.code != Some(0) {
        return BranchHistory::Unknown;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let ids: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    match ids.as_slice() {
        [] => BranchHistory::Unknown,
        all if all.iter().all(|id| *id == tip.as_str()) => BranchHistory::NeverAdvanced,
        _ => BranchHistory::Advanced,
    }
}

struct Out {
    code: Option<i32>,
    stdout: Vec<u8>,
}

/// Runs the pinned Git with the handle's environment policy. The wrapper's own
/// runner takes a crate-private options type, so the few read-only commands the
/// inspector has no wrapper for (symbolic-ref, reflog, shallow check) go here.
fn run(git: &Git, cwd: &Path, args: &[&str]) -> Result<Out, std::io::Error> {
    let out = Command::new(git.spawn_path())
        .current_dir(cwd)
        .env_clear()
        .envs(git.child_env())
        .arg("--no-optional-locks")
        .args(args.iter().map(OsStr::new))
        .stdin(Stdio::null())
        .output()?;
    Ok(Out {
        code: out.status.code(),
        stdout: out.stdout,
    })
}

fn git_failed(e: &crate::git::GitError) -> Note {
    Note::GitFailed {
        detail: e.to_string(),
    }
}

fn human_age(age: Duration) -> String {
    let secs = age.as_secs();
    match secs {
        0..=59 => "less than a minute".into(),
        60..=3599 => format!("{} minutes", secs / 60),
        3600..=86_399 => format!("{} hours", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    //! S12 (cleanup safety, merge half): pushed-only, integrated, squash-merged,
    //! stale remote, new branch at an old commit; plus shallow, missing target
    //! and failure handling. Every repository is built in a disposable temp
    //! directory with a scrubbed environment; nothing touches the owner's repos.
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(0);
    const DAY: Duration = Duration::from_secs(86_400);

    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(label: &str) -> Self {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir()
                .join(format!("tadpole-merge-{label}-{}-{n}", std::process::id()));
            fs::create_dir_all(root.join("home")).unwrap();
            Self {
                root: root.canonicalize().unwrap(),
            }
        }
        fn home(&self) -> PathBuf {
            self.root.join("home")
        }
        fn git(&self) -> Git {
            Git::new().scrubbed(self.home())
        }
        fn p(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }
        /// Raw git, independent of the code under test. Returns trimmed stdout.
        fn g(&self, cwd: &Path, args: &[&str]) -> String {
            self.g_env(cwd, args, &[])
        }
        fn g_env(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
            use crate::git::testutil::{checked, git_cmd_undated};
            let mut cmd = git_cmd_undated(&self.home(), cwd, args);
            cmd.envs(env.iter().copied());
            checked(cmd, args)
        }
        /// Commits a file change on the current branch of `repo`.
        fn commit(&self, repo: &Path, file: &str, msg: &str) -> String {
            fs::write(repo.join(file), msg).unwrap();
            self.g(repo, &["add", "-A"]);
            self.g(repo, &["commit", "-q", "-m", msg]);
            self.g(repo, &["rev-parse", "HEAD"])
        }
        /// Like [`Sandbox::commit`] with author and committer date `iso`.
        fn commit_dated(&self, repo: &Path, file: &str, msg: &str, iso: &str) -> String {
            fs::write(repo.join(file), msg).unwrap();
            self.g(repo, &["add", "-A"]);
            let env = [("GIT_AUTHOR_DATE", iso), ("GIT_COMMITTER_DATE", iso)];
            self.g_env(repo, &["commit", "-q", "-m", msg], &env);
            self.g(repo, &["rev-parse", "HEAD"])
        }
        /// Bare `origin` plus a working clone `a` on `main` with one commit, pushed.
        fn with_origin(&self) -> PathBuf {
            let origin = self.p("origin.git");
            fs::create_dir_all(&origin).unwrap();
            self.g(&origin, &["init", "-q", "--bare", "-b", "main"]);
            let a = self.p("a");
            self.g(&self.root, &["clone", "-q", origin.to_str().unwrap(), "a"]);
            self.g(&a, &["checkout", "-q", "-b", "main"]);
            self.commit(&a, "base.txt", "base");
            self.g(&a, &["push", "-q", "-u", "origin", "main"]);
            // Gives the clone the remote default-branch pointer a real clone has.
            self.g(&a, &["remote", "set-head", "origin", "main"]);
            self.g(&a, &["fetch", "-q", "origin"]);
            a
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn fresh<'a>(repo: &'a Path, head: &'a str) -> MergeRequest<'a> {
        MergeRequest::new(repo, head)
    }

    #[test]
    fn pushed_only_branch_is_not_confirmed_against_fresh_target() {
        let sb = Sandbox::new("pushed");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["push", "-q", "-u", "origin", "feature"]);
        sb.g(&a, &["fetch", "-q", "origin"]);

        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        let t = r.target.expect("target shown");
        assert_eq!(t.reference, "refs/remotes/origin/main");
        assert_eq!(t.kind, TargetKind::RemoteTracking);
        assert!(matches!(t.freshness, Freshness::Fetched { .. }));
        assert_eq!(r.notes, vec![Note::IdentityMayChange]);
        assert_eq!(r.branch_history, BranchHistory::Unknown); // only set when included
    }

    #[test]
    fn integrated_branch_is_included_and_advanced() {
        let sb = Sandbox::new("integrated");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(
            &a,
            &["merge", "-q", "--no-ff", "-m", "merge feature", "feature"],
        );
        sb.g(&a, &["push", "-q", "origin", "main"]);

        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
        assert_eq!(r.branch_history, BranchHistory::Advanced);
        assert!(r.notes.is_empty(), "{:?}", r.notes);
        assert_eq!(r.target.unwrap().reference, "refs/remotes/origin/main");
    }

    #[test]
    fn squash_merged_branch_is_not_confirmed_with_explanation() {
        let sb = Sandbox::new("squash");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--squash", "feature"]);
        sb.g(&a, &["commit", "-q", "-m", "squashed feature"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);

        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed);
        assert!(r.notes.contains(&Note::IdentityMayChange));
        let text = Note::IdentityMayChange.explain();
        assert!(text.contains("squash or rebase"), "{text}");
    }

    #[test]
    fn stale_remote_downgrades_negative_to_unknown_but_keeps_positive() {
        let sb = Sandbox::new("stale");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["checkout", "-q", "-b", "done"]);
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--ff-only", "done"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        // `feature` and `done` point at the same commit, both included now.
        // A second branch with its own work, not merged:
        sb.g(&a, &["checkout", "-q", "-b", "other", "feature~1"]);
        sb.commit(&a, "o.txt", "other work");

        let later = SystemTime::now() + 30 * DAY;
        let r = assess(&sb.git(), &fresh(&a, "other").with_now(later));
        assert_eq!(r.verdict, MergeVerdict::Unknown, "{:?}", r.notes);
        assert!(matches!(r.notes.as_slice(), [Note::StaleTarget { age }] if *age >= 29 * DAY));
        let t = r.target.unwrap();
        match t.freshness {
            Freshness::Fetched { age, .. } => assert!(age >= 29 * DAY),
            other => panic!("expected Fetched, got {other:?}"),
        }

        // Same instant, branch that is included: positive answer stands, with a note.
        let r = assess(&sb.git(), &fresh(&a, "done").with_now(later));
        assert_eq!(r.verdict, MergeVerdict::Included);
        assert!(matches!(r.notes.as_slice(), [Note::StaleTarget { .. }]));

        // And with a recent clock the negative answer is trusted again.
        let r = assess(&sb.git(), &fresh(&a, "other"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed);
    }

    #[test]
    fn remote_merged_elsewhere_looks_unmerged_until_fetched() {
        // The remote merged the branch (second clone), this clone has not fetched.
        let sb = Sandbox::new("elsewhere");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["push", "-q", "-u", "origin", "feature"]);

        let origin = sb.p("origin.git");
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "b"]);
        let b = sb.p("b");
        sb.g(&b, &["merge", "-q", "--ff-only", "origin/feature"]);
        sb.g(&b, &["push", "-q", "origin", "main"]);

        let later = SystemTime::now() + 30 * DAY;
        let r = assess(&sb.git(), &fresh(&a, "feature").with_now(later));
        assert_eq!(
            r.verdict,
            MergeVerdict::Unknown,
            "stale view must not claim a negative"
        );

        sb.g(&a, &["fetch", "-q", "origin"]);
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
    }

    #[test]
    fn new_branch_at_old_commit_is_included_but_never_advanced() {
        let sb = Sandbox::new("oldcommit");
        let a = sb.with_origin();
        sb.g(&a, &["branch", "fresh-start"]); // created at main's tip
        sb.commit(&a, "later.txt", "main moves on");
        sb.g(&a, &["push", "-q", "origin", "main"]);

        let r = assess(&sb.git(), &fresh(&a, "fresh-start"));
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
        assert_eq!(r.branch_history, BranchHistory::NeverAdvanced);

        // A branch that was used and then merged reads differently.
        sb.g(&a, &["checkout", "-q", "-b", "used", "fresh-start"]);
        sb.commit(&a, "u.txt", "used");
        sb.g(&a, &["checkout", "-q", "main"]);
        sb.g(&a, &["merge", "-q", "--no-ff", "-m", "merge used", "used"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        let r = assess(&sb.git(), &fresh(&a, "used"));
        assert_eq!(r.verdict, MergeVerdict::Included);
        assert_eq!(r.branch_history, BranchHistory::Advanced);
    }

    #[test]
    fn detached_commit_included_has_unknown_branch_history() {
        let sb = Sandbox::new("detached");
        let a = sb.with_origin();
        let base = sb.g(&a, &["rev-parse", "HEAD"]);
        let r = assess(&sb.git(), &fresh(&a, &base));
        assert_eq!(r.verdict, MergeVerdict::Included);
        assert_eq!(r.branch_history, BranchHistory::Unknown);
    }

    #[test]
    fn shallow_history_hides_negative_but_not_positive() {
        let sb = Sandbox::new("shallow");
        let a = sb.with_origin();
        sb.commit(&a, "two.txt", "two");
        sb.commit(&a, "three.txt", "three");
        sb.g(&a, &["push", "-q", "origin", "main"]);

        let url = format!("file://{}", sb.p("origin.git").display());
        sb.g(&sb.root, &["clone", "-q", "--depth", "1", &url, "s"]);
        let s = sb.p("s");
        assert!(sb.g(&s, &["rev-parse", "--is-shallow-repository"]) == "true");

        // A local branch with its own commit: not reachable from the target.
        sb.g(&s, &["checkout", "-q", "-b", "work"]);
        sb.commit(&s, "w.txt", "work");
        let r = assess(&sb.git(), &fresh(&s, "work"));
        assert_eq!(r.verdict, MergeVerdict::Unknown, "{:?}", r.notes);
        assert!(r.notes.contains(&Note::ShallowHistory));

        // The target's own tip is reachable: positive answer stands.
        let r = assess(&sb.git(), &fresh(&s, "origin/main"));
        assert_eq!(r.verdict, MergeVerdict::Included);
    }

    #[test]
    fn explicit_target_missing_is_unknown_with_name() {
        let sb = Sandbox::new("missing-explicit");
        let a = sb.with_origin();
        let r = assess(
            &sb.git(),
            &fresh(&a, "main").with_target(TargetSpec::Ref("origin/release".into())),
        );
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(r.target.is_none());
        assert_eq!(
            r.notes,
            vec![Note::TargetMissing {
                reference: "origin/release".into()
            }]
        );
        assert!(r.notes[0].explain().contains("origin/release"));
    }

    #[test]
    fn no_target_anywhere_is_unknown() {
        let sb = Sandbox::new("no-target");
        let repo = sb.p("r");
        fs::create_dir_all(&repo).unwrap();
        sb.g(&repo, &["init", "-q", "-b", "trunk"]);
        sb.commit(&repo, "x", "x");
        let r = assess(&sb.git(), &fresh(&repo, "HEAD"));
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert_eq!(r.notes, vec![Note::NoTarget]);
    }

    #[test]
    fn local_target_without_remote_is_usable_and_flagged() {
        let sb = Sandbox::new("local-only");
        let repo = sb.p("r");
        fs::create_dir_all(&repo).unwrap();
        sb.g(&repo, &["init", "-q", "-b", "main"]);
        sb.commit(&repo, "x", "x");
        sb.g(&repo, &["checkout", "-q", "-b", "wip"]);
        sb.commit(&repo, "y", "y");
        let r = assess(&sb.git(), &fresh(&repo, "wip"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed);
        let t = r.target.unwrap();
        assert_eq!(t.kind, TargetKind::LocalBranch);
        assert_eq!(t.freshness, Freshness::NotApplicable);
        assert!(r.notes.contains(&Note::LocalTarget));
    }

    #[test]
    fn remote_target_never_fetched_has_unknown_freshness_and_downgrades() {
        let sb = Sandbox::new("never-fetched");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature");
        // Hand-made tracking ref with no FETCH_HEAD and no reflog.
        let common = a.join(".git");
        let _ = fs::remove_file(common.join("FETCH_HEAD"));
        let _ = fs::remove_dir_all(common.join("logs/refs/remotes"));
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.target.unwrap().freshness, Freshness::Unknown);
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(r.notes.contains(&Note::FreshnessUnknown));
    }

    #[test]
    fn unknown_head_and_non_repository_are_explained_not_panics() {
        let sb = Sandbox::new("failures");
        let a = sb.with_origin();
        let r = assess(&sb.git(), &fresh(&a, "no-such-branch"));
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert_eq!(
            r.notes,
            vec![Note::HeadMissing {
                reference: "no-such-branch".into()
            }]
        );

        let r = assess(&sb.git(), &fresh(&a, "--output=x"));
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(matches!(r.notes.as_slice(), [Note::GitFailed { .. }]));

        let plain = sb.p("plain");
        fs::create_dir_all(&plain).unwrap();
        let r = assess(&sb.git(), &fresh(&plain, "main"));
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(r.target.is_none() || !r.notes.is_empty());
    }

    #[test]
    fn labels_match_the_spec() {
        assert_eq!(MergeVerdict::Included.label(), "Included in target");
        assert_eq!(MergeVerdict::NotConfirmed.label(), "Not confirmed");
        assert_eq!(MergeVerdict::Unknown.label(), "Unknown");
    }

    #[test]
    fn assessment_never_writes_the_repository() {
        let sb = Sandbox::new("readonly");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature");
        let before = (
            sb.g(&a, &["for-each-ref", "--format=%(refname) %(objectname)"]),
            sb.g(&a, &["status", "--porcelain"]),
            fs::metadata(a.join(".git/FETCH_HEAD"))
                .and_then(|m| m.modified())
                .ok(),
        );
        let _ = assess(&sb.git(), &fresh(&a, "feature"));
        let after = (
            sb.g(&a, &["for-each-ref", "--format=%(refname) %(objectname)"]),
            sb.g(&a, &["status", "--porcelain"]),
            fs::metadata(a.join(".git/FETCH_HEAD"))
                .and_then(|m| m.modified())
                .ok(),
        );
        assert_eq!(before, after);
    }

    #[test]
    fn fresh_clone_of_a_quiet_repository_is_not_stale() {
        // Freshness is when the ref was last updated here, not the tip commit's date.
        let sb = Sandbox::new("quiet-clone");
        let origin = sb.p("origin.git");
        fs::create_dir_all(&origin).unwrap();
        sb.g(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let seed = sb.p("seed");
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "seed"]);
        sb.g(&seed, &["checkout", "-q", "-b", "main"]);
        sb.commit_dated(&seed, "old.txt", "old tip", "2020-01-01T00:00:00Z");
        sb.g(&seed, &["push", "-q", "origin", "main"]);

        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "c"]);
        let c = sb.p("c");
        let _ = fs::remove_file(c.join(".git/FETCH_HEAD"));
        sb.g(&c, &["checkout", "-q", "-b", "work"]);
        sb.commit(&c, "w.txt", "work");

        let r = assess(&sb.git(), &fresh(&c, "work"));
        match r.target.expect("target").freshness {
            Freshness::Fetched { age, .. } => assert!(age < DAY, "age {age:?}"),
            other => panic!("expected Fetched from the clone's reflog, got {other:?}"),
        }
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
    }

    // ---- remote default target, and squash merges whose upstream branch is gone ----

    /// A second clone of `origin` that squash-merges `branch` into main, pushes it and
    /// deletes the remote branch, as a hosted squash merge does. `a` is left untouched
    /// until it fetches.
    fn squash_on_origin(sb: &Sandbox, branch: &str) {
        let origin = sb.p("origin.git");
        if !sb.p("b").exists() {
            sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "b"]);
        }
        let b = sb.p("b");
        sb.g(&b, &["fetch", "-q", "origin"]);
        sb.g(
            &b,
            &["merge", "-q", "--squash", &format!("origin/{branch}")],
        );
        sb.g(&b, &["commit", "-q", "-m", &format!("squash {branch}")]);
        sb.g(&b, &["push", "-q", "origin", "main"]);
        sb.g(&b, &["push", "-q", "origin", "--delete", branch]);
    }

    fn pushed_feature(sb: &Sandbox) -> PathBuf {
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");
        sb.g(&a, &["push", "-q", "-u", "origin", "feature"]);
        a
    }

    #[test]
    fn integration_is_decided_against_the_remote_default_not_a_stale_local_main() {
        let sb = Sandbox::new("remote-default");
        let a = pushed_feature(&sb);
        // The remote merged the branch; the local `main` of `a` never moves.
        let origin = sb.p("origin.git");
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "b"]);
        let b = sb.p("b");
        sb.g(&b, &["merge", "-q", "--ff-only", "origin/feature"]);
        sb.g(&b, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["fetch", "-q", "origin"]);
        assert_ne!(
            sb.g(&a, &["rev-parse", "main"]),
            sb.g(&a, &["rev-parse", "origin/main"]),
            "setup: local main must lag"
        );

        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
        assert_eq!(r.target.unwrap().reference, "refs/remotes/origin/main");
    }

    #[test]
    fn without_origin_head_the_target_falls_back_to_origin_main_then_local() {
        let sb = Sandbox::new("no-origin-head");
        let a = pushed_feature(&sb);
        sb.g(&a, &["remote", "set-head", "origin", "--delete"]);
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.target.unwrap().reference, "refs/remotes/origin/main");
        sb.g(&a, &["remote", "remove", "origin"]);
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.target.unwrap().reference, "refs/heads/main");
    }

    #[test]
    fn a_squash_merged_branch_with_its_upstream_gone_counts_as_integrated_when_asked() {
        let sb = Sandbox::new("gone");
        let a = pushed_feature(&sb);
        squash_on_origin(&sb, "feature");
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);
        assert!(sb.g(&a, &["branch", "-vv"]).contains(": gone]"));

        // Plain ancestry cannot see a squash.
        let plain = assess(&sb.git(), &fresh(&a, "refs/heads/feature"));
        assert_eq!(plain.verdict, MergeVerdict::NotConfirmed);

        let req = fresh(&a, "refs/heads/feature").with_gone_upstream_evidence(true);
        let r = assess(&sb.git(), &req);
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
        assert!(r.notes.contains(&Note::IntegratedAfterUpstreamGone));
        assert!(!r.notes.contains(&Note::IdentityMayChange));
        assert_eq!(r.branch_history, BranchHistory::Advanced);
        assert_eq!(r.target.unwrap().reference, "refs/remotes/origin/main");
    }

    #[test]
    fn a_rebase_merged_branch_with_its_upstream_gone_counts_as_integrated() {
        let sb = Sandbox::new("gone-rebase");
        let a = pushed_feature(&sb);
        let b_dir = sb.p("b");
        sb.g(
            &sb.root,
            &["clone", "-q", sb.p("origin.git").to_str().unwrap(), "b"],
        );
        // Main moves on, then the feature commit is cherry-picked (a rebase merge).
        sb.commit(&b_dir, "other.txt", "other");
        sb.g(&b_dir, &["fetch", "-q", "origin"]);
        sb.g(&b_dir, &["cherry-pick", "origin/feature"]);
        sb.g(&b_dir, &["push", "-q", "origin", "main"]);
        sb.g(&b_dir, &["push", "-q", "origin", "--delete", "feature"]);
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);

        let req = fresh(&a, "refs/heads/feature").with_gone_upstream_evidence(true);
        let r = assess(&sb.git(), &req);
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
    }

    #[test]
    fn an_unpushed_commit_keeps_a_gone_upstream_branch_unconfirmed() {
        let sb = Sandbox::new("gone-unpushed");
        let a = pushed_feature(&sb);
        squash_on_origin(&sb, "feature");
        // Work that was never pushed, so the squash does not contain it.
        sb.commit(&a, "late.txt", "late work");
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);
        assert!(sb.g(&a, &["branch", "-vv"]).contains(": gone]"));

        let req = fresh(&a, "refs/heads/feature").with_gone_upstream_evidence(true);
        let r = assess(&sb.git(), &req);
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        assert!(!r.notes.contains(&Note::IntegratedAfterUpstreamGone));
    }

    #[test]
    fn a_branch_whose_upstream_still_exists_is_not_integrated_by_that_rule() {
        let sb = Sandbox::new("not-gone");
        let a = pushed_feature(&sb);
        // Squash merged, but the remote branch was not deleted.
        let origin = sb.p("origin.git");
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "b"]);
        let b = sb.p("b");
        sb.g(&b, &["merge", "-q", "--squash", "origin/feature"]);
        sb.g(&b, &["commit", "-q", "-m", "squash"]);
        sb.g(&b, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);

        let req = fresh(&a, "refs/heads/feature").with_gone_upstream_evidence(true);
        assert_eq!(assess(&sb.git(), &req).verdict, MergeVerdict::NotConfirmed);
    }

    #[test]
    fn a_branch_that_was_never_pushed_is_not_integrated_by_that_rule() {
        let sb = Sandbox::new("never-pushed");
        let a = sb.with_origin();
        sb.g(&a, &["checkout", "-q", "-b", "local-only"]);
        sb.commit(&a, "l.txt", "local");
        let req = fresh(&a, "refs/heads/local-only").with_gone_upstream_evidence(true);
        assert_eq!(assess(&sb.git(), &req).verdict, MergeVerdict::NotConfirmed);
    }

    #[test]
    fn a_stale_target_stays_unknown_even_with_a_gone_upstream() {
        let sb = Sandbox::new("gone-stale");
        let a = pushed_feature(&sb);
        squash_on_origin(&sb, "feature");
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);
        let later = SystemTime::now() + 30 * DAY;
        let req = fresh(&a, "refs/heads/feature")
            .with_gone_upstream_evidence(true)
            .with_now(later);
        assert_eq!(assess(&sb.git(), &req).verdict, MergeVerdict::Unknown);
    }

    /// Rewrites every timestamp in a reflog file to `secs` since the epoch.
    fn set_reflog_time(path: &Path, secs: u64) {
        let text = fs::read_to_string(path).unwrap();
        let mut rewritten = String::new();
        for line in text.lines() {
            let (prefix, message) = match line.split_once('\t') {
                Some((prefix, message)) => (prefix, Some(message)),
                None => (line, None),
            };
            let mut fields = prefix.rsplitn(3, ' ');
            let tz = fields.next().expect("reflog timezone");
            let _old = fields.next().expect("reflog timestamp");
            let rest = fields.next().expect("reflog prefix");
            rewritten.push_str(&format!("{rest} {secs} {tz}"));
            if let Some(message) = message {
                rewritten.push('\t');
                rewritten.push_str(message);
            }
            rewritten.push('\n');
        }
        fs::write(path, rewritten).unwrap();
    }

    fn set_mtime(path: &Path, when: SystemTime) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn auto_target_prefers_remote_default_over_origin_main() {
        let sb = Sandbox::new("m1-remote-default");
        let origin = sb.p("origin.git");
        fs::create_dir_all(&origin).unwrap();
        sb.g(&origin, &["init", "-q", "--bare", "-b", "release"]);
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "a"]);
        let a = sb.p("a");
        sb.g(&a, &["checkout", "-q", "-b", "release"]);
        sb.commit(&a, "base.txt", "base");
        sb.g(&a, &["push", "-q", "-u", "origin", "release"]);
        // Make the fallback candidate exist too, so dropping origin/HEAD picks a different ref.
        sb.g(&a, &["branch", "main"]);
        sb.g(&a, &["push", "-q", "origin", "main"]);
        sb.g(&a, &["remote", "set-head", "origin", "release"]);
        sb.g(&a, &["fetch", "-q", "origin"]);
        assert_eq!(
            sb.g(&a, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
            "refs/remotes/origin/release"
        );
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "f.txt", "feature work");

        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        let t = r.target.expect("target resolved from origin/HEAD");
        assert_eq!(t.reference, "refs/remotes/origin/release");
        assert_eq!(t.kind, TargetKind::RemoteTracking);
        assert!(matches!(t.freshness, Freshness::Fetched { .. }));
    }

    #[test]
    fn stale_boundary_is_strictly_longer_than_stale_after() {
        let sb = Sandbox::new("m2-stale-boundary");
        let a = pushed_feature(&sb);
        let base = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(base.verdict, MergeVerdict::NotConfirmed, "{:?}", base.notes);
        let Freshness::Fetched { at, .. } = base.target.unwrap().freshness else {
            panic!("expected fetch evidence");
        };

        // Exactly equal to the limit is still fresh enough to confirm the negative answer.
        let r = assess(
            &sb.git(),
            &fresh(&a, "feature").with_now(at + DEFAULT_STALE_AFTER),
        );
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        assert_eq!(r.notes, vec![Note::IdentityMayChange]);

        // One nanosecond past the limit is stale.
        let r = assess(
            &sb.git(),
            &fresh(&a, "feature").with_now(at + DEFAULT_STALE_AFTER + Duration::from_nanos(1)),
        );
        assert_eq!(r.verdict, MergeVerdict::Unknown, "{:?}", r.notes);
        assert!(
            matches!(
                r.notes.as_slice(),
                [Note::StaleTarget { age }] if *age == DEFAULT_STALE_AFTER + Duration::from_nanos(1)
            ),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn backwards_clock_gives_zero_age_not_stale() {
        let sb = Sandbox::new("m3-clock-backwards");
        let a = pushed_feature(&sb);
        let now = SystemTime::now() - 2 * DAY;
        let r = assess(&sb.git(), &fresh(&a, "feature").with_now(now));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        assert!(
            matches!(
                r.target.unwrap().freshness,
                Freshness::Fetched { age, .. } if age == Duration::ZERO
            ),
            "backwards clock must give age zero"
        );
        assert_eq!(r.notes, vec![Note::IdentityMayChange]);
    }

    #[test]
    fn freshness_takes_newest_of_fetch_head_and_reflog() {
        let month = 30 * DAY;
        let old_secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - month.as_secs();

        // Fresh FETCH_HEAD plus month-old reflogs: the fetch wins.
        let sb = Sandbox::new("m4-fresh-fetch-old-reflog");
        let a = pushed_feature(&sb);
        for name in ["origin/main", "origin/HEAD"] {
            set_reflog_time(&a.join(".git/logs/refs/remotes").join(name), old_secs);
        }
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        let Freshness::Fetched { age, .. } = r.target.unwrap().freshness else {
            panic!("expected fetched");
        };
        assert!(age < DAY, "fresh FETCH_HEAD should win, age {age:?}");

        // Month-old FETCH_HEAD plus a fresh reflog: the reflog wins.
        let sb = Sandbox::new("m4-old-fetch-fresh-reflog");
        let a = pushed_feature(&sb);
        set_mtime(&a.join(".git/FETCH_HEAD"), SystemTime::now() - month);
        let r = assess(&sb.git(), &fresh(&a, "feature"));
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        let Freshness::Fetched { age, .. } = r.target.unwrap().freshness else {
            panic!("expected fetched");
        };
        assert!(age < DAY, "fresh reflog should win, age {age:?}");
    }

    #[test]
    fn branch_history_ignores_non_local_refs() {
        let sb = Sandbox::new("m5-non-local-history");
        let a = sb.with_origin();
        assert!(
            !sb.g(
                &a,
                &["reflog", "show", "--format=%H", "refs/remotes/origin/main"]
            )
            .is_empty(),
            "fixture: remote-tracking ref must have a reflog to reject"
        );
        let r = assess(&sb.git(), &fresh(&a, "origin/main"));
        assert_eq!(r.verdict, MergeVerdict::Included, "{:?}", r.notes);
        assert_eq!(r.branch_history, BranchHistory::Unknown);
    }

    #[test]
    fn a_gone_upstream_branch_with_a_merge_commit_is_not_called_merged() {
        let sb = Sandbox::new("m6-merge-commit-guard");
        let a = sb.with_origin();
        // Branch feature has commit A; branch other has commit B.
        sb.g(&a, &["checkout", "-q", "-b", "feature"]);
        sb.commit(&a, "a.txt", "A");
        sb.g(&a, &["push", "-q", "-u", "origin", "feature"]);
        sb.g(&a, &["checkout", "-q", "-b", "other", "main"]);
        sb.commit(&a, "b.txt", "B");
        sb.g(&a, &["push", "-q", "-u", "origin", "other"]);
        // feature merges other in a merge commit that also adds a file absent from main.
        sb.g(&a, &["checkout", "-q", "feature"]);
        sb.g(&a, &["merge", "--no-commit", "--no-ff", "other"]);
        fs::write(a.join("extra.txt"), "resolution only in the merge commit").unwrap();
        sb.g(&a, &["add", "-A"]);
        sb.g(&a, &["commit", "-q", "-m", "merge other with resolution"]);
        // On origin, main cherry-picks A and B (patch-id twins) and deletes feature.
        let origin = sb.p("origin.git");
        sb.g(&sb.root, &["clone", "-q", origin.to_str().unwrap(), "b"]);
        let b = sb.p("b");
        sb.g(&b, &["cherry-pick", "origin/feature"]);
        sb.g(&b, &["cherry-pick", "origin/other"]);
        sb.g(&b, &["push", "-q", "origin", "main"]);
        sb.g(&b, &["push", "-q", "origin", "--delete", "feature"]);
        sb.g(&b, &["push", "-q", "origin", "--delete", "other"]);
        sb.g(&a, &["fetch", "-q", "--prune", "origin"]);
        assert!(sb.g(&a, &["branch", "-vv"]).contains(": gone]"));

        // Fixture sanity: only the merge commit stops `git cherry` calling it merged.
        let target = sb.g(&a, &["rev-parse", "origin/main"]);
        assert_eq!(
            sb.g(
                &a,
                &[
                    "rev-list",
                    "--merges",
                    "--count",
                    &format!("{target}..feature")
                ]
            ),
            "1"
        );
        let cherry = sb.g(&a, &["cherry", &target, "feature"]);
        assert!(
            !cherry.is_empty() && cherry.lines().all(|l| l.starts_with('-')),
            "{cherry}"
        );

        let req = fresh(&a, "feature").with_gone_upstream_evidence(true);
        let r = assess(&sb.git(), &req);
        assert_eq!(r.verdict, MergeVerdict::NotConfirmed, "{:?}", r.notes);
        assert!(
            !r.notes.contains(&Note::IntegratedAfterUpstreamGone),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn a_git_failure_resolving_a_target_is_not_reported_as_missing() {
        let sb = Sandbox::new("m7-target-git-failure");
        let plain = sb.p("plain");
        fs::create_dir_all(&plain).unwrap();

        let r = assess(&sb.git(), &fresh(&plain, "main"));
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(r.target.is_none());
        assert!(
            matches!(r.notes.as_slice(), [Note::GitFailed { .. }]),
            "{:?}",
            r.notes
        );
        assert!(r.notes[0].explain().contains("Git could not answer"));
        assert!(!r.notes.contains(&Note::NoTarget));

        let r = assess(
            &sb.git(),
            &fresh(&plain, "main").with_target(TargetSpec::Ref("origin/main".into())),
        );
        assert_eq!(r.verdict, MergeVerdict::Unknown);
        assert!(r.target.is_none());
        assert!(
            matches!(r.notes.as_slice(), [Note::GitFailed { .. }]),
            "{:?}",
            r.notes
        );
        assert!(
            !r.notes
                .iter()
                .any(|n| matches!(n, Note::TargetMissing { .. })),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn a_tag_or_bare_commit_target_is_other_not_a_local_branch() {
        let sb = Sandbox::new("m8-other-target");
        let repo = sb.p("r");
        fs::create_dir_all(&repo).unwrap();
        sb.g(&repo, &["init", "-q", "-b", "main"]);
        let base = sb.commit(&repo, "base.txt", "base");
        sb.g(&repo, &["checkout", "-q", "-b", "wip"]);
        sb.commit(&repo, "wip.txt", "wip work");
        sb.g(&repo, &["tag", "v1", "main"]);

        for (name, target) in [("bare commit", base), ("tag", "v1".to_string())] {
            let r = assess(
                &sb.git(),
                &fresh(&repo, "wip").with_target(TargetSpec::Ref(target)),
            );
            assert_eq!(
                r.verdict,
                MergeVerdict::NotConfirmed,
                "{name}: {:?}",
                r.notes
            );
            let t = r
                .target
                .unwrap_or_else(|| panic!("{name}: target resolved"));
            assert_eq!(t.kind, TargetKind::Other, "{name}");
            assert_eq!(t.freshness, Freshness::NotApplicable, "{name}");
            assert_eq!(r.notes, vec![Note::IdentityMayChange], "{name}");
        }
    }

    #[test]
    fn human_age_reads_naturally() {
        assert_eq!(human_age(Duration::from_secs(5)), "less than a minute");
        assert_eq!(human_age(Duration::from_secs(300)), "5 minutes");
        assert_eq!(human_age(Duration::from_secs(7200)), "2 hours");
        assert_eq!(human_age(30 * DAY), "30 days");
    }
}
