//! The store's directories, its lock, stage directories and the sweep (design 4.1).
//!
//! ```text
//! <git common dir>/treepool/deps/
//!   seeds/<key>/{tree,marker.json}   a seed; complete only when marker.json exists
//!   seeds/<key>.partial/             a capture in progress or killed
//!   seeds/<key>.used                 empty file; its mtime is the last use (for eviction)
//!   stage/<op>/                      one operation's clones, scratch and removals; always removed
//!   lock                             flock: exclusive for capture, sweep and eviction; shared
//!                                    while cloning out of a seed
//!   events                           see `events`
//! ```
//!
//! Nothing here is ever inside a worktree. A stage directory is named `<pid>-<nanos>-<n>`, so
//! a later run can tell whether its owner is gone.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::events::Reason;

/// How long a busy lock is retried before the answer is `lock_busy`.
const LOCK_WAIT: Duration = Duration::from_millis(150);

/// A stage directory younger than this is never swept, even if its owner looks gone.
pub const STALE_STAGE_AGE: Duration = Duration::from_secs(3600);

/// The seed store of one repository.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The store under `<common_git_dir>/treepool/deps`. Nothing is created.
    pub fn new(common_git_dir: &Path) -> Self {
        Store {
            root: common_git_dir.join("treepool").join("deps"),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn seeds(&self) -> PathBuf {
        self.root.join("seeds")
    }
    pub fn stage(&self) -> PathBuf {
        self.root.join("stage")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.root.join("lock")
    }
    pub fn events_file(&self) -> PathBuf {
        self.root.join("events")
    }
    pub fn seed_dir(&self, key_hex: &str) -> PathBuf {
        self.seeds().join(key_hex)
    }
    pub fn partial_dir(&self, key_hex: &str) -> PathBuf {
        self.seeds().join(format!("{key_hex}.partial"))
    }
    pub fn used_file(&self, key_hex: &str) -> PathBuf {
        self.seeds().join(format!("{key_hex}.used"))
    }

    /// Creates the directories (mode `0700`). Refuses a `deps` or `treepool` directory that is
    /// a symlink: the store must be the real directory inside the Git directory.
    pub fn ensure(&self) -> io::Result<()> {
        for d in [self.root.parent().expect("has a parent"), &self.root] {
            match fs::symlink_metadata(d) {
                Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                    return Err(io::Error::other("the store path is not a real directory"));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(d)?;
                }
                Err(e) => return Err(e),
            }
        }
        for d in [self.seeds(), self.stage()] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)?;
        }
        Ok(())
    }

    /// Takes the store lock without waiting. `shared` for reading a seed, exclusive for
    /// capture, sweep and eviction. Released when the guard drops (or the process dies).
    pub fn lock(&self, shared: bool) -> Result<LockGuard, Reason> {
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.lock_file())?;
        let op = if shared { libc::LOCK_SH } else { libc::LOCK_EX } | libc::LOCK_NB;
        // A process forked by another thread holds a copy of this descriptor until its `exec`
        // closes it (`O_CLOEXEC`), so a lock just released can look held for a moment. Wait a
        // short, bounded time before calling it busy.
        let deadline = std::time::Instant::now() + LOCK_WAIT;
        loop {
            // SAFETY: a valid descriptor and a valid flock operation.
            if unsafe { libc::flock(f.as_raw_fd(), op) } == 0 {
                return Ok(LockGuard { _file: f });
            }
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EWOULDBLOCK) {
                return Err(Reason::from_io(&e));
            }
            if std::time::Instant::now() >= deadline {
                return Err(Reason::LockBusy);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Starts an operation: a fresh `stage/<id>/` directory.
    pub fn new_op(&self) -> io::Result<Op> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let id = format!(
            "{}-{nanos:x}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let dir = self.stage().join(&id);
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Op { id, dir })
    }

    /// Marks the use of a seed for eviction: creates `<key>.used` and sets its mtime to now.
    pub fn touch_used(&self, key_hex: &str) {
        if let Ok(f) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.used_file(key_hex))
        {
            let _ = f.set_modified(SystemTime::now());
        }
    }
}

/// The lock, held while this value lives.
#[derive(Debug)]
pub struct LockGuard {
    _file: File,
}

/// One operation's stage directory.
#[derive(Debug)]
pub struct Op {
    pub id: String,
    pub dir: PathBuf,
}

impl Op {
    /// The throwaway `HOME`, temp and cache directories for package-manager processes, created
    /// now. Every path the cleaned environment names lies under it.
    pub fn scratch(&self) -> io::Result<PathBuf> {
        let s = self.dir.join("scratch");
        for d in ["home", "tmp", "cache"] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(s.join(d))?;
        }
        Ok(s)
    }

    /// Removes the stage directory and everything in it.
    pub fn remove(&self) {
        let _ = force_remove(&self.dir);
    }
}

/// Removes `p` without following symlinks, making directories writable first (a package may
/// ship a read-only directory; a seed's top is `0500`).
pub fn force_remove(p: &Path) -> io::Result<()> {
    let m = match fs::symlink_metadata(p) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !m.is_dir() {
        return fs::remove_file(p);
    }
    if m.permissions().mode() & 0o700 != 0o700 {
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    }
    for e in fs::read_dir(p)? {
        force_remove(&e?.path())?;
    }
    fs::remove_dir(p)
}

/// `true` if a process with this id exists (or exists but is not ours).
pub fn pid_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let rc = unsafe { libc::kill(pid as i32, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// What a sweep removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    pub stages: u64,
    pub partials: u64,
    pub unmarked: u64,
}

/// Removes, under the exclusive lock: stage directories whose owner is gone and which are
/// older than `min_age`; `<key>.partial` directories; seed directories without a readable
/// marker; and `.used` files of seeds that no longer exist. A valid seed is never touched.
pub fn sweep(
    store: &Store,
    min_age: Duration,
    is_alive: &dyn Fn(u32) -> bool,
    now: SystemTime,
) -> Result<SweepReport, Reason> {
    store.ensure()?;
    let _lock = store.lock(false)?;
    let mut out = SweepReport::default();

    for e in fs::read_dir(store.stage())?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid: Option<u32> = name.split('-').next().and_then(|p| p.parse().ok());
        if pid.is_some_and(is_alive) {
            continue;
        }
        let age = fs::symlink_metadata(e.path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .unwrap_or(Duration::ZERO);
        if age >= min_age && force_remove(&e.path()).is_ok() {
            out.stages += 1;
        }
    }

    let mut seeds: Vec<String> = Vec::new();
    for e in fs::read_dir(store.seeds())?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if name.ends_with(".used") {
            continue;
        }
        if name.ends_with(".partial") {
            if remove_seed_dir(store, &name).is_ok() {
                out.partials += 1;
            }
            continue;
        }
        let marker_ok = fs::symlink_metadata(path.join("marker.json")).is_ok_and(|m| m.is_file())
            && fs::read_to_string(path.join("marker.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some_and(|v| v.is_object());
        if marker_ok {
            seeds.push(name);
        } else if remove_seed_dir(store, &name).is_ok() {
            out.unmarked += 1;
        }
    }
    for e in fs::read_dir(store.seeds())?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(key) = name.strip_suffix(".used") {
            if !seeds.iter().any(|s| s == key) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    Ok(out)
}

/// Removes `seeds/<name>` (a seed or a partial) by renaming it into a fresh stage directory
/// and deleting it there, so a reader never sees half a seed. Caller holds the exclusive lock.
pub fn remove_seed_dir(store: &Store, name: &str) -> io::Result<()> {
    let from = store.seeds().join(name);
    if fs::symlink_metadata(&from).is_err() {
        return Ok(());
    }
    // A seed's top directories are `0500`; renaming a directory needs write permission on it.
    for d in [from.join("tree"), from.clone()] {
        if fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
            fs::set_permissions(&d, fs::Permissions::from_mode(0o700))?;
        }
    }
    let op = store.new_op()?;
    let moved = op.dir.join("gone");
    let r = fs::rename(&from, &moved).and_then(|()| force_remove(&moved));
    op.remove();
    if !name.ends_with(".partial") {
        let _ = fs::remove_file(store.used_file(name));
    }
    r
}

/// The seconds since the epoch of `t`, `0` before it.
pub fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The device, inode and change time of `p` (no symlink followed). Used to recognise a
/// directory we published and nothing has touched since.
pub fn identity(p: &Path) -> io::Result<(u64, u64, i64, i64)> {
    let m = fs::symlink_metadata(p)?;
    Ok((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}
