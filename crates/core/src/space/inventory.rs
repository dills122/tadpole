//! Device-scoped extent inventory (backlog item E24).
//!
//! Production space accounting needs to say, for a *selected set* of
//! worktrees, how many bytes are shared, private and reclaimable. The first
//! implementation compared every view with every sibling (`inspect` in
//! `clone/backend.rs`): about N² × F path probes, 4 billion at 200 views of
//! 100,000 files ([modeled], tech design, "Space accounting cost"). This
//! module replaces that with **one inventory per measurement epoch**:
//!
//! 1. **Scan** (`Inventory::scan`): open each file of each owner once, map it
//!    to physical device ranges with `fcntl(F_LOG2PHYS_EXT)`, and intern the
//!    result. Files with identical physical extents (the clones of one file in
//!    N views) become one *extent class* holding a list of references, so the
//!    cost of a clone farm is N × F opens but only F classes.
//! 2. **Sweep**: one sorted pass over the classes' ranges cuts the device into
//!    segments and labels each with *who references it* (a signature: the
//!    owners, the number of files, whether something outside the scan holds
//!    it). Identical signatures are interned and their bytes added up, so the
//!    finished inventory is small whatever the number of files.
//! 3. **Query**: `report(selected)` walks the signatures once and returns the
//!    numbers for any selection; `owner_reports()` returns every owner's
//!    numbers in one linear pass. Neither touches the filesystem.
//!
//! # What the numbers mean
//!
//! For a selection `S` of owners (see [`SelectionReport`]): `distinct_bytes`
//! is the union of their extents. Each byte is classed by who references it:
//!
//! - `private_bytes`: exactly one measured file, in `S`, and nothing outside
//!   the scan holds it.
//! - `shared_within_bytes`: two or more files, all in `S`. Freed only when the
//!   whole selection goes (the "selected set" effect: ten views that share
//!   one checkout free it together, none alone).
//! - `retained_by_other_owners_bytes`: also referenced by a scanned owner
//!   outside `S`. Stays on disk.
//! - `external_reference_bytes`: the kernel says a file **outside the
//!   scanned set** shares them (a copy or a renamed clone placed elsewhere).
//!   Stays on disk; never counted as reclaimed.
//! - `uncertain_bytes`: private as far as the scan can see, but the kernel
//!   signal that would have said otherwise is unavailable.
//!
//! `reclaim_bytes() = private + shared_within`. Files that cannot be mapped
//! (compressed, sparse, zero-length, open or mapping errors) are listed as
//! [`Unmeasurable`] with an upper bound on their allocation. They are never
//! counted as zero and never charged to private (the old code charged them
//! to private).
//!
//! # External references: what is and is not detected
//!
//! The inventory can only see owners it was told about. To find holders
//! outside the scan it uses two APFS attributes read with `fgetattrlist`
//! (`ATTR_CMNEXT_CLONE_REFCNT`, `ATTR_CMNEXT_CLONEID`, `ATTR_CMNEXT_PRIVATESIZE`;
//! docs/gates/evidence/e24.md has the probes):
//!
//! - **Whole-file clone families.** The clone refcount counts the inodes
//!   sharing one data stream. If it is larger than the number of scanned
//!   inodes with that clone id, a copy exists outside the scan.
//! - **Partly edited copies.** An edited clone gets a new clone id and a
//!   refcount of 1 although it still shares most blocks, so the refcount is
//!   blind to it. The kernel's private size (bytes no other file references)
//!   is not: where the inventory believes a file owns `P` private bytes and
//!   the kernel says `K < P`, exactly `P - K` bytes are held elsewhere.
//!
//! - **Hard links.** A hard link changes neither attribute. The scan counts
//!   the names it meets for each multiply-linked inode; if `st_nlink` is
//!   larger, a name exists outside the scan (a package store linked into a
//!   view) and all bytes of that file are reported `external_reference_bytes`.
//!   This is conservative where the other name is in a scanned tree but not
//!   listed (for example an untracked file when owners use explicit file
//!   lists).
//!
//! Not detectable: a partly edited copy outside the scan of blocks that are
//! already shared by two or more scanned files. The kernel gives no signal for
//! it (no file's private size changes). `SelectionReport::caveats` says so
//! whenever `shared_within_bytes` is non-zero. The main checkout, from which
//! views are cloned, **must be scanned as an owner** (and not selected), or
//! every clone looks externally held.
//!
//! # Scope and limits
//!
//! - File data forks only, rounded up to the volume block size. Excludes
//!   directory and allocation metadata, xattrs, snapshots and allocation
//!   beyond EOF (as the oracle in `crates/conformance/src/physical.rs`, which
//!   the tests use and this module does not call).
//! - An inventory is a snapshot. Files that change during the scan are
//!   reported `ChangedDuringMeasurement` only if their size changed; rebuild
//!   per epoch and never cache across a removal or a re-share.
//! - Never reads or logs file contents; only sizes, flags, offsets and
//!   kernel attributes.
//! - Memory while scanning: one `(owner set, count)` pair per file plus one
//!   entry per distinct extent set, so about 8 B per file and about 100 B per
//!   distinct file. The finished inventory keeps only signatures, owner
//!   names and the unmeasurable list.
//! - Scanning is single-threaded. `ScanOptions::background_io` lowers the
//!   scanning thread's I/O and CPU priority so a foreground workload is
//!   disturbed less.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// One tree whose files are measured, for example a worktree or the main
/// checkout. Every owner scanned in one epoch must live on one device.
#[derive(Debug, Clone)]
pub struct OwnerSpec {
    /// Caller's stable name for the owner (a worktree id). Unique per scan.
    pub id: String,
    pub root: PathBuf,
    /// `None`: walk `root` (skipping a top-level `.git` per
    /// [`ScanOptions::skip_dot_git`]). `Some`: measure exactly these paths,
    /// relative to `root`, for example Git's list of tracked files.
    pub files: Option<Vec<PathBuf>>,
    /// Absolute directories a tree walk does not enter, for example another
    /// owner's root nested inside this one (a linked worktree kept under the
    /// main checkout). Ignored when `files` is `Some`.
    pub skip_dirs: Vec<PathBuf>,
}

impl OwnerSpec {
    /// Measure every regular file under `root`.
    pub fn tree(id: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            root: root.into(),
            files: None,
            skip_dirs: Vec::new(),
        }
    }

    /// Measure exactly `rel` (paths relative to `root`).
    pub fn files(id: impl Into<String>, root: impl Into<PathBuf>, rel: Vec<PathBuf>) -> Self {
        Self {
            id: id.into(),
            root: root.into(),
            files: Some(rel),
            skip_dirs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Skip a top-level `.git` entry (file or directory) when walking a tree.
    /// Default `true`: a worktree's `.git` is Git's bookkeeping, not data.
    pub skip_dot_git: bool,
    /// Read the APFS clone attributes (see the module docs). Default `true`.
    /// When `false`, or when the volume does not provide them, bytes that
    /// would have been checked are reported as `uncertain_bytes`.
    pub kernel_clone_signals: bool,
    /// Lower the scanning thread's I/O and CPU priority
    /// (`setpriority(PRIO_DARWIN_THREAD, PRIO_DARWIN_BG)`) for the scan.
    /// Default `false`.
    pub background_io: bool,
    /// Stop with [`InventoryError::TooManyFiles`] once the scan has visited
    /// more than this many regular files. Default `None` (no limit). Bounds
    /// the work of one call; nothing is reported for an aborted scan.
    pub max_files: Option<u64>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            skip_dot_git: true,
            kernel_clone_signals: true,
            background_io: false,
            max_files: None,
        }
    }
}

/// Why a file has no trustworthy physical extents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnmeasurableReason {
    /// Zero-length file: nothing to map; not counted as a measured zero.
    ZeroLength,
    /// `UF_COMPRESSED` (decmpfs): the data lives in an xattr or resource fork.
    Compressed,
    /// `SEEK_HOLE` found a hole before EOF; `F_LOG2PHYS_EXT` maps holes to
    /// bogus offsets.
    SparseHoles,
    /// `open` failed with this errno (a symlink fails with `ELOOP`).
    OpenFailed(i32),
    /// `fstat`, `fstatvfs` or `lseek` failed with this errno.
    ProbeFailed(i32),
    /// `fcntl(F_LOG2PHYS_EXT)` failed with this errno.
    MappingFailed(i32),
    /// The device offset was not a multiple of the volume block size.
    Misaligned { file_offset: u64 },
    /// The kernel returned no bytes for a region inside the file.
    NoProgress { file_offset: u64 },
    /// File size changed while it was being measured.
    ChangedDuringMeasurement,
}

/// A file left out of every byte count, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmeasurable {
    /// Index into [`Inventory::owner_ids`].
    pub owner: usize,
    /// Path relative to the owner's root.
    pub path: PathBuf,
    pub reason: UnmeasurableReason,
    /// `st_blocks * 512`: an **upper bound** on what the file occupies, for
    /// display only. It is part of no total.
    pub allocated_bytes: u64,
    /// Inode number (the device is the inventory's); hard links to one inode
    /// seen from two owners appear once per owner and are counted once per
    /// selection.
    pub inode: u64,
}

#[derive(Debug)]
pub enum InventoryError {
    Io(PathBuf, std::io::Error),
    /// Files on different devices: their physical offsets are not comparable.
    /// Scan one inventory per device.
    MixedVolumes {
        first: PathBuf,
        other: PathBuf,
    },
    DuplicateOwner(String),
    /// The scan would visit more than [`ScanOptions::max_files`] files.
    TooManyFiles {
        limit: u64,
    },
}

impl std::fmt::Display for InventoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Self::MixedVolumes { first, other } => write!(
                f,
                "owners span volumes: {} and {}",
                first.display(),
                other.display()
            ),
            Self::DuplicateOwner(id) => write!(f, "duplicate owner id {id:?}"),
            Self::TooManyFiles { limit } => write!(f, "more than {limit} files"),
        }
    }
}

impl std::error::Error for InventoryError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionError {
    UnknownOwner(String),
}

impl std::fmt::Display for SelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownOwner(id) => write!(f, "unknown owner {id:?}"),
        }
    }
}

impl std::error::Error for SelectionError {}

/// Work counters of one scan. The tests assert on these instead of clocks, so
/// a busy host cannot flake the "not quadratic" check.
#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    /// Regular files visited (a hard link seen twice counts twice).
    pub files_seen: u64,
    /// `open` calls. Exactly one per file seen, never one per sibling.
    pub opens: u64,
    /// Distinct inodes whose extents were requested.
    pub inodes_probed: u64,
    /// `F_LOG2PHYS_EXT` calls.
    pub extent_calls: u64,
    /// `fgetattrlist` calls.
    pub kernel_attr_calls: u64,
    /// Distinct physical extent sets.
    pub classes: u64,
    /// Distinct sets of owners that hold one inode (one per owner, plus
    /// hard-link groups).
    pub ownersets: u64,
    /// Range boundaries sorted in the sweep.
    pub sweep_events: u64,
    /// Device segments labelled.
    pub segments: u64,
    /// Distinct signatures kept.
    pub signatures: u64,
    /// Clone families the kernel says have holders outside the scan.
    pub external_families: u64,
    /// Hard-linked inodes with more names than the scan met.
    pub external_hard_links: u64,
    /// Files whose kernel private size exceeded the inventory's. Should be
    /// zero; a nonzero value means the two views of "private" disagree.
    pub kernel_private_exceeds_inventory: u64,
    pub scan_wall: Duration,
    pub sweep_wall: Duration,
}

/// What a reader must keep in mind about a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caveat {
    /// These files are in no total. An upper bound on their allocation is in
    /// `unmeasurable_allocated_bytes`.
    UnmeasurableFiles { files: usize },
    /// The kernel says something outside the scan holds these bytes.
    ExternalReferenceDetected { bytes: u64 },
    /// No kernel signal for these bytes: they may or may not be freed.
    ExternalCheckUnavailable { bytes: u64 },
    /// These bytes are shared by several scanned files; a partly edited copy
    /// outside the scan would not be detectable. See the module docs.
    SharedBlocksExternalCheckImpossible { bytes: u64 },
}

/// Numbers for one selection of owners, from one inventory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectionReport {
    pub selected_owners: usize,
    /// Distinct measured inodes referenced by the selection.
    pub measured_files: usize,
    /// Union of the selection's physical extents.
    pub distinct_bytes: u64,
    /// One file references it, it is in the selection, nothing outside the
    /// scan holds it.
    pub private_bytes: u64,
    /// Two or more files reference it, all in the selection.
    pub shared_within_bytes: u64,
    /// Also referenced by a scanned owner outside the selection.
    pub retained_by_other_owners_bytes: u64,
    /// The kernel says a file outside the scanned set also holds it.
    pub external_reference_bytes: u64,
    /// Private as far as the scan can see; the kernel check is unavailable.
    pub uncertain_bytes: u64,
    /// Files in no total (see [`Unmeasurable`]), counted once per inode.
    pub unmeasurable_files: usize,
    /// Upper bound on what those files occupy; part of no total.
    pub unmeasurable_allocated_bytes: u64,
}

impl SelectionReport {
    /// Bytes freed if every selected owner is removed together.
    pub fn reclaim_bytes(&self) -> u64 {
        self.private_bytes + self.shared_within_bytes
    }

    /// Bytes the selection uses that removing it would not free.
    pub fn shared_bytes(&self) -> u64 {
        self.retained_by_other_owners_bytes + self.external_reference_bytes
    }

    /// `reclaim_bytes` plus the bytes whose fate cannot be determined.
    pub fn reclaim_upper_bound_bytes(&self) -> u64 {
        self.reclaim_bytes() + self.uncertain_bytes
    }

    pub fn caveats(&self) -> Vec<Caveat> {
        let mut out = Vec::new();
        if self.unmeasurable_files > 0 {
            out.push(Caveat::UnmeasurableFiles {
                files: self.unmeasurable_files,
            });
        }
        if self.external_reference_bytes > 0 {
            out.push(Caveat::ExternalReferenceDetected {
                bytes: self.external_reference_bytes,
            });
        }
        if self.uncertain_bytes > 0 {
            out.push(Caveat::ExternalCheckUnavailable {
                bytes: self.uncertain_bytes,
            });
        }
        if self.shared_within_bytes > 0 {
            out.push(Caveat::SharedBlocksExternalCheckImpossible {
                bytes: self.shared_within_bytes,
            });
        }
        out
    }
}

/// One labelled kind of segment: who holds a stretch of the device.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SigKey {
    /// Distinct measured inodes referencing the stretch.
    files: u32,
    /// The kernel says a file outside the scan references it too.
    external: bool,
    /// Owners (sorted, distinct) with a file referencing it.
    owners: Box<[u32]>,
}

#[derive(Debug)]
struct Signature {
    key: SigKey,
    bytes: u64,
}

/// Bytes of one sole-owner file that the kernel says are shared elsewhere
/// (`external`) or that cannot be checked (`uncertain`); moved out of
/// `private` for selections that contain every owner of the file.
#[derive(Debug)]
struct SoleAdjust {
    owners: Box<[u32]>,
    external: u64,
    uncertain: u64,
}

/// A finished inventory: immutable, answers queries without I/O.
#[derive(Debug)]
pub struct Inventory {
    owner_ids: Vec<String>,
    owner_ix: HashMap<String, u32>,
    sigs: Vec<Signature>,
    adjusts: Vec<SoleAdjust>,
    /// Owners of each owner set, and how many measured inodes it holds.
    ownersets: Vec<(Box<[u32]>, u64)>,
    unmeasurable: Vec<Unmeasurable>,
    stats: ScanStats,
    started: SystemTime,
    finished: SystemTime,
    block_size: u64,
    device: u64,
}

// ---------------------------------------------------------------- scanning

/// Kernel facts about one file, from `fgetattrlist`.
#[derive(Debug, Clone, Copy)]
struct KernelFacts {
    private_bytes: u64,
    clone_id: u64,
    refcount: u32,
}

type Ranges = Vec<(u64, u64)>;

struct Probed {
    ranges: Ranges,
    kernel: Option<KernelFacts>,
}

enum LinkOutcome {
    Class(u32),
    Unmeasurable(UnmeasurableReason, u64),
}

struct LinkRec {
    owners: Vec<u32>,
    outcome: LinkOutcome,
    /// `st_nlink` when first seen, and how many of those names the scan met.
    nlink: u64,
    seen: u64,
}

#[derive(Default)]
struct Family {
    seen: u32,
    refcount: u32,
    class: u32,
}

struct Builder {
    opts: ScanOptions,
    owner_ids: Vec<String>,
    stats: ScanStats,
    block_size: u64,
    device: Option<(u64, PathBuf)>,
    /// Interned physical extent sets.
    class_ix: HashMap<Box<[(u64, u64)]>, u32>,
    class_refs: Vec<Vec<(u32, u32)>>,
    class_kernel_private: Vec<Option<u64>>,
    /// Interned owner sets; ids `0..n` are the singletons `{0}..{n-1}`.
    ownerset_ix: HashMap<Box<[u32]>, u32>,
    ownersets: Vec<(Box<[u32]>, u64)>,
    /// Multiply-linked inodes, by inode number, so a hard link counts once.
    links: HashMap<u64, LinkRec>,
    families: HashMap<u64, Family>,
    unmeasurable: Vec<Unmeasurable>,
}

fn errno_of(e: &std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(libc::EIO)
}

fn io_err(path: &Path, e: std::io::Error) -> InventoryError {
    InventoryError::Io(path.to_path_buf(), e)
}

/// Lowers this thread's priority for the scan and restores it on drop.
struct BackgroundGuard(bool);

impl BackgroundGuard {
    fn enter(on: bool) -> Self {
        if on {
            // SAFETY: setpriority takes integers only. PRIO_DARWIN_THREAD with
            // id 0 means the calling thread.
            let rc =
                unsafe { libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG) };
            return Self(rc == 0);
        }
        Self(false)
    }
}

impl Drop for BackgroundGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: as in `enter`; priority 0 restores the default.
            unsafe { libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, 0) };
        }
    }
}

const FSOPT_ATTR_CMN_EXTENDED: libc::c_ulong = 0x20;
const ATTR_CMNEXT_PRIVATESIZE: u32 = 0x8;
const ATTR_CMNEXT_CLONEID: u32 = 0x100;
const ATTR_CMNEXT_CLONE_REFCNT: u32 = 0x1000;

/// Reply layout of `fgetattrlist` for the three fork attributes above, which
/// the kernel packs in ascending bit order after a length word.
#[repr(C, packed(4))]
struct KernelReply {
    length: u32,
    private_size: i64,
    clone_id: u64,
    clone_refcount: u32,
}

extern "C" {
    fn fgetattrlist(
        fd: libc::c_int,
        attr_list: *mut libc::attrlist,
        attr_buf: *mut libc::c_void,
        attr_buf_size: libc::size_t,
        options: libc::c_ulong,
    ) -> libc::c_int;
}

fn kernel_facts(file: &File) -> Option<KernelFacts> {
    // SAFETY: attrlist is plain integers; all zero is a valid empty request.
    let mut list: libc::attrlist = unsafe { MaybeUninit::zeroed().assume_init() };
    list.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    list.forkattr = ATTR_CMNEXT_PRIVATESIZE | ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_CLONE_REFCNT;
    let mut reply = MaybeUninit::<KernelReply>::zeroed();
    // SAFETY: valid descriptor; `reply` is writable and its size is passed.
    let rc = unsafe {
        fgetattrlist(
            file.as_raw_fd(),
            &mut list,
            reply.as_mut_ptr().cast(),
            std::mem::size_of::<KernelReply>(),
            FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: zero-initialized integers, then overwritten by the kernel.
    let reply = unsafe { reply.assume_init() };
    let length = reply.length;
    if (length as usize) < std::mem::size_of::<KernelReply>() {
        return None;
    }
    let (private, id, refs) = (reply.private_size, reply.clone_id, reply.clone_refcount);
    if private < 0 || refs == 0 {
        return None;
    }
    Some(KernelFacts {
        private_bytes: private as u64,
        clone_id: id,
        refcount: refs,
    })
}

/// Physical byte ranges of `file`, merged, block aligned, sorted.
fn map_extents(
    file: &File,
    size: u64,
    block: u64,
    calls: &mut u64,
) -> Result<Ranges, UnmeasurableReason> {
    // SAFETY: valid descriptor; lseek has no memory arguments.
    let hole = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_HOLE) };
    if hole < 0 {
        return Err(UnmeasurableReason::ProbeFailed(errno_of(
            &std::io::Error::last_os_error(),
        )));
    }
    // The first hole of a dense file is end of file itself.
    if (hole as u64) < size {
        return Err(UnmeasurableReason::SparseHoles);
    }
    let mut raw: Ranges = Vec::new();
    let mut at = 0u64;
    while at < size {
        let mut ask = libc::log2phys {
            l2p_flags: 0,
            l2p_contigbytes: (size - at) as libc::off_t,
            l2p_devoffset: at as libc::off_t,
        };
        *calls += 1;
        // SAFETY: F_LOG2PHYS_EXT reads and writes one `struct log2phys`.
        let rc = unsafe {
            libc::fcntl(
                file.as_raw_fd(),
                libc::F_LOG2PHYS_EXT,
                &mut ask as *mut libc::log2phys,
            )
        };
        if rc == -1 {
            return Err(UnmeasurableReason::MappingFailed(errno_of(
                &std::io::Error::last_os_error(),
            )));
        }
        if ask.l2p_contigbytes <= 0 || ask.l2p_devoffset < 0 {
            return Err(UnmeasurableReason::NoProgress { file_offset: at });
        }
        let (run, dev) = (ask.l2p_contigbytes as u64, ask.l2p_devoffset as u64);
        if dev % block != 0 {
            return Err(UnmeasurableReason::Misaligned { file_offset: at });
        }
        let take = run.min(size - at);
        raw.push((dev, dev + take.div_ceil(block) * block));
        at += take;
    }
    Ok(merge(raw))
}

/// Sort and merge overlapping or touching ranges.
fn merge(mut raw: Ranges) -> Ranges {
    raw.sort_unstable();
    let mut out: Ranges = Vec::with_capacity(raw.len());
    for (s, e) in raw {
        match out.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

fn push_ref(refs: &mut Vec<(u32, u32)>, set: u32) {
    match refs.last_mut() {
        Some(last) if last.0 == set => last.1 += 1,
        _ => refs.push((set, 1)),
    }
}

impl Builder {
    fn new(owners: &[OwnerSpec], opts: &ScanOptions) -> Result<Self, InventoryError> {
        let mut seen = HashSet::new();
        for o in owners {
            if !seen.insert(o.id.as_str()) {
                return Err(InventoryError::DuplicateOwner(o.id.clone()));
            }
        }
        let n = owners.len() as u32;
        let mut ownerset_ix = HashMap::new();
        let mut ownersets = Vec::new();
        for i in 0..n {
            let key: Box<[u32]> = Box::new([i]);
            ownerset_ix.insert(key.clone(), i);
            ownersets.push((key, 0));
        }
        Ok(Self {
            opts: opts.clone(),
            owner_ids: owners.iter().map(|o| o.id.clone()).collect(),
            stats: ScanStats::default(),
            block_size: 0,
            device: None,
            class_ix: HashMap::new(),
            class_refs: Vec::new(),
            class_kernel_private: Vec::new(),
            ownerset_ix,
            ownersets,
            links: HashMap::new(),
            families: HashMap::new(),
            unmeasurable: Vec::new(),
        })
    }

    fn ownerset(&mut self, owners: &[u32]) -> u32 {
        if let Some(&id) = self.ownerset_ix.get(owners) {
            return id;
        }
        let id = self.ownersets.len() as u32;
        let key: Box<[u32]> = owners.into();
        self.ownerset_ix.insert(key.clone(), id);
        self.ownersets.push((key, 0));
        id
    }

    fn class_of(&mut self, ranges: Ranges, kernel_private: Option<u64>) -> u32 {
        if let Some(&c) = self.class_ix.get(ranges.as_slice()) {
            return c;
        }
        let c = self.class_refs.len() as u32;
        self.class_ix.insert(ranges.into_boxed_slice(), c);
        self.class_refs.push(Vec::new());
        self.class_kernel_private.push(kernel_private);
        c
    }

    fn unmeasured(
        &mut self,
        owner: u32,
        rel: &Path,
        reason: UnmeasurableReason,
        allocated: u64,
        inode: u64,
    ) {
        self.unmeasurable.push(Unmeasurable {
            owner: owner as usize,
            path: rel.to_path_buf(),
            reason,
            allocated_bytes: allocated,
            inode,
        });
    }

    fn note_device(&mut self, dev: u64, path: &Path) -> Result<(), InventoryError> {
        match &self.device {
            None => {
                self.device = Some((dev, path.to_path_buf()));
                let bs = volume_block_size(path).map_err(|e| io_err(path, e))?;
                if bs == 0 {
                    return Err(io_err(
                        path,
                        std::io::Error::from_raw_os_error(libc::EINVAL),
                    ));
                }
                self.block_size = bs;
                Ok(())
            }
            Some((d, _)) if *d == dev => Ok(()),
            Some((_, first)) => Err(InventoryError::MixedVolumes {
                first: first.clone(),
                other: path.to_path_buf(),
            }),
        }
    }

    /// Measure one regular file of `owner`.
    fn add_file(&mut self, owner: u32, rel: &Path, abs: &Path) -> Result<(), InventoryError> {
        self.stats.files_seen += 1;
        if let Some(limit) = self.opts.max_files {
            if self.stats.files_seen > limit {
                return Err(InventoryError::TooManyFiles { limit });
            }
        }
        self.stats.opens += 1;
        let opened = OpenOptions::new()
            .read(true)
            // O_NONBLOCK: never hang opening a FIFO. O_NOFOLLOW: no symlinks.
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(abs);
        let file = match opened {
            Ok(f) => f,
            Err(e) => {
                self.unmeasured(
                    owner,
                    rel,
                    UnmeasurableReason::OpenFailed(errno_of(&e)),
                    0,
                    0,
                );
                return Ok(());
            }
        };
        let meta = match file.metadata() {
            Ok(m) => m,
            Err(e) => {
                self.unmeasured(
                    owner,
                    rel,
                    UnmeasurableReason::ProbeFailed(errno_of(&e)),
                    0,
                    0,
                );
                return Ok(());
            }
        };
        if !meta.is_file() {
            return Ok(());
        }
        self.note_device(meta.dev(), abs)?;
        let inode = meta.ino();
        let allocated = meta.blocks() * 512;

        if meta.nlink() > 1 {
            if let Some(rec) = self.links.get_mut(&inode) {
                rec.seen += 1;
                if !rec.owners.contains(&owner) {
                    rec.owners.push(owner);
                    if let LinkOutcome::Unmeasurable(reason, alloc) = &rec.outcome {
                        let (reason, alloc) = (reason.clone(), *alloc);
                        self.unmeasured(owner, rel, reason, alloc, inode);
                    }
                }
                return Ok(());
            }
        }

        self.stats.inodes_probed += 1;
        let outcome = match self.probe(&file, &meta) {
            Ok(p) => {
                let class = self.class_of(p.ranges, p.kernel.map(|k| k.private_bytes));
                if let Some(k) = p.kernel {
                    let fam = self.families.entry(k.clone_id).or_default();
                    fam.seen += 1;
                    fam.refcount = fam.refcount.max(k.refcount);
                    fam.class = class;
                }
                if meta.nlink() <= 1 {
                    push_ref(&mut self.class_refs[class as usize], owner);
                    self.ownersets[owner as usize].1 += 1;
                }
                LinkOutcome::Class(class)
            }
            Err(reason) => {
                self.unmeasured(owner, rel, reason.clone(), allocated, inode);
                LinkOutcome::Unmeasurable(reason, allocated)
            }
        };
        if meta.nlink() > 1 {
            self.links.insert(
                inode,
                LinkRec {
                    owners: vec![owner],
                    outcome,
                    nlink: meta.nlink(),
                    seen: 1,
                },
            );
        }
        Ok(())
    }

    fn probe(&mut self, file: &File, meta: &fs::Metadata) -> Result<Probed, UnmeasurableReason> {
        let size = meta.len();
        if size == 0 {
            return Err(UnmeasurableReason::ZeroLength);
        }
        if meta.st_flags() & libc::UF_COMPRESSED != 0 {
            return Err(UnmeasurableReason::Compressed);
        }
        let ranges = map_extents(file, size, self.block_size, &mut self.stats.extent_calls)?;
        let kernel = if self.opts.kernel_clone_signals {
            self.stats.kernel_attr_calls += 1;
            kernel_facts(file)
        } else {
            None
        };
        match file.metadata() {
            Ok(m) if m.len() == size => Ok(Probed { ranges, kernel }),
            Ok(_) => Err(UnmeasurableReason::ChangedDuringMeasurement),
            Err(e) => Err(UnmeasurableReason::ProbeFailed(errno_of(&e))),
        }
    }

    fn walk_owner(&mut self, owner: u32, spec: &OwnerSpec) -> Result<(), InventoryError> {
        if let Some(list) = &spec.files {
            for rel in list {
                let abs = spec.root.join(rel);
                match fs::symlink_metadata(&abs) {
                    Ok(m) if m.is_file() => self.add_file(owner, rel, &abs)?,
                    Ok(_) => {}
                    Err(e) => self.unmeasured(
                        owner,
                        rel,
                        UnmeasurableReason::OpenFailed(errno_of(&e)),
                        0,
                        0,
                    ),
                }
            }
            return Ok(());
        }
        let mut stack = vec![spec.root.clone()];
        while let Some(dir) = stack.pop() {
            let entries = fs::read_dir(&dir).map_err(|e| io_err(&dir, e))?;
            for entry in entries {
                let entry = entry.map_err(|e| io_err(&dir, e))?;
                if self.opts.skip_dot_git && dir == spec.root && entry.file_name() == ".git" {
                    continue;
                }
                let kind = entry.file_type().map_err(|e| io_err(&entry.path(), e))?;
                let abs = entry.path();
                if kind.is_dir() {
                    if spec.skip_dirs.contains(&abs) {
                        continue;
                    }
                    stack.push(abs);
                } else if kind.is_file() {
                    let rel = abs.strip_prefix(&spec.root).unwrap_or(&abs).to_path_buf();
                    self.add_file(owner, &rel, &abs)?;
                }
            }
        }
        Ok(())
    }
}

/// Block size of the volume holding `path` (`statvfs.f_frsize`).
fn volume_block_size(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mut st = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is NUL-terminated and `st` is writable memory of the right
    // type; `statvfs` initializes it when it returns 0.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: rc == 0, so the struct is initialized.
    Ok(unsafe { st.assume_init() }.f_frsize)
}

// ------------------------------------------------------------------- sweep

/// Owners of a class: every owner in any of its references.
fn class_owners(refs: &[(u32, u32)], ownersets: &[(Box<[u32]>, u64)]) -> Vec<u32> {
    let mut v: Vec<u32> = refs
        .iter()
        .flat_map(|(set, _)| ownersets[*set as usize].0.iter().copied())
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

struct Sweep<'a> {
    refs: &'a [Vec<(u32, u32)>],
    ownersets: &'a [(Box<[u32]>, u64)],
    external: &'a [bool],
    /// Distinct inodes per class.
    files: Vec<u32>,
    /// Bytes of each class where it is the only holder, for classes of one file.
    sole_bytes: Vec<u64>,
    sig_ix: HashMap<SigKey, usize>,
    sig_bytes: Vec<u64>,
    by_classes: HashMap<Vec<u32>, usize>,
}

impl Sweep<'_> {
    fn signature(&mut self, active: &BTreeSet<u32>) -> usize {
        let classes: Vec<u32> = active.iter().copied().collect();
        if let Some(&s) = self.by_classes.get(&classes) {
            return s;
        }
        let mut owners: Vec<u32> = Vec::new();
        let mut files = 0u32;
        let mut external = false;
        for &c in &classes {
            files += self.files[c as usize];
            external |= self.external[c as usize];
            owners.extend(class_owners(&self.refs[c as usize], self.ownersets));
        }
        owners.sort_unstable();
        owners.dedup();
        let key = SigKey {
            files,
            external,
            owners: owners.into_boxed_slice(),
        };
        let next = self.sig_bytes.len();
        let id = *self.sig_ix.entry(key).or_insert(next);
        if id == next {
            self.sig_bytes.push(0);
        }
        self.by_classes.insert(classes, id);
        id
    }
}

impl Inventory {
    /// Scan `owners` once and build the inventory for this epoch. All owners
    /// must live on one device ([`InventoryError::MixedVolumes`] otherwise).
    pub fn scan(owners: &[OwnerSpec], opts: &ScanOptions) -> Result<Self, InventoryError> {
        let started = SystemTime::now();
        let t0 = Instant::now();
        let mut b = Builder::new(owners, opts)?;
        {
            let _bg = BackgroundGuard::enter(opts.background_io);
            for (i, spec) in owners.iter().enumerate() {
                b.walk_owner(i as u32, spec)?;
            }
            b.stats.scan_wall = t0.elapsed();
            let t1 = Instant::now();
            let mut inv = b.finish(started)?;
            inv.stats.sweep_wall = t1.elapsed();
            inv.finished = SystemTime::now();
            Ok(inv)
        }
    }
}

impl Builder {
    fn finish(mut self, started: SystemTime) -> Result<Inventory, InventoryError> {
        // Hard-linked inodes: one reference for the whole owner group.
        let links = std::mem::take(&mut self.links);
        let mut groups: Vec<(u32, u32)> = Vec::new();
        let mut linked_outside: Vec<u32> = Vec::new();
        for rec in links.values() {
            if let LinkOutcome::Class(c) = rec.outcome {
                if rec.nlink > rec.seen {
                    // A name outside the scan keeps the data alive.
                    linked_outside.push(c);
                    self.stats.external_hard_links += 1;
                }
                let mut owners = rec.owners.clone();
                owners.sort_unstable();
                owners.dedup();
                let set = self.ownerset(&owners);
                self.ownersets[set as usize].1 += 1;
                groups.push((c, set));
            }
        }
        for (class, set) in groups {
            push_ref(&mut self.class_refs[class as usize], set);
        }
        // Normalize: per class, one entry per owner set.
        for refs in &mut self.class_refs {
            refs.sort_unstable_by_key(|r| r.0);
            let mut out: Vec<(u32, u32)> = Vec::with_capacity(refs.len());
            for &(set, n) in refs.iter() {
                match out.last_mut() {
                    Some(last) if last.0 == set => last.1 += n,
                    _ => out.push((set, n)),
                }
            }
            *refs = out;
        }

        let classes = self.class_refs.len();
        let files: Vec<u32> = self
            .class_refs
            .iter()
            .map(|r| r.iter().map(|x| x.1).sum())
            .collect();

        // Families the kernel says have holders outside the scan.
        let mut external = vec![false; classes];
        for fam in self.families.values() {
            if fam.refcount > fam.seen {
                external[fam.class as usize] = true;
                self.stats.external_families += 1;
            }
        }

        for c in linked_outside {
            external[c as usize] = true;
        }

        // Cut the device into segments by sorting every class's range ends.
        let mut ranges: Vec<Ranges> = vec![Vec::new(); classes];
        for (r, c) in std::mem::take(&mut self.class_ix) {
            ranges[c as usize] = r.into_vec();
        }
        let mut events: Vec<(u64, u32, bool)> = Vec::new();
        for (c, rs) in ranges.iter().enumerate() {
            for &(s, e) in rs {
                events.push((s, c as u32, true));
                events.push((e, c as u32, false));
            }
        }
        events.sort_unstable_by_key(|e| e.0);
        drop(ranges);

        let mut sweep = Sweep {
            refs: &self.class_refs,
            ownersets: &self.ownersets,
            external: &external,
            files,
            sole_bytes: vec![0; classes],
            sig_ix: HashMap::new(),
            sig_bytes: Vec::new(),
            by_classes: HashMap::new(),
        };
        let mut active: BTreeSet<u32> = BTreeSet::new();
        let mut i = 0;
        while i < events.len() {
            let pos = events[i].0;
            while i < events.len() && events[i].0 == pos {
                let (_, c, start) = events[i];
                if start {
                    active.insert(c);
                } else {
                    active.remove(&c);
                }
                i += 1;
            }
            if i < events.len() && !active.is_empty() {
                let len = events[i].0 - pos;
                let sig = sweep.signature(&active);
                sweep.sig_bytes[sig] += len;
                self.stats.segments += 1;
                if active.len() == 1 {
                    let c = *active.iter().next().unwrap_or(&0) as usize;
                    if sweep.files[c] == 1 && !sweep.external[c] {
                        sweep.sole_bytes[c] += len;
                    }
                }
            }
        }
        self.stats.sweep_events = events.len() as u64;
        drop(events);

        // Compare each sole-owner file with the kernel's private size.
        let mut adjust: HashMap<u32, (u64, u64)> = HashMap::new();
        for c in 0..classes {
            if sweep.files[c] != 1 || sweep.external[c] || sweep.sole_bytes[c] == 0 {
                continue;
            }
            let ours = sweep.sole_bytes[c];
            let (ext, unc) = match self.class_kernel_private[c] {
                Some(k) if k >= ours => {
                    if k > ours {
                        self.stats.kernel_private_exceeds_inventory += 1;
                    }
                    (0, 0)
                }
                Some(k) => (ours - k, 0),
                None => (0, ours),
            };
            if ext + unc > 0 {
                let set = sweep.refs[c][0].0;
                let e = adjust.entry(set).or_default();
                e.0 += ext;
                e.1 += unc;
            }
        }
        let adjusts = adjust
            .into_iter()
            .map(|(set, (external, uncertain))| SoleAdjust {
                owners: self.ownersets[set as usize].0.clone(),
                external,
                uncertain,
            })
            .collect();

        let mut sigs: Vec<Signature> = sweep
            .sig_ix
            .into_iter()
            .map(|(key, id)| Signature {
                key,
                bytes: sweep.sig_bytes[id],
            })
            .collect();
        sigs.sort_by(|a, b| {
            a.key
                .owners
                .cmp(&b.key.owners)
                .then(a.key.files.cmp(&b.key.files))
        });

        self.stats.classes = classes as u64;
        self.stats.ownersets = self.ownersets.len() as u64;
        self.stats.signatures = sigs.len() as u64;
        self.unmeasurable
            .sort_by(|a, b| (a.owner, &a.path).cmp(&(b.owner, &b.path)));
        let (device, block_size) = (self.device.map_or(0, |d| d.0), self.block_size);
        Ok(Inventory {
            owner_ix: self
                .owner_ids
                .iter()
                .enumerate()
                .map(|(i, id)| (id.clone(), i as u32))
                .collect(),
            owner_ids: self.owner_ids,
            sigs,
            adjusts,
            ownersets: self.ownersets,
            unmeasurable: self.unmeasurable,
            stats: self.stats,
            started,
            finished: started,
            block_size,
            device,
        })
    }
}

// ------------------------------------------------------------------ queries

impl Inventory {
    /// Owner ids in scan order; `owner_reports()` is parallel to this.
    pub fn owner_ids(&self) -> &[String] {
        &self.owner_ids
    }

    pub fn stats(&self) -> &ScanStats {
        &self.stats
    }

    /// When the scan started and finished. A report is only as current as its
    /// epoch; the caller decides how old is too old.
    pub fn epoch(&self) -> (SystemTime, SystemTime) {
        (self.started, self.finished)
    }

    pub fn block_size(&self) -> u64 {
        self.block_size
    }

    /// The device number every owner lives on.
    pub fn device(&self) -> u64 {
        self.device
    }

    /// Every file left out of the totals, sorted by owner and path.
    pub fn unmeasurable(&self) -> &[Unmeasurable] {
        &self.unmeasurable
    }

    /// Numbers for the selection `selected` (owner ids). Pure; no I/O.
    pub fn report(&self, selected: &[&str]) -> Result<SelectionReport, SelectionError> {
        let mut inside = vec![false; self.owner_ids.len()];
        for id in selected {
            let ix = self
                .owner_ix
                .get(*id)
                .ok_or_else(|| SelectionError::UnknownOwner((*id).to_owned()))?;
            inside[*ix as usize] = true;
        }
        let mut rep = SelectionReport {
            selected_owners: inside.iter().filter(|x| **x).count(),
            ..SelectionReport::default()
        };
        for sig in &self.sigs {
            let key = &sig.key;
            if !key.owners.iter().any(|o| inside[*o as usize]) {
                continue;
            }
            rep.distinct_bytes += sig.bytes;
            if key.external {
                rep.external_reference_bytes += sig.bytes;
            } else if key.owners.iter().any(|o| !inside[*o as usize]) {
                rep.retained_by_other_owners_bytes += sig.bytes;
            } else if key.files == 1 {
                rep.private_bytes += sig.bytes;
            } else {
                rep.shared_within_bytes += sig.bytes;
            }
        }
        for adj in &self.adjusts {
            if adj.owners.iter().all(|o| inside[*o as usize]) {
                rep.private_bytes = rep
                    .private_bytes
                    .saturating_sub(adj.external + adj.uncertain);
                rep.external_reference_bytes += adj.external;
                rep.uncertain_bytes += adj.uncertain;
            }
        }
        for (set, files) in &self.ownersets {
            if set.iter().any(|o| inside[*o as usize]) {
                rep.measured_files += *files as usize;
            }
        }
        let mut inodes = HashSet::new();
        for u in &self.unmeasurable {
            if inside[u.owner] && inodes.insert((u.inode, u.owner_if_inodeless())) {
                rep.unmeasurable_files += 1;
                rep.unmeasurable_allocated_bytes += u.allocated_bytes;
            }
        }
        Ok(rep)
    }

    /// Numbers for each owner alone, in `owner_ids()` order, computed in one
    /// pass over the signatures. Equal to `report(&[id])` for each owner.
    pub fn owner_reports(&self) -> Vec<SelectionReport> {
        let n = self.owner_ids.len();
        let mut out = vec![
            SelectionReport {
                selected_owners: 1,
                ..SelectionReport::default()
            };
            n
        ];
        for sig in &self.sigs {
            let key = &sig.key;
            for &o in key.owners.iter() {
                let r = &mut out[o as usize];
                r.distinct_bytes += sig.bytes;
                if key.external {
                    r.external_reference_bytes += sig.bytes;
                } else if key.owners.len() > 1 {
                    r.retained_by_other_owners_bytes += sig.bytes;
                } else if key.files == 1 {
                    r.private_bytes += sig.bytes;
                } else {
                    r.shared_within_bytes += sig.bytes;
                }
            }
        }
        for adj in &self.adjusts {
            if let [o] = *adj.owners {
                let r = &mut out[o as usize];
                r.private_bytes = r.private_bytes.saturating_sub(adj.external + adj.uncertain);
                r.external_reference_bytes += adj.external;
                r.uncertain_bytes += adj.uncertain;
            }
        }
        for (set, files) in &self.ownersets {
            for &o in set.iter() {
                out[o as usize].measured_files += *files as usize;
            }
        }
        for u in &self.unmeasurable {
            let r = &mut out[u.owner];
            r.unmeasurable_files += 1;
            r.unmeasurable_allocated_bytes += u.allocated_bytes;
        }
        out
    }
}

impl Unmeasurable {
    /// Dedup key part: unmeasurable entries with no inode (open failures)
    /// are distinct per path, so key them by owner too.
    fn owner_if_inodeless(&self) -> (usize, &Path) {
        if self.inode == 0 {
            (self.owner, self.path.as_path())
        } else {
            (usize::MAX, Path::new(""))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use treepool_conformance::fixtures::ScratchDir;
    use treepool_conformance::physical::{
        cohort, physical_extents, volume_block_size, IsolatedVolume, REQUIRE_VOLUME_ENV,
    };

    // ---- helpers ----

    /// Deterministic incompressible-looking bytes (xorshift); no real data.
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

    fn write_synced(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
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

    fn clone_path(src: &Path, dst: &Path) {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let s = CString::new(src.as_os_str().as_bytes()).unwrap();
        let d = CString::new(dst.as_os_str().as_bytes()).unwrap();
        // SAFETY: both are valid NUL-terminated paths.
        let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0) };
        assert_eq!(rc, 0, "clonefile: {}", std::io::Error::last_os_error());
    }

    fn block() -> u64 {
        volume_block_size(&std::env::temp_dir()).unwrap()
    }

    /// Relative path and size in blocks (plus extra bytes) of the base tree.
    const BASE_FILES: &[(&str, u64, u64)] = &[
        ("a.bin", 8, 0),
        ("sub/b.bin", 3, 17),
        ("sub/deep/c.bin", 0, 1),
        ("d.bin", 20, 0),
        ("e.bin", 5, 0),
        ("f.bin", 4, 0),
        ("g.bin", 6, 0),
        ("h.bin", 2, 0),
    ];

    struct World {
        _scratch: ScratchDir,
        root: PathBuf,
        ids: Vec<String>,
    }

    impl World {
        fn path(&self, id: &str) -> PathBuf {
            self.root.join(id)
        }

        fn specs(&self) -> Vec<OwnerSpec> {
            self.ids
                .iter()
                .map(|id| OwnerSpec::tree(id.clone(), self.path(id)))
                .collect()
        }

        fn scan(&self) -> Inventory {
            Inventory::scan(&self.specs(), &ScanOptions::default()).unwrap()
        }
    }

    /// `base` plus four views made the ways Treepool makes them, then
    /// diverged: partial CoW edit, delete plus unique file, rename, and hard
    /// links within and across owners. Also a zero-length file everywhere.
    fn build_world() -> World {
        let scratch = ScratchDir::new("e24").unwrap();
        let root = scratch.path().to_path_buf();
        let bs = block();
        let base = root.join("base");
        for (i, (rel, blocks, extra)) in BASE_FILES.iter().enumerate() {
            write_synced(
                &base.join(rel),
                &noise((blocks * bs + extra) as usize, 100 + i as u64),
            );
        }
        write_synced(&base.join("empty"), b"");
        clone_path(&base, &root.join("v1"));
        for (rel, _, _) in BASE_FILES {
            clone_path(&base.join(rel), &root.join("v2").join(rel));
        }
        write_synced(&root.join("v2/empty"), b"");
        clone_path(&base, &root.join("v3"));
        for (rel, _, _) in BASE_FILES {
            clone_path(&base.join(rel), &root.join("v4").join(rel));
        }
        write_synced(&root.join("v4/empty"), b"");

        // Divergence.
        overwrite_at(&root.join("v2/a.bin"), bs, &noise(bs as usize, 900));
        fs::remove_file(root.join("v3/d.bin")).unwrap();
        write_synced(&root.join("v3/u3.bin"), &noise(5 * bs as usize, 901));
        fs::rename(root.join("v4/e.bin"), root.join("v4/sub/renamed.bin")).unwrap();
        fs::hard_link(root.join("v1/a.bin"), root.join("v1/a-link")).unwrap();
        fs::hard_link(root.join("v1/f.bin"), root.join("v2/f-linked.bin")).unwrap();

        World {
            _scratch: scratch,
            root,
            ids: ["base", "v1", "v2", "v3", "v4"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
        }
    }

    /// Independent per-block brute force: no sweep, no interning.
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Brute {
        distinct: u64,
        private: u64,
        shared_within: u64,
        retained_other: u64,
    }

    fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut kids: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        kids.sort();
        for p in kids {
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                all_files(&p, out);
            } else if m.is_file() {
                out.push(p);
            }
        }
    }

    fn brute(world: &World, selected: &[&str]) -> Brute {
        let bs = block();
        // inode -> (owner ids, extents)
        type Inodes = HashMap<(u64, u64), (BTreeSet<String>, Vec<std::ops::Range<u64>>)>;
        let mut inodes: Inodes = HashMap::new();
        for id in &world.ids {
            let mut files = Vec::new();
            all_files(&world.path(id), &mut files);
            for f in files {
                let Ok(set) = physical_extents(&f) else {
                    continue;
                };
                let m = fs::metadata(&f).unwrap();
                let e = inodes
                    .entry((m.dev(), m.ino()))
                    .or_insert_with(|| (BTreeSet::new(), set.ranges().to_vec()));
                e.0.insert(id.clone());
            }
        }
        let mut per_block: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
        for (key, (_, ranges)) in &inodes {
            for r in ranges {
                for b in r.start / bs..r.end / bs {
                    per_block.entry(b).or_default().push(*key);
                }
            }
        }
        let mut out = Brute::default();
        for refs in per_block.values() {
            let mut owners: BTreeSet<&String> = BTreeSet::new();
            for k in refs {
                owners.extend(inodes[k].0.iter());
            }
            if !owners.iter().any(|o| selected.contains(&o.as_str())) {
                continue;
            }
            out.distinct += bs;
            if owners.iter().any(|o| !selected.contains(&o.as_str())) {
                out.retained_other += bs;
            } else if refs.len() == 1 {
                out.private += bs;
            } else {
                out.shared_within += bs;
            }
        }
        out
    }

    fn subsets(ids: &[String]) -> Vec<Vec<&str>> {
        (1u32..(1 << ids.len()))
            .map(|m| {
                ids.iter()
                    .enumerate()
                    .filter(|(i, _)| m & (1 << i) != 0)
                    .map(|(_, s)| s.as_str())
                    .collect()
            })
            .collect()
    }

    fn roots<'a>(world: &World, ids: impl IntoIterator<Item = &'a str>) -> Vec<PathBuf> {
        ids.into_iter().map(|i| world.path(i)).collect()
    }

    // ---- agreement with the independent oracle ----

    #[test]
    fn every_selection_agrees_with_the_oracle_and_the_brute_force() {
        let world = build_world();
        let inv = world.scan();
        let all: Vec<&str> = world.ids.iter().map(String::as_str).collect();
        let all_distinct = cohort(&roots(&world, all.iter().copied()))
            .unwrap()
            .distinct_bytes;
        for sel in subsets(&world.ids) {
            let rep = inv.report(&sel).unwrap();
            let oracle = cohort(&roots(&world, sel.iter().copied())).unwrap();
            assert_eq!(
                rep.distinct_bytes, oracle.distinct_bytes,
                "distinct {sel:?}"
            );
            assert_eq!(rep.measured_files, oracle.measured_files, "files {sel:?}");
            assert_eq!(
                rep.unmeasurable_files,
                oracle.unmeasurable.len(),
                "unmeasurable {sel:?}"
            );
            let rest: Vec<&str> = all.iter().copied().filter(|i| !sel.contains(i)).collect();
            let rest_distinct = cohort(&roots(&world, rest.iter().copied()))
                .unwrap()
                .distinct_bytes;
            assert_eq!(
                rep.reclaim_bytes(),
                all_distinct - rest_distinct,
                "reclaim {sel:?} vs oracle distinct(all) - distinct(rest)"
            );
            let b = brute(&world, &sel);
            assert_eq!(
                (
                    rep.distinct_bytes,
                    rep.private_bytes,
                    rep.shared_within_bytes,
                    rep.retained_by_other_owners_bytes
                ),
                (b.distinct, b.private, b.shared_within, b.retained_other),
                "buckets {sel:?}"
            );
            assert_eq!(rep.external_reference_bytes, 0, "{sel:?}");
            assert_eq!(rep.uncertain_bytes, 0, "{sel:?}");
        }
    }

    #[test]
    fn fixture_really_has_cow_partial_sharing_and_unique_data() {
        // Guards the fixture: the agreement test is only meaningful if the
        // buckets it compares are not all empty.
        let world = build_world();
        let inv = world.scan();
        let v2 = inv.report(&["v2"]).unwrap();
        let v3 = inv.report(&["v3"]).unwrap();
        assert!(v2.private_bytes > 0, "{v2:?}");
        assert!(v2.retained_by_other_owners_bytes > 0, "{v2:?}");
        assert!(v3.private_bytes >= 5 * block(), "{v3:?}");
        let all: Vec<&str> = world.ids.iter().map(String::as_str).collect();
        let whole = inv.report(&all).unwrap();
        assert!(whole.shared_within_bytes > 0, "{whole:?}");
        assert_eq!(whole.retained_by_other_owners_bytes, 0);
    }

    #[test]
    fn owner_reports_equal_one_owner_selections() {
        let world = build_world();
        let inv = world.scan();
        let each = inv.owner_reports();
        assert_eq!(each.len(), world.ids.len());
        for (id, rep) in world.ids.iter().zip(&each) {
            assert_eq!(rep, &inv.report(&[id.as_str()]).unwrap(), "{id}");
        }
    }

    #[test]
    fn empty_selection_is_zero_and_unknown_owner_is_an_error() {
        let world = build_world();
        let inv = world.scan();
        assert_eq!(inv.report(&[]).unwrap(), SelectionReport::default());
        assert_eq!(
            inv.report(&["nope"]),
            Err(SelectionError::UnknownOwner("nope".into()))
        );
        // A repeated id is one owner.
        assert_eq!(
            inv.report(&["v1", "v1"]).unwrap(),
            inv.report(&["v1"]).unwrap()
        );
    }

    // ---- paths do not matter ----

    #[test]
    fn a_renamed_clone_still_counts_as_shared() {
        // The old accounting compared the same relative path in each sibling,
        // so a renamed clone looked private. An extent inventory keys on
        // physical ranges, so a rename changes nothing.
        let world = build_world();
        let before = world.scan().report(&["v2"]).unwrap();
        fs::rename(world.path("v2/g.bin"), world.path("v2/renamed-g.bin")).unwrap();
        fs::create_dir_all(world.path("v2/moved/deeper")).unwrap();
        fs::rename(
            world.path("v2/h.bin"),
            world.path("v2/moved/deeper/other-name"),
        )
        .unwrap();
        let after = world.scan().report(&["v2"]).unwrap();
        assert_eq!(before, after);
        assert!(after.retained_by_other_owners_bytes > 0);
    }

    // ---- unmeasurable files ----

    #[test]
    fn unmeasurable_files_are_listed_and_never_counted_as_zero_or_private() {
        let scratch = ScratchDir::new("e24-unmeasurable").unwrap();
        let root = scratch.path().join("only");
        let bs = block();
        write_synced(&root.join("ok.bin"), &noise(3 * bs as usize, 1));
        write_synced(&root.join("empty"), b"");
        let plain = scratch.path().join("plain");
        write_synced(&plain, &vec![b'a'; 256 * 1024]);
        let ok = std::process::Command::new("ditto")
            .arg("--hfsCompression")
            .arg(&plain)
            .arg(root.join("packed"))
            .status()
            .unwrap()
            .success();
        assert!(ok, "ditto --hfsCompression failed");
        let size = 256 * 1024 * 1024;
        let f = File::create(root.join("sparse")).unwrap();
        f.set_len(size).unwrap();
        let mut f = OpenOptions::new()
            .write(true)
            .open(root.join("sparse"))
            .unwrap();
        f.seek(SeekFrom::Start(size / 2)).unwrap();
        f.write_all(&noise(bs as usize, 2)).unwrap();
        f.sync_all().unwrap();

        let inv =
            Inventory::scan(&[OwnerSpec::tree("only", &root)], &ScanOptions::default()).unwrap();
        let rep = inv.report(&["only"]).unwrap();
        assert_eq!(rep.private_bytes, 3 * bs, "{rep:?}");
        assert_eq!(rep.distinct_bytes, 3 * bs);
        assert_eq!(rep.measured_files, 1);
        assert_eq!(rep.unmeasurable_files, 3);
        let reasons: BTreeSet<String> = inv
            .unmeasurable()
            .iter()
            .map(|u| format!("{}:{:?}", u.path.display(), u.reason))
            .collect();
        assert_eq!(
            reasons,
            BTreeSet::from([
                "empty:ZeroLength".to_owned(),
                "packed:Compressed".to_owned(),
                "sparse:SparseHoles".to_owned(),
            ])
        );
        assert!(
            rep.unmeasurable_allocated_bytes > 0,
            "an upper bound on the unknown must be reported: {rep:?}"
        );
        // The oracle agrees on what is unmeasurable.
        let oracle = cohort(&[&root]).unwrap();
        assert_eq!(oracle.unmeasurable.len(), 3);
        assert_eq!(oracle.distinct_bytes, rep.distinct_bytes);
    }

    // ---- external references ----

    /// `base` plus two clones; returns the world and the out-of-scope dir.
    fn external_world() -> (World, PathBuf) {
        let scratch = ScratchDir::new("e24-external").unwrap();
        let root = scratch.path().to_path_buf();
        let bs = block();
        for i in 0..4u64 {
            write_synced(
                &root.join("base").join(format!("f{i}.bin")),
                &noise((6 * bs) as usize, 40 + i),
            );
        }
        clone_path(&root.join("base"), &root.join("v1"));
        clone_path(&root.join("base"), &root.join("v2"));
        // A file only v1 has: private unless something outside shares it.
        write_synced(&root.join("v1/unique.bin"), &noise((8 * bs) as usize, 77));
        fs::create_dir_all(root.join("outside")).unwrap();
        let world = World {
            _scratch: scratch,
            root: root.clone(),
            ids: ["base", "v1", "v2"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
        };
        (world, root.join("outside"))
    }

    fn file_bytes(path: &Path) -> u64 {
        physical_extents(path).unwrap().bytes()
    }

    #[test]
    fn a_clone_moved_outside_the_scanned_set_is_reported_external_not_reclaimed() {
        let (world, outside) = external_world();
        // The "renamed clone outside the cohort": a clone of a shared file
        // placed where no owner scans it.
        clone_path(&world.path("v1/f0.bin"), &outside.join("renamed-copy"));
        let inv = world.scan();
        let all: Vec<&str> = world.ids.iter().map(String::as_str).collect();
        let rep = inv.report(&all).unwrap();
        let f0 = file_bytes(&world.path("base/f0.bin"));
        assert_eq!(rep.external_reference_bytes, f0, "{rep:?}");
        // The naive oracle total would call f0 reclaimable; the inventory must not.
        let naive = cohort(&roots(&world, all.iter().copied()))
            .unwrap()
            .distinct_bytes;
        assert_eq!(rep.reclaim_bytes() + f0, naive);
        assert!(rep
            .caveats()
            .contains(&Caveat::ExternalReferenceDetected { bytes: f0 }));
        assert!(inv.stats().external_families >= 1);
        // Selecting one view reports the same external bytes as retained.
        let v2 = inv.report(&["v2"]).unwrap();
        assert_eq!(v2.external_reference_bytes, f0);
    }

    #[test]
    fn a_hard_link_whose_other_name_is_outside_the_scan_is_external_not_reclaimed() {
        // Neither kernel signal sees this: a hard link changes neither the
        // clone refcount nor the private size. Only st_nlink exceeding the
        // names the scan met gives it away.
        let (world, outside) = external_world();
        fs::hard_link(world.path("v1/unique.bin"), outside.join("store-link")).unwrap();
        fs::hard_link(world.path("v1/f1.bin"), outside.join("store-link-shared")).unwrap();
        let inv = world.scan();
        let rep = inv.report(&["v1"]).unwrap();
        let unique = file_bytes(&world.path("v1/unique.bin"));
        let f1 = file_bytes(&world.path("v1/f1.bin"));
        assert_eq!(rep.external_reference_bytes, unique + f1, "{rep:?}");
        assert_eq!(rep.private_bytes, 0, "{rep:?}");
        assert_eq!(rep.reclaim_bytes(), 0, "{rep:?}");
        assert!(inv.stats().external_hard_links >= 2);
        // All names inside the scan is not external (no false positive).
        let (world, _) = external_world();
        fs::hard_link(world.path("v1/unique.bin"), world.path("v1/second-name")).unwrap();
        let rep = world.scan().report(&["v1"]).unwrap();
        assert_eq!(rep.external_reference_bytes, 0, "{rep:?}");
        assert!(rep.private_bytes > 0);
    }

    #[test]
    fn a_moved_clone_with_partial_edits_is_still_detected_as_external() {
        let (world, outside) = external_world();
        let bs = block();
        // v1's unique file is cloned outside, then edited there: the copy no
        // longer looks like a whole-file clone, but still shares most blocks.
        let copy = outside.join("copy-of-unique");
        clone_path(&world.path("v1/unique.bin"), &copy);
        overwrite_at(&copy, 0, &noise(bs as usize, 5));
        let shared_with_copy = shared_bytes_between(&world.path("v1/unique.bin"), &copy);
        // The edit copies one allocation unit (16 KiB here), not the file.
        let whole = file_bytes(&world.path("v1/unique.bin"));
        assert!(
            shared_with_copy > 0 && shared_with_copy < whole,
            "fixture: copy shares {shared_with_copy} of {whole}"
        );
        let inv = world.scan();
        let rep = inv.report(&["v1"]).unwrap();
        assert_eq!(rep.external_reference_bytes, shared_with_copy, "{rep:?}");
        let own_private = file_bytes(&world.path("v1/unique.bin")) - shared_with_copy;
        assert_eq!(rep.private_bytes, own_private, "{rep:?}");
    }

    fn shared_bytes_between(a: &Path, b: &Path) -> u64 {
        let bs = block();
        let blocks = |p: &Path| -> BTreeSet<u64> {
            physical_extents(p)
                .unwrap()
                .ranges()
                .iter()
                .flat_map(|r| r.start / bs..r.end / bs)
                .collect()
        };
        blocks(a).intersection(&blocks(b)).count() as u64 * bs
    }

    #[test]
    fn without_kernel_signals_unverifiable_private_bytes_are_uncertain_not_reclaimed() {
        let (world, outside) = external_world();
        clone_path(&world.path("v1/unique.bin"), &outside.join("hidden-copy"));
        let inv = Inventory::scan(
            &world.specs(),
            &ScanOptions {
                kernel_clone_signals: false,
                ..ScanOptions::default()
            },
        )
        .unwrap();
        let rep = inv.report(&["v1"]).unwrap();
        let unique = file_bytes(&world.path("v1/unique.bin"));
        assert_eq!(rep.uncertain_bytes, unique, "{rep:?}");
        assert_eq!(rep.private_bytes, 0, "{rep:?}");
        assert_eq!(
            rep.reclaim_upper_bound_bytes(),
            unique + rep.shared_within_bytes
        );
        assert!(rep
            .caveats()
            .contains(&Caveat::ExternalCheckUnavailable { bytes: unique }));
    }

    // ---- structure ----

    #[test]
    fn hard_links_count_once_across_owners() {
        let world = build_world();
        let inv = world.scan();
        let v1 = inv.report(&["v1"]).unwrap();
        let oracle = cohort(&[world.path("v1")]).unwrap();
        assert_eq!(v1.measured_files, oracle.measured_files);
        // v1/f.bin is also linked into v2: the two owners share one inode,
        // so selecting v1 alone cannot reclaim those bytes.
        assert!(v1.retained_by_other_owners_bytes > 0);
        let both = inv.report(&["v1", "v2"]).unwrap();
        assert!(both.reclaim_bytes() > v1.reclaim_bytes());
    }

    #[test]
    fn dot_git_is_skipped_by_default_and_counted_on_request() {
        let scratch = ScratchDir::new("e24-dotgit").unwrap();
        let root = scratch.path().join("wt");
        write_synced(&root.join("a.bin"), &noise(block() as usize, 3));
        write_synced(&root.join(".git"), b"gitdir: /elsewhere\n");
        let spec = [OwnerSpec::tree("wt", &root)];
        let skip = Inventory::scan(&spec, &ScanOptions::default()).unwrap();
        assert_eq!(skip.report(&["wt"]).unwrap().measured_files, 1);
        let keep = Inventory::scan(
            &spec,
            &ScanOptions {
                skip_dot_git: false,
                ..ScanOptions::default()
            },
        )
        .unwrap();
        assert_eq!(keep.report(&["wt"]).unwrap().measured_files, 2);
    }

    #[test]
    fn explicit_file_lists_scan_only_those_files() {
        let world = build_world();
        let spec = OwnerSpec::files(
            "v1",
            world.path("v1"),
            vec![PathBuf::from("a.bin"), PathBuf::from("nope.bin")],
        );
        let inv = Inventory::scan(&[spec], &ScanOptions::default()).unwrap();
        let rep = inv.report(&["v1"]).unwrap();
        assert_eq!(rep.measured_files, 1);
        assert_eq!(
            rep.unmeasurable_files, 1,
            "a missing listed file is Unmeasurable"
        );
        assert!(matches!(
            inv.unmeasurable()[0].reason,
            UnmeasurableReason::OpenFailed(_)
        ));
    }

    #[test]
    fn duplicate_owner_ids_and_mixed_volumes_are_errors() {
        let world = build_world();
        let dup = [
            OwnerSpec::tree("x", world.path("v1")),
            OwnerSpec::tree("x", world.path("v2")),
        ];
        assert!(matches!(
            Inventory::scan(&dup, &ScanOptions::default()),
            Err(InventoryError::DuplicateOwner(_))
        ));
        // A second device: an isolated image (skipped loudly without hdiutil).
        let Some(other) = volume_or_skip("duplicate_owner_ids_and_mixed_volumes_are_errors", 64)
        else {
            return;
        };
        write_synced(&other.mount_path().join("x/f.bin"), &noise(8192, 4));
        let a = OwnerSpec::tree("data", world.path("v1"));
        let b = OwnerSpec::tree("image", other.mount_path().join("x"));
        match Inventory::scan(&[a, b], &ScanOptions::default()) {
            Err(InventoryError::MixedVolumes { .. }) => {}
            other => panic!("expected MixedVolumes, got {other:?}"),
        }
    }

    // ---- scaling: the point of E24 ----

    /// `files` base files and `views` per-file clones, nothing else.
    fn clone_farm(views: usize, files: usize) -> (ScratchDir, Vec<OwnerSpec>) {
        let scratch = ScratchDir::new("e24-farm").unwrap();
        let bs = block() as usize;
        for i in 0..files {
            write_synced(
                &scratch.path().join(format!("base/d{}/f{i}.bin", i % 5)),
                &noise(bs * (1 + i % 3), 500 + i as u64),
            );
        }
        for v in 0..views {
            for i in 0..files {
                clone_path(
                    &scratch.path().join(format!("base/d{}/f{i}.bin", i % 5)),
                    &scratch.path().join(format!("v{v}/d{}/f{i}.bin", i % 5)),
                );
            }
        }
        let mut specs = vec![OwnerSpec::tree("base", scratch.path().join("base"))];
        specs.extend(
            (0..views)
                .map(|v| OwnerSpec::tree(format!("v{v}"), scratch.path().join(format!("v{v}")))),
        );
        (scratch, specs)
    }

    #[test]
    fn work_is_linear_in_views_not_quadratic() {
        // Counters, not clocks, so the assertion cannot flake on a busy host.
        // The old per-view comparison probed every sibling's copy of every
        // path: views x (views - 1) x files opens. One inventory opens each
        // file once, and its sweep depends on distinct extent sets (files),
        // not on views.
        let files = 24;
        let mut seen = Vec::new();
        for views in [2usize, 4, 8, 16] {
            let (_s, specs) = clone_farm(views, files);
            let inv = Inventory::scan(&specs, &ScanOptions::default()).unwrap();
            let st = inv.stats().clone();
            let owners = (views + 1) as u64;
            assert_eq!(
                st.opens,
                owners * files as u64,
                "one open per file, {views} views"
            );
            assert_eq!(st.inodes_probed, st.opens);
            assert_eq!(st.kernel_attr_calls, st.inodes_probed);
            assert!(
                st.opens < (views as u64) * (views as u64) * files as u64 || views <= 2,
                "{views} views: {} opens is not below views^2 x files",
                st.opens
            );
            assert_eq!(
                st.classes, files as u64,
                "clones of one file are one extent set"
            );
            seen.push((views, st));
        }
        // Everything the sweep does is independent of the number of views.
        let first = &seen[0].1;
        for (views, st) in &seen[1..] {
            assert_eq!(st.sweep_events, first.sweep_events, "{views} views");
            assert_eq!(st.segments, first.segments, "{views} views");
            assert_eq!(st.signatures, first.signatures, "{views} views");
        }
        // Reports for every view stay cheap and correct at the top size.
        let (_s, specs) = clone_farm(16, files);
        let inv = Inventory::scan(&specs, &ScanOptions::default()).unwrap();
        let each = inv.owner_reports();
        assert!(each
            .iter()
            .all(|r| r.private_bytes == 0 && r.unmeasurable_files == 0));
    }

    // ---- ground truth: free space on an isolated image ----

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

    #[test]
    fn selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image() {
        let Some(vol) = volume_or_skip(
            "selected_set_reclaim_matches_the_free_space_delta_on_an_isolated_image",
            256,
        ) else {
            return;
        };
        let root = vol.mount_path().join("t");
        let mib = 1024 * 1024usize;
        for i in 0..6u64 {
            write_synced(&root.join(format!("base/f{i}.bin")), &noise(mib, 60 + i));
        }
        for v in ["v1", "v2", "v3"] {
            for i in 0..6 {
                clone_path(
                    &root.join(format!("base/f{i}.bin")),
                    &root.join(format!("{v}/f{i}.bin")),
                );
            }
        }
        overwrite_at(&root.join("v2/f0.bin"), 0, &noise(256 * 1024, 8));
        write_synced(&root.join("v3/own.bin"), &noise(2 * mib, 9));
        // One file of v1 is also held outside the scanned set.
        clone_path(&root.join("v1/f5.bin"), &root.join("outside/held.bin"));

        let specs: Vec<OwnerSpec> = ["base", "v1", "v2", "v3"]
            .iter()
            .map(|i| OwnerSpec::tree(*i, root.join(i)))
            .collect();
        let inv = Inventory::scan(&specs, &ScanOptions::default()).unwrap();
        let rep = inv.report(&["v1", "v2", "v3"]).unwrap();
        assert!(rep.external_reference_bytes >= mib as u64, "{rep:?}");

        let before = vol.free_bytes().unwrap();
        for v in ["v1", "v2", "v3"] {
            fs::remove_dir_all(root.join(v)).unwrap();
        }
        let freed = vol.free_bytes().unwrap().saturating_sub(before);
        let predicted = rep.reclaim_bytes();
        let slack = 64 * 1024 + 512 * 40;
        eprintln!("freed {freed}, predicted {predicted}, report {rep:?}");
        assert!(
            freed.abs_diff(predicted) <= slack,
            "freed {freed} vs predicted reclaim {predicted} (slack {slack})"
        );
    }

    // ---- benchmark (ignored): scan time, memory and foreground slowdown ----
    //
    // Run in release, one process per configuration:
    //   TREEPOOL_E24_VIEWS=10 TREEPOOL_E24_OUT=<jsonl> cargo test --release \
    //     -p treepool-core space::inventory::tests::bench_e24 -- --ignored --nocapture
    // Raw lines go to the file named by TREEPOOL_E24_OUT; docs/gates/evidence/e24.md
    // explains them. Not part of `cargo test` because it needs minutes, an
    // isolated image and a quiet host.

    fn env_num(name: &str, default: u64) -> u64 {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    fn load1() -> f64 {
        let mut l = [0f64; 3];
        // SAFETY: writes at most 3 doubles into `l`.
        let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
        if n >= 1 {
            l[0]
        } else {
            f64::NAN
        }
    }

    /// Wait up to `max` for the 1-minute load average to fall below 4.
    /// Returns (load at the end, settled, seconds waited).
    fn settle_load(max: Duration) -> (f64, bool, f64) {
        let t = std::time::Instant::now();
        loop {
            let l = load1();
            if l < 4.0 {
                return (l, true, t.elapsed().as_secs_f64());
            }
            if t.elapsed() >= max {
                return (l, false, t.elapsed().as_secs_f64());
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    fn rss_now() -> u64 {
        let mut info = std::mem::MaybeUninit::<libc::mach_task_basic_info>::zeroed();
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        // SAFETY: `info` is writable and `count` is its size in 32-bit words.
        // libc marks `mach_task_self` deprecated in favour of a crate this
        // workspace does not use; the call is the documented one.
        #[allow(deprecated)]
        let rc = unsafe {
            libc::task_info(
                libc::mach_task_self(),
                libc::MACH_TASK_BASIC_INFO,
                info.as_mut_ptr().cast(),
                &mut count,
            )
        };
        if rc != 0 {
            return 0;
        }
        // SAFETY: task_info succeeded (and the struct was zeroed first).
        unsafe { info.assume_init() }.resident_size
    }

    fn median_ms(v: &[f64]) -> f64 {
        if v.is_empty() {
            return f64::NAN;
        }
        let mut s = v.to_vec();
        s.sort_by(f64::total_cmp);
        s[s.len() / 2]
    }

    fn json_list(v: &[f64]) -> String {
        let items: Vec<String> = v.iter().map(|x| format!("{x:.3}")).collect();
        format!("[{}]", items.join(","))
    }

    /// Synthetic tree: `files` files in directories of 100, 1 to 5 blocks each
    /// (every 50th 64 KiB). `views` per-file clones (how creation works), then
    /// each view edits about 1% of its files and adds 20 files of its own.
    fn bench_fixture(root: &Path, views: usize, files: usize) -> (Vec<OwnerSpec>, Vec<PathBuf>) {
        let bs = block() as usize;
        let rels: Vec<PathBuf> = (0..files)
            .map(|i| PathBuf::from(format!("d{:03}/f{i:05}.bin", i / 100)))
            .collect();
        for (i, rel) in rels.iter().enumerate() {
            let len = if i % 50 == 0 {
                64 * 1024
            } else {
                bs * (1 + (i * 7) % 5)
            };
            let p = root.join("base").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, noise(len, 1000 + i as u64)).unwrap();
        }
        // SAFETY: sync takes no arguments. Settles delayed allocation so the
        // clones and the extent maps see real blocks.
        unsafe { libc::sync() };
        for v in 0..views {
            for rel in &rels {
                clone_path(
                    &root.join("base").join(rel),
                    &root.join(format!("v{v}")).join(rel),
                );
            }
            for (i, rel) in rels.iter().enumerate() {
                if i % 97 == v % 97 {
                    let p = root.join(format!("v{v}")).join(rel);
                    let mut f = OpenOptions::new().write(true).open(p).unwrap();
                    f.write_all(&noise(bs, 7000 + v as u64)).unwrap();
                }
            }
            for u in 0..20 {
                let p = root.join(format!("v{v}/own/u{u}.bin"));
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, noise(bs * (1 + u % 3), 9000 + (v * 20 + u) as u64)).unwrap();
            }
        }
        // SAFETY: as above.
        unsafe { libc::sync() };
        let mut specs = vec![OwnerSpec::tree("base", root.join("base"))];
        specs.extend(
            (0..views).map(|v| OwnerSpec::tree(format!("v{v}"), root.join(format!("v{v}")))),
        );
        (specs, rels)
    }

    /// The foreground workload: stat, open and read the first 4 KiB of each file.
    fn foreground_pass(paths: &[PathBuf]) -> f64 {
        let t = std::time::Instant::now();
        let mut buf = [0u8; 4096];
        for p in paths {
            if fs::symlink_metadata(p).is_ok() {
                if let Ok(mut f) = File::open(p) {
                    use std::io::Read;
                    let _ = f.read(&mut buf);
                }
            }
        }
        t.elapsed().as_secs_f64() * 1000.0
    }

    /// The old accounting's probe pattern: every owner's file against the same
    /// path in every owner. (Not the production `inspect`: no Git, same
    /// per-probe cost as the scan's own mapping.) Returns (probes, ms).
    fn pairwise_probe(owners: &[PathBuf], rels: &[PathBuf], bs: u64) -> (u64, f64) {
        use std::os::unix::fs::OpenOptionsExt;
        let t = std::time::Instant::now();
        let mut probes = 0u64;
        let mut calls = 0u64;
        for _mine in owners {
            for rel in rels {
                for sib in owners {
                    probes += 1;
                    let p = sib.join(rel);
                    if let Ok(f) = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(&p)
                    {
                        if let Ok(m) = f.metadata() {
                            let _ = map_extents(&f, m.len(), bs, &mut calls);
                        }
                    }
                }
            }
        }
        (probes, t.elapsed().as_secs_f64() * 1000.0)
    }

    #[test]
    #[ignore = "benchmark: minutes, needs hdiutil and a quiet host; see the comment above"]
    fn bench_e24() {
        use std::io::Write as _;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::Arc;

        let views = env_num("TREEPOOL_E24_VIEWS", 10) as usize;
        let files = env_num("TREEPOOL_E24_FILES", 10_000) as usize;
        let reps = env_num("TREEPOOL_E24_REPS", 5);
        let wait = Duration::from_secs(env_num("TREEPOOL_E24_WAIT_S", 300));
        let out_path = std::env::var("TREEPOOL_E24_OUT").expect("set TREEPOOL_E24_OUT");
        let mut out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&out_path)
            .unwrap();
        let mut emit = |line: String| {
            eprintln!("{line}");
            writeln!(out, "{line}").unwrap();
        };

        let vol = IsolatedVolume::create(4096).expect("isolated image");
        let root = vol.mount_path().join("bench");
        let t = std::time::Instant::now();
        let (specs, rels) = bench_fixture(&root, views, files);
        let owners: Vec<PathBuf> = specs.iter().map(|s| s.root.clone()).collect();
        let fg_paths: Vec<PathBuf> = rels
            .iter()
            .take(3000)
            .map(|r| owners[owners.len() - 1].join(r))
            .collect();
        let build_s = t.elapsed().as_secs_f64();
        emit(format!(
            "{{\"kind\":\"setup\",\"views\":{views},\"files_per_tree\":{files},\"owners\":{},\"fixture_build_s\":{build_s:.1},\"profile\":\"{}\",\"fg_files\":{},\"block_size\":{},\"load1_at_setup\":{:.2}}}",
            specs.len(),
            if cfg!(debug_assertions) { "debug" } else { "release" },
            fg_paths.len(),
            block(),
            load1(),
        ));

        let arms = ["alone", "scan_normal", "scan_background"];
        for rep in 0..reps {
            let (load, settled, waited) = settle_load(wait);
            let mut order: Vec<&str> = arms.to_vec();
            if rep % 2 == 1 {
                order.reverse();
            }
            for arm in order {
                foreground_pass(&fg_paths); // warm the cache
                let before_load = load1();
                let rss_before = rss_now();
                let mut fg: Vec<f64> = Vec::new();
                let mut scan_json = String::new();
                if arm == "alone" {
                    for _ in 0..10 {
                        fg.push(foreground_pass(&fg_paths));
                    }
                } else {
                    let done = Arc::new(AtomicBool::new(false));
                    let peak = Arc::new(AtomicU64::new(rss_before));
                    let sampler = {
                        let (done, peak) = (done.clone(), peak.clone());
                        std::thread::spawn(move || {
                            while !done.load(Ordering::Relaxed) {
                                peak.fetch_max(rss_now(), Ordering::Relaxed);
                                std::thread::sleep(Duration::from_millis(1));
                            }
                        })
                    };
                    let scanner = {
                        let specs = specs.clone();
                        let done = done.clone();
                        let background = arm == "scan_background";
                        std::thread::spawn(move || {
                            let inv = Inventory::scan(
                                &specs,
                                &ScanOptions {
                                    background_io: background,
                                    ..ScanOptions::default()
                                },
                            )
                            .unwrap();
                            done.store(true, Ordering::Relaxed);
                            inv
                        })
                    };
                    while !done.load(Ordering::Relaxed) {
                        let ms = foreground_pass(&fg_paths);
                        if !done.load(Ordering::Relaxed) {
                            fg.push(ms);
                        }
                    }
                    let inv = scanner.join().unwrap();
                    sampler.join().unwrap();
                    let q = std::time::Instant::now();
                    let each = inv.owner_reports();
                    let owner_reports_us = q.elapsed().as_secs_f64() * 1e6;
                    let sel: Vec<&str> =
                        inv.owner_ids().iter().take(3).map(String::as_str).collect();
                    let q = std::time::Instant::now();
                    let rep3 = inv.report(&sel).unwrap();
                    let report_us = q.elapsed().as_secs_f64() * 1e6;
                    let st = inv.stats();
                    let peak = peak.load(Ordering::Relaxed);
                    scan_json = format!(
                        ",\"scan_wall_ms\":{:.1},\"sweep_wall_ms\":{:.1},\"opens\":{},\"extent_calls\":{},\"classes\":{},\"signatures\":{},\"segments\":{},\"ownersets\":{},\"external_families\":{},\"kernel_private_exceeds_inventory\":{},\"unmeasurable\":{},\"peak_rss_bytes\":{peak},\"rss_growth_bytes\":{},\"owner_reports_us\":{owner_reports_us:.0},\"report3_us\":{report_us:.0},\"report3_reclaim_bytes\":{},\"owners_with_private\":{}",
                        st.scan_wall.as_secs_f64() * 1000.0,
                        st.sweep_wall.as_secs_f64() * 1000.0,
                        st.opens,
                        st.extent_calls,
                        st.classes,
                        st.signatures,
                        st.segments,
                        st.ownersets,
                        st.external_families,
                        st.kernel_private_exceeds_inventory,
                        inv.unmeasurable().len(),
                        peak.saturating_sub(rss_before),
                        rep3.reclaim_bytes(),
                        each.iter().filter(|r| r.private_bytes > 0).count(),
                    );
                }
                emit(format!(
                    "{{\"kind\":\"arm\",\"views\":{views},\"rep\":{rep},\"arm\":\"{arm}\",\"load1_at_settle\":{load:.2},\"settled_below_4\":{settled},\"waited_s\":{waited:.0},\"load1_before_arm\":{before_load:.2},\"load1_after_arm\":{:.2},\"rss_before_bytes\":{rss_before},\"fg_passes\":{},\"fg_median_ms\":{:.3},\"fg_pass_ms\":{}{scan_json}}}",
                    load1(),
                    fg.len(),
                    median_ms(&fg),
                    json_list(&fg),
                ));
            }
        }

        // The old pairwise probe pattern, once, for contrast (not repeated: at
        // 25 views it is millions of probes).
        let (load, settled, waited) = settle_load(wait);
        let (probes, ms) = pairwise_probe(&owners, &rels, block());
        emit(format!(
            "{{\"kind\":\"pairwise\",\"views\":{views},\"owners\":{},\"probes\":{probes},\"wall_ms\":{ms:.1},\"load1_at_settle\":{load:.2},\"settled_below_4\":{settled},\"waited_s\":{waited:.0},\"load1_after\":{:.2}}}",
            owners.len(),
            load1(),
        ));
    }
}
