//! Oracle harness (backlog item 0.5).
//!
//! Plain Git is the oracle for every conformance test. [`snapshot`] captures
//! everything a backend must reproduce for a worktree: file bytes (as
//! fingerprints), modes, the index, staged and unstaged diffs, status, branch
//! and physical allocation. [`Snapshot::changed_fields`] says which of those
//! differ between two snapshots, and [`Snapshot::to_jsonl`] renders one record
//! in the research-spike result format (one JSON object per line, flat keys,
//! nested `{volume, mapped}`-style objects for measurements; see
//! docs/spikes/results).
//!
//! Rules this module keeps:
//!
//! - Read-only. Git runs with `GIT_OPTIONAL_LOCKS=0`, so `git status` does not
//!   refresh (write) the index.
//! - No file contents leave memory. Bytes appear only as 64-bit FNV-1a
//!   fingerprints, diffs only as raw entries (modes, object ids, paths) plus a
//!   patch fingerprint. Fingerprints detect change; they are not a security
//!   hash.
//! - Allocation is measured from the filesystem (`st_blocks`), never by
//!   summing file sizes.
//! - Run it on disposable fixtures only (docs/spikes/README.md).

use std::collections::{BTreeMap, HashSet};
use std::ffi::CString;
use std::fmt;
use std::io::Read;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

/// Names accepted in [`Snapshot::changed_fields`], in report order.
pub const FIELDS: [&str; 9] = [
    "bytes",
    "modes",
    "index",
    "staged_diff",
    "unstaged_diff",
    "status",
    "branch",
    "head",
    "allocation",
];

#[derive(Debug)]
pub enum OracleError {
    Io(String, std::io::Error),
    Git {
        args: String,
        status: String,
        stderr: String,
    },
}

impl fmt::Display for OracleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(what, e) => write!(f, "{what}: {e}"),
            Self::Git {
                args,
                status,
                stderr,
            } => write!(f, "git {args} failed ({status}): {stderr}"),
        }
    }
}

impl std::error::Error for OracleError {}

/// A diff as the oracle sees it: raw entries and a fingerprint of the full
/// patch, never the patch text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffSummary {
    /// `git diff --raw` records, e.g. `:100644 100644 <old> <new> M\0path`
    /// rendered with a tab in place of the NUL.
    pub entries: Vec<String>,
    /// Fingerprint of the binary-safe patch.
    pub patch: String,
}

/// Allocation measured from the filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Allocation {
    /// Bytes allocated to regular files in the worktree outside the git
    /// directory: `st_blocks * 512`, each `(dev, ino)` counted once.
    pub worktree_bytes: u64,
    /// Same measure for the git directory of this worktree (the common
    /// object store of a linked worktree is not included).
    pub git_dir_bytes: u64,
    /// Sum of `st_size` for the worktree files, kept for comparison with
    /// `worktree_bytes` (sparse files, compression). Not an allocation figure.
    pub logical_bytes: u64,
    /// Regular files counted in `worktree_bytes`.
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Path (relative, `/`-separated) to a fingerprint: 16 hex digits for a
    /// regular file, `link:<target>` for a symlink, `special` otherwise.
    /// Everything outside the git directory, ignored files included.
    pub bytes: BTreeMap<String, String>,
    /// Path to permission bits as octal, e.g. `0o755`.
    pub modes: BTreeMap<String, String>,
    /// `git ls-files -s` entries, `<mode> <object> <stage>\t<path>`.
    pub index: Vec<String>,
    pub staged_diff: DiffSummary,
    pub unstaged_diff: DiffSummary,
    /// `git status --porcelain=v1 -z --untracked-files=all` records.
    pub status: Vec<String>,
    /// Short branch name; `None` when HEAD is detached.
    pub branch: Option<String>,
    pub head: String,
    pub allocation: Allocation,
}

impl Snapshot {
    /// Names (from [`FIELDS`]) of the fields that differ from `other`.
    pub fn changed_fields(&self, other: &Snapshot) -> Vec<&'static str> {
        let differs = [
            self.bytes != other.bytes,
            self.modes != other.modes,
            self.index != other.index,
            self.staged_diff != other.staged_diff,
            self.unstaged_diff != other.unstaged_diff,
            self.status != other.status,
            self.branch != other.branch,
            self.head != other.head,
            self.allocation != other.allocation,
        ];
        FIELDS
            .into_iter()
            .zip(differs)
            .filter_map(|(name, d)| d.then_some(name))
            .collect()
    }

    /// One JSONL record (no trailing newline) labelled `label`.
    pub fn to_jsonl(&self, label: &str) -> String {
        let diff = |d: &DiffSummary| json!({ "entries": d.entries, "patch": d.patch });
        json!({
            "record": "snapshot",
            "label": label,
            "branch": self.branch,
            "head": self.head,
            "files": self.bytes.len(),
            "bytes": self.bytes,
            "modes": self.modes,
            "index": self.index,
            "staged_diff": diff(&self.staged_diff),
            "unstaged_diff": diff(&self.unstaged_diff),
            "status": self.status,
            "allocation": {
                "worktree_bytes": self.allocation.worktree_bytes,
                "git_dir_bytes": self.allocation.git_dir_bytes,
                "logical_bytes": self.allocation.logical_bytes,
                "files": self.allocation.files,
            },
        })
        .to_string()
    }
}

/// Captures the oracle view of the worktree at `worktree`.
pub fn snapshot(worktree: &Path) -> Result<Snapshot, OracleError> {
    // `git diff` refreshes stat data and rewrites the index even with
    // GIT_OPTIONAL_LOCKS=0, so every command runs on a private copy of it.
    let index_copy = IndexCopy::new(worktree)?;
    let git = |args: &[&str]| run_git(worktree, &index_copy.path, args);

    let head = text(&git(&["rev-parse", "HEAD"])?).trim().to_string();
    let branch = run_git_allow_failure(
        worktree,
        &index_copy.path,
        &["symbolic-ref", "-q", "--short", "HEAD"],
    )?
    .map(|out| text(&out).trim().to_string());
    let git_dir_raw = text(&git(&["rev-parse", "--absolute-git-dir"])?)
        .trim()
        .to_string();
    let git_dir = Path::new(&git_dir_raw);

    let index = nul_records(&git(&["ls-files", "-s", "-z"])?);
    let status = nul_records(&git(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
    ])?);
    let staged_diff = diff_summary(worktree, &index_copy.path, true)?;
    let unstaged_diff = diff_summary(worktree, &index_copy.path, false)?;

    let mut walk = Walk::default();
    walk.dir(worktree, Path::new(""), git_dir)?;
    let git_dir_bytes = dir_allocation(git_dir)?;

    Ok(Snapshot {
        bytes: walk.bytes,
        modes: walk.modes,
        index,
        staged_diff,
        unstaged_diff,
        status,
        branch,
        head,
        allocation: Allocation {
            worktree_bytes: walk.allocated,
            git_dir_bytes,
            logical_bytes: walk.logical,
            files: walk.files,
        },
    })
}

/// Available bytes (`f_bavail * f_frsize`) on the volume holding `path`.
pub fn volume_free_bytes(path: &Path) -> Result<u64, OracleError> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(|e| {
        OracleError::Io(
            "volume path".into(),
            std::io::Error::new(std::io::ErrorKind::InvalidInput, e),
        )
    })?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is a valid NUL-terminated path and `st` is writable memory
    // of the right type; `statvfs` fully initializes it when it returns 0.
    let rc = unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) };
    if rc != 0 {
        return Err(OracleError::Io(
            format!("statvfs {}", path.display()),
            std::io::Error::last_os_error(),
        ));
    }
    // SAFETY: rc == 0, so the struct is initialized.
    let st = unsafe { st.assume_init() };
    Ok(u64::from(st.f_bavail).saturating_mul(st.f_frsize))
}

/// Volume delta as the spikes define it: `baseline_free` minus the bytes
/// available now. Positive means space was used. Includes unrelated activity,
/// metadata and delayed reclamation, so treat small values as noise.
///
/// On a machine's main volume that noise is large: measured with no writes of
/// our own, 0.4 s windows moved free space from -55 MiB to +34 MiB. For exact
/// numbers measure on `physical::IsolatedVolume`, where a 32 MiB write reads as
/// 32 MiB less 8 KiB every time.
pub fn volume_free_delta(path: &Path, baseline_free: u64) -> Result<i64, OracleError> {
    let now = volume_free_bytes(path)?;
    Ok(baseline_free as i64 - now as i64)
}

/// A private copy of the worktree's index in the system temp dir, removed on
/// drop. A missing index (nothing staged yet) stays missing, which Git reads
/// as empty.
struct IndexCopy {
    path: PathBuf,
}

static INDEX_COPIES: AtomicU64 = AtomicU64::new(0);

impl IndexCopy {
    fn new(worktree: &Path) -> Result<Self, OracleError> {
        // `--git-path index` would echo GIT_INDEX_FILE back, so build the path
        // from the git directory (per worktree for linked worktrees).
        let probe = std::env::temp_dir().join("treepool-oracle-probe-index");
        let git_dir = text(&run_git(
            worktree,
            &probe,
            &["rev-parse", "--absolute-git-dir"],
        )?)
        .trim()
        .to_string();
        let real = Path::new(&git_dir).join("index");
        let n = INDEX_COPIES.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("treepool-oracle-index-{}-{n}", std::process::id()));
        match std::fs::copy(&real, &path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(OracleError::Io(format!("copy index {}", real.display()), e)),
        }
        Ok(Self { path })
    }
}

impl Drop for IndexCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn nul_records(out: &[u8]) -> Vec<String> {
    out.split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(text)
        .collect()
}

fn git_command(cwd: &Path, index: &Path, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    c.current_dir(cwd)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        // Read-only: no opportunistic index refresh from `git status`/`diff`.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_INDEX_FILE", index)
        .env("LC_ALL", "C");
    c
}

fn run_git(cwd: &Path, index: &Path, args: &[&str]) -> Result<Vec<u8>, OracleError> {
    let out = git_command(cwd, index, args)
        .output()
        .map_err(|e| OracleError::Io(format!("spawn git {}", args.first().unwrap_or(&"")), e))?;
    if !out.status.success() {
        let mut stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if stderr.len() > 400 {
            let mut cut = 400;
            while !stderr.is_char_boundary(cut) {
                cut -= 1;
            }
            stderr.truncate(cut);
        }
        return Err(OracleError::Git {
            args: args.join(" "),
            status: out.status.to_string(),
            stderr,
        });
    }
    Ok(out.stdout)
}

/// `Ok(None)` on a non-zero exit (used for `symbolic-ref` on a detached HEAD).
fn run_git_allow_failure(
    cwd: &Path,
    index: &Path,
    args: &[&str],
) -> Result<Option<Vec<u8>>, OracleError> {
    let out = git_command(cwd, index, args)
        .output()
        .map_err(|e| OracleError::Io(format!("spawn git {}", args.first().unwrap_or(&"")), e))?;
    Ok(out.status.success().then_some(out.stdout))
}

fn diff_summary(worktree: &Path, index: &Path, staged: bool) -> Result<DiffSummary, OracleError> {
    let mut base = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
    if staged {
        base.push("--cached");
    }
    let mut raw_args = base.clone();
    raw_args.extend(["--raw", "--no-abbrev", "--no-renames", "-z"]);
    let mut patch_args = base;
    patch_args.extend(["--binary", "--no-renames"]);

    // `--raw -z` is `:meta NUL path NUL`; pair them back up.
    let raw = nul_records(&run_git(worktree, index, &raw_args)?);
    let entries = raw
        .chunks(2)
        .map(|c| match c {
            [meta, path] => format!("{meta}\t{path}"),
            [meta] => meta.clone(),
            _ => unreachable!("chunks(2) yields one or two items"),
        })
        .collect();
    let patch = hex(fnv1a(&run_git(worktree, index, &patch_args)?));
    Ok(DiffSummary { entries, patch })
}

#[derive(Default)]
struct Walk {
    bytes: BTreeMap<String, String>,
    modes: BTreeMap<String, String>,
    allocated: u64,
    logical: u64,
    files: u64,
    seen: HashSet<(u64, u64)>,
}

impl Walk {
    /// Walks `abs` (the directory `rel` below the worktree root) without
    /// following symlinks, skipping the git directory and any `.git` entry.
    fn dir(&mut self, abs_root: &Path, rel: &Path, git_dir: &Path) -> Result<(), OracleError> {
        let abs = abs_root.join(rel);
        let mut names: Vec<_> = std::fs::read_dir(&abs)
            .map_err(|e| OracleError::Io(format!("read dir {}", abs.display()), e))?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()
            .map_err(|e| OracleError::Io(format!("read dir {}", abs.display()), e))?;
        names.sort();
        for name in names {
            if rel.as_os_str().is_empty() && name == ".git" {
                continue;
            }
            let child_rel = rel.join(&name);
            let child = abs_root.join(&child_rel);
            if child == git_dir {
                continue;
            }
            let meta = std::fs::symlink_metadata(&child)
                .map_err(|e| OracleError::Io(format!("stat {}", child.display()), e))?;
            let key = child_rel.to_string_lossy().replace('\\', "/");
            let ft = meta.file_type();
            if ft.is_dir() {
                self.dir(abs_root, &child_rel, git_dir)?;
                continue;
            }
            self.modes
                .insert(key.clone(), format!("{:#o}", meta.mode() & 0o7777));
            if ft.is_symlink() {
                let target = std::fs::read_link(&child)
                    .map_err(|e| OracleError::Io(format!("readlink {}", child.display()), e))?;
                self.bytes
                    .insert(key, format!("link:{}", target.to_string_lossy()));
            } else if ft.is_file() {
                let h = fingerprint_file(&child)?;
                self.bytes.insert(key, h);
                self.logical += meta.len();
                if self.seen.insert((meta.dev(), meta.ino())) {
                    self.allocated += meta.blocks() * 512;
                    self.files += 1;
                }
            } else {
                self.bytes.insert(key, "special".into());
            }
        }
        Ok(())
    }
}

/// Allocated bytes (`st_blocks * 512`) of regular files under `dir`, each
/// `(dev, ino)` once.
fn dir_allocation(dir: &Path) -> Result<u64, OracleError> {
    fn go(dir: &Path, seen: &mut HashSet<(u64, u64)>, total: &mut u64) -> Result<(), OracleError> {
        let rd = std::fs::read_dir(dir)
            .map_err(|e| OracleError::Io(format!("read dir {}", dir.display()), e))?;
        for entry in rd {
            let entry =
                entry.map_err(|e| OracleError::Io(format!("read dir {}", dir.display()), e))?;
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path)
                .map_err(|e| OracleError::Io(format!("stat {}", path.display()), e))?;
            if meta.file_type().is_dir() {
                go(&path, seen, total)?;
            } else if meta.file_type().is_file() && seen.insert((meta.dev(), meta.ino())) {
                *total += meta.blocks() * 512;
            }
        }
        Ok(())
    }
    let mut total = 0;
    go(dir, &mut HashSet::new(), &mut total)?;
    Ok(total)
}

fn fingerprint_file(path: &Path) -> Result<String, OracleError> {
    let io = |e| OracleError::Io(format!("read {}", path.display()), e);
    let mut f = std::fs::File::open(path).map_err(io)?;
    let mut buf = vec![0u8; 1 << 16];
    let mut h = FNV_OFFSET;
    loop {
        let n = f.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        h = fnv1a_update(h, &buf[..n]);
    }
    Ok(hex(h))
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv1a(data: &[u8]) -> u64 {
    fnv1a_update(FNV_OFFSET, data)
}

fn fnv1a_update(mut h: u64, data: &[u8]) -> u64 {
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hex(h: u64) -> String {
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
    use crate::physical::{IsolatedVolume, REQUIRE_VOLUME_ENV};
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    fn tiny_repo() -> (ScratchDir, Fixture) {
        let dir = ScratchDir::new("oracle-test").unwrap();
        let opts = FixtureOptions {
            seed: 11,
            scale: Scale::Tiny,
        };
        let f = Fixture::try_build(FixtureKind::SmallFiles, dir.path(), opts).unwrap();
        (dir, f)
    }

    /// Changed fields, ignoring allocation (block counts move with any write).
    fn changed(a: &Snapshot, b: &Snapshot) -> Vec<&'static str> {
        a.changed_fields(b)
            .into_iter()
            .filter(|f| *f != "allocation")
            .collect()
    }

    fn first_tracked(f: &Fixture) -> String {
        f.git(&["ls-files"])
            .unwrap()
            .lines()
            .find(|l| !l.is_empty() && fs::symlink_metadata(f.root.join(l)).unwrap().is_file())
            .unwrap()
            .to_string()
    }

    #[test]
    fn untouched_worktree_is_clean_and_snapshots_repeat() {
        let (_d, f) = tiny_repo();
        let a = snapshot(&f.root).unwrap();
        let b = snapshot(&f.root).unwrap();
        assert_eq!(a, b);
        assert!(a.status.is_empty(), "status: {:?}", a.status);
        assert!(a.staged_diff.entries.is_empty());
        assert!(a.unstaged_diff.entries.is_empty());
        assert_eq!(a.branch.as_deref(), Some("main"));
        assert_eq!(a.head, f.head);
        assert!(!a.index.is_empty());
        assert!(a.changed_fields(&b).is_empty());
    }

    #[test]
    fn edit_stage_commit_change_the_expected_fields() {
        let (_d, f) = tiny_repo();
        let path = first_tracked(&f);
        let s0 = snapshot(&f.root).unwrap();

        // Edit in place: bytes, unstaged diff and status move; index, staged
        // diff, modes, branch and head do not.
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(f.root.join(&path))
            .unwrap();
        file.write_all(b"\nedited line\n").unwrap();
        drop(file);
        let s1 = snapshot(&f.root).unwrap();
        assert_eq!(changed(&s0, &s1), ["bytes", "unstaged_diff", "status"]);
        assert_eq!(s1.unstaged_diff.entries.len(), 1);
        assert!(s1.unstaged_diff.entries[0].ends_with(&path));
        assert_eq!(s1.status, [format!(" M {path}")]);

        // Stage it: index and staged diff appear, unstaged diff empties.
        f.git(&["add", &path]).unwrap();
        let s2 = snapshot(&f.root).unwrap();
        assert_eq!(
            changed(&s1, &s2),
            ["index", "staged_diff", "unstaged_diff", "status"]
        );
        assert_eq!(s2.bytes, s1.bytes);
        assert_eq!(s2.status, [format!("M  {path}")]);

        // Mode change: modes (and the unstaged diff) move, bytes do not.
        let mut perm = fs::metadata(f.root.join(&path)).unwrap().permissions();
        perm.set_mode(perm.mode() | 0o100);
        fs::set_permissions(f.root.join(&path), perm).unwrap();
        let s3 = snapshot(&f.root).unwrap();
        assert_eq!(changed(&s2, &s3), ["modes", "unstaged_diff", "status"]);
        assert_eq!(s3.bytes, s2.bytes);

        // Commit: head moves, the staged diff drains, the index is unchanged.
        f.git(&["add", &path]).unwrap();
        let s4 = snapshot(&f.root).unwrap();
        f.git(&["commit", "-q", "--no-gpg-sign", "-m", "edit"])
            .unwrap();
        let s5 = snapshot(&f.root).unwrap();
        assert_eq!(changed(&s4, &s5), ["staged_diff", "status", "head"]);
        assert!(s5.status.is_empty());
        assert_ne!(s5.head, s0.head);
    }

    #[test]
    fn snapshot_does_not_write_the_index() {
        let (_d, f) = tiny_repo();
        let path = first_tracked(&f);
        // Rewrite identical bytes: stat data goes stale, so a plain `git status`
        // would refresh and rewrite the index.
        let bytes = fs::read(f.root.join(&path)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(f.root.join(&path), bytes).unwrap();
        let index = f.root.join(".git/index");
        let before = fs::read(&index).unwrap();
        snapshot(&f.root).unwrap();
        assert_eq!(
            fs::read(&index).unwrap(),
            before,
            "snapshot rewrote the index"
        );
    }

    #[test]
    fn branch_switch_changes_only_branch() {
        let (_d, f) = tiny_repo();
        let s0 = snapshot(&f.root).unwrap();
        f.git(&["checkout", "-q", "-b", "topic"]).unwrap();
        let s1 = snapshot(&f.root).unwrap();
        assert_eq!(changed(&s0, &s1), ["branch"]);
        assert_eq!(s1.branch.as_deref(), Some("topic"));
        f.git(&["checkout", "-q", "--detach"]).unwrap();
        let s2 = snapshot(&f.root).unwrap();
        assert_eq!(s2.branch, None);
    }

    #[test]
    fn untracked_files_are_captured_as_bytes() {
        let (_d, f) = tiny_repo();
        let s0 = snapshot(&f.root).unwrap();
        fs::write(f.root.join("new-untracked.txt"), b"hello").unwrap();
        let s1 = snapshot(&f.root).unwrap();
        assert_eq!(changed(&s0, &s1), ["bytes", "modes", "status"]);
        assert_eq!(s1.status, ["?? new-untracked.txt"]);
        assert!(s1.bytes.contains_key("new-untracked.txt"));
    }

    #[test]
    fn allocation_comes_from_blocks_not_file_sizes() {
        let (_d, f) = tiny_repo();
        let repo = f.root.clone();
        let base = snapshot(&repo).unwrap().allocation;
        // 64 MiB logical, almost nothing allocated.
        let sparse = fs::File::create(repo.join("sparse.bin")).unwrap();
        sparse.set_len(64 << 20).unwrap();
        drop(sparse);
        // Dense 1 MiB file.
        let dense: Vec<u8> = (0..(1u32 << 20))
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .collect();
        fs::write(repo.join("dense.bin"), &dense).unwrap();
        // Hard link to the dense file: same blocks, counted once.
        fs::hard_link(repo.join("dense.bin"), repo.join("dense-link.bin")).unwrap();

        let a = snapshot(&repo).unwrap().allocation;
        assert_eq!(a.files, base.files + 2, "hard link counted once: {a:?}");
        let grew_logical = a.logical_bytes - base.logical_bytes;
        let grew_alloc = a.worktree_bytes - base.worktree_bytes;
        assert!(grew_logical >= (64 << 20) + 2 * (1 << 20));
        // ~1 MiB dense (one copy) plus rounding; far below the 64 MiB sparse size.
        assert!(
            (1 << 20..8 << 20).contains(&grew_alloc),
            "allocated {grew_alloc} must be ~1 MiB, not the {grew_logical} logical"
        );
        assert!(a.git_dir_bytes > 0);
    }

    #[test]
    fn linked_worktree_is_snapshotted_like_a_plain_one() {
        let (d, f) = tiny_repo();
        let linked = d.path().join("linked");
        f.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt",
            linked.to_str().unwrap(),
        ])
        .unwrap();
        let s = snapshot(&linked).unwrap();
        assert_eq!(s.branch.as_deref(), Some("wt"));
        assert!(s.status.is_empty());
        assert!(!s
            .bytes
            .keys()
            .any(|p| p == ".git" || p.starts_with(".git/")));
        assert!(s.allocation.git_dir_bytes > 0);
    }

    #[test]
    fn jsonl_is_one_line_and_carries_no_file_contents() {
        let (_d, f) = tiny_repo();
        let marker = "SECRET-MARKER-9f3a";
        fs::write(f.root.join("secret.txt"), format!("{marker}\n")).unwrap();
        f.git(&["add", "secret.txt"]).unwrap();
        fs::write(f.root.join("secret.txt"), format!("{marker} changed\n")).unwrap();
        let s = snapshot(&f.root).unwrap();
        let line = s.to_jsonl("after-edit");
        assert!(!line.contains('\n'));
        assert!(!line.contains(marker), "file contents leaked into JSONL");
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["record"], "snapshot");
        assert_eq!(v["label"], "after-edit");
        assert_eq!(v["branch"], "main");
        assert_eq!(v["head"], f.head);
        assert!(v["bytes"]["secret.txt"].is_string());
        assert!(v["modes"]["secret.txt"].is_string());
        assert!(v["allocation"]["worktree_bytes"].is_u64());
        assert!(v["allocation"]["git_dir_bytes"].is_u64());
        assert!(v["staged_diff"]["patch"].is_string());
        assert!(v["unstaged_diff"]["entries"].is_array());
        assert!(v["status"].is_array());
        assert!(v["index"].is_array());
    }

    /// Allocates and frees 64 MiB in a loop on the shared temp volume until
    /// dropped: stands in for other processes (builds, other tests) that move
    /// free space on the machine's main volume.
    struct Churn {
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
        _dir: ScratchDir,
    }

    impl Churn {
        fn start() -> Self {
            let dir = ScratchDir::new("oracle-churn").unwrap();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (path, flag) = (dir.path().join("churn.bin"), stop.clone());
            let thread = std::thread::spawn(move || {
                let chunk = vec![0x5au8; 64 << 20];
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    let mut f = fs::File::create(&path).unwrap();
                    f.write_all(&chunk).unwrap();
                    f.sync_all().unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(3));
                    drop(f);
                    fs::remove_file(&path).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(3));
                }
            });
            Churn {
                stop,
                thread: Some(thread),
                _dir: dir,
            }
        }
    }

    impl Drop for Churn {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// 32 MiB of incompressible bytes.
    fn noise_32_mib() -> Vec<u8> {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        (0..(32usize << 20))
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect()
    }

    /// The isolated image, or skip loudly, or fail when
    /// `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` (as CI sets it). Same policy as the
    /// physical-extent tests.
    fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
        match IsolatedVolume::create(size_mib) {
            Ok(v) => Some(v),
            Err(e) => {
                if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                    panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1 but hdiutil failed: {e}");
                }
                eprintln!(
                    "SKIPPED {test}: cannot create isolated APFS image ({e}). Set {REQUIRE_VOLUME_ENV}=1 to make this a failure."
                );
                None
            }
        }
    }

    /// Free-space deltas are only meaningful on a volume nothing else writes
    /// to. The machine's main volume moves by tens of MiB in well under a
    /// second (builds, other tests), so this runs on a fixed-size APFS image,
    /// with churn on the shared volume proving the isolation.
    #[test]
    fn volume_delta_matches_a_large_write_despite_unrelated_churn() {
        let Some(vol) = volume_or_skip(
            "volume_delta_matches_a_large_write_despite_unrelated_churn",
            256,
        ) else {
            return;
        };
        let _churn = Churn::start();
        let buf = noise_32_mib();
        let before = volume_free_bytes(vol.mount_path()).unwrap();
        let mut file = fs::File::create(vol.mount_path().join("big.bin")).unwrap();
        file.write_all(&buf).unwrap();
        file.sync_all().unwrap();
        let delta = volume_free_delta(vol.mount_path(), before).unwrap();
        let written = buf.len() as i64;
        // Measured: 33,546,240 B (32 MiB less 8 KiB) in 20 of 20 runs with
        // churn running. +-1 MiB leaves room for APFS metadata and rounding
        // while still catching a missing or doubled write.
        assert!(
            (written - (1 << 20)..=written + (1 << 20)).contains(&delta),
            "delta {delta} not within 1 MiB of the {written} B written"
        );
    }

    #[test]
    fn volume_delta_is_quiet_on_an_idle_image_despite_unrelated_churn() {
        let Some(vol) = volume_or_skip(
            "volume_delta_is_quiet_on_an_idle_image_despite_unrelated_churn",
            256,
        ) else {
            return;
        };
        let _churn = Churn::start();
        let before = volume_free_bytes(vol.mount_path()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let delta = volume_free_delta(vol.mount_path(), before).unwrap();
        // The shared volume moves by tens of MiB in this window; the image by
        // none.
        assert!(delta.abs() <= 1 << 20, "idle image moved by {delta} B");
    }
}
