//! Answers the frozen [`StorageBackend`] trait: what a worktree this backend made
//! is, what it holds, and letting go of it.
//!
//! `reshare_candidates` and `estimate_reclaim` are real. `reshare` is retired
//! (2026-12-09, archive tag `archive/reshare-lane-2026-12-09`): the trait method
//! stays because the trait is frozen, and it always answers `Skipped` with
//! `Unsupported` after checking that the view is ours. `create_view` is one call
//! into `create`.
//!
//! # Order of a release
//!
//! `release` `Intent`, then check that Git can read `HEAD`, then remove the
//! marker, then `Done`. On doubt before the marker goes nothing is released and
//! the `Intent` is closed `Undone`. If removing the marker failed, it is closed
//! `Undone` only when a marker is provably still there; otherwise it stays open,
//! so `recover` keeps the partial release visible (#512 F7).
//!
//! # Limits
//!
//! `inspect` measures every worktree of the repository in one E24 space
//! inventory (the same scan as item 4.1), the main checkout included as the
//! clones' source: files at any path, tracked or untracked, and the kernel's
//! clone attributes. Blocks that a copy at another path, or outside the
//! scanned worktrees, shares are shared, not private. A scan that cannot
//! finish (the root is gone, over the file budget, I/O) is an error, never a
//! zero report. A non-empty file whose extents cannot be mapped is counted in
//! the report's `unmeasurable` slot (files, and `st_blocks * 512` as an upper
//! bound, a hard-linked file once). It is in no other number: not shared, not
//! private, not reclaimable. Zero-length files are exactly zero bytes and are
//! not in the slot. Bytes whose sharing no kernel signal could check
//! (`uncertain_bytes`) are in no number either; the frozen report has no slot
//! for them, and they are never counted as reclaimable.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::admin::{admin_dir, existing_marker, remove_marker};
use super::disk::canon;
use super::git_calls::{anchor_of, map_git, run_git};
use super::sources::inside_operation_dir;
use super::{CloneBackend, CreateOptions};
use crate::backend::{JournalReader, StorageBackend};
use crate::clone::journal::{classify, new_op_id, scan_op_records, state_dir, FileJournal};
use crate::clone::probe;
use crate::git::{Git, Worktree};
use crate::space::measure as space_measure;
use crate::types::{
    BackendError, BackendId, Candidate, Capability, Coverage, CreateOutcome, CreateRequest,
    Expectation, JournalState, PendingReason, ReclaimEstimate, RecoveryReport, ReleaseReport,
    ReshareOutcome, SkipReason, Unmeasurable, ViewHandle, ViewReport,
};

impl StorageBackend for CloneBackend {
    fn id(&self) -> BackendId {
        BackendId::new("clone")
    }

    fn probe(&self, volume: &Path) -> Result<Capability, BackendError> {
        probe::probe(volume)
    }

    /// Creates a worktree with default options. A request that must go to plain
    /// Git is `Ok(CreateOutcome::Delegate(reason))`. Callers that need other
    /// options use [`CloneBackend::create`].
    fn create_view(&self, req: &CreateRequest) -> Result<CreateOutcome, BackendError> {
        self.create(req, &CreateOptions::default())
    }

    fn inspect(&self, view: &ViewHandle) -> Result<ViewReport, BackendError> {
        let l = self.locate(view)?;
        match l.state {
            LocatedState::Pending => Ok(ViewReport {
                coverage: Coverage::Pending {
                    reason: PendingReason::OperationInProgress,
                },
                shared_bytes: 0,
                private_bytes: 0,
                unmeasurable: Unmeasurable::default(),
            }),
            // A missing path is never deletion: report it as unknown.
            LocatedState::Missing => Ok(ViewReport {
                coverage: Coverage::Unknown,
                shared_bytes: 0,
                private_bytes: 0,
                unmeasurable: Unmeasurable::default(),
            }),
            LocatedState::Managed => {
                let (shared_bytes, private_bytes, unmeasurable) = self.measure(view, &l)?;
                Ok(ViewReport {
                    coverage: Coverage::Managed,
                    shared_bytes,
                    private_bytes,
                    unmeasurable,
                })
            }
        }
    }

    fn reshare_candidates(&self, view: &ViewHandle) -> Result<Vec<Candidate>, BackendError> {
        self.locate_ready(view)?;
        let mut out = Vec::new();
        for f in tracked_files(&self.git, &view.path)? {
            let Ok(meta) = fs::symlink_metadata(view.path.join(&f.rel)) else {
                continue;
            };
            if meta.is_file() {
                out.push(Candidate {
                    view: view.clone(),
                    rel_path: f.rel,
                    observed: expectation_of(&meta),
                });
            }
        }
        Ok(out)
    }

    /// Retired: the re-share lane was removed (archive tag
    /// `archive/reshare-lane-2026-12-09`). A view this backend does not manage is
    /// still `ViewNotFound`; for ours, nothing is read or written.
    fn reshare(&self, c: &Candidate, _exp: &Expectation) -> Result<ReshareOutcome, BackendError> {
        self.locate_ready(&c.view)?;
        Ok(ReshareOutcome::Skipped {
            reason: SkipReason::Unsupported,
        })
    }

    fn estimate_reclaim(&self, view: &ViewHandle) -> Result<ReclaimEstimate, BackendError> {
        let l = self.locate_ready(view)?;
        let (_, private, unmeasurable) = self.measure(view, &l)?;
        Ok(ReclaimEstimate {
            reclaimable_bytes: private,
            unmeasurable,
        })
    }

    /// Clones are ordinary files, so nothing moves: the marker goes away and
    /// Git's state is verified. The worktree stays registered.
    fn release(&self, view: &ViewHandle) -> Result<ReleaseReport, BackendError> {
        let l = self.locate_ready(view)?;
        let op = new_op_id();
        let journal = FileJournal::at(state_dir(&l.common).join("journal.log"));
        journal.append(&op, "release", JournalState::Intent)?;
        // The worktree must still be sound for plain Git, and it is checked before
        // the managed marker goes. On doubt nothing is released and the `Intent` is
        // closed as undone: leaving it open made `recover` report the operation as
        // needing attention forever (#512 F7).
        let close_undone = || journal.append(&op, "release", JournalState::Undone);
        let head = match self.git.rev_parse(&view.path, "HEAD") {
            Ok(head) => head,
            Err(e) => {
                close_undone()?;
                return Err(map_git("verify HEAD before release", &e));
            }
        };
        if head.is_none() {
            close_undone()?;
            return Err(BackendError::Internal(
                "HEAD unreadable; the worktree stays managed".into(),
            ));
        }
        if let Err(e) = remove_marker(&l.admin) {
            // `remove_marker` is not atomic: it can take the current marker away and
            // then fail on the legacy one. Close the Intent only when a marker is
            // provably still there (management retained); otherwise the worktree may
            // now be unmanaged and release cannot be retried, so leave the Intent open
            // and let `recover` keep the partial release needing attention (#512 F7).
            if existing_marker(&l.admin).is_some() {
                close_undone()?;
            }
            return Err(BackendError::Io {
                kind: e.kind(),
                context: "remove managed marker".into(),
            });
        }
        journal.append(&op, "release", JournalState::Done)?;
        Ok(ReleaseReport::default())
    }

    /// Reports from the journal without changing anything: complete operations
    /// are `completed`, fully undone ones `rolled_back`, and anything
    /// unfinished is `needs_attention`, left visible and never guessed at.
    /// The frozen signature carries a journal and no repository, so it cannot
    /// act; settling interrupted operations is [`CloneBackend::recover_repo`].
    fn recover(&self, journal: &dyn JournalReader) -> Result<RecoveryReport, BackendError> {
        Ok(classify(&journal.entries()?))
    }
}

struct Located {
    common: PathBuf,
    admin: PathBuf,
    state: LocatedState,
    all: Vec<Worktree>,
}

enum LocatedState {
    Managed,
    Pending,
    /// Registered and ours, but the directory is gone or offline.
    Missing,
}

/// Files one space inventory may visit across a repository, the bound the daemon's
/// item 4.1 scan uses (`space_report::MAX_FILES`). `measure` is a read-only backend
/// call and must stay finite on a very large tree.
const MAX_MEASURE_FILES: u64 = 200_000;

impl CloneBackend {
    /// Finds `view` among the repository's registered worktrees and reads its
    /// state. `ViewNotFound` unless this backend manages it.
    fn locate(&self, view: &ViewHandle) -> Result<Located, BackendError> {
        let not_found = || BackendError::ViewNotFound {
            path: view.path.clone(),
        };
        if view.backend != self.id() {
            return Err(not_found());
        }
        let common = self.resolver.common_dir(&view.repo)?;
        let (listed, _) = anchor_of(&self.git, &common)?;
        let want = canon(&view.path);
        if listed.is_empty() {
            return Err(not_found());
        }
        let all = listed;
        let wt = all
            .iter()
            .find(|w| canon(&w.path) == want)
            .ok_or_else(not_found)?;
        let admin = admin_dir(&wt.path, &common).ok_or_else(not_found)?;
        let scan = scan_op_records(&common);
        let managed = existing_marker(&admin).is_some();
        // An operation record that cannot be read may belong to this very
        // worktree. Until it is dealt with, an unmarked worktree is pending,
        // never "not ours".
        if scan.busy_paths().contains(&want)
            || inside_operation_dir(&scan, &want)
            || (!managed && scan.has_unknown())
        {
            return Ok(Located {
                common,
                admin,
                state: LocatedState::Pending,
                all,
            });
        }
        if !managed {
            return Err(not_found());
        }
        let state = if view.path.is_dir() {
            LocatedState::Managed
        } else {
            LocatedState::Missing
        };
        Ok(Located {
            common,
            admin,
            state,
            all,
        })
    }

    /// Like `locate`, for calls that need a ready view.
    fn locate_ready(&self, view: &ViewHandle) -> Result<Located, BackendError> {
        let l = self.locate(view)?;
        match l.state {
            LocatedState::Managed => Ok(l),
            LocatedState::Pending | LocatedState::Missing => Err(BackendError::Busy),
        }
    }

    /// One E24 inventory over every worktree of the repository, the main checkout
    /// included as the clones' source (#512 F8). The old per-relative-path
    /// comparison charged blocks to the view as private when a sibling's copy sat
    /// at another path; the inventory maps every file of every worktree and reads
    /// the kernel's clone attributes, so a copy anywhere is shared, not private.
    fn measure(
        &self,
        view: &ViewHandle,
        l: &Located,
    ) -> Result<(u64, u64, Unmeasurable), BackendError> {
        let me = canon(&view.path);
        let mut trees: Vec<space_measure::Tree> = Vec::new();
        let mut view_id = "view".to_owned();
        for (i, w) in l.all.iter().enumerate() {
            // A missing or prunable directory cannot be scanned; its clones are
            // still seen as external references by the others' clone attributes.
            if !w.path.is_dir() || w.prunable.is_some() {
                continue;
            }
            let id = format!("wt{i}");
            if canon(&w.path) == me {
                view_id = id.clone();
            }
            trees.push(space_measure::Tree {
                id,
                root: w.path.clone(),
            });
        }
        if !trees.iter().any(|t| t.id == view_id) {
            trees.push(space_measure::Tree {
                id: view_id.clone(),
                root: view.path.clone(),
            });
        }
        // The daemon's item 4.1 bound keeps one call finite. An incomplete scan
        // (missing root, over the budget, I/O) is a failure, not a zero report:
        // the numbers are unknown, and the caller must not read them as "nothing
        // is private or reclaimable". Clone views live on APFS, where the kernel
        // clone signals are available, so `uncertain_bytes` is empty; it has no
        // slot in the frozen report and is never counted as reclaimable.
        let opts = space_measure::MeasureOptions {
            max_files: MAX_MEASURE_FILES,
            background_io: false,
        };
        match space_measure::measure(&trees, &opts).remove(&view_id) {
            Some(space_measure::SpaceState::Measured(m)) => Ok((
                m.shared_bytes,
                m.private_bytes,
                Unmeasurable {
                    files: m.unmeasurable_files,
                    allocated_upper_bound_bytes: m.unmeasurable_upper_bound_bytes,
                },
            )),
            Some(space_measure::SpaceState::NotMeasured(why)) => Err(BackendError::Internal(
                format!("space scan did not finish: {}", not_measured_text(&why)),
            )),
            None => Err(BackendError::Internal(
                "space scan reported nothing for the view".to_owned(),
            )),
        }
    }
}

/// A [`space_measure::NotMeasured`] reason in words, for the error `measure`
/// returns when the scan did not finish. It carries no paths or file contents.
fn not_measured_text(why: &space_measure::NotMeasured) -> String {
    match why {
        space_measure::NotMeasured::Missing => "the worktree root is missing".to_owned(),
        space_measure::NotMeasured::TooLarge { limit } => {
            format!("the scan would visit more than {limit} files")
        }
        space_measure::NotMeasured::Failed(text) => text.clone(),
    }
}

struct Tracked {
    rel: PathBuf,
}

/// Regular files (`100644`, `100755`) in the index of the worktree at `wt`.
fn tracked_files(git: &Git, wt: &Path) -> Result<Vec<Tracked>, BackendError> {
    let out = run_git(
        git,
        wt,
        &[OsStr::new("ls-files"), OsStr::new("-s"), OsStr::new("-z")],
        None,
        None,
    )
    .map_err(|_| BackendError::Internal("list tracked files".into()))?;
    if out.code != Some(0) {
        return Err(BackendError::Internal("list tracked files failed".into()));
    }
    let mut files = Vec::new();
    for rec in out.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let Some(tab) = rec.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let meta = &rec[..tab];
        if meta.starts_with(b"100644 ") || meta.starts_with(b"100755 ") {
            files.push(Tracked {
                rel: PathBuf::from(OsStr::from_bytes(&rec[tab + 1..])),
            });
        }
    }
    Ok(files)
}

fn expectation_of(m: &fs::Metadata) -> Expectation {
    Expectation {
        size: m.len(),
        mtime_ns: m.mtime() * 1_000_000_000 + m.mtime_nsec(),
        ctime_ns: m.ctime() * 1_000_000_000 + m.ctime_nsec(),
    }
}
