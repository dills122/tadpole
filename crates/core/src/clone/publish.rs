//! Creation publication (backlog item E20): how a finished worktree reaches
//! its final name without ever overwriting something that is not ours.
//!
//! # The exposure
//!
//! `git worktree add --no-checkout` registers the worktree and returns. From
//! then until creation finishes the destination is live: an editor can save a
//! file into it, a Git client can stage a change in it. Before E20 the fill step
//! ran `read-tree HEAD` (which rewrites the index) and `checkout-index -f`
//! (which overwrites) over whatever was there. Plain Git has the same exposure
//! (`docs/gates/evidence/e20.md`, measured), so this is a defect we must not
//! inherit, not one we must match.
//!
//! # The rule
//!
//! **An occupied destination is a preservation failure.** Nothing a Treepool
//! step writes may replace an existing name:
//!
//! - files are written by `checkout-index` **without** `-f`, which creates each
//!   file with `O_EXCL`; the one exception is a path the volume itself reports as
//!   another spelling of a file Git just wrote (a case-only or Unicode collision
//!   inside the tree), which keeps plain Git's own order ([`classify_refusals`]);
//! - the index is built in a private file and published with an exclusive hard
//!   link ([`link_exclusive`]); an index that already exists is somebody's
//!   staged work and stays;
//! - a final name is taken by `git worktree move`, which refuses an existing
//!   target.
//!
//! The failure is visible: the creation returns `NeedsRecovery`, the view reports
//! `Pending`, the journal's last word is the unfinished step, and the early
//! writer's data is untouched.
//!
//! # Where the worktree is built
//!
//! [`Publication::InPlace`] builds at the final path, as before (plus the rule
//! above). [`Publication::Hidden`] builds in an operation-owned directory next
//! to the final path, registers and fills it there, and moves it to the final
//! name as the last step. No path under the final name exists until the worktree
//! is complete, so nothing can write into it early and a crash leaves nothing
//! behind that looks finished.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Where a worktree is built before it carries its final name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Publication {
    /// Register and fill at the final path. The worktree is visible, and Pending
    /// to cooperating readers, from registration on.
    #[default]
    InPlace,
    /// Register and fill in an operation-owned directory beside the final path,
    /// then `git worktree move` it into place.
    Hidden,
}

/// The directories one creation uses.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// What the operation record names as the operation's own scratch space.
    pub(crate) op_dir: PathBuf,
    /// Where verified clones are staged. Same volume as `worktree`.
    pub(crate) stage: PathBuf,
    /// Where the worktree is registered and filled.
    pub(crate) worktree: PathBuf,
    /// Hidden publication only: the directory holding `worktree`.
    pub(crate) holder: Option<PathBuf>,
}

impl Layout {
    pub(crate) fn new(mode: Publication, final_path: &Path, parent: &Path, op: &str) -> Self {
        let op_dir = parent.join(format!(".treepool-stage-{op}"));
        match mode {
            Publication::InPlace => Self {
                stage: op_dir.clone(),
                op_dir,
                worktree: final_path.to_path_buf(),
                holder: None,
            },
            Publication::Hidden => {
                // The admin directory Git creates is named after the last
                // component, so the worktree keeps its final name inside the
                // holder.
                let holder = op_dir.join("tree");
                let name = final_path.file_name().unwrap_or(OsStr::new("worktree"));
                Self {
                    stage: op_dir.join("stage"),
                    worktree: holder.join(name),
                    holder: Some(holder),
                    op_dir,
                }
            }
        }
    }
}

/// Hard-links `src` to `dst` and fails with `AlreadyExists` if `dst` exists.
/// Used to publish a privately built index without replacing an existing one.
pub(crate) fn link_exclusive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::hard_link(src, dst)
}

/// The paths among `paths` that already exist in `wt` (a file, a link, a
/// directory), or whose parent is not a directory. These are somebody else's.
pub(crate) fn occupied(wt: &Path, paths: &[PathBuf]) -> HashSet<PathBuf> {
    paths
        .iter()
        .filter(|rel| match fs::symlink_metadata(wt.join(rel)) {
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Not found because a leading component is a file is also
                // "occupied".
                rel.ancestors()
                    .skip(1)
                    .filter(|a| !a.as_os_str().is_empty())
                    .any(|a| fs::symlink_metadata(wt.join(a)).is_ok_and(|m| !m.is_dir()))
            }
            Err(_) => true,
        })
        .cloned()
        .collect()
}

/// Removes from `occupied` the names that are only another spelling of a file
/// this operation already published (same device and inode, found through the
/// volume's own case or normalization folding). Those are not somebody else's:
/// they are a collision inside the tree, which Git orders itself.
pub(crate) fn without_aliases_of_published(
    wt: &Path,
    mut occupied: HashSet<PathBuf>,
    published: &HashSet<PathBuf>,
) -> HashSet<PathBuf> {
    if occupied.is_empty() {
        return occupied;
    }
    let ours: HashSet<(u64, u64)> = published
        .iter()
        .filter_map(|p| fs::symlink_metadata(wt.join(p)).ok())
        .map(|m| (m.dev(), m.ino()))
        .collect();
    occupied.retain(|p| {
        fs::symlink_metadata(wt.join(p)).map_or(true, |m| !ours.contains(&(m.dev(), m.ino())))
    });
    occupied
}

/// Paths Git refused to write because the name existed, from `checkout-index`'s
/// stderr (`<path> already exists, no checkout`, one per line).
pub(crate) fn refused_paths(stderr: &str) -> (Vec<PathBuf>, bool) {
    let mut refused = Vec::new();
    let mut other = false;
    for line in stderr.lines().filter(|l| !l.trim().is_empty()) {
        match line.strip_suffix(" already exists, no checkout") {
            Some(p) => refused.push(PathBuf::from(OsStr::from_bytes(p.as_bytes()))),
            None => other = true,
        }
    }
    (refused, other)
}

/// What to do with the paths Git refused.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Refusals {
    /// Not ours: left exactly as found. The creation fails visibly.
    pub(crate) preserved: Vec<PathBuf>,
    /// Another spelling of a file Git itself just wrote in this operation (case
    /// or Unicode collision inside the tree). Git writes these in its own order.
    pub(crate) collisions: Vec<PathBuf>,
}

/// Sorts `refused` into preserved and collisions. `before` is what was occupied
/// before Git ran; `listed` is everything Git was asked to write.
///
/// A refused path that was free before Git ran is a collision only if the
/// volume says another listed path is the same file (same device and inode):
/// the filesystem decides, not a name-folding table. Anything else appeared
/// from outside, after the pre-scan, and is preserved.
pub(crate) fn classify_refusals(
    wt: &Path,
    refused: &[PathBuf],
    before: &HashSet<PathBuf>,
    listed: &[PathBuf],
) -> Refusals {
    let mut out = Refusals::default();
    let mut by_inode: Option<std::collections::HashMap<(u64, u64), Vec<&PathBuf>>> = None;
    for p in refused {
        if before.contains(p) {
            out.preserved.push(p.clone());
            continue;
        }
        let map = by_inode.get_or_insert_with(|| {
            let mut m: std::collections::HashMap<(u64, u64), Vec<&PathBuf>> =
                std::collections::HashMap::new();
            for q in listed.iter().filter(|q| !before.contains(*q)) {
                if let Ok(meta) = fs::symlink_metadata(wt.join(q)) {
                    m.entry((meta.dev(), meta.ino())).or_default().push(q);
                }
            }
            m
        });
        let alias = fs::symlink_metadata(wt.join(p))
            .ok()
            .and_then(|meta| map.get(&(meta.dev(), meta.ino())))
            .is_some_and(|peers| peers.iter().any(|q| *q != p));
        if alias {
            out.collisions.push(p.clone());
        } else {
            out.preserved.push(p.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_in_place_builds_at_the_final_path() {
        let l = Layout::new(
            Publication::InPlace,
            Path::new("/v/wts/a"),
            Path::new("/v/wts"),
            "op1",
        );
        assert_eq!(l.worktree, Path::new("/v/wts/a"));
        assert_eq!(l.stage, Path::new("/v/wts/.treepool-stage-op1"));
        assert!(l.holder.is_none());
    }

    #[test]
    fn layout_hidden_keeps_the_final_name_inside_the_operation_directory() {
        let l = Layout::new(
            Publication::Hidden,
            Path::new("/v/wts/my tree"),
            Path::new("/v/wts"),
            "op1",
        );
        assert_eq!(l.op_dir, Path::new("/v/wts/.treepool-stage-op1"));
        assert_eq!(l.stage, Path::new("/v/wts/.treepool-stage-op1/stage"));
        assert_eq!(
            l.worktree,
            Path::new("/v/wts/.treepool-stage-op1/tree/my tree")
        );
        assert_eq!(
            l.holder.as_deref(),
            Some(Path::new("/v/wts/.treepool-stage-op1/tree"))
        );
    }

    #[test]
    fn refused_lines_are_parsed_and_other_errors_are_flagged() {
        let (r, other) =
            refused_paths("a b/c.txt already exists, no checkout\nb already exists, no checkout\n");
        assert_eq!(r, vec![PathBuf::from("a b/c.txt"), PathBuf::from("b")]);
        assert!(!other);
        let (_, other) = refused_paths("error: unable to create file x (Not a directory)\n");
        assert!(other);
    }

    #[test]
    fn occupied_sees_files_directories_and_file_in_place_of_a_directory() {
        let d = tempfile::tempdir().unwrap();
        let wt = d.path();
        fs::create_dir_all(wt.join("src")).unwrap();
        fs::write(wt.join("src/a"), b"x").unwrap();
        fs::write(wt.join("dirfile"), b"x").unwrap();
        let paths: Vec<PathBuf> = ["src/a", "src/b", "dirfile/child", "new/deep"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let occ = occupied(wt, &paths);
        assert!(occ.contains(Path::new("src/a")));
        assert!(!occ.contains(Path::new("src/b")));
        assert!(occ.contains(Path::new("dirfile/child")));
        assert!(!occ.contains(Path::new("new/deep")));
    }

    #[test]
    fn link_exclusive_refuses_an_existing_name() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("tmp"), b"mine").unwrap();
        fs::write(d.path().join("index"), b"theirs").unwrap();
        let err = link_exclusive(&d.path().join("tmp"), &d.path().join("index")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(d.path().join("index")).unwrap(), b"theirs");
    }
}
