//! Verification of staged clones, one at a time or on a few threads (#639).
//!
//! [`verify_staged`] is the only place a clone is judged; the serial primitive
//! and [`clone_batch`] both go through it, so they check the same things.
//!
//! # Ordering
//!
//! In a batch one thread clones, in input order, and takes every decision.
//! Worker threads only read staged files and answer. The rules that keep the
//! result the same as the serial loop:
//!
//! - A file is reported as cloned only after its own verification said yes,
//!   and [`clone_batch`] returns only when every verification has answered. An
//!   error returns no list at all.
//! - Answers are applied in the order the files were submitted. A rejected
//!   clone is unlinked and the next source tried by the cloning thread, into the
//!   staging directory it already holds for that file; workers never change
//!   staging.
//! - A name that is taken may be taken by a clone that is about to be rejected
//!   (serially it would be gone already). So every collision first settles all
//!   outstanding verifications and asks again: the first spelling that *passes*
//!   is kept.
//! - A rejection that leaves something under the name (the staged file was
//!   replaced, or could not be read) refuses the whole batch.

use super::{
    clone_unverified, clone_unverified_into, content_matches, file_meta, git_reference_meta,
    is_kind, mode_matches, openat, stat_at, stat_fd, unlink, BlobExpect, CloneError, CloneOpts,
    Dir, DirWalk, FileMeta, Stage,
};
use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};

/// Most verification threads a batch starts. Small on purpose: several
/// creations may run at once. With small files one thread keeps up with the
/// cloning; with large files two get most of what four would (#639).
const MAX_THREADS: usize = 2;
/// Clones waiting for an answer, per thread. Bounds the directory descriptors
/// held open beyond the walks.
const IN_FLIGHT_PER_THREAD: usize = 8;
/// How often (in files) the caller's check runs, as in the serial loop.
const CHECK_EVERY: usize = 64;

/// What [`clone_batch`] staged.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Batch {
    /// Files that passed verification, in input order.
    pub cloned: Vec<PathBuf>,
    /// Directories staging created, parents before children.
    pub created: Vec<PathBuf>,
    /// Something unexpected happened: the caller must publish nothing.
    pub refused: bool,
}

/// Why [`clone_batch`] stopped early. Nothing in staging may be published.
#[derive(Debug, PartialEq, Eq)]
pub enum BatchError<E> {
    /// The caller's check asked to stop.
    Stopped(E),
    NoSpace,
}

/// Verification threads for one batch.
pub fn verify_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS))
}

/// A refused clone. `remove`: the staged file is ours and must be unlinked.
pub(super) struct Rejected {
    pub(super) error: CloneError,
    pub(super) remove: bool,
}

fn keep(error: CloneError) -> Rejected {
    Rejected {
        error,
        remove: false,
    }
}

fn remove(error: CloneError) -> Rejected {
    Rejected {
        error,
        remove: true,
    }
}

fn open_err(errno: i32, context: &'static str) -> Rejected {
    keep(super::io_err(errno, context))
}

/// Proves that `name` in the staging directory `parent` is what Git would
/// write there: the expected blob, with the metadata of `reference`. Changes
/// nothing. `reference` is asked for only once the file type and mode pass.
pub(super) fn verify_staged(
    parent: RawFd,
    name: &CStr,
    expect: &BlobExpect,
    reference: &mut dyn FnMut() -> Result<FileMeta, CloneError>,
    abort: Option<&AtomicBool>,
) -> Result<(), Rejected> {
    // If the name no longer holds the file we created, report it and leave the
    // replacement alone.
    let staged = match openat(parent, name, libc::O_RDONLY | libc::O_NONBLOCK) {
        Ok(fd) => fd,
        Err(libc::ELOOP) => return Err(keep(CloneError::SymlinkRefused)),
        Err(libc::ENOENT) => return Err(keep(CloneError::DestinationChanged)),
        Err(e) => return Err(open_err(e, "open staged file")),
    };
    let st = stat_fd(staged.as_raw_fd()).map_err(|e| open_err(e, "stat staged file"))?;
    match stat_at(parent, name) {
        Ok(now) if now.st_dev == st.st_dev && now.st_ino == st.st_ino => {}
        _ => return Err(keep(CloneError::DestinationChanged)),
    }
    if !is_kind(&st, libc::S_IFREG) {
        return Err(keep(CloneError::DestinationChanged));
    }
    if !mode_matches(st.st_mode, expect) {
        return Err(remove(CloneError::ModeMismatch));
    }
    // Metadata plain Git would write differently: leave the file for Git.
    let reference = reference().map_err(keep)?;
    let actual = file_meta(staged.as_raw_fd()).map_err(|e| open_err(e, "read staged metadata"))?;
    if actual != reference {
        return Err(remove(CloneError::ModeMismatch));
    }
    if st.st_size as u64 != expect.size
        || !content_matches(File::from(staged), expect, abort).map_err(remove)?
    {
        return Err(remove(CloneError::ContentMismatch));
    }
    Ok(())
}

/// Errors after which the next source may still supply the file.
fn falls_back(e: &CloneError) -> bool {
    matches!(
        e,
        CloneError::SourceMissing
            | CloneError::SymlinkRefused
            | CloneError::NotRegularFile
            | CloneError::ContentMismatch
            | CloneError::ModeMismatch
            | CloneError::CrossVolume
    )
}

struct Job {
    parent: Arc<OwnedFd>,
    name: CString,
    expect: BlobExpect,
    reference: FileMeta,
    answer: mpsc::SyncSender<Result<(), Rejected>>,
}

/// A clone waiting for its answer.
struct Pending {
    file: usize,
    source: usize,
    parent: Arc<OwnedFd>,
    name: CString,
    answer: mpsc::Receiver<Result<(), Rejected>>,
}

fn worker(jobs: &Mutex<mpsc::Receiver<Job>>, abort: &AtomicBool) {
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else { return };
        if abort.load(Ordering::Relaxed) {
            continue;
        }
        #[cfg(test)]
        assert!(
            job.name.as_bytes() != tests::KILLS_ITS_VERIFIER.as_bytes(),
            "verification thread killed by the test"
        );
        let out = verify_staged(
            job.parent.as_raw_fd(),
            &job.name,
            &job.expect,
            &mut || Ok(job.reference.clone()),
            Some(abort),
        );
        // Nobody listening means the batch is over.
        let _ = job.answer.send(out);
    }
}

/// The cloning thread's state.
struct Run<'a, 'h> {
    sources: &'a [Dir],
    dst: &'a Dir,
    /// `dst` itself, for files at its top level.
    root: Arc<OwnedFd>,
    files: &'a [(&'a Path, BlobExpect)],
    opts: CloneOpts,
    walks: Vec<DirWalk>,
    dst_walk: DirWalk,
    jobs: mpsc::Sender<Job>,
    abort: &'a AtomicBool,
    window: usize,
    pending: VecDeque<Pending>,
    verified: Vec<bool>,
    refused: bool,
    collided: &'h mut dyn FnMut(&Path),
    hook: &'h mut dyn FnMut(Stage, &Path),
}

/// The only error that ends the cloning itself.
struct NoSpace;

impl Run<'_, '_> {
    /// Clones `file` from the first source from `source` on that can supply it
    /// and queues its verification. `held` is the staging directory an earlier
    /// source's clone of this file was made in.
    fn start(
        &mut self,
        file: usize,
        mut source: usize,
        held: Option<&Arc<OwnedFd>>,
    ) -> Result<(), NoSpace> {
        while source < self.sources.len() {
            match self.submit(file, source, held) {
                Ok(()) => return Ok(()),
                Err(e) if falls_back(&e) => source += 1,
                Err(CloneError::NoSpace) => return Err(NoSpace),
                Err(CloneError::Collision(_)) if !self.pending.is_empty() => self.settle_all()?,
                Err(CloneError::Collision(_)) => {
                    (self.collided)(self.files[file].0);
                    return Ok(());
                }
                Err(_) => {
                    self.refused = true;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn submit(
        &mut self,
        file: usize,
        source: usize,
        held: Option<&Arc<OwnedFd>>,
    ) -> Result<(), CloneError> {
        let (rel, expect) = self.files[file];
        let hook = &mut self.hook;
        let mut at = |stage| hook(stage, rel);
        let (walk, src) = (&mut self.walks[source], &self.sources[source]);
        let (parent, name) = match held {
            Some(held) => {
                let dir = held.as_raw_fd();
                let name = clone_unverified_into(walk, src, rel, dir, &expect, &mut at)?;
                (Arc::clone(held), name)
            }
            None => {
                let (_, name) = clone_unverified(
                    walk,
                    src,
                    rel,
                    &mut self.dst_walk,
                    self.dst,
                    &expect,
                    &self.opts,
                    &mut at,
                )?;
                let parent = self.dst_walk.held();
                (parent.unwrap_or_else(|| Arc::clone(&self.root)), name)
            }
        };
        let dir = parent.as_raw_fd();
        // Read now, as the serial path does: the directory's group and ACL at
        // this file's check, never an earlier file's.
        let reference = git_reference_meta(dir, expect.executable)?;
        let (answer, receive) = mpsc::sync_channel(1);
        let job = Job {
            parent: Arc::clone(&parent),
            name: name.clone(),
            expect,
            reference,
            answer,
        };
        // With no worker left the answer channel closes and the batch is refused.
        let _ = self.jobs.send(job);
        self.pending.push_back(Pending {
            file,
            source,
            parent,
            name,
            answer: receive,
        });
        Ok(())
    }

    /// Waits for the oldest verification and acts on it.
    fn settle(&mut self) -> Result<(), NoSpace> {
        let Some(p) = self.pending.pop_front() else {
            return Ok(());
        };
        match p.answer.recv() {
            Ok(Ok(())) => self.verified[p.file] = true,
            Ok(Err(r)) if r.remove => {
                unlink(p.parent.as_raw_fd(), &p.name);
                if falls_back(&r.error) {
                    self.start(p.file, p.source + 1, Some(&p.parent))?;
                } else {
                    self.refused = true;
                }
            }
            // Something else holds the name, or nothing could be checked.
            Ok(Err(_)) | Err(_) => self.refused = true,
        }
        Ok(())
    }

    fn settle_all(&mut self) -> Result<(), NoSpace> {
        while !self.pending.is_empty() {
            self.settle()?;
        }
        Ok(())
    }

    fn run<E>(&mut self, check: &mut dyn FnMut() -> Result<(), E>) -> Result<(), BatchError<E>> {
        for file in 0..self.files.len() {
            if file % CHECK_EVERY == 0 {
                check().map_err(BatchError::Stopped)?;
            }
            self.start(file, 0, None)
                .map_err(|NoSpace| BatchError::NoSpace)?;
            while self.pending.len() >= self.window {
                self.settle().map_err(|NoSpace| BatchError::NoSpace)?;
            }
        }
        while !self.pending.is_empty() {
            check().map_err(BatchError::Stopped)?;
            self.settle().map_err(|NoSpace| BatchError::NoSpace)?;
        }
        Ok(())
    }
}

impl Drop for Run<'_, '_> {
    /// Stops the workers early when the batch ends with clones outstanding.
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Relaxed);
    }
}

/// [`clone_file_walked`](super::clone_file_walked) for every file of `files`,
/// each from the first of `sources` that can supply it, with verification on
/// `threads` threads (at least one). Returns once every staged file has been
/// judged; the threads are gone by then. If the OS starts none of them, nothing
/// is cloned and the batch is refused.
///
/// `check` runs every few files and may stop the batch. `collided` is called
/// for a file whose name the volume already holds in staging, with staging as
/// the serial loop would have left it at that point.
pub fn clone_batch<E>(
    sources: &[Dir],
    dst: &Dir,
    files: &[(&Path, BlobExpect)],
    opts: &CloneOpts,
    threads: usize,
    check: &mut dyn FnMut() -> Result<(), E>,
    collided: &mut dyn FnMut(&Path),
) -> Result<Batch, BatchError<E>> {
    clone_batch_hooked(
        sources,
        dst,
        files,
        opts,
        threads,
        check,
        collided,
        &mut |_, _| {},
        &std::thread::Builder::new,
    )
}

/// The batch that staged nothing because it could not be set up.
fn not_started() -> Batch {
    Batch {
        refused: true,
        ..Batch::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn clone_batch_hooked<E>(
    sources: &[Dir],
    dst: &Dir,
    files: &[(&Path, BlobExpect)],
    opts: &CloneOpts,
    threads: usize,
    check: &mut dyn FnMut() -> Result<(), E>,
    collided: &mut dyn FnMut(&Path),
    hook: &mut dyn FnMut(Stage, &Path),
    worker_thread: &dyn Fn() -> std::thread::Builder,
) -> Result<Batch, BatchError<E>> {
    let Ok(root) = dst.fd.try_clone().map(Arc::new) else {
        return Ok(not_started());
    };
    let abort = AtomicBool::new(false);
    let (jobs, queue) = mpsc::channel();
    let queue = Arc::new(Mutex::new(queue));
    std::thread::scope(|scope| {
        // Under a thread limit fewer may start; a panic here would be a new way
        // for a creation to fail.
        let mut started = 0;
        for _ in 0..threads.max(1) {
            let (queue, abort) = (Arc::clone(&queue), &abort);
            let spawned = worker_thread().spawn_scoped(scope, move || worker(&queue, abort));
            started += usize::from(spawned.is_ok());
        }
        // Only the workers hold the receiver now. If they all die, it goes with
        // them, and so does every job still queued: no answer is waited for.
        drop(queue);
        if started == 0 {
            return Ok(not_started());
        }
        let mut run = Run {
            sources,
            dst,
            root,
            files,
            opts: *opts,
            walks: sources.iter().map(|_| DirWalk::new()).collect(),
            dst_walk: DirWalk::new(),
            jobs,
            abort: &abort,
            window: started * IN_FLIGHT_PER_THREAD,
            pending: VecDeque::new(),
            verified: vec![false; files.len()],
            refused: false,
            collided,
            hook,
        };
        run.run(check)?;
        Ok(Batch {
            cloned: files
                .iter()
                .zip(&run.verified)
                .filter(|(_, ok)| **ok)
                .map(|((rel, _), _)| rel.to_path_buf())
                .collect(),
            created: run.dst_walk.created().to_vec(),
            refused: run.refused,
        })
        // `run` drops here: the queue closes and the scope joins the workers.
    })
}

#[cfg(test)]
mod tests;
