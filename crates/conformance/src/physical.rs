//! Physical extent measurement (backlog item 0.8).
//!
//! `st_blocks` (used by the 0.5 oracle) counts a block once per file that
//! references it, so APFS clones look like full copies. This module measures
//! what is *physically* allocated: it maps each file's contents to device
//! byte ranges with `fcntl(F_LOG2PHYS_EXT)` and compares ranges across files.
//!
//! - [`physical_extents`]: one file to a merged [`ExtentSet`], or an
//!   [`UnmeasurableReason`]. A file that cannot be mapped is never reported
//!   as zero bytes.
//! - [`cohort`]: several trees to `distinct`, `shared` (referenced by 2+
//!   files) and `private` (exactly 1) byte counts plus the unmeasurable list.
//! - [`IsolatedVolume`]: a fixed-size APFS disk image, so free space can be
//!   compared with `distinct_bytes` without unrelated activity.
//!
//! Deliberately independent of `tadpole-core`: this is a test oracle, and
//! production space accounting is a separate item (4.1).
//!
//! Scope and limits:
//!
//! - Counts file data forks only, rounded up to the volume block size.
//!   Excludes directory and allocation metadata, extended attributes,
//!   snapshots and allocation beyond EOF.
//! - Hard links to one inode count as one file.
//! - Files must not change while being measured.
//! - Never reads or logs file contents; only sizes, flags and offsets.
//! - Run on disposable directories or the isolated image only
//!   (docs/spikes/README.md).

use std::collections::HashSet;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::mem::MaybeUninit;
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Sorted, non-overlapping, non-adjacent physical byte ranges on one device.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtentSet {
    ranges: Vec<Range<u64>>,
}

impl ExtentSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build from arbitrary ranges: sorts, drops empty ones, merges overlapping
    /// and adjacent ones.
    pub fn from_ranges(ranges: impl IntoIterator<Item = Range<u64>>) -> Self {
        let mut all: Vec<Range<u64>> = ranges.into_iter().filter(|r| r.start < r.end).collect();
        all.sort_by_key(|r| (r.start, r.end));
        let mut merged: Vec<Range<u64>> = Vec::with_capacity(all.len());
        for r in all {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => merged.push(r),
            }
        }
        Self { ranges: merged }
    }

    pub fn ranges(&self) -> &[Range<u64>] {
        &self.ranges
    }

    /// Total bytes covered.
    pub fn bytes(&self) -> u64 {
        self.ranges.iter().map(|r| r.end - r.start).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn union(&self, other: &ExtentSet) -> ExtentSet {
        Self::from_ranges(self.ranges.iter().chain(&other.ranges).cloned())
    }
}

/// Why a file has no trustworthy physical extents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnmeasurableReason {
    /// Zero-length file: nothing to map, and not counted as a measured zero.
    ZeroLength,
    /// `UF_COMPRESSED` (decmpfs): data lives in an xattr or resource fork.
    Compressed,
    /// `SEEK_HOLE` found a hole before EOF. `F_LOG2PHYS_EXT` silently maps
    /// holes to bogus offsets, so sparse files cannot be trusted.
    SparseHoles,
    /// Not a regular file (directory, FIFO, socket, device).
    NotRegular,
    /// `open` failed with this errno (a symlink fails with `ELOOP`).
    OpenFailed(i32),
    /// `fstat`, `fstatvfs` or `lseek` failed with this errno.
    ProbeFailed(i32),
    /// `fcntl(F_LOG2PHYS_EXT)` failed with this errno.
    MappingFailed(i32),
    /// The mapped device offset was not a multiple of the volume block size.
    Misaligned { file_offset: u64 },
    /// The kernel returned no contiguous bytes for a region inside the file.
    NoProgress { file_offset: u64 },
    /// File size changed while it was being measured.
    ChangedDuringMeasurement,
}

fn errno_of(e: &std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(libc::EIO)
}

fn c_path(path: &Path) -> std::io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))
}

/// Volume allocation block size for the filesystem holding `path`, from
/// `statvfs.f_frsize`. Never assumed to be 4096.
pub fn volume_block_size(path: &Path) -> std::io::Result<u64> {
    let c = c_path(path)?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is NUL-terminated and `st` is writable memory of the right
    // type; `statvfs` initializes it when it returns 0.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: rc == 0, so the struct is initialized.
    Ok(unsafe { st.assume_init() }.f_frsize)
}

fn fd_block_size(file: &File) -> std::io::Result<u64> {
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `file` owns a valid descriptor; `st` as above.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: rc == 0, so the struct is initialized.
    Ok(unsafe { st.assume_init() }.f_frsize)
}

/// Merged physical byte ranges of one regular file (symlinks are not
/// followed). Ranges are in device bytes, start and end aligned to the volume
/// block size, so a partial last block counts whole.
pub fn physical_extents(path: &Path) -> Result<ExtentSet, UnmeasurableReason> {
    let file = OpenOptions::new()
        .read(true)
        // O_NONBLOCK: never hang opening a FIFO. O_NOFOLLOW: no symlinks.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| UnmeasurableReason::OpenFailed(errno_of(&e)))?;
    let meta = file
        .metadata()
        .map_err(|e| UnmeasurableReason::ProbeFailed(errno_of(&e)))?;
    if !meta.is_file() {
        return Err(UnmeasurableReason::NotRegular);
    }
    let size = meta.len();
    if size == 0 {
        return Err(UnmeasurableReason::ZeroLength);
    }
    if meta.st_flags() & libc::UF_COMPRESSED != 0 {
        return Err(UnmeasurableReason::Compressed);
    }
    let bs = fd_block_size(&file).map_err(|e| UnmeasurableReason::ProbeFailed(errno_of(&e)))?;
    if bs == 0 {
        return Err(UnmeasurableReason::ProbeFailed(libc::EINVAL));
    }

    // The first hole of a dense file is EOF itself.
    // SAFETY: valid descriptor; lseek has no memory arguments.
    let hole = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_HOLE) };
    if hole < 0 {
        return Err(UnmeasurableReason::ProbeFailed(errno_of(
            &std::io::Error::last_os_error(),
        )));
    }
    if (hole as u64) < size {
        return Err(UnmeasurableReason::SparseHoles);
    }

    let mut ranges = Vec::new();
    let mut pos = 0u64;
    while pos < size {
        let mut l2p = libc::log2phys {
            l2p_flags: 0,
            l2p_contigbytes: (size - pos) as libc::off_t,
            l2p_devoffset: pos as libc::off_t,
        };
        // SAFETY: F_LOG2PHYS_EXT reads and writes a `struct log2phys`; `l2p`
        // is one, with the kernel's packed(4) layout, and outlives the call.
        let rc = unsafe {
            libc::fcntl(
                file.as_raw_fd(),
                libc::F_LOG2PHYS_EXT,
                &mut l2p as *mut libc::log2phys,
            )
        };
        if rc == -1 {
            return Err(UnmeasurableReason::MappingFailed(errno_of(
                &std::io::Error::last_os_error(),
            )));
        }
        let (length, dev) = (l2p.l2p_contigbytes, l2p.l2p_devoffset);
        if length <= 0 || dev < 0 {
            return Err(UnmeasurableReason::NoProgress { file_offset: pos });
        }
        let (length, dev) = (length as u64, dev as u64);
        if dev % bs != 0 {
            return Err(UnmeasurableReason::Misaligned { file_offset: pos });
        }
        let take = length.min(size - pos);
        ranges.push(dev..dev + take.div_ceil(bs) * bs);
        pos += take;
    }

    match file.metadata() {
        Ok(m) if m.len() == size => Ok(ExtentSet::from_ranges(ranges)),
        Ok(_) => Err(UnmeasurableReason::ChangedDuringMeasurement),
        Err(e) => Err(UnmeasurableReason::ProbeFailed(errno_of(&e))),
    }
}

/// A file that was left out of the byte counts, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasurable {
    pub path: PathBuf,
    pub reason: UnmeasurableReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CohortReport {
    /// Bytes in the union of all measured files' extents.
    pub distinct_bytes: u64,
    /// Bytes referenced by two or more measured files.
    pub shared_bytes: u64,
    /// Bytes referenced by exactly one measured file.
    pub private_bytes: u64,
    /// Regular files that contributed extents (hard links counted once).
    pub measured_files: usize,
    /// Files not counted in any total above, sorted by path.
    pub unmeasurable: Vec<Unmeasurable>,
}

#[derive(Debug)]
pub enum CohortError {
    Io(PathBuf, std::io::Error),
    /// Files on different devices: their physical offsets are not comparable.
    MixedVolumes {
        first: PathBuf,
        other: PathBuf,
    },
}

impl std::fmt::Display for CohortError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::MixedVolumes { first, other } => write!(
                f,
                "cohort spans volumes: {} and {}",
                first.display(),
                other.display()
            ),
        }
    }
}

impl std::error::Error for CohortError {}

/// `(distinct, shared, private)` byte counts for per-file extent sets (one
/// entry per file). `distinct == shared + private`. Pure; used by [`cohort`].
pub fn account(files: &[ExtentSet]) -> (u64, u64, u64) {
    let mut events: Vec<(u64, i64)> = files
        .iter()
        .flat_map(|f| f.ranges())
        .flat_map(|r| [(r.start, 1), (r.end, -1)])
        .collect();
    events.sort_unstable();
    let (mut distinct, mut shared, mut private) = (0u64, 0u64, 0u64);
    let (mut depth, mut prev) = (0i64, 0u64);
    for (pos, delta) in events {
        let span = pos - prev;
        if depth >= 1 {
            distinct += span;
            if depth >= 2 {
                shared += span;
            } else {
                private += span;
            }
        }
        depth += delta;
        prev = pos;
    }
    (distinct, shared, private)
}

/// Measure every regular file under `roots` (files or directories; symlinks
/// are not followed and not counted). Hard links to one inode count once.
/// All files must live on one device.
pub fn cohort<P: AsRef<Path>>(roots: &[P]) -> Result<CohortReport, CohortError> {
    let mut stack: Vec<PathBuf> = roots
        .iter()
        .rev()
        .map(|p| p.as_ref().to_path_buf())
        .collect();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut device: Option<(u64, PathBuf)> = None;
    let mut sets = Vec::new();
    let mut unmeasurable = Vec::new();

    while let Some(path) = stack.pop() {
        let meta = fs::symlink_metadata(&path).map_err(|e| CohortError::Io(path.clone(), e))?;
        if meta.is_dir() {
            let mut kids: Vec<PathBuf> = fs::read_dir(&path)
                .map_err(|e| CohortError::Io(path.clone(), e))?
                .map(|e| e.map(|e| e.path()))
                .collect::<Result<_, _>>()
                .map_err(|e| CohortError::Io(path.clone(), e))?;
            kids.sort();
            stack.extend(kids.into_iter().rev());
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        match &device {
            None => device = Some((meta.dev(), path.clone())),
            Some((dev, first)) if *dev != meta.dev() => {
                return Err(CohortError::MixedVolumes {
                    first: first.clone(),
                    other: path,
                })
            }
            Some(_) => {}
        }
        if !seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        match physical_extents(&path) {
            Ok(set) => sets.push(set),
            Err(reason) => unmeasurable.push(Unmeasurable { path, reason }),
        }
    }

    unmeasurable.sort_by(|a, b| a.path.cmp(&b.path));
    let (distinct_bytes, shared_bytes, private_bytes) = account(&sets);
    Ok(CohortReport {
        distinct_bytes,
        shared_bytes,
        private_bytes,
        measured_files: sets.len(),
        unmeasurable,
    })
}

/// Environment variable: when set to `1`, tests that need the isolated image
/// fail instead of skipping loudly when `hdiutil` cannot create or attach it.
pub const REQUIRE_VOLUME_ENV: &str = "TREEPOOL_REQUIRE_ISOLATED_VOLUME";

#[derive(Debug)]
pub struct VolumeError(pub String);

impl std::fmt::Display for VolumeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VolumeError {}

static VOLUMES: AtomicU64 = AtomicU64::new(0);

/// Held while one volume is created and attached, so the many tests of one
/// binary never run `hdiutil create` or `attach` at the same moment.
/// Detaching is not covered: `Drop` takes no part in it.
static SETUP: Mutex<()> = Mutex::new(());

/// How long `create` keeps asking while `hdiutil` answers "Resource busy".
/// [PROPOSED]: a patience budget, not a measured number.
const CREATE_BUDGET: Duration = Duration::from_secs(30);
const CREATE_PAUSE: Duration = Duration::from_millis(500);

fn hdiutil(tool: &str, args: &[&std::ffi::OsStr]) -> Result<(), VolumeError> {
    let out = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| VolumeError(format!("cannot run hdiutil: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(VolumeError(format!(
            "hdiutil {} failed ({}): {}",
            args.first()
                .map_or_else(String::new, |a| a.to_string_lossy().into_owned()),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

/// Time as the retry loops below see it. Production uses the real clock; tests swap in one
/// that never really waits, so what a loop does when its budget runs out can be proved from
/// call counts and error text, not from how long a loaded machine happened to take.
trait Clock {
    /// Time since an arbitrary fixed origin; never goes backwards.
    fn now(&self) -> Duration;
    /// Wait for `d`.
    fn wait(&self, d: Duration);
}

struct RealClock(std::time::Instant);

impl RealClock {
    fn new() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for RealClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn wait(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// `hdiutil` again and again while it answers "Resource busy", for at most
/// `budget`; `before_retry` runs between attempts. Any other failure, and the
/// last busy one, is returned at once, the busy one with the attempts made and
/// the disk-image processes then running.
fn hdiutil_while_busy(
    tool: &str,
    args: &[&std::ffi::OsStr],
    budget: Duration,
    pause: Duration,
    before_retry: impl Fn(),
    clock: &dyn Clock,
) -> Result<(), VolumeError> {
    let began = clock.now();
    let elapsed = || clock.now() - began;
    let mut attempts = 1_u32;
    loop {
        let err = match hdiutil(tool, args) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        if !err.0.contains("Resource busy") {
            return Err(err);
        }
        if elapsed() + pause >= budget {
            return Err(VolumeError(format!(
                "{err}; still busy after {attempts} attempts in {:.1} s. Disk-image processes: {}",
                elapsed().as_secs_f64(),
                disk_image_processes()
            )));
        }
        before_retry();
        clock.wait(pause);
        attempts += 1;
    }
}

/// `ps` lines of the processes that could be holding disk-image machinery,
/// for the failure message of a create that stayed busy.
fn disk_image_processes() -> String {
    match Command::new("/bin/ps")
        .args(["-axo", "pid,etime,command"])
        .output()
    {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let lines: Vec<String> = text
                .lines()
                .filter(|l| {
                    ["hdiutil", "diskimages", "newfs_apfs", "diskarbitrationd"]
                        .iter()
                        .any(|k| l.contains(k))
                })
                .take(12)
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            if lines.is_empty() {
                "none".to_string()
            } else {
                lines.join(" | ")
            }
        }
        Err(e) => format!("ps unavailable: {e}"),
    }
}

/// Create the sparse APFS image `image` of `size_mib` MiB and attach it at `mount`, with the
/// patience and the one-at-a-time rule of [`IsolatedVolume::create`]: a "Resource busy"
/// answer is asked again for up to 30 s and only one create or attach runs per process at a
/// time. For test helpers that need their own image (a volume they detach and attach again
/// on purpose); they must not call `hdiutil create` themselves, which has neither (#457: the
/// daemon's reconcile tests did, and failed on a busy runner at the first refusal). On
/// failure nothing is left attached; the caller owns the directory of `image`.
pub fn create_and_attach_image(
    image: &Path,
    mount: &Path,
    size_mib: u64,
    volname: &str,
) -> Result<(), VolumeError> {
    create_and_attach_image_as(image, mount, size_mib, volname, "APFS")
}

/// [`create_and_attach_image`] with a file system of the caller's choice (`APFS`, `HFS+`, `ExFAT`), for tests of what
/// the code does on a volume that cannot clone. `image` should end in `.sparseimage`: `hdiutil` adds that extension
/// to a sparse image's name when it is missing, and the attach would then look for a file that is not there.
pub fn create_and_attach_image_as(
    image: &Path,
    mount: &Path,
    size_mib: u64,
    volname: &str,
    fs_name: &str,
) -> Result<(), VolumeError> {
    create_and_attach_timed(
        "hdiutil",
        image,
        mount,
        size_mib,
        volname,
        fs_name,
        CREATE_BUDGET,
        CREATE_PAUSE,
        &RealClock::new(),
    )
}

/// Attach an existing image at `mount` (after a [`detach_and_confirm`]), with the patience
/// of [`create_and_attach_image`].
pub fn attach_image(image: &Path, mount: &Path) -> Result<(), VolumeError> {
    let _one_setup_at_a_time = SETUP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    attach_timed(
        "hdiutil",
        image,
        mount,
        CREATE_BUDGET,
        CREATE_PAUSE,
        &RealClock::new(),
    )
}

#[allow(clippy::too_many_arguments)]
fn create_and_attach_timed(
    tool: &str,
    image: &Path,
    mount: &Path,
    size_mib: u64,
    volname: &str,
    fs_name: &str,
    budget: Duration,
    pause: Duration,
    clock: &dyn Clock,
) -> Result<(), VolumeError> {
    let size = format!("{size_mib}m");
    let _one_setup_at_a_time = SETUP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    hdiutil_while_busy(
        tool,
        &[
            "create".as_ref(),
            "-size".as_ref(),
            size.as_ref(),
            "-fs".as_ref(),
            fs_name.as_ref(),
            "-volname".as_ref(),
            volname.as_ref(),
            "-type".as_ref(),
            "SPARSE".as_ref(),
            image.as_os_str(),
        ],
        budget,
        pause,
        || {
            // A create that failed half way may have left its file.
            let _ = fs::remove_file(image);
        },
        clock,
    )?;
    attach_timed(tool, image, mount, budget, pause, clock)
}

fn attach_timed(
    tool: &str,
    image: &Path,
    mount: &Path,
    budget: Duration,
    pause: Duration,
    clock: &dyn Clock,
) -> Result<(), VolumeError> {
    hdiutil_while_busy(
        tool,
        &[
            "attach".as_ref(),
            "-nobrowse".as_ref(),
            "-noverify".as_ref(),
            "-noautoopen".as_ref(),
            "-mountpoint".as_ref(),
            mount.as_os_str(),
            image.as_os_str(),
        ],
        budget,
        pause,
        || {},
        clock,
    )
}

/// A fixed-size APFS volume in a disk image, mounted without root. Detached
/// and deleted on drop, including during a panic.
///
/// The image is a `.sparseimage`: the volume capacity is fixed at creation
/// while the backing file only grows as data is written. Spotlight
/// is told to skip the volume so background indexing does not move free space.
pub struct IsolatedVolume {
    dir: PathBuf,
    /// Empty until `attach` has succeeded, so `Drop` never tries to detach an
    /// image that was not attached.
    mount: PathBuf,
}

impl IsolatedVolume {
    /// [`IsolatedVolume::create`] for a test: `None` with a loud `SKIPPED` line when the
    /// image cannot be made, and a panic instead when `REQUIRE_VOLUME_ENV=1`.
    pub fn create_or_skip(test: &str, size_mib: u64) -> Option<Self> {
        match Self::create(size_mib) {
            Ok(v) => Some(v),
            Err(e) => {
                if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                    panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}");
                }
                eprintln!(
                    "SKIPPED {test}: cannot create isolated APFS image ({e}). Set {REQUIRE_VOLUME_ENV}=1 to make this a failure."
                );
                None
            }
        }
    }

    /// Create and attach an APFS volume of `size_mib` MiB under the system
    /// temp dir. Needs no privileges.
    pub fn create(size_mib: u64) -> Result<Self, VolumeError> {
        // Once per process, before the first volume: detach what a dead test process left.
        sweep_orphaned_volumes();
        let base = fs::canonicalize(std::env::temp_dir())
            .map_err(|e| VolumeError(format!("temp dir: {e}")))?;
        Self::create_in(&base, size_mib, "hdiutil")
    }

    /// `create` with an explicit parent directory and `hdiutil` program, so
    /// failure paths can be tested without a real failing disk image.
    fn create_in(base: &Path, size_mib: u64, tool: &str) -> Result<Self, VolumeError> {
        Self::create_with(base, size_mib, tool, CREATE_BUDGET, CREATE_PAUSE)
    }

    /// `create_in` with the patience made explicit, on the real clock.
    fn create_with(
        base: &Path,
        size_mib: u64,
        tool: &str,
        budget: Duration,
        pause: Duration,
    ) -> Result<Self, VolumeError> {
        Self::create_timed(base, size_mib, tool, budget, pause, &RealClock::new())
    }

    /// `create_with` on a given clock.
    ///
    /// `hdiutil create` and `hdiutil attach` sometimes answer `Resource busy`
    /// when the machine is busy with other disk images (CI run 47872789740:
    /// the volume never existed, so this was not a detach). That one answer
    /// is retried until `budget` is spent, the partial image removed before
    /// each retry; every other failure is final at once. Only one volume per
    /// process is being created at any moment.
    fn create_timed(
        base: &Path,
        size_mib: u64,
        tool: &str,
        budget: Duration,
        pause: Duration,
        clock: &dyn Clock,
    ) -> Result<Self, VolumeError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let n = VOLUMES.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "{}{n}-{nanos}",
            volume_dir_prefix(std::process::id())
        ));
        let mount = dir.join("mnt");
        let image = dir.join("vol.sparseimage");
        // The guard owns the directory from here (it is removed on every
        // failure path) but holds no mount until `attach` succeeds.
        let mut vol = Self {
            dir,
            mount: PathBuf::new(),
        };
        fs::create_dir_all(&mount).map_err(|e| VolumeError(format!("{}: {e}", mount.display())))?;
        create_and_attach_timed(
            tool,
            &image,
            &mount,
            size_mib,
            "tadpole-oracle",
            "APFS",
            budget,
            pause,
            clock,
        )?;
        vol.mount = mount;
        File::create(vol.mount.join(".metadata_never_index"))
            .map_err(|e| VolumeError(format!("marker file: {e}")))?;
        Ok(vol)
    }

    pub fn mount_path(&self) -> &Path {
        &self.mount
    }

    /// Exact free bytes (`f_bavail * f_frsize`) on the mounted image, after
    /// flushing pending writes so delayed allocation is settled.
    pub fn free_bytes(&self) -> std::io::Result<u64> {
        // SAFETY: sync takes no arguments.
        unsafe { libc::sync() };
        if let Ok(dir) = File::open(&self.mount) {
            // SAFETY: valid descriptor; F_FULLFSYNC takes no argument.
            unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_FULLFSYNC) };
        }
        let c = c_path(&self.mount)?;
        let mut st = MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: see `volume_block_size`.
        if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: rc == 0, so the struct is initialized.
        let st = unsafe { st.assume_init() };
        Ok(u64::from(st.f_bavail) * st.f_frsize)
    }
}

/// Whether `path` is itself a mounted volume: it exists and is on a different
/// device from its parent directory. A missing path, or a plain directory
/// (including the empty mount point of a volume that is gone), is not.
fn is_mounted(path: &Path) -> bool {
    let (Ok(here), Some(parent)) = (fs::metadata(path), path.parent()) else {
        return false;
    };
    fs::metadata(parent).is_ok_and(|up| up.dev() != here.dev())
}

/// `/private/tmp/x` and `/tmp/x` are the same place; `hdiutil info` and the
/// caller may spell it either way.
fn without_private(p: &Path) -> PathBuf {
    p.strip_prefix("/private")
        .map_or_else(|_| p.to_path_buf(), |r| Path::new("/").join(r))
}

/// The whole-disk device (`/dev/diskN`, the first one listed) of `image` in
/// `hdiutil info` text, if the image is still attached.
fn device_of_image(info: &str, image: &Path) -> Option<String> {
    let want = without_private(image);
    let mut in_block = false;
    for line in info.lines() {
        if line.starts_with("====") {
            in_block = false;
        } else if let Some(rest) = line.strip_prefix("image-path") {
            let path = rest.trim_start().trim_start_matches(':').trim();
            in_block = without_private(Path::new(path)) == want;
        } else if in_block {
            if let Some(dev) = line
                .split_whitespace()
                .next()
                .filter(|d| d.starts_with("/dev/disk"))
            {
                return Some(dev.to_string());
            }
        }
    }
    None
}

/// Whether `image` is attached as a device, from `hdiutil info`. An `info` that cannot
/// be run or fails is an error, never "not attached": a caller about to delete the
/// image's directory must not take silence for a confirmation.
fn image_attached_with(tool: &str, image: &Path) -> Result<bool, String> {
    let out = Command::new(tool)
        .arg("info")
        .output()
        .map_err(|e| format!("cannot run {tool} info: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{tool} info failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(device_of_image(&String::from_utf8_lossy(&out.stdout), image).is_some())
}

/// [`image_attached_with`] for the real `hdiutil`. Used by callers that are about to delete
/// an image's directory and must not do it while the image is still a device.
pub fn image_attached(image: &Path) -> Result<bool, String> {
    image_attached_with("hdiutil", image)
}

/// An image whose volume is already unmounted can still be attached as a device (a detach
/// that failed after unmounting). Eject it and **confirm**: a plain `detach <device>`
/// first, `-force` only after the plain one left the device listed, and `Ok` only when
/// `hdiutil info`, read again after the last attempt, no longer lists the image. Anything
/// else, including an unreadable `info`, is an error and the caller must keep the image.
fn eject_confirmed(tool: &str, image: &Path) -> Result<(), String> {
    eject_confirmed_within(tool, image, DETACH_BUDGET, DETACH_PAUSE, &RealClock::new())
}

/// [`eject_confirmed`] with the patience made explicit, on a given clock.
///
/// A device that answers "Resource busy" is asked again every `pause` until `budget` is
/// spent: plain for the first half, then `-force`. Until #457 this made exactly one plain and
/// one forced attempt back to back, so a device that `diskarbitrationd` or `diskimages-helper`
/// still held for a moment after the unmount failed the whole release (CI runs 48244088054
/// and 47743533105: `couldn't eject "disk7" - Resource busy`, then the directory was kept,
/// which is right, and the test asserting its removal failed). The unmount side
/// ([`detach_within`]) already waited 20 s; the eject side now waits the same. Nothing about
/// the safety rule changed: `Ok` is returned only when `hdiutil info` no longer lists the
/// image, and a device that stays attached is an error whatever was tried.
fn eject_confirmed_within(
    tool: &str,
    image: &Path,
    budget: Duration,
    pause: Duration,
    clock: &dyn Clock,
) -> Result<(), String> {
    let device_of = || -> Result<Option<String>, String> {
        let out = Command::new(tool)
            .arg("info")
            .output()
            .map_err(|e| format!("cannot run {tool} info: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "{tool} info failed ({}): {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(device_of_image(
            &String::from_utf8_lossy(&out.stdout),
            image,
        ))
    };
    let Some(dev) = device_of()? else {
        return Ok(());
    };
    let began = clock.now();
    let elapsed = || clock.now() - began;
    let mut attempts = 0_u32;
    let mut last = String::new();
    loop {
        // The first attempt is always plain. Later ones go to `-force` for the second half of
        // the budget, and the last one the budget allows is always forced.
        let force = attempts > 0 && (elapsed() * 2 >= budget || elapsed() + pause >= budget);
        let mut args = vec!["detach".to_string(), dev.clone()];
        if force {
            args.push("-force".to_string());
        }
        attempts += 1;
        match Command::new(tool).args(&args).output() {
            Ok(o) if o.status.success() => {}
            Ok(o) => last = String::from_utf8_lossy(&o.stderr).trim().to_string(),
            Err(e) => last = format!("cannot run {tool}: {e}"),
        }
        // Another process may have ejected it between our attempt and this read: that is
        // gone, too.
        if device_of()?.is_none() {
            return Ok(());
        }
        if elapsed() + pause >= budget && force {
            break;
        }
        clock.wait(pause);
    }
    Err(format!(
        "{} is still attached as {dev} after {attempts} attempts in {:.1} s, the last forced ({last})",
        image.display(),
        elapsed().as_secs_f64()
    ))
}

/// How long `Drop` keeps trying to detach a volume that reports busy, in total.
/// [PROPOSED], not measured: the detach that failed on CI (PR #71 attempt 1)
/// gave up after six attempts 250 ms apart, about 1.5 s of waiting; locally a
/// single detach takes 0.5 to 2.7 s under 6 to 16 concurrent volumes and never
/// failed in 200 (docs/gates/evidence/flakes.md). What held the volume on CI is
/// not known; the failure message now says.
const DETACH_BUDGET: Duration = Duration::from_secs(20);
const DETACH_PAUSE: Duration = Duration::from_millis(250);

/// Detach the volume mounted at `mount` with the patience of `IsolatedVolume`'s
/// `Drop` (plain first, then `-force`, 20 s [PROPOSED]) and its rule that a path
/// that is no longer a mount is already detached. For test helpers that attach
/// their own images and must not keep a private, weaker copy of this loop.
pub fn detach_mount(mount: &Path) -> Result<(), String> {
    detach_within(
        "hdiutil",
        mount,
        DETACH_BUDGET,
        DETACH_PAUSE,
        &is_mounted,
        &RealClock::new(),
    )
}

/// `hdiutil detach` of `mount` until it succeeds or `budget` is spent: plain
/// for the first half of the budget, then `-force`. Returns the last error.
fn detach_within(
    tool: &str,
    mount: &Path,
    budget: Duration,
    pause: Duration,
    mounted: &dyn Fn(&Path) -> bool,
    clock: &dyn Clock,
) -> Result<(), String> {
    let began = clock.now();
    let elapsed = || clock.now() - began;
    loop {
        // `hdiutil detach <path>` on a path that is no longer a mounted volume
        // answers "No such file or directory" however often it is asked (CI,
        // PR #90): an earlier attempt, or someone else, already detached it.
        // Checked before each attempt and after each failure; a volume that
        // is still a mount is never treated as gone.
        if !mounted(mount) {
            return Ok(());
        }
        let force = elapsed() * 2 >= budget;
        let mut args: Vec<&std::ffi::OsStr> = vec!["detach".as_ref()];
        if force {
            args.push("-force".as_ref());
        }
        args.push(mount.as_os_str());
        let err = match hdiutil(tool, &args) {
            Ok(()) => return Ok(()),
            Err(e) => e.0,
        };
        if !mounted(mount) {
            return Ok(());
        }
        if elapsed() >= budget {
            return Err(err);
        }
        clock.wait(pause);
    }
}

impl IsolatedVolume {
    /// Detach the volume, eject its image if that is still attached as a device, and only
    /// when `hdiutil info` confirms the image is gone delete the directory. On any error
    /// the directory and its image are kept.
    fn release(
        &mut self,
        tool: &str,
        budget: Duration,
        pause: Duration,
        mounted: &dyn Fn(&Path) -> bool,
        clock: &dyn Clock,
    ) -> Result<(), String> {
        // An empty mount means attach never succeeded.
        if !self.mount.as_os_str().is_empty() {
            detach_within(tool, &self.mount, budget, pause, mounted, clock)?;
        }
        // Unmounted is not ejected: a detach that failed after unmounting leaves the
        // image attached as a device, and deleting its backing file then strands it.
        // An image that was never created has nothing to eject.
        let image = self.dir.join("vol.sparseimage");
        if image.exists() {
            eject_confirmed_within(tool, &image, budget, pause, clock)?;
        }
        // Already gone (an earlier `release`) is as good as removed.
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("{}: {e}", self.dir.display()))
            }
            _ => Ok(()),
        }
    }
}

impl Drop for IsolatedVolume {
    fn drop(&mut self) {
        if let Err(why) = self.release(
            "hdiutil",
            DETACH_BUDGET,
            DETACH_PAUSE,
            &is_mounted,
            &RealClock::new(),
        ) {
            // Never delete a directory that may still hold a live mount or an attached image.
            eprintln!(
                "tadpole physical: could not detach {} ({why}); leaving {} for manual cleanup. Holding it: {}",
                self.mount.display(),
                self.dir.display(),
                holders_of(&self.mount)
            );
        }
    }
}

// ---- the images of dead test processes ----

/// The start of the name of the directory that holds one test image (`<prefix><n>-<nanos>`,
/// or `<prefix><random>` for a `tempfile` builder): `tadpole-volume-<pid>-`. The pid is the
/// owner's marker. A process that is killed (a timeout, a signal, a crash with `panic=abort`)
/// never runs `Drop`, and its image stays attached; the next run reads the pid back from the
/// name and, when that process is gone, detaches the image ([`sweep_orphaned_volumes`]).
pub fn volume_dir_prefix(pid: u32) -> String {
    format!("tadpole-volume-{pid}-")
}

/// An image in `hdiutil info` whose directory carries a process marker.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OwnedImage {
    image: PathBuf,
    dir: PathBuf,
    pid: u32,
}

/// The owning pid in the name of a directory made by [`volume_dir_prefix`].
fn pid_of_volume_dir(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("tadpole-volume-")?;
    let (pid, _) = rest.split_once('-')?;
    pid.parse().ok()
}

/// Every image `hdiutil info` lists as `<dir>/vol.sparseimage`, where `<dir>` is named
/// `tadpole-volume-<pid>-...`. Any other image (another tool's, another name, a pid that is
/// not a number) is not ours and is not returned.
fn volume_images(info: &str) -> Vec<OwnedImage> {
    info.lines()
        .filter_map(|line| line.strip_prefix("image-path"))
        .filter_map(|rest| {
            let image = PathBuf::from(rest.trim_start().trim_start_matches(':').trim());
            if image.file_name()? != "vol.sparseimage" {
                return None;
            }
            let dir = image.parent()?.to_path_buf();
            let pid = pid_of_volume_dir(&dir.file_name()?.to_string_lossy())?;
            Some(OwnedImage { image, dir, pid })
        })
        .collect()
}

/// Whether process `pid` exists. A pid that cannot be signalled is still alive; a pid that
/// cannot be a process (0, or beyond `i32`) is treated as alive, the direction that sweeps
/// nothing.
fn process_is_alive(pid: u32) -> bool {
    let Ok(p) = libc::pid_t::try_from(pid) else {
        return true;
    };
    if p == 0 {
        return true;
    }
    // SAFETY: signal 0 only checks that the process exists.
    if unsafe { libc::kill(p, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[derive(Debug, Default)]
struct SweepReport {
    swept: Vec<PathBuf>,
    failed: Vec<(PathBuf, String)>,
}

/// Release the image of a process that is gone: `eject` it (and confirm), and only then delete
/// its directory. The directory must carry the marker and hold the image; anything else is
/// refused, so a wrong parse can delete nothing.
fn release_orphan(
    img: &OwnedImage,
    eject: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let name = img
        .dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    if name.as_deref().and_then(pid_of_volume_dir) != Some(img.pid)
        || img.image.parent() != Some(img.dir.as_path())
        || !img.dir.is_absolute()
    {
        return Err(format!(
            "{} is not a test volume directory",
            img.dir.display()
        ));
    }
    eject(&img.image)?;
    match fs::remove_dir_all(&img.dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", img.dir.display()))
        }
        _ => Ok(()),
    }
}

/// The sweep over `hdiutil info` text: `release` every marked image whose process is not
/// `alive`. One failure is reported and does not stop the others.
fn sweep_orphans_with(
    info: &str,
    alive: &dyn Fn(u32) -> bool,
    release: &mut dyn FnMut(&OwnedImage) -> Result<(), String>,
) -> SweepReport {
    let mut report = SweepReport::default();
    for img in volume_images(info) {
        if alive(img.pid) {
            continue;
        }
        match release(&img) {
            Ok(()) => report.swept.push(img.image),
            Err(why) => report.failed.push((img.image, why)),
        }
    }
    report
}

/// Detach the images that dead test processes left attached (the `tadpole-volume-<pid>-`
/// directories whose pid is no longer running) and delete their directories. Runs once per
/// process; called by [`IsolatedVolume::create`], and by test helpers that make their own
/// volumes under [`volume_dir_prefix`]. Never fails: a sweep that cannot run says so on
/// stderr and the tests go on.
pub fn sweep_orphaned_volumes() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| {
        let out = match Command::new("hdiutil").arg("info").output() {
            Ok(o) if o.status.success() => o,
            Ok(o) => {
                eprintln!(
                    "tadpole physical: orphan sweep skipped, hdiutil info failed ({})",
                    o.status
                );
                return;
            }
            Err(e) => {
                eprintln!("tadpole physical: orphan sweep skipped, cannot run hdiutil: {e}");
                return;
            }
        };
        let report = sweep_orphans_with(
            &String::from_utf8_lossy(&out.stdout),
            &process_is_alive,
            &mut |img| release_orphan(img, &|image| eject_confirmed("hdiutil", image)),
        );
        for image in &report.swept {
            eprintln!(
                "tadpole physical: detached {} (its process is gone)",
                image.display()
            );
        }
        for (image, why) in &report.failed {
            eprintln!(
                "tadpole physical: could not detach {} ({why})",
                image.display()
            );
        }
    });
}

/// Detach `mount`, eject the image at `image` if it is still attached, and confirm it is
/// gone (see [`eject_confirmed`]). For test helpers that attach their own images: delete
/// the image's directory only after this returned `Ok`.
pub fn detach_and_confirm(mount: &Path, image: &Path) -> Result<(), String> {
    detach_mount(mount)?;
    eject_confirmed("hdiutil", image)
}

/// Who has files open under `mount`, for the failure message: `lsof` output as
/// `command pid` pairs, or why it could not be read.
fn holders_of(mount: &Path) -> String {
    match Command::new("/usr/sbin/lsof")
        .arg("-F")
        .arg("pc")
        .arg("+D")
        .arg(mount)
        .output()
    {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut pairs = Vec::new();
            let mut pid = String::new();
            for line in text.lines() {
                match line.split_at_checked(1) {
                    Some(("p", v)) => pid = v.to_string(),
                    Some(("c", v)) => pairs.push(format!("{v} {pid}")),
                    _ => {}
                }
            }
            if pairs.is_empty() {
                "nothing found by lsof".to_string()
            } else {
                pairs.join(", ")
            }
        }
        Err(e) => format!("lsof unavailable: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::ScratchDir;
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::time::Duration;

    /// Deterministic incompressible-looking bytes (xorshift), no real data.
    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    fn clone_file(src: &Path, dst: &Path) {
        let s = CString::new(src.as_os_str().as_bytes()).unwrap();
        let d = CString::new(dst.as_os_str().as_bytes()).unwrap();
        // SAFETY: both are valid NUL-terminated paths.
        let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0) };
        assert_eq!(rc, 0, "clonefile: {}", std::io::Error::last_os_error());
    }

    fn write_synced(path: &Path, bytes: &[u8]) {
        let mut f = File::create(path).unwrap();
        f.write_all(bytes).unwrap();
        f.sync_all().unwrap();
    }

    fn overwrite_at(path: &Path, offset: u64, bytes: &[u8]) {
        let mut f = OpenOptions::new().write(true).open(path).unwrap();
        f.seek(SeekFrom::Start(offset)).unwrap();
        f.write_all(bytes).unwrap();
        f.sync_all().unwrap();
    }

    fn block() -> u64 {
        volume_block_size(&std::env::temp_dir()).unwrap()
    }

    /// Bytes APFS copies when `len` bytes are written at `offset` into a
    /// cloned file. Measured: copy-on-write happens per VM page (16 KiB on
    /// Apple silicon), not per 4 KiB volume block, because writeback is paged.
    fn cow_bytes(offset: u64, len: u64) -> u64 {
        // SAFETY: sysconf takes an integer name and has no memory arguments.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        let start = offset / page * page;
        let end = (offset + len).div_ceil(page) * page;
        end - start
    }

    // ---- ExtentSet and accounting (pure) ----

    #[test]
    fn extent_set_merges_overlapping_adjacent_and_drops_empty() {
        let s = ExtentSet::from_ranges([20..30, 0..10, 10..15, 12..18, 40..40, 25..35]);
        assert_eq!(s.ranges(), &[0..18, 20..35]);
        assert_eq!(s.bytes(), 33);
        assert!(!s.is_empty());
        assert!(ExtentSet::from_ranges(std::iter::once(5..5)).is_empty());
        assert_eq!(ExtentSet::new().bytes(), 0);
    }

    #[test]
    fn extent_set_union() {
        let a = ExtentSet::from_ranges([0..10, 20..30]);
        let b = ExtentSet::from_ranges([5..22, 50..60]);
        assert_eq!(a.union(&b).ranges(), &[0..30, 50..60]);
    }

    #[test]
    fn account_splits_shared_and_private() {
        // A: 0..100. B: 0..60 and 200..210. C: 50..70.
        let a = ExtentSet::from_ranges(std::iter::once(0..100));
        let b = ExtentSet::from_ranges([0..60, 200..210]);
        let c = ExtentSet::from_ranges(std::iter::once(50..70));
        let (distinct, shared, private) = account(&[a, b, c]);
        // distinct: 0..100 + 200..210 = 110. Shared (2+ files): 0..70 = 70.
        // Private: 70..100 (A) and 200..210 (B) = 40.
        assert_eq!((distinct, shared, private), (110, 70, 40));
        assert_eq!(distinct, shared + private);
    }

    #[test]
    fn account_of_nothing_is_zero() {
        assert_eq!(account(&[]), (0, 0, 0));
    }

    // ---- real filesystem ----

    #[test]
    fn block_size_comes_from_the_filesystem() {
        let dir = ScratchDir::new("phys-bs").unwrap();
        let bs = volume_block_size(dir.path()).unwrap();
        assert!(bs.is_power_of_two() && bs >= 512, "block size {bs}");
        assert!(volume_block_size(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn extents_are_block_aligned_and_cover_the_file() {
        let dir = ScratchDir::new("phys-one").unwrap();
        let p = dir.path().join("f");
        let len = 10 * block() as usize + 123; // partial last block
        write_synced(&p, &noise(len, 1));
        let e = physical_extents(&p).unwrap();
        let bs = block();
        assert_eq!(e.bytes(), 11 * bs);
        assert!(e
            .ranges()
            .iter()
            .all(|r| r.start % bs == 0 && r.end % bs == 0));
    }

    #[test]
    fn clone_shares_everything_and_distinct_equals_one_file() {
        let dir = ScratchDir::new("phys-clone").unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        write_synced(&a, &noise(64 * block() as usize, 2));
        clone_file(&a, &b);
        let one = physical_extents(&a).unwrap().bytes();
        assert_eq!(physical_extents(&b).unwrap(), physical_extents(&a).unwrap());
        let r = cohort(&[dir.path()]).unwrap();
        assert_eq!(r.measured_files, 2);
        assert_eq!(r.distinct_bytes, one);
        assert_eq!(r.shared_bytes, one);
        assert_eq!(r.private_bytes, 0);
        assert!(r.unmeasurable.is_empty());
    }

    #[test]
    fn editing_a_clone_grows_distinct_by_the_edited_blocks() {
        let dir = ScratchDir::new("phys-edit").unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let bs = block();
        let n = 64u64;
        write_synced(&a, &noise((n * bs) as usize, 3));
        clone_file(&a, &b);
        let before = cohort(&[dir.path()]).unwrap();
        // Edit 3 whole blocks in the middle of the clone.
        let k = 3u64;
        overwrite_at(&b, 10 * bs, &noise((k * bs) as usize, 4));
        let after = cohort(&[dir.path()]).unwrap();
        let edit = k * bs;
        let copied = cow_bytes(10 * bs, edit);
        assert!(copied >= edit);
        assert_eq!(after.distinct_bytes, before.distinct_bytes + copied);
        assert_eq!(after.shared_bytes, before.shared_bytes - copied);
        // The original keeps the replaced range privately; the clone owns the new one.
        assert_eq!(after.private_bytes, 2 * copied);
        assert_eq!(
            after.distinct_bytes,
            after.shared_bytes + after.private_bytes
        );
    }

    #[test]
    fn partial_block_edit_costs_one_copy_unit() {
        let dir = ScratchDir::new("phys-partial").unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let bs = block();
        write_synced(&a, &noise((8 * bs) as usize, 5));
        clone_file(&a, &b);
        let before = cohort(&[dir.path()]).unwrap().distinct_bytes;
        overwrite_at(&b, 2 * bs + 17, &[0xAB; 32]);
        let after = cohort(&[dir.path()]).unwrap().distinct_bytes;
        assert_eq!(after, before + cow_bytes(2 * bs + 17, 32));
    }

    #[test]
    fn cohort_spans_several_trees_and_dedupes_hard_links() {
        let dir = ScratchDir::new("phys-trees").unwrap();
        let t1 = dir.path().join("t1");
        let t2 = dir.path().join("t2");
        fs::create_dir_all(t1.join("sub")).unwrap();
        fs::create_dir_all(&t2).unwrap();
        let bs = block();
        write_synced(&t1.join("sub/a"), &noise((4 * bs) as usize, 6));
        clone_file(&t1.join("sub/a"), &t2.join("a"));
        fs::hard_link(t1.join("sub/a"), t1.join("hard")).unwrap();
        std::os::unix::fs::symlink(t1.join("sub/a"), t2.join("link")).unwrap();
        let r = cohort(&[&t1, &t2]).unwrap();
        // sub/a (and its hard link) plus the clone: two files, symlink ignored.
        assert_eq!(r.measured_files, 2);
        assert_eq!(r.distinct_bytes, 4 * bs);
        assert_eq!(r.shared_bytes, 4 * bs);
    }

    #[test]
    fn compressed_file_is_unmeasurable_not_zero() {
        let dir = ScratchDir::new("phys-compressed").unwrap();
        let plain = dir.path().join("plain");
        let packed = dir.path().join("packed");
        write_synced(&plain, &vec![b'a'; 256 * 1024]);
        let ok = std::process::Command::new("ditto")
            .arg("--hfsCompression")
            .arg(&plain)
            .arg(&packed)
            .status()
            .unwrap()
            .success();
        assert!(ok, "ditto --hfsCompression failed");
        use std::os::macos::fs::MetadataExt;
        let flags = fs::metadata(&packed).unwrap().st_flags();
        assert!(
            flags & libc::UF_COMPRESSED != 0,
            "fixture was not compressed (st_flags {flags:#x})"
        );
        assert_eq!(
            physical_extents(&packed),
            Err(UnmeasurableReason::Compressed)
        );
        let r = cohort(&[&packed]).unwrap();
        assert_eq!(r.distinct_bytes, 0);
        assert_eq!(r.measured_files, 0);
        assert_eq!(
            r.unmeasurable,
            vec![Unmeasurable {
                path: packed,
                reason: UnmeasurableReason::Compressed
            }]
        );
    }

    #[test]
    fn sparse_file_is_unmeasurable() {
        use std::os::unix::fs::MetadataExt;
        let dir = ScratchDir::new("phys-sparse").unwrap();
        let p = dir.path().join("sparse");
        let bs = block();
        // APFS allocates small zero gaps (a 1 MiB file with a "hole" is dense),
        // so the hole must be large to be real.
        let size = 256 * 1024 * 1024;
        let mut f = File::create(&p).unwrap();
        f.set_len(size).unwrap();
        f.seek(SeekFrom::Start(size / 2)).unwrap();
        f.write_all(&noise(bs as usize, 7)).unwrap();
        f.sync_all().unwrap();
        let m = fs::metadata(&p).unwrap();
        assert!(m.blocks() * 512 < size / 8, "fixture is not sparse");
        assert_eq!(physical_extents(&p), Err(UnmeasurableReason::SparseHoles));
        // A trailing hole (data first, then extended length) is also sparse.
        let q = dir.path().join("tail");
        write_synced(&q, &noise(bs as usize, 8));
        File::options()
            .write(true)
            .open(&q)
            .unwrap()
            .set_len(size)
            .unwrap();
        assert!(fs::metadata(&q).unwrap().blocks() * 512 < size / 8);
        assert_eq!(physical_extents(&q), Err(UnmeasurableReason::SparseHoles));
        // The cohort reports both and counts no bytes for them.
        let r = cohort(&[dir.path()]).unwrap();
        assert_eq!(r.distinct_bytes, 0);
        assert_eq!(r.unmeasurable.len(), 2);
    }

    #[test]
    fn zero_length_and_missing_files_are_unmeasurable() {
        let dir = ScratchDir::new("phys-edge").unwrap();
        let z = dir.path().join("empty");
        File::create(&z).unwrap();
        assert_eq!(physical_extents(&z), Err(UnmeasurableReason::ZeroLength));
        let missing = dir.path().join("nope");
        assert!(matches!(
            physical_extents(&missing),
            Err(UnmeasurableReason::OpenFailed(e)) if e == libc::ENOENT
        ));
        let r = cohort(&[dir.path()]).unwrap();
        assert_eq!(r.distinct_bytes, 0);
        assert_eq!(r.unmeasurable.len(), 1);
        assert_eq!(r.unmeasurable[0].reason, UnmeasurableReason::ZeroLength);
    }

    #[test]
    fn unmeasurable_files_do_not_disturb_other_totals() {
        let dir = ScratchDir::new("phys-mixed").unwrap();
        let bs = block();
        write_synced(&dir.path().join("dense"), &noise((5 * bs) as usize, 9));
        File::create(dir.path().join("empty")).unwrap();
        let r = cohort(&[dir.path()]).unwrap();
        assert_eq!(r.distinct_bytes, 5 * bs);
        assert_eq!(r.private_bytes, 5 * bs);
        assert_eq!(r.measured_files, 1);
        assert_eq!(r.unmeasurable.len(), 1);
    }

    // ---- isolated volume ----

    #[test]
    fn isolated_volume_is_mounted_and_detached_on_drop() {
        let Some(v) =
            IsolatedVolume::create_or_skip("isolated_volume_is_mounted_and_detached_on_drop", 64)
        else {
            return;
        };
        let mount = v.mount_path().to_path_buf();
        assert!(is_mount_point(&mount), "not mounted: {}", mount.display());
        assert!(v.free_bytes().unwrap() > 32 * 1024 * 1024);
        drop(v);
        assert!(!is_mount_point(&mount));
        assert!(!mount.exists(), "mount dir should be deleted");
    }

    #[test]
    fn failed_create_cleans_up_without_trying_to_detach() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("phys-failed-create-tool").unwrap();
        let log = dir.path().join("calls.log");
        let tool = dir.path().join("fake-hdiutil");
        // An hdiutil that fails before anything attaches.
        fs::write(
            &tool,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\necho 'hdiutil: create failed - Operation not permitted' >&2\nexit 1\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let base = ScratchDir::new("phys-failed-create").unwrap();
        let err = IsolatedVolume::create_in(base.path(), 64, tool.to_str().unwrap());
        assert!(err.is_err());
        let left: Vec<_> = fs::read_dir(base.path()).unwrap().collect();
        assert!(left.is_empty(), "failed create leaked {left:?}");
        // One `create`, then nothing: no retry and no detach (each detach
        // retry sleeps 250 ms). Counted, not timed: creating volumes waits its
        // turn behind the other tests of the binary (`SETUP`), and a wall-clock
        // bound would then measure that wait.
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls.lines().count(), 1, "{calls}");
        assert!(calls.starts_with("create "), "{calls}");
    }

    #[test]
    fn isolated_volume_is_detached_on_panic() {
        let Some(v) = IsolatedVolume::create_or_skip("isolated_volume_is_detached_on_panic", 64)
        else {
            return;
        };
        let mount = v.mount_path().to_path_buf();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = v;
            panic!("deliberate");
        }));
        assert!(result.is_err());
        assert!(!is_mount_point(&mount));
        assert!(!mount.exists());
    }

    // ---- creating a volume: `hdiutil create` refused with "Resource busy" ----
    //
    // CI run 47872789740 attempt 2: `isolated_volume_is_detached_on_panic`
    // panicked in `volume_or_skip`, not in a detach: `hdiutil create failed -
    // Resource busy`. No image or mount existed, so there was nothing to
    // detach. Six tests create volumes at the same time in one test binary.

    const TEST_PAUSE: Duration = Duration::from_millis(10);

    /// A clock that never really waits: `wait` only moves the time forward and is counted.
    /// Everything a retry loop does when its budget runs out is then a function of the
    /// budget and the pause, not of how fast or loaded the machine is.
    struct VirtualClock {
        now: std::cell::Cell<Duration>,
        waits: std::cell::Cell<usize>,
    }

    impl VirtualClock {
        fn new() -> Self {
            Self {
                now: std::cell::Cell::new(Duration::ZERO),
                waits: std::cell::Cell::new(0),
            }
        }
        fn waits(&self) -> usize {
            self.waits.get()
        }
    }

    impl Clock for VirtualClock {
        fn now(&self) -> Duration {
            self.now.get()
        }
        fn wait(&self, d: Duration) {
            self.now.set(self.now.get() + d);
            self.waits.set(self.waits.get() + 1);
        }
    }

    /// A busy `create` (the first two calls) is retried and the volume comes
    /// up. Red when `create` gives up at the first refusal.
    #[test]
    fn a_busy_hdiutil_create_is_retried_until_it_clears() {
        let dir = ScratchDir::new("phys-create-busy").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), 2);
        let base = ScratchDir::new("phys-create-busy-base").unwrap();
        let clock = VirtualClock::new();
        let v = IsolatedVolume::create_timed(
            base.path(),
            64,
            tool.to_str().unwrap(),
            Duration::from_secs(5),
            TEST_PAUSE,
            &clock,
        )
        .expect("a busy create must be retried");
        assert_eq!(clock.waits(), 2, "waited once per busy answer");
        let calls: Vec<String> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
            .collect();
        assert_eq!(calls, ["create", "create", "create", "attach"], "{calls:?}");
        drop(v);
    }

    /// `hdiutil create` that fails half way can leave the image file behind,
    /// and the next `create` then answers "File exists". The partial image
    /// must be removed before each retry.
    #[test]
    fn a_partial_image_is_removed_before_a_create_is_retried() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("phys-create-partial").unwrap();
        let flag = dir.path().join("first-call-done");
        let script = dir.path().join("fake-hdiutil");
        fs::write(
            &script,
            format!(
                "#!/bin/sh
if [ \"$1\" = create ]; then\n  for last; do :; done\n  if [ -e \"$last\" ]; then echo 'hdiutil: create failed - File exists' >&2; exit 1; fi\n  if [ ! -e '{flag}' ]; then : > '{flag}'; : > \"$last\"; echo 'hdiutil: create failed - Resource busy' >&2; exit 16; fi\nfi\nexit 0\n",
                flag = flag.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let base = ScratchDir::new("phys-create-partial-base").unwrap();
        let v = IsolatedVolume::create_timed(
            base.path(),
            64,
            script.to_str().unwrap(),
            Duration::from_secs(5),
            TEST_PAUSE,
            &VirtualClock::new(),
        )
        .expect("the partial image must be cleared before the retry");
        drop(v);
    }

    /// A create that never stops being busy gives up when its budget is spent, says it was
    /// busy and how often it tried, and leaves nothing behind. Deterministic: the clock is
    /// virtual (budget 100 ms, pause 10 ms), so it must be exactly 10 attempts and 9 waits
    /// however slow the machine or the first exec of the fake is. CI main run 47906903242
    /// failed the previous wall-clock form of this test ("took 15.66 s") under load.
    #[test]
    fn a_create_that_stays_busy_gives_up_with_its_cause_and_leaves_nothing() {
        let dir = ScratchDir::new("phys-create-stuck").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), usize::MAX / 2);
        let base = ScratchDir::new("phys-create-stuck-base").unwrap();
        let clock = VirtualClock::new();
        let err = IsolatedVolume::create_timed(
            base.path(),
            64,
            tool.to_str().unwrap(),
            Duration::from_millis(100),
            TEST_PAUSE,
            &clock,
        )
        .err()
        .expect("must give up");
        let msg = err.to_string();
        assert!(msg.contains("Resource busy"), "{msg}");
        assert!(msg.contains("still busy after 10 attempts"), "{msg}");
        let calls: Vec<String> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
            .collect();
        assert_eq!(calls, vec!["create"; 10], "{calls:?}");
        assert_eq!(clock.waits(), 9);
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
    }

    /// Only "Resource busy" is worth waiting for. Any other refusal is final
    /// at the first call, so a real misconfiguration is not hidden for 30 s.
    #[test]
    fn a_create_failure_that_is_not_busy_is_not_retried() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("phys-create-final").unwrap();
        let log = dir.path().join("calls.log");
        let script = dir.path().join("fake-hdiutil");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\necho 'hdiutil: create failed - No space left on device' >&2\nexit 1\n",
                log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let base = ScratchDir::new("phys-create-final-base").unwrap();
        let clock = VirtualClock::new();
        let err = IsolatedVolume::create_timed(
            base.path(),
            64,
            script.to_str().unwrap(),
            Duration::from_secs(30),
            TEST_PAUSE,
            &clock,
        )
        .err()
        .expect("must fail");
        assert!(err.to_string().contains("No space"), "{err}");
        assert_eq!(clock.waits(), 0, "a final failure must not wait");
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
    }

    /// Volume setup is one at a time inside a process. The fake `hdiutil`
    /// refuses with "Resource busy" when another call is already running, as a
    /// sensitive `diskimages` would, and no retry is allowed (zero budget), so
    /// five threads only all succeed if their setups never overlap. Red when
    /// the setups run at once.
    #[test]
    fn volume_setup_never_overlaps_inside_one_process() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("phys-create-serial").unwrap();
        let script = dir.path().join("fake-hdiutil");
        let lock = dir.path().join("in-flight");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nif ! mkdir '{lock}' 2>/dev/null; then echo 'hdiutil: create failed - Resource busy' >&2; exit 16; fi\nsleep 0.15\nrmdir '{lock}'\nexit 0\n",
                lock = lock.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let tool = script.to_str().unwrap().to_string();
        let base = ScratchDir::new("phys-create-serial-base").unwrap();
        let barrier = std::sync::Barrier::new(5);
        let results: Vec<Result<(), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..5)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        IsolatedVolume::create_with(
                            base.path(),
                            64,
                            &tool,
                            Duration::ZERO,
                            TEST_PAUSE,
                        )
                        .map(drop)
                        .map_err(|e| e.to_string())
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert!(results.iter().all(Result::is_ok), "{results:?}");
    }

    /// A stand-in for `hdiutil`: logs its arguments, answers "Resource busy"
    /// for the first `busy` calls and succeeds afterwards.
    fn fake_hdiutil(dir: &Path, busy: usize) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let log = dir.join("calls.log");
        let script = dir.join("fake-hdiutil");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{log}'\nn=$(wc -l < '{log}')\nif [ \"$n\" -le {busy} ]; then echo 'hdiutil: unmount failed - Resource busy' >&2; exit 16; fi\nexit 0\n",
                log = log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, log)
    }

    /// The detach that failed on CI gave up after six attempts. A volume that
    /// is busy for a while (here: 8 calls) must still be detached.
    #[test]
    fn detach_keeps_trying_while_the_volume_is_busy_within_its_budget() {
        let dir = ScratchDir::new("phys-detach-busy").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), 8);
        let clock = VirtualClock::new();
        let r = detach_within(
            tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_secs(20),
            Duration::from_millis(5),
            &|_| true,
            &clock,
        );
        assert_eq!(r, Ok(()));
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 9);
        assert_eq!(clock.waits(), 8);
    }

    /// And it does give up: never hangs, reports the last error, and goes from
    /// a plain detach to `-force` rather than only ever asking nicely.
    #[test]
    fn detach_gives_up_after_its_budget_and_says_why() {
        let dir = ScratchDir::new("phys-detach-never").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), usize::MAX / 2);
        let clock = VirtualClock::new();
        let r = detach_within(
            tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_millis(400),
            Duration::from_millis(20),
            &|_| true,
            &clock,
        );
        let err = r.unwrap_err();
        assert!(err.contains("Resource busy"), "{err}");
        // Virtual time, so exact: a call at 0, 20, ... 400 ms is 21 calls and 20 waits;
        // plain for the first half of the budget (calls at 0..180 ms), `-force` from 200 ms.
        assert_eq!(clock.waits(), 20);
        let calls = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), 21, "{calls}");
        assert!(lines[..10].iter().all(|l| !l.contains("-force")), "{calls}");
        assert!(lines[10..].iter().all(|l| l.contains("-force")), "{calls}");
    }

    /// The failure message names who holds the mount: this process, here.
    #[test]
    fn holders_of_names_a_process_with_a_file_open_under_the_mount() {
        let dir = ScratchDir::new("phys-holders").unwrap();
        let root = dir.path().canonicalize().unwrap();
        let _open = File::create(root.join("held")).unwrap();
        let who = holders_of(&root);
        assert!(who.contains(&std::process::id().to_string()), "{who}");
        drop(_open);
        assert_eq!(holders_of(&root), "nothing found by lsof");
    }

    /// The CI failure behind this (PR #90, demo `image_run_creates_compares_and_cleans_up`):
    /// the volume was already detached when `Drop` ran, `hdiutil detach <mount>`
    /// answered `No such file or directory` on every attempt, and `Drop` spent
    /// its whole budget and left the directory behind.
    #[test]
    fn a_volume_already_detached_behind_its_back_drops_cleanly() {
        let Some(v) = IsolatedVolume::create_or_skip(
            "a_volume_already_detached_behind_its_back_drops_cleanly",
            64,
        ) else {
            return;
        };
        let mount = v.mount_path().to_path_buf();
        let dir = mount.parent().unwrap().to_path_buf();
        let status = std::process::Command::new("hdiutil")
            .arg("detach")
            .arg(&mount)
            .output()
            .unwrap();
        assert!(status.status.success(), "setup: detach by hand");
        assert!(!is_mount_point(&mount), "setup: it is gone");
        // The detach phase must not retry a detach that cannot succeed: the same
        // `detach_within` that `release` calls, on a virtual clock, returns at once
        // without waiting (PR #90), whatever the machine's speed.
        let detach_clock = VirtualClock::new();
        detach_within(
            "hdiutil",
            &mount,
            DETACH_BUDGET,
            DETACH_PAUSE,
            &is_mounted,
            &detach_clock,
        )
        .expect("an already detached mount is detached");
        assert_eq!(
            detach_clock.waits(),
            0,
            "kept retrying a detach that cannot succeed"
        );
        // The same `release` that `Drop` runs, on a virtual clock. The image can stay
        // listed in `hdiutil info` briefly after a manual detach (#792), so the
        // eject-confirmation loop may wait a little; it must still succeed well under
        // its ~80-wait budget, where a device that never lets go errors out.
        let clock = VirtualClock::new();
        let mut v = v;
        v.release("hdiutil", DETACH_BUDGET, DETACH_PAUSE, &is_mounted, &clock)
            .expect("an already detached volume is released");
        let budget_waits = (DETACH_BUDGET.as_millis() / DETACH_PAUSE.as_millis()) as usize;
        assert!(
            clock.waits() < budget_waits,
            "release waited {} times, the whole eject budget is {budget_waits}",
            clock.waits()
        );
        assert!(
            !dir.exists(),
            "the directory of a detached volume is removed"
        );
        drop(v); // a second release finds nothing left and stays quiet
    }

    /// Detach the test's own real volume by hand for the setup of a test that then
    /// asserts what `detach_mount` does to a volume that is already gone (#887).
    /// `hdiutil detach <mount>` can answer "Resource busy" briefly on a loaded runner;
    /// only that is retried, bounded on `clock` like `detach_within`. The setup's goal
    /// is a mount that is no longer mounted, so a volume that is already gone is done
    /// too. Any other failure while it is still mounted is returned.
    fn detach_by_hand_retrying_busy(
        tool: &str,
        mount: &Path,
        budget: Duration,
        pause: Duration,
        mounted: &dyn Fn(&Path) -> bool,
        clock: &dyn Clock,
    ) -> Result<(), VolumeError> {
        if !mounted(mount) {
            return Ok(());
        }
        match hdiutil_while_busy(
            tool,
            &["detach".as_ref(), mount.as_os_str()],
            budget,
            pause,
            || {},
            clock,
        ) {
            Ok(()) => Ok(()),
            // A failed attempt that left the volume unmounted is the state the
            // setup needs (another detach won the race).
            Err(_) if !mounted(mount) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The setup detach of the already-gone test must retry a transient "Resource busy"
    /// (red when the retry is disabled: the first busy answer fails the setup), stop at
    /// its budget, and accept a volume that is already unmounted (#887).
    #[test]
    fn a_busy_manual_detach_in_the_already_gone_setup_is_retried_only_while_mounted() {
        let dir = ScratchDir::new("phys-manual-detach-busy").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), 2);
        let clock = VirtualClock::new();
        detach_by_hand_retrying_busy(
            tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_millis(100),
            TEST_PAUSE,
            &|_| true,
            &clock,
        )
        .expect("a busy manual detach is retried");
        assert_eq!(
            fs::read_to_string(&log).unwrap().lines().count(),
            3,
            "two busy answers and the successful attempt"
        );
        assert_eq!(clock.waits(), 2);

        // Still mounted and still busy: gives up at the budget with the cause.
        let stuck_dir = ScratchDir::new("phys-manual-detach-stuck").unwrap();
        let (stuck_tool, _) = fake_hdiutil(stuck_dir.path(), usize::MAX / 2);
        let clock = VirtualClock::new();
        let err = detach_by_hand_retrying_busy(
            stuck_tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_millis(100),
            Duration::from_millis(10),
            &|_| true,
            &clock,
        )
        .expect_err("must give up");
        assert!(err.0.contains("Resource busy"), "{err}");
        assert_eq!(clock.waits(), 9, "one attempt per step until the budget");

        // Already unmounted: no call, no wait.
        let empty = ScratchDir::new("phys-manual-detach-gone").unwrap();
        let (gone_tool, gone_log) = fake_hdiutil(empty.path(), usize::MAX / 2);
        let clock = VirtualClock::new();
        detach_by_hand_retrying_busy(
            gone_tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_secs(5),
            TEST_PAUSE,
            &|_| false,
            &clock,
        )
        .expect("a volume that is already gone is done");
        assert_eq!(clock.waits(), 0);
        assert_eq!(
            fs::read_to_string(&gone_log).map_or(0, |t| t.lines().count()),
            0,
            "no hdiutil call for an already unmounted path"
        );

        // Any other failure while still mounted fails at once, without waiting.
        use std::os::unix::fs::PermissionsExt;
        let final_dir = ScratchDir::new("phys-manual-detach-final").unwrap();
        let final_log = final_dir.path().join("calls.log");
        let final_tool = final_dir.path().join("fake-hdiutil");
        fs::write(
            &final_tool,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\necho 'hdiutil: detach failed - Permission denied' >&2\nexit 1\n",
                final_log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&final_tool, fs::Permissions::from_mode(0o755)).unwrap();
        let clock = VirtualClock::new();
        let err = detach_by_hand_retrying_busy(
            final_tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_secs(5),
            TEST_PAUSE,
            &|_| true,
            &clock,
        )
        .expect_err("a still-mounted volume that fails for another reason is an error");
        assert!(err.0.contains("Permission denied"), "{err}");
        assert_eq!(clock.waits(), 0, "a final failure must not wait");
        assert_eq!(fs::read_to_string(&final_log).unwrap().lines().count(), 1);
    }

    /// The shared detach for test helpers that keep their own images (daemon
    /// `reconcile` tests, `tests/prune.rs`): CI run 47873334162 failed with
    /// `hdiutil: detach failed - No such file or directory` from a private
    /// six-attempt copy. A volume already gone is done, and quickly.
    #[test]
    fn detach_mount_treats_a_volume_that_is_already_gone_as_done() {
        let Some(v) = IsolatedVolume::create_or_skip(
            "detach_mount_treats_a_volume_that_is_already_gone_as_done",
            64,
        ) else {
            return;
        };
        let mount = v.mount_path().to_path_buf();
        // The setup detach is bounded and retries a transient busy answer (#887: the
        // raw `hdiutil detach <mount>` status panicked on a hosted runner); any other
        // failure while still mounted is reported with the hdiutil error.
        detach_by_hand_retrying_busy(
            "hdiutil",
            &mount,
            DETACH_BUDGET,
            DETACH_PAUSE,
            &is_mounted,
            &RealClock::new(),
        )
        .expect("setup: detach by hand");
        assert!(!is_mounted(&mount), "setup: it is gone");
        detach_mount(&mount).expect("already gone is detached");
        // And without a single retry: the same loop on a virtual clock never waits.
        let clock = VirtualClock::new();
        detach_within(
            "hdiutil",
            &mount,
            DETACH_BUDGET,
            DETACH_PAUSE,
            &is_mounted,
            &clock,
        )
        .expect("already gone is detached");
        assert_eq!(clock.waits(), 0);
        drop(v);
    }

    // ---- never delete an image's directory unless the image is confirmed detached ----
    //
    // PR #114 review: `eject_if_attached` discarded the `hdiutil info` error and the exit
    // status of the forced eject, and `Drop` then removed the directory anyway, leaving a
    // device attached with its backing image unlinked.

    /// A stand-in `hdiutil` for the eject path. `info` prints `<dir>/info.txt` (or fails
    /// when `info_fails`). `detach <dev>` does nothing and fails, unless `succeeds_with`
    /// says which form works: `Some(false)` = plain, `Some(true)` = only with `-force`;
    /// a working detach deletes `info.txt` (the device is gone). Every call is logged.
    fn fake_eject_tool(
        dir: &Path,
        info_fails: bool,
        succeeds_with: Option<bool>,
    ) -> (PathBuf, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (log, info) = (dir.join("calls.log"), dir.join("info.txt"));
        let script = dir.join("fake-hdiutil");
        let ok_plain = succeeds_with == Some(false);
        let ok_force = succeeds_with.is_some();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{log}'\ncase \"$1\" in\n  info) {info_cmd};;\n  detach) force=0; for a; do [ \"$a\" = -force ] && force=1; done\n    if [ $force = 1 ]; then ok={ok_force}; else ok={ok_plain}; fi\n    if [ $ok = 1 ]; then rm -f '{info}'; exit 0; fi\n    echo 'hdiutil: couldn'\\''t eject \"disk99\" - Resource busy' >&2; exit 16;;\nesac\nexit 0\n",
                log = log.display(),
                info = info.display(),
                info_cmd = if info_fails { "echo 'hdiutil: info failed' >&2; exit 1".to_string() } else { format!("cat '{}' 2>/dev/null; exit 0", info.display()) },
                ok_force = u8::from(ok_force),
                ok_plain = u8::from(ok_plain),
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, log, info)
    }

    /// `hdiutil info` text listing `image` attached as /dev/disk99.
    fn attached_info(image: &Path) -> String {
        format!(
            "================================================\nimage-path      : {}\n/dev/disk99         \tGUID_partition_scheme\t\n/dev/disk99s1       \tApple_APFS\t\n",
            image.display()
        )
    }

    #[test]
    fn an_eject_that_fails_is_an_error_and_tries_plain_before_force() {
        let dir = ScratchDir::new("phys-eject-fails").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, log, info) = fake_eject_tool(dir.path(), false, None);
        fs::write(&info, attached_info(&image)).unwrap();
        let clock = VirtualClock::new();
        let err = eject_confirmed_within(
            tool.to_str().unwrap(),
            &image,
            Duration::from_secs(2),
            Duration::from_millis(250),
            &clock,
        )
        .expect_err("must not claim success");
        assert!(err.contains("still attached"), "{err}");
        let calls = fs::read_to_string(&log).unwrap();
        let detaches: Vec<&str> = calls.lines().filter(|l| l.starts_with("detach")).collect();
        // Plain first, forced last, and every plain attempt before the first forced one.
        assert_eq!(detaches.first(), Some(&"detach /dev/disk99"), "{calls}");
        assert_eq!(
            detaches.last(),
            Some(&"detach /dev/disk99 -force"),
            "{calls}"
        );
        let first_force = detaches.iter().position(|l| l.ends_with("-force")).unwrap();
        assert!(first_force >= 1, "{calls}");
        assert!(
            detaches[first_force..]
                .iter()
                .all(|l| l.ends_with("-force")),
            "{calls}"
        );
        assert!(detaches.len() > 2, "it kept asking: {calls}");
    }

    /// A stand-in `hdiutil` whose device answers "Resource busy" to the first `busy`
    /// detaches (plain or forced) and then lets go, as `diskarbitrationd` does when it
    /// finishes with the volume. `info` lists the device until a detach succeeds.
    fn fake_busy_then_free_eject_tool(dir: &Path, busy: usize) -> (PathBuf, PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let (log, info) = (dir.join("calls.log"), dir.join("info.txt"));
        let script = dir.join("fake-hdiutil");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{log}'\ncase \"$1\" in\n  info) cat '{info}' 2>/dev/null; exit 0;;\n  detach) n=$(grep -c '^detach' '{log}')\n    if [ \"$n\" -le {busy} ]; then echo 'hdiutil: couldn'\\''t eject \"disk99\" - Resource busy' >&2; exit 16; fi\n    rm -f '{info}'; exit 0;;\nesac\nexit 0\n",
                log = log.display(),
                info = info.display(),
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, log, info)
    }

    /// The CI failure of #457: the first plain and the first forced eject both said
    /// "Resource busy" a moment after the unmount, and the release gave up. A device that is
    /// busy for a few attempts and then lets go must be ejected, confirmed, and not by force
    /// when plain attempts are still within the budget.
    #[test]
    fn a_device_that_is_busy_for_a_while_is_ejected_when_it_lets_go() {
        let dir = ScratchDir::new("phys-eject-busy-then-free").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, log, info) = fake_busy_then_free_eject_tool(dir.path(), 3);
        fs::write(&info, attached_info(&image)).unwrap();
        let clock = VirtualClock::new();
        eject_confirmed_within(
            tool.to_str().unwrap(),
            &image,
            Duration::from_secs(20),
            Duration::from_millis(250),
            &clock,
        )
        .expect("a busy device that lets go is ejected");
        assert!(!info.exists(), "the device is gone");
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls.lines().filter(|l| l.starts_with("detach")).count(), 4);
        assert!(
            !calls.contains("-force"),
            "plain attempts were enough: {calls}"
        );
        assert_eq!(clock.waits(), 3);
    }

    /// The budget is a ceiling, and the image stays listed (so its directory is kept by the
    /// caller) when the device never lets go: nothing is reported ejected that is not.
    #[test]
    fn a_device_that_stays_busy_is_an_error_after_its_budget_not_a_success() {
        let dir = ScratchDir::new("phys-eject-busy-forever").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, _log, info) = fake_busy_then_free_eject_tool(dir.path(), usize::MAX / 2);
        fs::write(&info, attached_info(&image)).unwrap();
        let clock = VirtualClock::new();
        let err = eject_confirmed_within(
            tool.to_str().unwrap(),
            &image,
            Duration::from_secs(20),
            Duration::from_millis(250),
            &clock,
        )
        .expect_err("a device that never lets go is not ejected");
        assert!(
            err.contains("still attached") && err.contains("Resource busy"),
            "{err}"
        );
        assert!(info.exists(), "still listed");
        assert!(
            clock.now() <= Duration::from_secs(21),
            "bounded by its budget"
        );
    }

    #[test]
    fn a_plain_eject_that_works_never_uses_force() {
        let dir = ScratchDir::new("phys-eject-plain").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, log, info) = fake_eject_tool(dir.path(), false, Some(false));
        fs::write(&info, attached_info(&image)).unwrap();
        eject_confirmed(tool.to_str().unwrap(), &image).expect("plain eject works");
        assert!(!fs::read_to_string(&log).unwrap().contains("-force"));
    }

    #[test]
    fn force_is_used_only_after_a_plain_eject_failed_and_is_then_verified() {
        let dir = ScratchDir::new("phys-eject-force").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, _log, info) = fake_eject_tool(dir.path(), false, Some(true));
        fs::write(&info, attached_info(&image)).unwrap();
        eject_confirmed_within(
            tool.to_str().unwrap(),
            &image,
            Duration::from_secs(2),
            Duration::from_millis(250),
            &VirtualClock::new(),
        )
        .expect("force works");
        assert!(!info.exists(), "the device should be gone");
    }

    #[test]
    fn an_unreadable_hdiutil_info_is_not_a_confirmation() {
        let dir = ScratchDir::new("phys-eject-info").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, _log, _info) = fake_eject_tool(dir.path(), true, Some(false));
        let err = eject_confirmed_within(
            tool.to_str().unwrap(),
            &image,
            Duration::from_secs(2),
            Duration::from_millis(250),
            &VirtualClock::new(),
        )
        .expect_err("cannot confirm");
        assert!(err.contains("info"), "{err}");
    }

    /// The regression the review asked for: the device will not eject, so the image's
    /// directory must be kept and `release` must say why. Red when `Drop` ejects best
    /// effort and deletes anyway.
    #[test]
    fn a_volume_whose_device_will_not_eject_keeps_its_directory() {
        let base = ScratchDir::new("phys-keep-dir-base").unwrap();
        let tooldir = ScratchDir::new("phys-keep-dir-tool").unwrap();
        let (tool, _log, info) = fake_eject_tool(tooldir.path(), false, None);
        let mut v = IsolatedVolume::create_timed(
            base.path(),
            64,
            tool.to_str().unwrap(),
            Duration::from_secs(5),
            TEST_PAUSE,
            &VirtualClock::new(),
        )
        .expect("the fake creates and attaches");
        let dir = v.mount_path().parent().unwrap().to_path_buf();
        let image = dir.join("vol.sparseimage");
        fs::write(&image, b"backing image").unwrap();
        fs::write(&info, attached_info(&image)).unwrap();
        let err = v
            .release(
                tool.to_str().unwrap(),
                Duration::from_millis(200),
                TEST_PAUSE,
                &|_| false,
                &VirtualClock::new(),
            )
            .expect_err("a device that will not eject is an error");
        assert!(err.contains("still attached"), "{err}");
        assert!(
            dir.exists(),
            "the directory was deleted under an attached device"
        );
        assert_eq!(fs::read(&image).unwrap(), b"backing image");
        // The device is "gone" now: finish the release through the fake tool, so the real
        // `Drop` at the end of the test has nothing left to do and never runs the real `hdiutil`.
        fs::remove_file(&info).unwrap();
        v.release(
            tool.to_str().unwrap(),
            Duration::from_millis(200),
            TEST_PAUSE,
            &|_| false,
            &VirtualClock::new(),
        )
        .expect("the device is gone, so the release finishes");
        assert!(
            !dir.exists(),
            "the directory is deleted once the device is gone"
        );
    }

    /// `remove_dir_if_unmounted`-style callers ask this before deleting anything.
    #[test]
    fn image_attached_reads_hdiutil_info_and_reports_a_failure() {
        let dir = ScratchDir::new("phys-image-attached").unwrap();
        let image = dir.path().join("vol.sparseimage");
        let (tool, _log, info) = fake_eject_tool(dir.path(), false, None);
        assert_eq!(
            image_attached_with(tool.to_str().unwrap(), &image),
            Ok(false)
        );
        fs::write(&info, attached_info(&image)).unwrap();
        assert_eq!(
            image_attached_with(tool.to_str().unwrap(), &image),
            Ok(true)
        );
        let bad_dir = ScratchDir::new("phys-image-attached-bad").unwrap();
        let (bad, _l, _i) = fake_eject_tool(bad_dir.path(), true, None);
        assert!(image_attached_with(bad.to_str().unwrap(), &image).is_err());
    }

    /// A detach that fails but did unmount (here: the fake `hdiutil` fails and
    /// the path is a plain directory, not a mount) is a success, at once.
    #[test]
    fn detach_treats_a_path_that_is_no_longer_a_mount_as_done() {
        let dir = ScratchDir::new("phys-detach-gone").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), usize::MAX / 2);
        let plain = dir.path().join("mnt");
        fs::create_dir(&plain).unwrap();
        let r = detach_within(
            tool.to_str().unwrap(),
            &plain,
            Duration::from_secs(20),
            Duration::from_millis(5),
            &is_mounted,
            &VirtualClock::new(),
        );
        assert_eq!(r, Ok(()));
        // Not a mount from the start: no `hdiutil` call is needed (a missing
        // log means none was made).
        assert!(
            fs::read_to_string(&log).map_or(0, |t| t.lines().count()) <= 1,
            "at most the one attempt that said it failed"
        );
    }

    /// An attempt that reports failure but did unmount (the case a later
    /// `No such file or directory` comes from): done, after that one call. And
    /// while the path stays a mount it is never reported as done.
    #[test]
    fn detach_stops_when_a_failed_attempt_left_the_volume_unmounted_and_not_before() {
        let dir = ScratchDir::new("phys-detach-after-fail").unwrap();
        let (tool, log) = fake_hdiutil(dir.path(), usize::MAX / 2);
        let checks = std::sync::atomic::AtomicUsize::new(0);
        let r = detach_within(
            tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_secs(20),
            Duration::from_millis(5),
            // Mounted at the first check (before the attempt), gone after it failed.
            &|_| checks.fetch_add(1, Ordering::SeqCst) == 0,
            &VirtualClock::new(),
        );
        assert_eq!(r, Ok(()));
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);

        let (tool, _) = fake_hdiutil(dir.path(), usize::MAX / 2);
        let r = detach_within(
            tool.to_str().unwrap(),
            Path::new("/mnt/x"),
            Duration::from_millis(100),
            Duration::from_millis(5),
            &|_| true,
            &VirtualClock::new(),
        );
        assert!(r.is_err(), "a volume that is still mounted is not done");
    }

    #[test]
    fn is_mounted_tells_a_volume_from_a_directory_and_a_missing_path() {
        let Some(v) = IsolatedVolume::create_or_skip(
            "is_mounted_tells_a_volume_from_a_directory_and_a_missing_path",
            64,
        ) else {
            return;
        };
        assert!(is_mounted(v.mount_path()));
        let sub = v.mount_path().join("sub");
        fs::create_dir(&sub).unwrap();
        assert!(
            !is_mounted(&sub),
            "a directory inside a volume is not a mount"
        );
        assert!(!is_mounted(&v.mount_path().join("missing")));
    }

    #[test]
    fn the_device_of_an_image_is_read_from_hdiutil_info() {
        let text = "framework       : 600\n================================================\n\
                    image-path      : /tmp/a/vol.sparseimage\nimage-alias     : /tmp/a/vol.sparseimage\n\
                    /dev/disk7          \tGUID_partition_scheme\t\n/dev/disk7s1        \tApple_APFS\t\n\
                    /dev/disk8          \tEF57347C-0000-11AA-AA11-0030654\t/private/tmp/a/mnt\n\
                    ================================================\nimage-path      : /tmp/b/vol.sparseimage\n\
                    /dev/disk9          \tGUID_partition_scheme\t\n";
        assert_eq!(
            device_of_image(text, Path::new("/tmp/a/vol.sparseimage")),
            Some("/dev/disk7".to_string())
        );
        assert_eq!(
            device_of_image(text, Path::new("/private/tmp/b/vol.sparseimage")),
            Some("/dev/disk9".to_string()),
            "/private/tmp and /tmp are the same place"
        );
        assert_eq!(
            device_of_image(text, Path::new("/tmp/c/vol.sparseimage")),
            None
        );
    }

    // ---- sweeping the images of dead test processes ----

    /// `hdiutil info` as the sweep reads it: one image of a dead process (pid 4000000), one of
    /// a live one (pid 77), one in a directory with no process marker, one whose "pid" is not a
    /// number, and a second image of the dead process.
    const INFO_WITH_ORPHANS: &str = "framework       : 600\n\
        ================================================\n\
        image-path      : /private/var/T/tadpole-volume-4000000-0-111/vol.sparseimage\n\
        /dev/disk7          \tGUID_partition_scheme\t\n/dev/disk7s1        \tApple_APFS\t\n\
        /dev/disk8          \tEF57347C-0000-11AA-AA11-0030654\t/private/var/T/tadpole-volume-4000000-0-111/mnt\n\
        ================================================\n\
        image-path      : /private/var/T/tadpole-volume-77-3-222/vol.sparseimage\n\
        /dev/disk9          \tGUID_partition_scheme\t\n\
        ================================================\n\
        image-path      : /private/var/T/.tmpAbC123/vol.sparseimage\n\
        /dev/disk10         \tGUID_partition_scheme\t\n\
        ================================================\n\
        image-path      : /private/var/T/tadpole-volume-notapid-1-2/vol.sparseimage\n\
        /dev/disk11         \tGUID_partition_scheme\t\n\
        ================================================\n\
        image-path      : /private/var/T/tadpole-volume-4000000-5-333/vol.sparseimage\n\
        /dev/disk12         \tGUID_partition_scheme\t\n";

    #[test]
    fn only_images_named_for_a_test_process_are_read_from_hdiutil_info() {
        let found = volume_images(INFO_WITH_ORPHANS);
        let pids: Vec<u32> = found.iter().map(|i| i.pid).collect();
        assert_eq!(pids, vec![4_000_000, 77, 4_000_000], "{found:?}");
        assert_eq!(
            found[0].image,
            Path::new("/private/var/T/tadpole-volume-4000000-0-111/vol.sparseimage")
        );
        assert_eq!(
            found[0].dir,
            Path::new("/private/var/T/tadpole-volume-4000000-0-111")
        );
    }

    #[test]
    fn the_sweep_ejects_the_images_of_dead_processes_and_only_those() {
        let mut released: Vec<PathBuf> = Vec::new();
        let report = sweep_orphans_with(INFO_WITH_ORPHANS, &|pid| pid == 77, &mut |img| {
            released.push(img.image.clone());
            Ok(())
        });
        assert_eq!(
            released,
            vec![
                PathBuf::from("/private/var/T/tadpole-volume-4000000-0-111/vol.sparseimage"),
                PathBuf::from("/private/var/T/tadpole-volume-4000000-5-333/vol.sparseimage"),
            ],
            "a live process's image, an unmarked image and an unreadable name are left alone"
        );
        assert_eq!(report.swept.len(), 2);
        assert!(report.failed.is_empty());
    }

    #[test]
    fn a_failed_release_is_reported_and_does_not_stop_the_sweep() {
        let mut tried = 0;
        let report = sweep_orphans_with(INFO_WITH_ORPHANS, &|_| false, &mut |img| {
            tried += 1;
            if img.pid == 77 {
                Err("busy".to_string())
            } else {
                Ok(())
            }
        });
        // All three marked images belong to a "dead" process here, one release fails.
        assert_eq!(tried, 3);
        assert_eq!(report.swept.len(), 2);
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].1.contains("busy"));
    }

    #[test]
    fn a_process_that_is_running_is_alive_and_a_gone_one_is_not() {
        assert!(process_is_alive(std::process::id()));
        // Spawn, finish and reap a child: its pid is then free (and nothing here reuses it).
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_is_alive(pid));
    }

    #[test]
    fn the_real_release_deletes_the_directory_only_after_the_eject_is_confirmed() {
        let base = ScratchDir::new("phys-sweep-release").unwrap();
        let marked = base.path().join("tadpole-volume-4000000-0-1");
        fs::create_dir_all(marked.join("mnt")).unwrap();
        fs::write(marked.join("vol.sparseimage"), b"x").unwrap();
        let img = OwnedImage {
            image: marked.join("vol.sparseimage"),
            dir: marked.clone(),
            pid: 4_000_000,
        };
        // An eject that fails keeps everything.
        let err = release_orphan(&img, &|_| Err("still attached".to_string()));
        assert!(err.unwrap_err().contains("still attached"));
        assert!(
            marked.join("vol.sparseimage").exists(),
            "kept after a failed eject"
        );
        // A confirmed eject deletes the directory.
        release_orphan(&img, &|_| Ok(())).unwrap();
        assert!(!marked.exists());
        // A directory that does not carry the marker is never deleted, whatever the image says.
        let other = base.path().join("precious");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("vol.sparseimage"), b"x").unwrap();
        let wrong = OwnedImage {
            image: other.join("vol.sparseimage"),
            dir: other.clone(),
            pid: 4_000_000,
        };
        assert!(release_orphan(&wrong, &|_| Ok(())).is_err());
        assert!(other.join("vol.sparseimage").exists());
    }

    /// How long a directory removal that answers `EBUSY` after a confirmed eject is retried
    /// by [`release_orphan_retrying_busy`] (#806). [PROPOSED], not measured: a bounded few
    /// seconds with short steps; any other failure still fails at once.
    const BUSY_REMOVE_BUDGET: Duration = Duration::from_secs(5);
    const BUSY_REMOVE_PAUSE: Duration = Duration::from_millis(100);

    /// True only for the `Resource busy` (`EBUSY`, os error 16) that `release_orphan` reports
    /// when `remove_dir_all` races the confirmed eject (#806). `release_orphan` formats the
    /// error as `"<dir>: <io error>"`, so matching the io error's own display ties the check
    /// to `libc::EBUSY` rather than to the directory's name.
    fn is_busy_directory_removal(err: &str) -> bool {
        err.ends_with(&std::io::Error::from_raw_os_error(libc::EBUSY).to_string())
    }

    /// Run a whole `release_orphan` call until it succeeds or fails with something other than
    /// a busy directory removal (#806), waiting at most `budget` across retries. After a
    /// confirmed eject the image is no longer in `hdiutil info`, so retrying the release
    /// re-confirms the eject (a no-op) and retries only the directory removal. Any other
    /// error is returned at once.
    fn release_orphan_retrying_busy(
        mut release: impl FnMut() -> Result<(), String>,
        budget: Duration,
        pause: Duration,
        clock: &dyn Clock,
    ) -> Result<(), String> {
        let began = clock.now();
        loop {
            match release() {
                Ok(()) => return Ok(()),
                Err(e) if is_busy_directory_removal(&e) && clock.now() - began + pause < budget => {
                    clock.wait(pause);
                }
                Err(e) => return Err(e),
            }
        }
    }

    #[test]
    fn a_busy_directory_removal_is_retried_only_while_busy() {
        let busy = format!(
            "/tmp/tadpole-volume-1-0-1: {}",
            std::io::Error::from_raw_os_error(libc::EBUSY)
        );
        // Two busy answers then success: both are retried and the release completes.
        let clock = VirtualClock::new();
        let mut tries = 0;
        release_orphan_retrying_busy(
            || {
                tries += 1;
                if tries <= 2 {
                    Err(busy.clone())
                } else {
                    Ok(())
                }
            },
            Duration::from_millis(100),
            Duration::from_millis(10),
            &clock,
        )
        .unwrap();
        assert_eq!(tries, 3);
        assert_eq!(clock.waits(), 2);

        // A directory that stays busy is retried only up to the budget, then fails.
        let clock = VirtualClock::new();
        let mut tries = 0;
        let err = release_orphan_retrying_busy(
            || {
                tries += 1;
                Err(busy.clone())
            },
            Duration::from_millis(100),
            Duration::from_millis(10),
            &clock,
        )
        .unwrap_err();
        assert!(err.contains("Resource busy"), "{err}");
        assert_eq!(tries, 10, "one attempt per step until the budget is spent");
        assert_eq!(clock.waits(), 9);

        // Any other failure fails at once, without waiting.
        let clock = VirtualClock::new();
        let mut tries = 0;
        let other = "/tmp/tadpole-volume-1-0-1: Permission denied (os error 13)".to_string();
        let err = release_orphan_retrying_busy(
            || {
                tries += 1;
                Err(other.clone())
            },
            Duration::from_millis(100),
            Duration::from_millis(10),
            &clock,
        )
        .unwrap_err();
        assert_eq!(err, other);
        assert_eq!(tries, 1);
        assert_eq!(clock.waits(), 0);
    }

    /// The whole release path on a real image: an attached volume is ejected and its directory
    /// deleted. The image is named for THIS process, which is alive, so no sweep (this binary's
    /// or another test binary's) ever treats it as an orphan while it is attached: the release
    /// is called directly and does not look at the pid's liveness.
    #[test]
    fn a_real_attached_image_is_ejected_and_its_directory_deleted() {
        let me = std::process::id();
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let dir = base.join(format!("{}real-release", volume_dir_prefix(me)));
        let mount = dir.join("mnt");
        let image = dir.join("vol.sparseimage");
        fs::create_dir_all(&mount).unwrap();
        // Through the shared helper, like `IsolatedVolume::create`: a raw `hdiutil create` here
        // failed at the first "Resource busy" on a shared runner (#457, runs 48242543152 and
        // 48249203384) and the test then failed for want of a volume it never got.
        let attached = create_and_attach_image(&image, &mount, 16, "tadpole-oracle").is_ok();
        if !attached {
            let _ = fs::remove_dir_all(&dir);
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "isolated APFS image required by {REQUIRE_VOLUME_ENV}=1"
            );
            eprintln!("SKIPPED: cannot create an isolated APFS image");
            return;
        }
        assert!(is_mounted(&mount));
        let img = OwnedImage {
            image: image.clone(),
            dir: dir.clone(),
            pid: me,
        };
        let info =
            String::from_utf8_lossy(&Command::new("hdiutil").arg("info").output().unwrap().stdout)
                .into_owned();
        assert!(
            volume_images(&info).contains(&img),
            "the image is in hdiutil info"
        );
        // On a busy runner the kernel can hold the directory busy for a moment after the
        // eject is confirmed (#806: `remove_dir_all` -> `Resource busy (os error 16)`).
        // Retry only that error, on a bounded clock; every other failure still fails at once.
        release_orphan_retrying_busy(
            || release_orphan(&img, &|i| eject_confirmed("hdiutil", i)),
            BUSY_REMOVE_BUDGET,
            BUSY_REMOVE_PAUSE,
            &RealClock::new(),
        )
        .unwrap();
        assert!(!dir.exists(), "directory deleted");
        assert!(!image_attached(&image).unwrap(), "no longer attached");
    }

    #[test]
    fn a_new_volume_names_its_directory_for_this_process() {
        let Some(v) =
            IsolatedVolume::create_or_skip("a_new_volume_names_its_directory_for_this_process", 32)
        else {
            return;
        };
        let dir = v.mount_path().parent().unwrap().to_path_buf();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with(&volume_dir_prefix(std::process::id())),
            "{name}"
        );
    }

    fn is_mount_point(path: &Path) -> bool {
        let out = std::process::Command::new("mount").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let needle = format!(" on {} (", path.display());
        text.contains(&needle)
    }

    #[test]
    fn log2phys_layout_matches_the_kernel_struct() {
        // struct log2phys is packed(4): u32 + off_t + off_t.
        assert_eq!(std::mem::size_of::<libc::log2phys>(), 20);
    }
}
