//! CORPUS-1: the real engine run over one real repository (docs/spikes/corpus).
//!
//! A correctness and tracked-file-space census. It makes no timing claim and
//! records no timings. It never installs or builds anything.
//!
//! One repository per run. `scripts/corpus-run.sh` (through
//! `scripts/corpus-fetch.sh`) puts a full clone, pinned to the manifest SHA,
//! inside a fresh isolated APFS image and runs the ignored test
//! [`census_one`] with:
//!
//! - `TREEPOOL_CORPUS_SRC`: the clone inside the image,
//! - `TREEPOOL_CORPUS_NAME`, `TREEPOOL_CORPUS_SHA`, `TREEPOOL_CORPUS_SET`,
//! - `TREEPOOL_CORPUS_OUT`: a directory that receives `engine.jsonl`,
//! - `TREEPOOL_CORPUS_ROW=partial` for the blobless-clone row (eligibility only).
//!
//! Per repository it records
//!
//! 1. what the real engine decides for a worktree request (`gather_facts` and
//!    `decide`, then the real `CloneBackend::create` through [`CloneArm`]),
//!    with the typed delegate reason;
//! 2. for an eligible repository: five worktrees on each arm (the clone
//!    backend, plain `git worktree add`, same branch names, each arm in its
//!    own local copy of the clone so the arms cannot share anything), the
//!    oracle comparison of the first three (tree bytes, modes, index, status,
//!    HEAD, no stray files) and `git status` clean in all five;
//! 3. the physical cost of the five added worktrees per arm: free-space delta
//!    of the image and the extent measure (E24 oracle) of tracked files,
//!    with the 64 MiB floor stated;
//! 4. tracked file count and bytes, tracked `node_modules` or build output,
//!    heavy directories the root `.gitignore` names.
//!
//! ANY parity mismatch is stored in full under `"parity": "MISMATCH"` with
//! the differing paths and the run stops that repository; the driver script
//! stops too. Nothing here weakens or skips a check.
//!
//! Default tests below run the same code on generated fixtures inside an
//! isolated image (skipped loudly when `hdiutil` cannot attach one, unless
//! `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};
use treepool_conformance::clone_arm::{AddResult, CloneArm};
use treepool_conformance::oracle::{self, Snapshot};
use treepool_conformance::physical::cohort;
use treepool_conformance::runner::PlainGit;
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::CreateOptions;
use treepool_core::clone::eligibility::{decide, gather_facts, AddFlags, Decision};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateOutcome, CreateRequest, RepoId, Target};

const MIB: u64 = 1024 * 1024;
/// 64 MiB, decided 2026-12-06 [S88]: a gap between the arms below this is not
/// quoted as a saving.
const NOISE_FLOOR_BYTES: u64 = 64 * MIB;
/// Worktrees added per arm.
const WORKTREES: usize = 5;
/// Worktrees compared with the full oracle.
const ORACLE_COMPARED: usize = 3;

// ---------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------

/// What `git ls-tree -r -l -z HEAD` says about a commit.
#[derive(Debug, Default, PartialEq, Eq)]
struct TreeStats {
    files: u64,
    bytes: u64,
    symlinks: u64,
    gitlinks: u64,
    executables: u64,
    node_modules_files: u64,
    /// Files under a top-level build-output directory, by directory.
    build_dir_files: BTreeMap<String, u64>,
    largest_bytes: u64,
    largest_path: String,
}

const BUILD_DIRS: [&str; 6] = ["dist", "build", "out", ".next", "coverage", "target"];

fn tree_stats(ls_tree_z: &[u8]) -> TreeStats {
    let mut s = TreeStats::default();
    for rec in ls_tree_z.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let text = String::from_utf8_lossy(rec);
        let Some((meta, path)) = text.split_once('\t') else {
            continue;
        };
        let mut f = meta.split_whitespace();
        let (mode, kind, _sha, size) = (f.next(), f.next(), f.next(), f.next());
        match (kind, mode) {
            (Some("commit"), _) => s.gitlinks += 1,
            (Some("blob"), Some("120000")) => s.symlinks += 1,
            (Some("blob"), _) => {
                let n = size.and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                s.files += 1;
                s.bytes += n;
                if mode == Some("100755") {
                    s.executables += 1;
                }
                if n > s.largest_bytes {
                    s.largest_bytes = n;
                    s.largest_path = path.to_string();
                }
                if path.starts_with("node_modules/") || path.contains("/node_modules/") {
                    s.node_modules_files += 1;
                }
                if let Some(top) = path.split('/').next() {
                    if path.contains('/') && BUILD_DIRS.contains(&top) {
                        *s.build_dir_files.entry(top.to_string()).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
    s
}

/// Heavy directories a `.gitignore` names, by the pattern text.
fn ignored_heavy(gitignore: &str) -> Vec<String> {
    const HEAVY: [&str; 14] = [
        "node_modules",
        "dist",
        "build",
        "out",
        ".next",
        ".nuxt",
        "coverage",
        "target",
        ".cache",
        ".turbo",
        ".angular",
        ".nx",
        ".parcel-cache",
        ".yarn",
    ];
    let mut found = BTreeSet::new();
    for line in gitignore.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with('!') {
            continue;
        }
        let bare = l
            .trim_matches('/')
            .trim_start_matches("**/")
            .trim_end_matches("/*");
        let bare = bare.trim_end_matches('/');
        if HEAVY.contains(&bare) {
            found.insert(bare.to_string());
        }
    }
    found.into_iter().collect()
}

/// The variant name of a payload-free reason, never a message.
fn reason_key(reason: impl std::fmt::Debug) -> String {
    format!("{reason:?}")
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Removes every secret (a path) from text before it is stored.
fn scrub(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for s in secrets {
        if s.len() >= 3 {
            out = out.replace(s.as_str(), "<img>");
        }
    }
    out.chars().take(300).collect()
}

fn first<T: Clone>(v: &[T], n: usize) -> Vec<T> {
    v.iter().take(n).cloned().collect()
}

/// Every difference between two oracle snapshots, as raw evidence: the fields
/// that differ and up to `cap` paths or lines for each. Allocation is a
/// measurement, not a contract, and is left out as everywhere else.
fn snapshot_diff(a: &Snapshot, b: &Snapshot, cap: usize) -> Value {
    let map_diff = |x: &BTreeMap<String, String>, y: &BTreeMap<String, String>| -> Vec<Value> {
        let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
        keys.into_iter()
            .filter(|k| x.get(*k) != y.get(*k))
            .take(cap)
            .map(|k| json!({"path": k, "plain": x.get(k), "clone": y.get(k)}))
            .collect()
    };
    let list_diff = |x: &[String], y: &[String]| -> Value {
        let xs: BTreeSet<&String> = x.iter().collect();
        let ys: BTreeSet<&String> = y.iter().collect();
        json!({
            "only_plain": xs.difference(&ys).take(cap).collect::<Vec<_>>(),
            "only_clone": ys.difference(&xs).take(cap).collect::<Vec<_>>(),
        })
    };
    let fields: Vec<&str> = a
        .changed_fields(b)
        .into_iter()
        .filter(|f| *f != "allocation")
        .collect();
    json!({
        "fields": fields,
        "bytes": map_diff(&a.bytes, &b.bytes),
        "modes": map_diff(&a.modes, &b.modes),
        "index": list_diff(&a.index, &b.index),
        "status": list_diff(&a.status, &b.status),
        "head": [a.head, b.head],
        "branch": [a.branch, b.branch],
        "staged_diff_entries": list_diff(&a.staged_diff.entries, &b.staged_diff.entries),
        "unstaged_diff_entries": list_diff(&a.unstaged_diff.entries, &b.unstaged_diff.entries),
    })
}

// ---------------------------------------------------------------------------
// Git and volume plumbing
// ---------------------------------------------------------------------------

/// A scrubbed Git run: no user or system configuration, a scratch `HOME`, no
/// prompts, no credential helper (clones were already done by the driver).
fn git_run(home: &Path, cwd: &Path, args: &[&str]) -> Result<String, String> {
    git_bytes(home, cwd, args).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn git_bytes(home: &Path, cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_PAGER", "cat")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_AUTHOR_NAME", "Treepool Corpus")
        .env("GIT_AUTHOR_EMAIL", "corpus@example.invalid")
        .env("GIT_COMMITTER_NAME", "Treepool Corpus")
        .env("GIT_COMMITTER_EMAIL", "corpus@example.invalid")
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "git {} failed ({}): {}",
            args.first().copied().unwrap_or(""),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Free bytes of the volume holding `mount` once two readings in a row agree
/// (at most 20 reads, 100 ms apart), after flushing writes. The caller
/// subtracts signed.
fn settled_free(mount: &Path) -> Option<u64> {
    let read = |mount: &Path| -> Option<u64> {
        // SAFETY: sync takes no arguments.
        unsafe { libc::sync() };
        if let Ok(dir) = fs::File::open(mount) {
            use std::os::fd::AsRawFd;
            // SAFETY: valid descriptor; F_FULLFSYNC takes no argument.
            unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_FULLFSYNC) };
        }
        oracle::volume_free_bytes(mount).ok()
    };
    let mut last = read(mount)?;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        let now = read(mount)?;
        if now == last {
            break;
        }
        last = now;
    }
    Some(last)
}

fn request(repo: &Path, head: &str, to: PathBuf, branch: &str) -> CreateRequest {
    CreateRequest {
        repo: RepoId::new(repo.to_string_lossy()),
        worktree_path: to,
        target: Target::NewBranch {
            name: branch.into(),
            at: CommitId::new(head.to_string()),
        },
    }
}

/// Tracked regular files of a checkout, relative, from its own index.
fn tracked_rel(home: &Path, tree: &Path) -> Vec<String> {
    git_run(home, tree, &["ls-files", "-z"])
        .map(|l| {
            l.split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn existing(tree: &Path, rel: &[String]) -> Vec<PathBuf> {
    rel.iter()
        .map(|p| tree.join(p))
        .filter(|p| fs::symlink_metadata(p).is_ok())
        .collect()
}

fn status_clean(home: &Path, tree: &Path) -> bool {
    git_run(home, tree, &["status", "--porcelain"])
        .map(|s| s.trim().is_empty())
        .unwrap_or(false)
}

/// Physical bytes the tracked files of every listed tree occupy, by the
/// extent oracle, or `None` when it cannot be measured.
fn extent_bytes(files: &[PathBuf]) -> Option<(u64, usize)> {
    cohort(files)
        .ok()
        .map(|c| (c.distinct_bytes, c.unmeasurable.len()))
}

// ---------------------------------------------------------------------------
// The census of one repository
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    /// Full clone: eligibility, parity and space.
    Full,
    /// Blobless clone: eligibility only, nothing is created.
    Partial,
}

struct Job<'a> {
    name: &'a str,
    set: &'a str,
    expected_sha: Option<&'a str>,
    /// The clone inside the image.
    src: &'a Path,
    row: Row,
}

fn census(job: &Job) -> Value {
    let src = job.src;
    let mount = src
        .parent()
        .expect("clone sits inside the image")
        .to_path_buf();
    let home = mount.join("home");
    fs::create_dir_all(&home).expect("scratch HOME inside the image");
    let secrets = vec![mount.to_string_lossy().into_owned()];
    let err = |e: String| scrub(&e, &secrets);

    let mut rec = json!({
        "record": "census",
        "name": job.name,
        "set": job.set,
        "row": if job.row == Row::Full { "full" } else { "partial" },
    });
    let put = |rec: &mut Value, k: &str, v: Value| rec[k] = v;

    let head = match git_run(&home, src, &["rev-parse", "HEAD"]) {
        Ok(h) => h.trim().to_string(),
        Err(e) => {
            put(&mut rec, "stage", json!("head"));
            put(&mut rec, "error", json!(err(e)));
            return rec;
        }
    };
    put(&mut rec, "head", json!(head));
    put(
        &mut rec,
        "pin_ok",
        json!(job.expected_sha.is_none_or(|s| s == head)),
    );

    // Tracked facts.
    let stats = git_bytes(&home, src, &["ls-tree", "-r", "-l", "-z", "HEAD"])
        .map(|b| tree_stats(&b))
        .unwrap_or_default();
    let gitignore = git_run(&home, src, &["show", "HEAD:.gitignore"]).unwrap_or_default();
    let store_kib: u64 = git_run(&home, src, &["count-objects", "-v"])
        .map(|c| {
            c.lines()
                .filter_map(|l| l.split_once(':'))
                .filter(|(k, _)| *k == "size" || *k == "size-pack")
                .filter_map(|(_, v)| v.trim().parse::<u64>().ok())
                .sum()
        })
        .unwrap_or(0);
    put(
        &mut rec,
        "tracked",
        json!({
            "files": stats.files,
            "bytes": stats.bytes,
            "symlinks": stats.symlinks,
            "gitlinks": stats.gitlinks,
            "executables": stats.executables,
            "node_modules_files": stats.node_modules_files,
            "build_dir_files": stats.build_dir_files,
            "largest_file_bytes": stats.largest_bytes,
            "largest_file": stats.largest_path,
            "git_store_bytes": store_kib * 1024,
            "gitignore_heavy_dirs": ignored_heavy(&gitignore),
        }),
    );

    // 1. Eligibility facts and the pure decision, straight from the engine.
    let git = Git::new().scrubbed(&home);
    let commit = CommitId::new(head.clone());
    let probe_req = request(
        src,
        &head,
        mount.join("probe-never-created"),
        "corpus-probe",
    );
    let decision_kind: Option<String> = match gather_facts(&git, src, &commit, AddFlags::default())
    {
        Ok(facts) => {
            put(
                &mut rec,
                "facts",
                json!({
                    "regular_files": facts.files.len(),
                    "submodules": facts.submodules.len(),
                    "submodule_paths": first(&facts.submodules.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(), 5),
                    "transforming_paths": facts.transforming_paths.len(),
                    "transforming_sample": first(&facts.transforming_paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(), 5),
                    "config_transforms": facts.config_transforms.iter().map(reason_key).collect::<Vec<_>>(),
                    "sparse_checkout": facts.sparse_checkout,
                    "partial_clone": facts.partial_clone,
                    "enabled_hooks": facts.enabled_hooks,
                    "hooks_unresolved": facts.hooks_unresolved,
                }),
            );
            match decide(&probe_req, &facts) {
                Decision::Eligible { clone_set } => {
                    put(
                        &mut rec,
                        "decide",
                        json!({"result": "eligible", "clone_set": clone_set.len()}),
                    );
                    None
                }
                Decision::Delegate { reason } => {
                    let kind = reason_key(reason.kind());
                    put(
                        &mut rec,
                        "decide",
                        json!({"result": "delegate", "reason": kind, "detail": reason.to_string()}),
                    );
                    Some(kind)
                }
            }
        }
        Err(e) => {
            put(
                &mut rec,
                "decide",
                json!({"result": "delegate", "reason": "FactsUnavailable", "detail": err(e.to_string())}),
            );
            Some("FactsUnavailable".to_string())
        }
    };

    if job.row == Row::Partial {
        // Nothing is created for the blobless row; the engine is asked once.
        let arm = CloneArm::new();
        let req = request(src, &head, mount.join("wt-partial").join("w0"), "corpus-0");
        fs::create_dir_all(mount.join("wt-partial")).ok();
        let d = match arm.add(&req, &CreateOptions::default()) {
            AddResult::Created(_) => json!({"result": "created"}),
            AddResult::Delegated(r) => json!({"result": "delegated", "reason": reason_key(r)}),
            AddResult::Refused(e) => json!({"result": "refused", "error": err(e.to_string())}),
        };
        put(&mut rec, "engine", d);
        return rec;
    }

    // 2. Arms: a local copy of the clone per arm.
    let need = 2 * (store_kib * 1024 + stats.bytes) + 2 * WORKTREES as u64 * stats.bytes + 64 * MIB;
    let free = settled_free(&mount).unwrap_or(0);
    if free < need {
        put(&mut rec, "skipped", json!("space-guard"));
        put(&mut rec, "space_guard", json!({"free": free, "need": need}));
        return rec;
    }
    let mut arms: Vec<(&str, PathBuf)> = Vec::new();
    for arm_name in ["clone", "plain"] {
        let dir = mount.join(format!("arm-{arm_name}"));
        let r = git_run(
            &home,
            &mount,
            &[
                "clone",
                "--local",
                "--no-hardlinks",
                "--quiet",
                &src.to_string_lossy(),
                &dir.to_string_lossy(),
            ],
        );
        match r {
            Ok(_) => arms.push((arm_name, dir)),
            Err(e) => {
                put(&mut rec, "skipped", json!("arm-copy"));
                put(&mut rec, "error", json!(err(e)));
                return rec;
            }
        }
    }
    let arm_repo = |n: &str| arms.iter().find(|a| a.0 == n).expect("arm").1.clone();

    // Real engine through the clone arm: the first request is the decision.
    let clone_repo = arm_repo("clone");
    let engine = CloneArm::new();
    let clone_tracked = tracked_rel(&home, &clone_repo);
    let clone_main = existing(&clone_repo, &clone_tracked);
    let clone_base_free = settled_free(&mount);
    let clone_base_extent = extent_bytes(&clone_main);
    let mut clone_wts: Vec<PathBuf> = Vec::new();
    let mut clone_decisions: Vec<Value> = Vec::new();
    for i in 0..WORKTREES {
        let to = mount.join("wt-clone").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = request(&clone_repo, &head, to.clone(), &format!("corpus-{i}"));
        match engine.add(&req, &CreateOptions::default()) {
            AddResult::Created(_) => {
                clone_decisions.push(json!({"result": "created"}));
                clone_wts.push(to);
            }
            AddResult::Delegated(r) => {
                clone_decisions.push(json!({"result": "delegated", "reason": reason_key(r)}));
                break;
            }
            AddResult::Refused(e) => {
                clone_decisions.push(json!({"result": "refused", "error": err(e.to_string())}));
                break;
            }
        }
    }
    let engine_first = clone_decisions.first().cloned().unwrap_or(Value::Null);
    put(&mut rec, "engine", engine_first.clone());
    let engine_kind = engine_first["reason"].as_str().map(str::to_string);
    put(
        &mut rec,
        "engine_agrees_with_decide",
        json!(match (&decision_kind, engine_first["result"].as_str()) {
            (None, Some("created")) => true,
            (Some(k), Some("delegated")) => engine_kind.as_deref() == Some(k.as_str()),
            // The engine may add reasons decide() cannot see (volume, source).
            _ => false,
        }),
    );
    if clone_wts.is_empty() {
        return rec;
    }
    put(&mut rec, "clone_decisions", json!(clone_decisions));

    // Space, clone arm.
    let clone_after_free = settled_free(&mount);
    let mut all = clone_main.clone();
    let rel = tracked_rel(&home, &clone_repo);
    for w in &clone_wts {
        all.extend(existing(w, &rel));
    }
    let clone_after_extent = extent_bytes(&all);
    let clone_space = space_reading(
        clone_base_free,
        clone_after_free,
        clone_base_extent,
        clone_after_extent,
    );
    let clone_clean = clone_wts.iter().filter(|w| status_clean(&home, w)).count();

    // Plain arm, same requests.
    let plain_repo = arm_repo("plain");
    let plain_tracked = tracked_rel(&home, &plain_repo);
    let plain_main = existing(&plain_repo, &plain_tracked);
    let plain_base_free = settled_free(&mount);
    let plain_base_extent = extent_bytes(&plain_main);
    let mut plain_wts: Vec<PathBuf> = Vec::new();
    let mut plain_failures: Vec<Value> = Vec::new();
    for i in 0..WORKTREES {
        let to = mount.join("wt-plain").join(format!("w{i}"));
        fs::create_dir_all(to.parent().expect("parent")).ok();
        let req = request(&plain_repo, &head, to.clone(), &format!("corpus-{i}"));
        match PlainGit.create_view(&req) {
            Ok(CreateOutcome::Created(_)) => plain_wts.push(to),
            other => plain_failures.push(json!(err(format!("{other:?}")))),
        }
    }
    let plain_after_free = settled_free(&mount);
    let mut all = plain_main.clone();
    let rel = tracked_rel(&home, &plain_repo);
    for w in &plain_wts {
        all.extend(existing(w, &rel));
    }
    let plain_after_extent = extent_bytes(&all);
    let plain_space = space_reading(
        plain_base_free,
        plain_after_free,
        plain_base_extent,
        plain_after_extent,
    );
    let plain_clean = plain_wts.iter().filter(|w| status_clean(&home, w)).count();

    let gap_free = plain_space["free_delta_bytes"]
        .as_i64()
        .zip(clone_space["free_delta_bytes"].as_i64())
        .map(|(p, c)| p - c);
    let gap_extent = plain_space["added_extent_bytes"]
        .as_i64()
        .zip(clone_space["added_extent_bytes"].as_i64())
        .map(|(p, c)| p - c);
    put(
        &mut rec,
        "space",
        json!({
            "worktrees": WORKTREES,
            "plain": plain_space,
            "clone": clone_space,
            "gap_free_delta_bytes": gap_free,
            "gap_extent_bytes": gap_extent,
            "floor_bytes": NOISE_FLOOR_BYTES,
            "gap_free_above_floor": gap_free.is_some_and(|g| g.unsigned_abs() >= NOISE_FLOOR_BYTES),
            "gap_extent_above_floor": gap_extent.is_some_and(|g| g.unsigned_abs() >= NOISE_FLOOR_BYTES),
        }),
    );
    put(
        &mut rec,
        "created",
        json!({"clone": clone_wts.len(), "plain": plain_wts.len(), "plain_failures": plain_failures}),
    );
    put(
        &mut rec,
        "status_clean",
        json!({"clone": clone_clean, "plain": plain_clean}),
    );

    // 3. Parity with the oracle: first three worktrees, then the main checkouts.
    let mut mismatches: Vec<Value> = Vec::new();
    let mut compared = 0usize;
    let mut oracle_errors: Vec<Value> = Vec::new();
    let n = ORACLE_COMPARED.min(clone_wts.len()).min(plain_wts.len());
    let mut pairs: Vec<(String, PathBuf, PathBuf)> = (0..n)
        .map(|i| (format!("w{i}"), plain_wts[i].clone(), clone_wts[i].clone()))
        .collect();
    pairs.push(("main".into(), plain_repo.clone(), clone_repo.clone()));
    for (label, p, c) in &pairs {
        match (oracle::snapshot(p), oracle::snapshot(c)) {
            (Ok(a), Ok(b)) => {
                compared += 1;
                let d = snapshot_diff(&a, &b, 20);
                if !d["fields"].as_array().is_some_and(Vec::is_empty) {
                    let mut d = d;
                    d["tree"] = json!(label);
                    mismatches.push(d);
                }
            }
            (a, b) => oracle_errors.push(json!({
                "tree": label,
                "plain": a.err().map(|e| err(e.to_string())),
                "clone": b.err().map(|e| err(e.to_string())),
            })),
        }
    }
    let counts_equal = clone_wts.len() == WORKTREES && plain_wts.len() == WORKTREES;
    let clean_all = clone_clean == clone_wts.len() && plain_clean == plain_wts.len();
    let ok = mismatches.is_empty() && oracle_errors.is_empty() && counts_equal && clean_all;
    put(
        &mut rec,
        "parity",
        json!(if ok { "pass" } else { "MISMATCH" }),
    );
    put(
        &mut rec,
        "parity_detail",
        json!({
            "compared_trees": compared,
            "oracle_errors": oracle_errors,
            "counts_equal": counts_equal,
            "status_clean_all": clean_all,
            "mismatches": mismatches,
            "reproduction": {
                "head": head,
                "branches": (0..WORKTREES).map(|i| format!("corpus-{i}")).collect::<Vec<_>>(),
                "plain": "git worktree add -b corpus-<i> <path> <head>",
                "clone": "CloneBackend::create via CloneArm::add, CreateOptions::default()",
            },
        }),
    );
    rec
}

/// Free-space delta and extent growth of one arm.
fn space_reading(
    base_free: Option<u64>,
    after_free: Option<u64>,
    base_extent: Option<(u64, usize)>,
    after_extent: Option<(u64, usize)>,
) -> Value {
    let free_delta = base_free.zip(after_free).map(|(b, a)| b as i64 - a as i64);
    let added = base_extent
        .zip(after_extent)
        .map(|(b, a)| a.0 as i64 - b.0 as i64);
    json!({
        "free_delta_bytes": free_delta,
        "added_extent_bytes": added,
        "main_extent_bytes": base_extent.map(|b| b.0),
        "unmeasurable_files": after_extent.map(|a| a.1),
    })
}

fn append_jsonl(dir: &Path, name: &str, value: &Value) {
    fs::create_dir_all(dir).expect("output directory");
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(name))
        .expect("raw data file");
    writeln!(f, "{value}").expect("write raw data");
}

/// One repository, run by `scripts/corpus-run.sh`. Needs the environment
/// listed in the module comment; without it nothing is written.
#[test]
#[ignore = "census: needs a pinned clone inside an isolated image; run by scripts/corpus-run.sh"]
fn census_one() {
    let (Some(src), Some(name), Some(out)) = (
        std::env::var_os("TREEPOOL_CORPUS_SRC"),
        std::env::var("TREEPOOL_CORPUS_NAME").ok(),
        std::env::var_os("TREEPOOL_CORPUS_OUT"),
    ) else {
        eprintln!("TREEPOOL_CORPUS_SRC, _NAME and _OUT are not all set: nothing to census");
        return;
    };
    let set = std::env::var("TREEPOOL_CORPUS_SET").unwrap_or_else(|_| "?".into());
    let sha = std::env::var("TREEPOOL_CORPUS_SHA").ok();
    let row = if std::env::var("TREEPOOL_CORPUS_ROW").as_deref() == Ok("partial") {
        Row::Partial
    } else {
        Row::Full
    };
    let src = PathBuf::from(src);
    let rec = census(&Job {
        name: &name,
        set: &set,
        expected_sha: sha.as_deref(),
        src: &src,
        row,
    });
    append_jsonl(Path::new(&out), "engine.jsonl", &rec);
    eprintln!(
        "census {name}: decide={} engine={} parity={}",
        rec["decide"]["result"], rec["engine"]["result"], rec["parity"]
    );
    if rec["parity"] == "MISMATCH" {
        // The driver stops on this exit code; the evidence is in engine.jsonl.
        eprintln!(
            "PARITY MISMATCH on {name} at {}: evidence kept",
            rec["head"]
        );
        std::process::exit(3);
    }
}

// ---------------------------------------------------------------------------
// Default tests: pure helpers, and the census on generated fixtures
// ---------------------------------------------------------------------------

#[test]
fn tree_stats_reads_ls_tree_records() {
    let raw = b"100644 blob aaaa      12\tsrc/a.js\x00100755 blob bbbb       7\tbin/run\x00\
120000 blob cccc       3\tlink\x00160000 commit dddd       -\tvendor/sub\x00\
100644 blob eeee    9000\tnode_modules/x/index.js\x00100644 blob ffff 5\tdist/out.js\x00\
100644 blob 1111 5\tdocs/dist/keep.js\x00";
    let s = tree_stats(raw);
    assert_eq!(s.files, 5);
    assert_eq!(s.bytes, 12 + 7 + 9000 + 5 + 5);
    assert_eq!(s.symlinks, 1);
    assert_eq!(s.gitlinks, 1);
    assert_eq!(s.executables, 1);
    assert_eq!(s.node_modules_files, 1);
    assert_eq!(s.build_dir_files.get("dist"), Some(&1));
    assert_eq!(s.largest_path, "node_modules/x/index.js");
}

#[test]
fn gitignore_heavy_dirs_are_found_by_pattern_not_by_substring() {
    let text = "# c\n/node_modules/\ndist\n**/build/\n!keep\nmy-dist-notes\n.yarn/*\ncoverage/*\n";
    assert_eq!(
        ignored_heavy(text),
        vec!["build", "coverage", "dist", "node_modules", ".yarn"]
            .into_iter()
            .map(String::from)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
}

#[test]
fn reasons_are_stored_as_variant_names_and_paths_are_scrubbed() {
    assert_eq!(
        reason_key(treepool_core::types::DelegateReason::Submodules),
        "Submodules"
    );
    assert_eq!(
        scrub("failed in /Volumes/x/src: no", &["/Volumes/x".to_string()]),
        "failed in <img>/src: no"
    );
}

fn snap(entries: &[(&str, &str)], status: &[&str]) -> Snapshot {
    let bytes: BTreeMap<String, String> = entries
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Snapshot {
        modes: bytes.keys().map(|k| (k.clone(), "0o644".into())).collect(),
        bytes,
        index: Vec::new(),
        staged_diff: Default::default(),
        unstaged_diff: Default::default(),
        status: status.iter().map(|s| s.to_string()).collect(),
        branch: Some("b".into()),
        head: "h".into(),
        allocation: Default::default(),
    }
}

#[test]
fn a_one_byte_difference_or_a_stray_file_is_reported_with_its_path() {
    let a = snap(&[("a.js", "1"), ("b.js", "2")], &[]);
    let same = snap(&[("a.js", "1"), ("b.js", "2")], &[]);
    assert_eq!(
        snapshot_diff(&a, &same, 20)["fields"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let changed = snap(
        &[("a.js", "1"), ("b.js", "9"), ("stray.tmp", "3")],
        &["?? stray.tmp"],
    );
    let d = snapshot_diff(&a, &changed, 20);
    let fields: Vec<&str> = d["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(fields.contains(&"bytes") && fields.contains(&"status"));
    let paths: Vec<&str> = d["bytes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["path"].as_str())
        .collect();
    assert_eq!(paths, vec!["b.js", "stray.tmp"]);
}

#[test]
fn space_reading_is_signed_and_keeps_missing_numbers_missing() {
    let r = space_reading(Some(1000), Some(400), Some((10, 0)), Some((310, 2)));
    assert_eq!(r["free_delta_bytes"], 600);
    assert_eq!(r["added_extent_bytes"], 300);
    assert_eq!(r["unmeasurable_files"], 2);
    let r = space_reading(None, Some(1), Some((10, 0)), None);
    assert!(r["free_delta_bytes"].is_null() && r["added_extent_bytes"].is_null());
}

mod on_fixtures {
    use super::*;
    use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale};
    use treepool_conformance::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};

    fn volume(test: &str) -> Option<IsolatedVolume> {
        match IsolatedVolume::create(512) {
            Ok(v) => Some(v),
            Err(e) => {
                if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                    panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}");
                }
                eprintln!("SKIPPED {test}: no isolated APFS image: {e}");
                None
            }
        }
    }

    fn run(test: &str, kind: FixtureKind, row: Row) -> Option<Value> {
        let vol = volume(test)?;
        let fx = Fixture::try_build(
            kind,
            &vol.mount_path().join("src-fixture"),
            FixtureOptions {
                scale: Scale::Tiny,
                ..FixtureOptions::default()
            },
        )
        .expect("fixture on the isolated volume");
        let rec = census(&Job {
            name: test,
            set: "fixture",
            expected_sha: Some(&fx.head),
            src: &fx.root,
            row,
        });
        Some(rec)
    }

    #[test]
    fn an_eligible_fixture_is_cloned_five_times_and_equals_plain_git() {
        let Some(rec) = run("small", FixtureKind::SmallFiles, Row::Full) else {
            return;
        };
        assert_eq!(rec["pin_ok"], true, "{rec}");
        assert_eq!(rec["decide"]["result"], "eligible", "{rec}");
        assert_eq!(rec["engine"]["result"], "created", "{rec}");
        assert_eq!(rec["engine_agrees_with_decide"], true, "{rec}");
        assert_eq!(rec["created"]["clone"], 5, "{rec}");
        assert_eq!(rec["created"]["plain"], 5, "{rec}");
        assert_eq!(rec["parity"], "pass", "{}", rec["parity_detail"]);
        assert_eq!(rec["parity_detail"]["compared_trees"], 4, "{rec}");
        assert_eq!(rec["status_clean"]["clone"], 5, "{rec}");
        assert_eq!(rec["status_clean"]["plain"], 5, "{rec}");
        assert!(rec["space"]["plain"]["free_delta_bytes"].is_i64(), "{rec}");
        assert!(
            rec["space"]["clone"]["added_extent_bytes"].is_i64(),
            "{rec}"
        );
        // Tiny fixtures are far below the floor: no saving may be claimed.
        assert_eq!(rec["space"]["gap_free_above_floor"], false, "{rec}");
        assert_eq!(rec["space"]["gap_extent_above_floor"], false, "{rec}");
    }

    #[test]
    fn a_submodule_fixture_delegates_for_that_reason_and_creates_nothing() {
        let Some(rec) = run("submodule", FixtureKind::Submodule, Row::Full) else {
            return;
        };
        assert_eq!(rec["decide"]["reason"], "Submodules", "{rec}");
        assert_eq!(rec["engine"]["result"], "delegated", "{rec}");
        assert_eq!(rec["engine"]["reason"], "Submodules", "{rec}");
        assert_eq!(rec["engine_agrees_with_decide"], true, "{rec}");
        assert!(rec.get("parity").is_none(), "nothing to compare: {rec}");
    }

    #[test]
    fn a_transforming_fixture_delegates_for_that_reason() {
        let Some(rec) = run("transforming", FixtureKind::Transforming, Row::Full) else {
            return;
        };
        assert_eq!(rec["decide"]["reason"], "TransformingAttributes", "{rec}");
        assert_eq!(rec["engine"]["reason"], "TransformingAttributes", "{rec}");
        assert!(
            rec["facts"]["transforming_paths"].as_u64().unwrap_or(0) > 0,
            "{rec}"
        );
    }
}
