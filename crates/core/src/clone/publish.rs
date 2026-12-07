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

use std::collections::{BTreeMap, HashSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::clone::primitive::Dir;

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

/// The staged files as a tree of names, to be moved into the worktree.
#[derive(Debug, Default)]
pub(crate) struct Node {
    files: Vec<OsString>,
    dirs: BTreeMap<OsString, Node>,
}

impl Node {
    pub(crate) fn insert(&mut self, rel: &Path) {
        let mut node = self;
        let mut parts = rel.components().peekable();
        while let Some(c) = parts.next() {
            let name = c.as_os_str().to_os_string();
            if parts.peek().is_none() {
                node.files.push(name);
            } else {
                node = node.dirs.entry(name).or_default();
            }
        }
    }

    /// Does the directory at `dir` hold exactly the names this node lists and
    /// nothing else (no leftover of a rejected clone, no other kind of entry)?
    /// Anything unreadable or unexpected is "no".
    fn is_exactly(&self, dir: &Path) -> bool {
        let Ok(rd) = fs::read_dir(dir) else {
            return false;
        };
        let (mut files, mut dirs) = (0, 0);
        for e in rd {
            let Ok(e) = e else { return false };
            let Ok(kind) = e.file_type() else {
                return false;
            };
            let name = e.file_name();
            if kind.is_dir() {
                match self.dirs.get(&name) {
                    Some(n) if n.is_exactly(&dir.join(&name)) => dirs += 1,
                    _ => return false,
                }
            } else if kind.is_file() && self.files.contains(&name) {
                files += 1;
            } else {
                return false;
            }
        }
        files == self.files.len() && dirs == self.dirs.len()
    }

    fn collect(&self, prefix: &Path, out: &mut HashSet<PathBuf>) {
        for f in &self.files {
            out.insert(prefix.join(f));
        }
        for (d, n) in &self.dirs {
            n.collect(&prefix.join(d), out);
        }
    }
}

/// Moves `from/name` to `to/name` and fails with `AlreadyExists` if the name is
/// taken in `to` (`renameatx_np` with `RENAME_EXCL`). Nothing is replaced.
pub(crate) fn rename_excl(from: &Dir, to: &Dir, name: &OsStr) -> io::Result<()> {
    let c =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: valid descriptors and one NUL-terminated name used for both sides.
    let rc = unsafe {
        libc::renameatx_np(
            from.raw_fd(),
            c.as_ptr(),
            to.raw_fd(),
            c.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Opens directory `name` under `parent` without following a final symlink.
fn open_dir_at(parent: &Dir, name: &OsStr) -> io::Result<Dir> {
    let c =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    parent.open_child(&c)
}

/// Moves what `node` names from `from` to `to`, never replacing an existing
/// name. `whole` allows a directory that is free in `to` to move in one call;
/// otherwise (and for a directory that exists) the entries move one by one.
/// Files and directories that were moved are added to `published` as paths under
/// `prefix`. A name that is taken is skipped, and so is everything under a
/// directory name taken by something that is not a directory (or is a symlink).
/// A directory moves whole only if reading it shows exactly the entries `node`
/// lists: a rejected clone whose removal failed (an immutable flag, say) is
/// still in staging and must not travel with its directory. `from_path` is the
/// path of `from`, for that reading only. `tick` runs once per entry and may
/// stop the walk.
#[allow(clippy::too_many_arguments)]
pub(crate) fn move_tree<E: From<MoveError>>(
    from: &Dir,
    from_path: &Path,
    to: &Dir,
    node: &Node,
    prefix: &Path,
    whole: bool,
    published: &mut HashSet<PathBuf>,
    tick: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), E> {
    for name in &node.files {
        tick()?;
        match rename_excl(from, to, name) {
            Ok(()) => {
                published.insert(prefix.join(name));
            }
            // Taken: left for Git, which refuses it and fails the creation.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(MoveError::new("publish", &e).into()),
        }
    }
    for (name, child) in &node.dirs {
        tick()?;
        let path = prefix.join(name);
        if whole && child.is_exactly(&from_path.join(name)) {
            match rename_excl(from, to, name) {
                Ok(()) => {
                    child.collect(&path, published);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(MoveError::new("publish", &e).into()),
            }
        }
        // Enter what is there, or make the directory as Git would.
        let into = match open_dir_at(to, name) {
            Ok(d) => d,
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => {
                to.make_dir(name, 0o777)
                    .map_err(|e| MoveError::new("publish dir", &e))?;
                open_dir_at(to, name).map_err(|e| MoveError::new("publish dir", &e))?
            }
            // A file or a symlink where a directory is needed is somebody's.
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => continue,
            Err(e) => return Err(MoveError::new("publish dir", &e).into()),
        };
        let out = open_dir_at(from, name).map_err(|e| MoveError::new("publish", &e))?;
        move_tree(
            &out,
            &from_path.join(name),
            &into,
            child,
            &path,
            whole,
            published,
            tick,
        )?;
    }
    Ok(())
}

/// A failure while moving staged names, with the caller's failure type made
/// from it.
#[derive(Debug)]
pub(crate) struct MoveError {
    pub(crate) no_space: bool,
    pub(crate) what: String,
}

impl MoveError {
    fn new(what: &str, e: &io::Error) -> Self {
        MoveError {
            no_space: e.raw_os_error() == Some(libc::ENOSPC)
                || e.raw_os_error() == Some(libc::EDQUOT),
            what: format!("{what}: {}", e.kind()),
        }
    }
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

    // ---- E1b: moving a staged tree ---------------------------------------

    fn staged_tree(root: &Path, files: &[&str]) -> Node {
        let mut node = Node::default();
        for f in files {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, format!("staged {f}")).unwrap();
            node.insert(Path::new(f));
        }
        node
    }

    fn run(
        from: &Path,
        to: &Path,
        node: &Node,
        whole: bool,
    ) -> Result<HashSet<PathBuf>, MoveError> {
        let (f, t) = (Dir::open(from).unwrap(), Dir::open(to).unwrap());
        let mut published = HashSet::new();
        move_tree(
            &f,
            from,
            &t,
            node,
            Path::new(""),
            whole,
            &mut published,
            &mut || Ok::<(), MoveError>(()),
        )?;
        Ok(published)
    }

    #[test]
    fn a_free_directory_moves_whole_and_every_file_is_published() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let node = staged_tree(&from, &["top", "a/b/one", "a/two", "c/three"]);
        let got = run(&from, &to, &node, true).unwrap();
        let want: HashSet<PathBuf> = ["top", "a/b/one", "a/two", "c/three"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(got, want);
        assert_eq!(fs::read(to.join("a/b/one")).unwrap(), b"staged a/b/one");
        assert!(!from.join("a").exists(), "moved, not copied");
    }

    #[test]
    fn a_taken_name_is_never_replaced_and_what_is_free_beside_it_still_moves() {
        for whole in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let (from, to) = (d.path().join("from"), d.path().join("to"));
            fs::create_dir(&from).unwrap();
            fs::create_dir(&to).unwrap();
            let node = staged_tree(&from, &["a/mine", "a/theirs", "b/new", "top"]);
            // An early editor saved these before publication.
            fs::create_dir(to.join("a")).unwrap();
            fs::write(to.join("a/theirs"), b"early edit").unwrap();
            fs::write(to.join("top"), b"early top").unwrap();
            let got = run(&from, &to, &node, whole).unwrap();
            assert_eq!(fs::read(to.join("a/theirs")).unwrap(), b"early edit");
            assert_eq!(fs::read(to.join("top")).unwrap(), b"early top");
            assert_eq!(fs::read(to.join("a/mine")).unwrap(), b"staged a/mine");
            assert_eq!(fs::read(to.join("b/new")).unwrap(), b"staged b/new");
            assert!(got.contains(Path::new("a/mine")) && got.contains(Path::new("b/new")));
            assert!(!got.contains(Path::new("a/theirs")) && !got.contains(Path::new("top")));
            // The refused files are still in staging for cleanup.
            assert!(from.join("a/theirs").exists() && from.join("top").exists());
        }
    }

    #[test]
    fn a_file_or_symlink_where_a_directory_is_needed_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let (from, to, outside) = (
            d.path().join("from"),
            d.path().join("to"),
            d.path().join("outside"),
        );
        for p in [&from, &to, &outside] {
            fs::create_dir(p).unwrap();
        }
        let node = staged_tree(&from, &["dir/x", "link/y", "ok/z"]);
        fs::write(to.join("dir"), b"a file").unwrap();
        std::os::unix::fs::symlink(&outside, to.join("link")).unwrap();
        let got = run(&from, &to, &node, true).unwrap();
        assert_eq!(fs::read(to.join("dir")).unwrap(), b"a file");
        assert!(
            fs::read_dir(&outside).unwrap().next().is_none(),
            "no escape"
        );
        assert_eq!(got, HashSet::from([PathBuf::from("ok/z")]));
    }

    #[test]
    fn without_whole_moves_directories_are_made_with_the_umask_and_files_move_singly() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let node = staged_tree(&from, &["a/b/one"]);
        run(&from, &to, &node, false).unwrap();
        assert!(from.join("a/b").is_dir(), "the staged directory stayed");
        assert_eq!(fs::read(to.join("a/b/one")).unwrap(), b"staged a/b/one");
        let probe = to.join("probe");
        fs::create_dir(&probe).unwrap();
        assert_eq!(
            fs::metadata(to.join("a")).unwrap().mode() & 0o7777,
            fs::metadata(&probe).unwrap().mode() & 0o7777
        );
    }

    #[test]
    fn rename_excl_refuses_an_existing_name() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("n"), b"mine").unwrap();
        fs::write(to.join("n"), b"theirs").unwrap();
        let (f, t) = (Dir::open(&from).unwrap(), Dir::open(&to).unwrap());
        let err = rename_excl(&f, &t, OsStr::new("n")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(to.join("n")).unwrap(), b"theirs");
        assert_eq!(fs::read(from.join("n")).unwrap(), b"mine");
    }

    #[test]
    fn a_directory_holding_a_leftover_never_moves_whole() {
        // A rejected clone that could not be removed is still in staging.
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        let node = staged_tree(&from, &["d/good", "d/sub/also", "e/fine"]);
        fs::write(from.join("d/bad"), b"rejected, not hashed").unwrap();
        fs::create_dir(from.join("d/sub/empty")).unwrap();
        let got = run(&from, &to, &node, true).unwrap();
        assert!(!to.join("d/bad").exists(), "the leftover was published");
        assert!(!to.join("d/sub/empty").exists());
        assert_eq!(fs::read(to.join("d/good")).unwrap(), b"staged d/good");
        assert_eq!(
            fs::read(to.join("d/sub/also")).unwrap(),
            b"staged d/sub/also"
        );
        // The clean sibling still moves in one call.
        assert!(!from.join("e").exists());
        assert_eq!(
            got,
            HashSet::from(["d/good", "d/sub/also", "e/fine"].map(PathBuf::from))
        );
        assert!(from.join("d/bad").exists(), "left in staging for cleanup");
    }
}
