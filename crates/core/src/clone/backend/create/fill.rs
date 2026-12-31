//! Has Git build the index and write every file that was not published.
//!
//! # Order
//!
//! 1. `read-tree` builds the index in a private file, which is published with an
//!    exclusive hard link. An index that is already there is somebody's staged
//!    work: it stays and the step fails.
//! 2. `checkout-index -z --stdin` writes the paths we did not publish, without
//!    `-f`, so Git refuses an occupied name.
//! 3. Only names that collide inside this very run are written again with `-f`,
//!    and only when refusals are all Git reported.
//!
//! Tadpole never writes index contents.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::operation::{Cx, Fail};
use crate::clone::backend::admin::git_dir_of;
use crate::clone::backend::disk::{is_enospc, lacks_room};
use crate::clone::backend::git_calls::{nul_list, run_git, RunError};
use crate::clone::publish;

impl Cx<'_> {
    /// Git builds the index, then writes every path we did not publish.
    ///
    /// Nothing here replaces a name that is not ours (E20, see
    /// [`crate::clone::publish`]): the index is built privately and published
    /// with an exclusive link, and files are written without `-f`.
    pub(super) fn fill(
        &self,
        wt: &Path,
        staging: &Path,
        published: &HashSet<PathBuf>,
        sizes: &HashMap<PathBuf, u64>,
    ) -> Result<(), Fail> {
        let admin = git_dir_of(wt).ok_or_else(|| Fail::Other("worktree .git unreadable".into()))?;
        let private = admin.join(format!("index.tadpole-{}", self.op));
        let _ = fs::remove_file(&private);
        let git = self.git.clone().env("GIT_INDEX_FILE", &private);
        let built = self
            .git_as(
                &git,
                wt,
                &[OsStr::new("read-tree"), OsStr::new("HEAD")],
                None,
            )
            .and_then(
                |_| match publish::link_exclusive(&private, &admin.join("index")) {
                    Ok(()) => Ok(()),
                    // Somebody staged something here first. It is theirs.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        Err(Fail::Preserved(vec![admin.join("index")]))
                    }
                    Err(e) if is_enospc(&e) => Err(Fail::NoSpace),
                    Err(e) => Err(Fail::Other(format!("publish index: {}", e.kind()))),
                },
            );
        let _ = fs::remove_file(&private);
        built?;
        let listing = self.git(wt, &[OsStr::new("ls-files"), OsStr::new("-z")], None)?;
        let mut wanted: Vec<PathBuf> = Vec::new();
        let mut needed = 0u64;
        for path in listing.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let rel = Path::new(OsStr::from_bytes(path));
            if !published.contains(rel) {
                wanted.push(rel.to_path_buf());
                needed += sizes.get(rel).copied().unwrap_or(0);
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let before =
            publish::without_aliases_of_published(wt, publish::occupied(wt, &wanted), published);
        // Everything this run may have written: the collision check below must
        // see a published spelling as well as a wanted one.
        let ours: Vec<PathBuf> = wanted.iter().chain(published.iter()).cloned().collect();
        let out = match run_git(
            self.git,
            wt,
            &["checkout-index", "-z", "--stdin"].map(OsStr::new),
            Some(&nul_list(&wanted)),
            self.cancel.as_deref(),
        ) {
            Ok(o) => o,
            Err(RunError::Cancelled) => return Err(Fail::Cancelled),
            Err(RunError::Io(k)) => return Err(Fail::Other(format!("git io error: {k}"))),
        };
        if out.code == Some(0) {
            return Ok(());
        }
        let (refused, other) = publish::refused_paths(&out.stderr);
        // Git ends with 1 once it has been through its whole list, so refusals are
        // then all it left undone. Another status, a signal or silence says nothing
        // about the rest of the list: fail closed, and force nothing (#1012).
        let only_refusals = out.code == Some(1) && !refused.is_empty() && !other;
        let sorted = publish::classify_refusals(wt, &refused, &before, &ours);
        // Another spelling of a file Git just wrote in this very run: plain
        // Git's own order, for these names only.
        if only_refusals && !sorted.collisions.is_empty() {
            self.git(
                wt,
                &["checkout-index", "-f", "-z", "--stdin"].map(OsStr::new),
                Some(&nul_list(&sorted.collisions)),
            )?;
        }
        let mut kept = sorted.preserved;
        let extra: Vec<PathBuf> = before.into_iter().filter(|p| !kept.contains(p)).collect();
        kept.extend(extra);
        if !kept.is_empty() {
            return Err(Fail::Preserved(kept));
        }
        if out.stderr.contains("No space left on device") {
            return Err(Fail::NoSpace);
        }
        if !only_refusals {
            // Git reports a failed write without the system error and removes
            // the partial file. If the volume cannot hold what was needed, that
            // is a full disk.
            return Err(if lacks_room(staging.parent().unwrap_or(wt), needed) {
                Fail::NoSpace
            } else {
                Fail::Other(format!(
                    "git checkout-index exited {}: {}",
                    out.code
                        .map_or_else(|| "by a signal".to_owned(), |c| c.to_string()),
                    self.git_diagnostic(&out.stderr)
                ))
            });
        }
        Ok(())
    }
}
