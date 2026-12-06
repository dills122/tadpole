//! Per-repository census: sizes, worktrees and eligibility decisions from the
//! real engine (`treepool_core::clone::eligibility::{gather_facts, decide}`).
//!
//! Read-only. Runs against an original repository or a disposable clone; the
//! caller decides which. The report is a JSON object with counts, bytes and
//! labels only.

use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};
use treepool_core::clone::eligibility::{
    decide, gather_facts, AddFlags, Decision, DelegateReason, RepoFacts,
};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateRequest, RepoId, Target};

use crate::gitcmd::{split_nul, Env, GitFailure};

/// What to measure.
pub struct RepoInput<'a> {
    /// Repo number, `R1`, `R2`, ...
    pub id: &'a str,
    /// Class label, for example `npm, mid-size`. Never a repository name.
    pub class: &'a str,
    pub path: &'a Path,
}

pub struct Options {
    /// How many commits of first-parent history to put through the engine
    /// (HEAD first, the rest evenly spread over the last 1,000 commits).
    pub samples: usize,
    /// `Some(home)` for fixtures: Git's global and system config off.
    pub scrub_home: Option<PathBuf>,
}

impl Options {
    pub fn env(&self) -> Env {
        Env {
            scrub_home: self.scrub_home.clone(),
        }
    }

    pub fn core_git(&self) -> Git {
        match &self.scrub_home {
            Some(h) => Git::new().scrubbed(h),
            None => Git::new(),
        }
    }
}

/// Stable short key of a Delegate reason. Variant name only, no payload.
pub fn reason_key(r: &DelegateReason) -> &'static str {
    match r {
        DelegateReason::StaleFacts => "StaleFacts",
        DelegateReason::ForceFlag => "ForceFlag",
        DelegateReason::ResetBranchFlag => "ResetBranchFlag",
        DelegateReason::OrphanFlag => "OrphanFlag",
        DelegateReason::NoCheckoutFlag => "NoCheckoutFlag",
        DelegateReason::SparseCheckout => "SparseCheckout",
        DelegateReason::PartialClone => "PartialClone",
        DelegateReason::Submodules { .. } => "Submodules",
        DelegateReason::TransformingAttributes { .. } => "TransformingAttributes",
        DelegateReason::TransformingConfig(_) => "TransformingConfig",
        DelegateReason::PostCheckoutHook => "PostCheckoutHook",
        DelegateReason::HooksUnresolved => "HooksUnresolved",
    }
}

/// `Eligible` or `Delegate:<Reason>`.
pub fn decision_key(d: &Decision) -> String {
    match d {
        Decision::Eligible { .. } => "Eligible".to_string(),
        Decision::Delegate { reason } => format!("Delegate:{}", reason_key(reason)),
    }
}

/// Runs the real engine on `commit` of the repository around `path`.
pub fn decide_at(
    git: &Git,
    path: &Path,
    commit: &CommitId,
) -> Result<(RepoFacts, Decision), String> {
    let facts = gather_facts(git, path, commit, AddFlags::default())
        .map_err(|e| format!("gather_facts failed: {}", first_word(&e.to_string())))?;
    let req = CreateRequest {
        repo: RepoId::new("census"),
        // Never created: the engine is pure and only reads the request's target.
        worktree_path: PathBuf::from("/nonexistent/census-never-created"),
        target: Target::Detached(commit.clone()),
    };
    let d = decide(&req, &facts);
    Ok((facts, d))
}

fn first_word(s: &str) -> String {
    // Errors from the inspector can quote a path; keep only the leading words
    // that name the failing subcommand.
    s.split_whitespace().take(3).collect::<Vec<_>>().join(" ")
}

fn fail(e: GitFailure) -> String {
    e.to_string()
}

/// One entry of `git ls-tree -r -l`: type, mode and size.
struct SizedEntry {
    kind: String,
    mode: u32,
    size: u64,
}

fn ls_tree_sizes(env: &Env, cwd: &Path, rev: &str) -> Result<HashMap<PathBuf, SizedEntry>, String> {
    use std::os::unix::ffi::OsStrExt;
    let out = env
        .out(cwd, &["ls-tree", "-r", "-l", "-z", "--full-tree", rev])
        .map_err(fail)?;
    let mut map = HashMap::new();
    for rec in split_nul(&out) {
        let tab = rec
            .iter()
            .position(|b| *b == b'\t')
            .ok_or("ls-tree record without tab")?;
        let meta = String::from_utf8_lossy(&rec[..tab]).to_string();
        let mut it = meta.split_whitespace();
        let (mode, kind, _oid, size) = match (it.next(), it.next(), it.next(), it.next()) {
            (Some(m), Some(k), Some(o), Some(s)) => (m, k, o, s),
            _ => return Err("ls-tree record header".into()),
        };
        let size = size.parse::<u64>().unwrap_or(0); // "-" for gitlinks
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&rec[tab + 1..]));
        map.insert(
            path,
            SizedEntry {
                kind: kind.to_string(),
                mode: u32::from_str_radix(mode, 8).unwrap_or(0),
                size,
            },
        );
    }
    Ok(map)
}

/// Up to `n` commits: HEAD first, then evenly spread over the first-parent
/// history (at most the last 1,000 commits).
fn sample_commits(env: &Env, cwd: &Path, n: usize) -> Result<Vec<CommitId>, String> {
    let out = env
        .out(cwd, &["rev-list", "--first-parent", "-n", "1000", "HEAD"])
        .map_err(fail)?;
    let all: Vec<String> = String::from_utf8_lossy(&out)
        .lines()
        .map(str::to_string)
        .collect();
    if all.is_empty() {
        return Err("no commits".into());
    }
    let n = n.max(1).min(all.len());
    let mut picked: Vec<usize> = (0..n)
        .map(|i| {
            if n == 1 {
                0
            } else {
                i * (all.len() - 1) / (n - 1)
            }
        })
        .collect();
    picked.dedup();
    Ok(picked.into_iter().map(|i| CommitId::new(&all[i])).collect())
}

/// Ignored, untracked-by-design files: count, apparent bytes, allocated bytes.
fn ignored_totals(env: &Env, cwd: &Path) -> Result<(u64, u64, u64, u64), String> {
    use std::os::unix::ffi::OsStrExt;
    let out = env
        .out(
            cwd,
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
            ],
        )
        .map_err(fail)?;
    let (mut files, mut bytes, mut alloc, mut other) = (0u64, 0u64, 0u64, 0u64);
    for rec in split_nul(&out) {
        let p = cwd.join(std::ffi::OsStr::from_bytes(rec));
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_file() => {
                files += 1;
                bytes += m.len();
                alloc += m.blocks() * 512;
            }
            _ => other += 1,
        }
    }
    Ok((files, bytes, alloc, other))
}

fn hooks_path_class(v: Option<&str>) -> &'static str {
    match v {
        None => "none",
        Some("") => "empty",
        Some(p) if p.starts_with('/') => "absolute",
        Some(p) if p == "~" || p.starts_with("~/") => "home",
        Some(_) => "relative",
    }
}

/// Executable hook files in the hooks directory of the invoking worktree, and
/// whether one of them is `post-checkout`. Names are never reported.
fn invoking_worktree_hooks(dir: &Path) -> Value {
    use std::os::unix::fs::PermissionsExt;
    let (mut executables, mut post_checkout) = (0u64, false);
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.ends_with(".sample") {
                continue;
            }
            if std::fs::metadata(e.path())
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            {
                executables += 1;
                post_checkout |= name == "post-checkout";
            }
        }
    }
    json!({ "executables": executables, "post_checkout": post_checkout })
}

/// The census of one repository.
pub fn census(input: &RepoInput, opts: &Options) -> Result<Value, String> {
    let started = Instant::now();
    let env = opts.env();
    let git = opts.core_git();
    let path = input.path;

    let commits = sample_commits(&env, path, opts.samples)?;
    let head = &commits[0];

    // Sizes at HEAD.
    let sized = ls_tree_sizes(&env, path, head.as_str())?;
    let (mut files, mut bytes, mut symlinks_n, mut submodules) = (0u64, 0u64, 0u64, 0u64);
    for e in sized.values() {
        match e.kind.as_str() {
            "blob" => {
                files += 1;
                bytes += e.size;
                if e.mode == 0o120000 {
                    symlinks_n += 1;
                }
            }
            "commit" => submodules += 1,
            _ => {}
        }
    }
    let (ignored_files, ignored_bytes, ignored_alloc, ignored_other) = ignored_totals(&env, path)?;

    // Worktrees.
    let wts = git
        .worktree_list(path)
        .map_err(|e| format!("worktree list failed: {}", first_word(&e.to_string())))?;
    let extra = wts.len().saturating_sub(1);
    let prunable = wts.iter().skip(1).filter(|w| w.prunable.is_some()).count();
    let locked = wts.iter().skip(1).filter(|w| w.locked.is_some()).count();

    // Engine across the sampled commits.
    let mut decisions: BTreeMap<String, u64> = BTreeMap::new();
    let mut head_key = String::new();
    let mut head_facts: Option<RepoFacts> = None;
    let mut delegates = 0u64;
    for (i, c) in commits.iter().enumerate() {
        let (facts, d) = decide_at(&git, path, c)?;
        let key = decision_key(&d);
        if key != "Eligible" {
            delegates += 1;
        }
        *decisions.entry(key.clone()).or_default() += 1;
        if i == 0 {
            head_key = key;
            head_facts = Some(facts);
        }
    }
    let facts = head_facts.expect("at least one commit");
    // `files` above also contains symlinks and the executable bit; the engine's
    // clone set is the regular files only.
    let clone_set_files = facts.files.len() as u64;
    let clone_set_bytes: u64 = facts
        .files
        .iter()
        .map(|f| sized.get(&f.path).map_or(0, |e| e.size))
        .sum();
    let transforming_bytes: u64 = facts
        .transforming_paths
        .iter()
        .map(|p| sized.get(p).map_or(0, |e| e.size))
        .sum();
    let hooks_value = git
        .effective_config(path)
        .ok()
        .and_then(|c| c.get_str("core.hooksPath").map(str::to_string));
    let hooks_path = if git.effective_config(path).is_ok() {
        hooks_path_class(hooks_value.as_deref()).to_string()
    } else {
        "unknown".to_string()
    };
    // Git resolves a relative core.hooksPath from the top of the worktree it is
    // invoked in (measured in `claims`), so look at what that worktree holds.
    let invoking_hooks = if hooks_path == "relative" {
        git.repo_paths(path)
            .ok()
            .and_then(|rp| rp.toplevel)
            .zip(hooks_value.as_deref())
            .map(|(top, rel)| invoking_worktree_hooks(&top.join(rel)))
    } else {
        None
    };

    let cfg: Vec<String> = facts
        .config_transforms
        .iter()
        .map(|c| format!("{c:?}"))
        .collect();
    Ok(json!({
        "id": input.id,
        "class": input.class,
        "kind": "census",
        "tracked_files": files,
        "tracked_bytes_t": bytes,
        "regular_files_in_clone_set": clone_set_files,
        "clone_set_bytes": clone_set_bytes,
        "symlinks": symlinks_n,
        "submodules": submodules,
        "ignored_files": ignored_files,
        "ignored_bytes_g": ignored_bytes,
        "ignored_alloc_bytes": ignored_alloc,
        "ignored_non_regular": ignored_other,
        "worktrees_extra": extra,
        "worktrees_prunable": prunable,
        "worktrees_locked": locked,
        "hooks_path": hooks_path,
        "enabled_hooks_head": facts.enabled_hooks,
        "hooks_unresolved": facts.hooks_unresolved,
        "relative_hooks_dir_in_invoking_worktree": invoking_hooks,
        "config_transforms": cfg,
        "sparse": facts.sparse_checkout,
        "partial_clone": facts.partial_clone,
        "samples": commits.len(),
        "decisions": decisions,
        "delegate_rate": delegates as f64 / commits.len() as f64,
        "head_decision": head_key,
        "transforming_paths_head": facts.transforming_paths.len(),
        "transforming_bytes_head": transforming_bytes,
        "transforming_share_of_t": if bytes == 0 { 0.0 } else { transforming_bytes as f64 / bytes as f64 },
        "seconds": started.elapsed().as_secs_f64(),
    }))
}
