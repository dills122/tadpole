//! Verified clone primitive (backlog item 1.2).
//!
//! [`clone_file`] clones one regular file from a source checkout into private
//! staging and proves the staged file is the expected Git blob before reporting
//! success. It pins review focus 1 (spaces, Unicode normalization, case-only
//! collisions).
//!
//! # Safety model
//!
//! - **Descriptor-relative, no-follow.** Both roots are open [`Dir`]s. Every
//!   component is opened with `openat(O_NOFOLLOW | O_DIRECTORY)` from the
//!   previous descriptor, so a path component swapped for a symlink during the
//!   call is refused ([`CloneError::SymlinkRefused`]) or, once a descriptor is
//!   held, simply never followed: later swaps cannot redirect the call.
//! - **Clone from the opened file.** `fclonefileat` clones the descriptor we
//!   checked is a regular file, not whatever the name points at by then.
//! - **Verify the clone, not the source.** A clone is an immutable snapshot of
//!   the source at clone time. Size, exec bit and the Git blob hash are checked on
//!   that snapshot, so a source that changes mid-call is detected and a source
//!   that changes after the clone cannot affect the staged bytes. A failed
//!   verification unlinks the clone.
//! - **Staging must be private.** `dst` is owned and created `0700` by the caller.
//!   Intermediate directories are created `0700`. Files already present are never
//!   overwritten: a name that exists is a [`CloneError::Collision`].
//! - **Collisions.** On case-insensitive or normalization-insensitive APFS, `Foo`
//!   and `foo`, or NFC and NFD spellings of one name, are the same entry. The
//!   directory is listed to tell an exact repeat ([`CollisionKind::SameName`])
//!   from a different spelling that would clobber it
//!   ([`CollisionKind::CaseOrNormalization`]). The first spelling is kept.
//! - **Lookup in the source** is by the name as given. APFS resolves NFC and NFD
//!   spellings to one file, and the blob hash proves the right bytes were cloned.
//!   Intermediate directories left behind by a failed call are empty and live in
//!   staging, which the caller discards.
//!
//! # Metadata parity (E23, review focus 9)
//!
//! `fclonefileat` copies the source's mode and extended attributes, which plain
//! Git's checkout does not. It takes the destination's group and inherited ACL
//! (with `CLONE_NOOWNERCOPY`) and drops an explicit source ACL (no `CLONE_ACL`),
//! both as Git's file would. No flag strips xattrs: on macOS 26.6.2 every flag
//! bit that `clonefile` accepts keeps them, so there is no `CLONE_NOXATTR` to
//! pass (`docs/gates/evidence/e23.md`).
//!
//! Policy: after the clone, the staged file is compared with a reference file
//! created in the same directory exactly as Git creates one (`open(O_CREAT |
//! O_EXCL, 0666 or 0777)`): permission bits, uid, gid, BSD flags, extended
//! attribute names and ACL. Umask and ACL inheritance are therefore the live
//! ones. A clone that differs is unlinked and reported as
//! [`CloneError::ModeMismatch`], which callers treat as "this source cannot
//! supply the file", so Git writes it. `com.apple.provenance` is ignored: the
//! kernel attaches it to files any process creates.
//!
//! The file hash uses the Git object format (`blob <len>\0` + bytes) so the
//! expectation is the blob id Git already knows. SHA-1 here guards against
//! accidental change, not an adversary able to craft collisions.
//!
//! Nothing here logs or returns file contents.

use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::ffi::{CStr, CString, OsStr};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// `CLONE_NOOWNERCOPY` from `<sys/clonefile.h>`: the clone is owned by the caller.
const CLONE_NOOWNERCOPY: u32 = 0x0002;
/// `ACL_TYPE_EXTENDED` from `<sys/acl.h>`.
const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
/// Set by the kernel on files a process creates; Git's files carry it too.
const PROVENANCE_XATTR: &[u8] = b"com.apple.provenance";

extern "C" {
    fn acl_get_fd_np(fd: libc::c_int, ty: libc::c_int) -> *mut libc::c_void;
    fn acl_to_text(acl: *mut libc::c_void, len: *mut isize) -> *mut libc::c_char;
    fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
}
const READ_CHUNK: usize = 256 * 1024;

/// An open directory. All path walking is relative to these descriptors.
#[derive(Debug)]
pub struct Dir {
    fd: OwnedFd,
}

impl Dir {
    /// Opens `path` as a directory. A symlink as the final component is refused;
    /// symlinks in earlier components are resolved by the OS as usual.
    pub fn open(path: &Path) -> io::Result<Dir> {
        let c = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `c` is a valid NUL-terminated path.
        let fd = unsafe { libc::open(c.as_ptr(), flags) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` is a fresh descriptor we own.
        Ok(Dir {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
        })
    }

    fn raw(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// The descriptor, for callers that move names between two directories.
    pub(crate) fn raw_fd(&self) -> RawFd {
        self.raw()
    }

    /// Opens directory `name` under this one, never following a final symlink.
    pub(crate) fn open_child(&self, name: &CStr) -> io::Result<Dir> {
        openat(self.raw(), name, libc::O_RDONLY | libc::O_DIRECTORY)
            .map(|fd| Dir { fd })
            .map_err(io::Error::from_raw_os_error)
    }

    /// Creates directory `name` under this one with `mode` (before the umask).
    /// An existing name is `AlreadyExists`, which the caller may accept.
    pub(crate) fn make_dir(&self, name: &OsStr, mode: u32) -> io::Result<()> {
        let c = CString::new(name.as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: valid descriptor and NUL-terminated name.
        match unsafe { libc::mkdirat(self.raw(), c.as_ptr(), mode as libc::mode_t) } {
            0 => Ok(()),
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
                e => Err(e),
            },
        }
    }
}

/// A Git object id: SHA-1 or SHA-256 depending on the repository's object format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oid {
    Sha1([u8; 20]),
    Sha256([u8; 32]),
}

impl Oid {
    /// Parses the 40 (SHA-1) or 64 (SHA-256) hex digits Git prints.
    pub fn from_hex(hex: &str) -> Option<Oid> {
        fn nibble(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        }
        fn decode<const N: usize>(hex: &[u8]) -> Option<[u8; N]> {
            let mut out = [0u8; N];
            for (o, pair) in out.iter_mut().zip(hex.chunks(2)) {
                *o = nibble(pair[0])? << 4 | nibble(pair[1])?;
            }
            Some(out)
        }
        match hex.len() {
            40 => decode(hex.as_bytes()).map(Oid::Sha1),
            64 => decode(hex.as_bytes()).map(Oid::Sha256),
            _ => None,
        }
    }
}

/// What the staged file must be: the blob Git expects at this path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobExpect {
    /// Git blob id of the content.
    pub oid: Oid,
    /// Content length in bytes.
    pub size: u64,
    /// Git mode `100755` (true) or `100644` (false).
    pub executable: bool,
}

/// A verified staged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cloned {
    /// Path of the staged file relative to `dst`, as requested.
    pub rel: PathBuf,
    pub bytes: u64,
    /// The bytes were not read: the caller's [`StatTrust`] matched the source
    /// before and after the clone.
    pub by_stat: bool,
}

/// Why a destination name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionKind {
    /// The exact same name is already staged.
    SameName,
    /// A different spelling of an existing name (case or Unicode normalization)
    /// that the volume treats as the same entry.
    CaseOrNormalization,
}

/// Why a clone was refused. Nothing from a refused call is left in staging
/// except empty directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneError {
    /// `rel` is empty, absolute, has `.`, `..`, empty or NUL-containing components.
    InvalidPath,
    SourceMissing,
    /// A symlink was found where a real file or directory was required.
    SymlinkRefused,
    NotRegularFile,
    /// Size or blob hash differs from the expectation.
    ContentMismatch,
    /// The staged file differs from what plain Git would write: not a regular
    /// file mode with the expected exec bit, or setuid, setgid or sticky, or
    /// other permission bits, owner, group, flags, extended attributes or ACL
    /// differ from a file Git creates in the same place. The clone is removed so
    /// the caller lets Git write the file.
    ModeMismatch,
    Collision(CollisionKind),
    /// The staged file was replaced after it was cloned. The replacement is left
    /// alone.
    DestinationChanged,
    CrossVolume,
    /// The volume does not support cloning.
    Unsupported,
    NoSpace,
    Io {
        kind: io::ErrorKind,
        /// The step that failed, never file contents.
        context: &'static str,
    },
}

impl fmt::Display for CloneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath => f.write_str("invalid relative path"),
            Self::SourceMissing => f.write_str("source file missing"),
            Self::SymlinkRefused => f.write_str("symlink refused"),
            Self::NotRegularFile => f.write_str("source is not a regular file"),
            Self::ContentMismatch => f.write_str("content differs from the expected blob"),
            Self::ModeMismatch => {
                f.write_str("mode or metadata differs from what plain Git writes")
            }
            Self::Collision(CollisionKind::SameName) => f.write_str("name already staged"),
            Self::Collision(CollisionKind::CaseOrNormalization) => {
                f.write_str("name collides by case or Unicode normalization")
            }
            Self::DestinationChanged => f.write_str("staged file was replaced"),
            Self::CrossVolume => f.write_str("source and staging are on different volumes"),
            Self::Unsupported => f.write_str("volume does not support cloning"),
            Self::NoSpace => f.write_str("no space left on volume"),
            Self::Io { kind, context } => write!(f, "io error ({kind}) during {context}"),
        }
    }
}

impl std::error::Error for CloneError {}

/// Points inside a call where tests inject a concurrent change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    BeforeSrcOpen,
    AfterSrcDirOpen,
    AfterSrcFileOpen,
    AfterDstDirOpen,
    AfterClone,
}

/// Clones `src/rel` to `dst/rel` and verifies it against `expect`.
///
/// `rel` is relative with plain components only. Missing destination directories
/// are created `0700`. An existing destination name is never overwritten.
pub fn clone_file(
    src: &Dir,
    rel: &Path,
    dst: &Dir,
    expect: &BlobExpect,
) -> Result<Cloned, CloneError> {
    clone_file_inner(src, rel, dst, expect, &mut |_| {})
}

fn io_err(errno: i32, context: &'static str) -> CloneError {
    match errno {
        libc::ENOSPC | libc::EDQUOT => CloneError::NoSpace,
        _ => CloneError::Io {
            kind: io::Error::from_raw_os_error(errno).kind(),
            context,
        },
    }
}

fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn split_rel(rel: &Path) -> Result<Vec<CString>, CloneError> {
    let bytes = rel.as_os_str().as_bytes();
    if bytes.is_empty() {
        return Err(CloneError::InvalidPath);
    }
    bytes
        .split(|b| *b == b'/')
        .map(|seg| {
            if seg.is_empty() || seg == b"." || seg == b".." {
                return Err(CloneError::InvalidPath);
            }
            CString::new(seg).map_err(|_| CloneError::InvalidPath)
        })
        .collect()
}

fn stat_fd(fd: RawFd) -> Result<libc::stat, i32> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: valid descriptor and out pointer.
    if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
        return Err(errno());
    }
    // SAFETY: fstat succeeded.
    Ok(unsafe { st.assume_init() })
}

/// `lstat` of `name` inside `dir`: never follows a final symlink.
fn stat_at(dir: RawFd, name: &CStr) -> Result<libc::stat, i32> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: valid descriptor, NUL-terminated name and out pointer.
    let rc = unsafe {
        libc::fstatat(
            dir,
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(errno());
    }
    // SAFETY: fstatat succeeded.
    Ok(unsafe { st.assume_init() })
}

fn openat(dir: RawFd, name: &CStr, flags: i32) -> Result<OwnedFd, i32> {
    // SAFETY: valid descriptor and NUL-terminated name.
    let fd = unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(errno());
    }
    // SAFETY: fresh descriptor we own.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn is_kind(st: &libc::stat, kind: libc::mode_t) -> bool {
    st.st_mode & libc::S_IFMT == kind
}

/// Does `dir` hold an entry whose stored name is exactly `name`? Lists the
/// directory through a fresh descriptor, so lookups that the volume treats as
/// equivalent (case, normalization) do not count.
fn has_exact_entry(dir: RawFd, name: &CStr) -> Result<bool, CloneError> {
    let fd = openat(dir, c".", libc::O_RDONLY | libc::O_DIRECTORY)
        .map_err(|e| io_err(e, "list staging directory"))?;
    // SAFETY: `fd` is a directory descriptor; on success `fdopendir` owns it.
    let handle = unsafe { libc::fdopendir(std::os::fd::IntoRawFd::into_raw_fd(fd)) };
    if handle.is_null() {
        return Err(io_err(errno(), "list staging directory"));
    }
    let mut found = false;
    loop {
        // SAFETY: `handle` is a valid open directory stream.
        let ent = unsafe { libc::readdir(handle) };
        if ent.is_null() {
            break;
        }
        // SAFETY: `d_name` is a NUL-terminated string inside the entry.
        let entry = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
        if entry == name {
            found = true;
            break;
        }
    }
    // SAFETY: `handle` is valid and closed exactly once.
    unsafe { libc::closedir(handle) };
    Ok(found)
}

fn collision(dir: RawFd, name: &CStr) -> Result<CloneError, CloneError> {
    Ok(CloneError::Collision(if has_exact_entry(dir, name)? {
        CollisionKind::SameName
    } else {
        CollisionKind::CaseOrNormalization
    }))
}

/// Opens source directory component `name` under `parent`, refusing symlinks.
fn open_src_dir(parent: RawFd, name: &CStr) -> Result<OwnedFd, CloneError> {
    match openat(parent, name, libc::O_RDONLY | libc::O_DIRECTORY) {
        Ok(fd) => Ok(fd),
        Err(libc::ENOENT) => Err(CloneError::SourceMissing),
        Err(libc::ELOOP) => Err(CloneError::SymlinkRefused),
        Err(libc::ENOTDIR) => match stat_at(parent, name) {
            Ok(st) if is_kind(&st, libc::S_IFLNK) => Err(CloneError::SymlinkRefused),
            _ => Err(CloneError::SourceMissing),
        },
        Err(e) => Err(io_err(e, "open source directory")),
    }
}

/// Opens (creating with `mode` if absent) destination directory `name` under
/// `parent`. The flag says whether this call created it.
fn open_dst_dir(parent: RawFd, name: &CStr, mode: u32) -> Result<(OwnedFd, bool), CloneError> {
    let mut created = true;
    // SAFETY: valid descriptor and NUL-terminated name.
    if unsafe { libc::mkdirat(parent, name.as_ptr(), mode as libc::mode_t) } != 0 {
        created = false;
        match errno() {
            // The entry exists. A different spelling of it is a collision.
            libc::EEXIST => {
                if !has_exact_entry(parent, name)? {
                    return Err(CloneError::Collision(CollisionKind::CaseOrNormalization));
                }
            }
            e => return Err(io_err(e, "create staging directory")),
        }
    }
    match openat(parent, name, libc::O_RDONLY | libc::O_DIRECTORY) {
        Ok(fd) => Ok((fd, created)),
        Err(libc::ELOOP) => Err(CloneError::SymlinkRefused),
        Err(libc::ENOTDIR) => match stat_at(parent, name) {
            Ok(st) if is_kind(&st, libc::S_IFLNK) => Err(CloneError::SymlinkRefused),
            _ => Err(CloneError::Collision(CollisionKind::SameName)),
        },
        Err(e) => Err(io_err(e, "open staging directory")),
    }
}

/// Opens (and maybe creates) one directory under a parent; the flag says it was created.
type OpenDir<'a> = dyn FnMut(RawFd, &CStr) -> Result<(OwnedFd, bool), CloneError> + 'a;

/// Directory descriptors kept open along the path of the file handled last, so
/// the files of one directory share one walk instead of each re-opening the
/// chain from the root (backlog item E1b).
///
/// Safety is unchanged: every descriptor is opened relative to its parent with
/// `O_NOFOLLOW | O_DIRECTORY`, and a held descriptor is never re-resolved by
/// name, so a component swapped for a symlink afterwards cannot redirect later
/// files (they keep reading, or writing, the directory that was checked). A walk
/// belongs to one root: a different root starts a new chain.
#[derive(Debug, Default)]
pub struct DirWalk {
    root: Option<RawFd>,
    chain: Vec<(CString, OwnedFd)>,
    created: Vec<PathBuf>,
}

impl DirWalk {
    pub fn new() -> DirWalk {
        DirWalk::default()
    }

    /// Directories this walk created (not found), relative to the root, in
    /// creation order. Only meaningful for a destination walk.
    pub fn created(&self) -> &[PathBuf] {
        &self.created
    }

    /// Descriptor of `dirs` under `root`, reusing the longest common prefix of
    /// the previous call. On error the chain keeps the prefix that did open.
    fn descend(
        &mut self,
        root: RawFd,
        dirs: &[CString],
        open: &mut OpenDir<'_>,
    ) -> Result<RawFd, CloneError> {
        if self.root != Some(root) {
            self.chain.clear();
            self.root = Some(root);
        }
        let keep = self
            .chain
            .iter()
            .zip(dirs)
            .take_while(|((n, _), d)| n == *d)
            .count();
        self.chain.truncate(keep);
        for comp in &dirs[keep..] {
            let parent = self.chain.last().map_or(root, |(_, fd)| fd.as_raw_fd());
            let (fd, made) = open(parent, comp)?;
            if made {
                let mut rel = PathBuf::new();
                for (n, _) in &self.chain {
                    rel.push(std::ffi::OsStr::from_bytes(n.to_bytes()));
                }
                rel.push(std::ffi::OsStr::from_bytes(comp.to_bytes()));
                self.created.push(rel);
            }
            self.chain.push((comp.clone(), fd));
        }
        Ok(self.chain.last().map_or(root, |(_, fd)| fd.as_raw_fd()))
    }
}

/// What a caller knows about a source file from the source's Git index entry
/// (backlog item E1b). It is offered only for an entry that names the wanted
/// blob with a matching mode and that is **not racily clean**; the primitive
/// still compares it with the opened file's own stat (Git's rule: nothing
/// trusted unless every field is equal) and checks again after the clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatTrust {
    pub mtime: (i64, i64),
    pub ctime: (i64, i64),
    pub dev: u64,
    pub ino: u64,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
}

impl StatTrust {
    /// Git keeps inode, device and size in 32 bits and compares those; so does
    /// this. It also compares the device, which Git's default does not.
    fn matches(&self, st: &libc::stat) -> bool {
        self.mtime == (st.st_mtime, st.st_mtime_nsec)
            && self.ctime == (st.st_ctime, st.st_ctime_nsec)
            && self.ino == (st.st_ino & 0xFFFF_FFFF)
            && self.dev == (st.st_dev as u64 & 0xFFFF_FFFF)
            && self.uid == st.st_uid
            && self.gid == st.st_gid
            && self.size == (st.st_size as u64 & 0xFFFF_FFFF)
    }
}

/// How one call behaves beyond its arguments.
#[derive(Debug, Clone, Copy)]
pub struct CloneOpts<'a> {
    /// Mode for destination directories this call creates (before the umask).
    pub dir_mode: u32,
    /// Skip reading and hashing the clone when the source's stat equals this.
    pub trust: Option<&'a StatTrust>,
}

impl Default for CloneOpts<'_> {
    fn default() -> Self {
        CloneOpts {
            dir_mode: 0o700,
            trust: None,
        }
    }
}

fn mode_matches(mode: libc::mode_t, expect: &BlobExpect) -> bool {
    mode & libc::S_IFMT == libc::S_IFREG
        && mode & (libc::S_ISUID | libc::S_ISGID | libc::S_ISVTX) == 0
        && (mode & 0o111 != 0) == expect.executable
}

enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl Hasher {
    fn blob(oid: &Oid, size: u64) -> Hasher {
        let header = format!("blob {size}\0");
        match oid {
            Oid::Sha1(_) => {
                let mut h = Sha1::new();
                h.update(header.as_bytes());
                Hasher::Sha1(h)
            }
            Oid::Sha256(_) => {
                let mut h = Sha256::new();
                h.update(header.as_bytes());
                Hasher::Sha256(h)
            }
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
        }
    }

    fn matches(self, oid: &Oid) -> bool {
        match (self, oid) {
            (Hasher::Sha1(h), Oid::Sha1(want)) => h.finalize().as_slice() == want,
            (Hasher::Sha256(h), Oid::Sha256(want)) => h.finalize().as_slice() == want,
            _ => false,
        }
    }
}

/// The metadata E23 compares between a staged clone and a file Git creates.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileMeta {
    /// `st_mode & 07777`.
    mode: u32,
    uid: u32,
    gid: u32,
    flags: u32,
    /// Extended attribute names except the kernel's provenance tag, sorted.
    xattrs: Vec<Vec<u8>>,
    /// ACL text, `None` when the file has no ACL.
    acl: Option<Vec<u8>>,
}

/// The ACL of `fd` as text, `None` when it has none.
fn acl_text(fd: RawFd) -> Result<Option<Vec<u8>>, i32> {
    // SAFETY: valid descriptor. NULL with ENOENT means "no ACL".
    let acl = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return match errno() {
            libc::ENOENT => Ok(None),
            e => Err(e),
        };
    }
    let mut len: isize = 0;
    // SAFETY: `acl` is a live ACL object; the text is freed below.
    let text = unsafe { acl_to_text(acl, &mut len) };
    let out = if text.is_null() {
        Err(errno())
    } else {
        // SAFETY: `acl_to_text` returned `len` readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), len.max(0) as usize) };
        let v = bytes.to_vec();
        // SAFETY: `text` came from `acl_to_text`.
        unsafe { acl_free(text.cast()) };
        Ok(Some(v))
    };
    // SAFETY: `acl` came from `acl_get_fd_np`.
    unsafe { acl_free(acl) };
    out
}

fn file_meta(fd: RawFd) -> Result<FileMeta, i32> {
    let st = stat_fd(fd)?;
    // SAFETY: size query with a null buffer is allowed.
    let n = unsafe { libc::flistxattr(fd, std::ptr::null_mut(), 0, 0) };
    if n < 0 {
        return Err(errno());
    }
    let mut buf = vec![0u8; n as usize];
    if n > 0 {
        // SAFETY: `buf` holds `n` bytes.
        let m = unsafe { libc::flistxattr(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if m < 0 {
            return Err(errno());
        }
        buf.truncate(m as usize);
    }
    let mut xattrs: Vec<Vec<u8>> = buf
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty() && *name != PROVENANCE_XATTR)
        .map(<[u8]>::to_vec)
        .collect();
    xattrs.sort();
    let acl_text = acl_text(fd)?;
    Ok(FileMeta {
        mode: st.st_mode as u32 & 0o7777,
        uid: st.st_uid,
        gid: st.st_gid,
        flags: st.st_flags,
        xattrs,
        acl: acl_text,
    })
}

/// How many times one probed reference is reused before the probe is repeated,
/// so a changed umask is noticed within this many files. A probe (create and
/// remove a file) costs about 100 us, reading metadata about 7 us
/// (`docs/gates/evidence/e23.md`).
const REFERENCE_REUSE: u32 = 256;

thread_local! {
    /// Probed references by (group of the directory, its ACL text, executable)
    /// with the uses left. The group and the inherited ACL come from the
    /// directory, uid from the caller and permission bits from the umask; the
    /// first two are part of the key and read on every call.
    static REFERENCES: std::cell::RefCell<std::collections::HashMap<ReferenceKey, (FileMeta, u32)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

type ReferenceKey = (u32, Option<Vec<u8>>, bool);

/// The metadata of a file plain Git would create in `dir`, from a recent probe
/// of the same kind of directory when there is one.
fn git_reference_meta(dir: RawFd, executable: bool) -> Result<FileMeta, CloneError> {
    let gid = stat_fd(dir)
        .map_err(|e| io_err(e, "stat staging directory"))?
        .st_gid;
    let acl = acl_text(dir).map_err(|e| io_err(e, "read staging directory ACL"))?;
    let key = (gid, acl, executable);
    let hit = REFERENCES.with(|cache| {
        let mut cache = cache.borrow_mut();
        match cache.get_mut(&key) {
            Some((meta, left)) if *left > 0 => {
                *left -= 1;
                Some(meta.clone())
            }
            _ => None,
        }
    });
    if let Some(meta) = hit {
        return Ok(meta);
    }
    let meta = probe_git_reference_meta(dir, executable)?;
    REFERENCES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(key, (meta.clone(), REFERENCE_REUSE));
    });
    Ok(meta)
}

/// Creates the file plain Git would create in `dir` (the same `open` Git's
/// checkout uses: `O_CREAT | O_EXCL`, mode 0777 or 0666, so umask, group and
/// inherited ACL are the live ones), reads its metadata and removes it.
fn probe_git_reference_meta(dir: RawFd, executable: bool) -> Result<FileMeta, CloneError> {
    static PROBES: AtomicU64 = AtomicU64::new(0);
    let name = CString::new(format!(
        ".treepool-ref-{}-{}",
        std::process::id(),
        PROBES.fetch_add(1, Ordering::Relaxed)
    ))
    .map_err(|_| CloneError::InvalidPath)?;
    let git_mode: libc::c_uint = if executable { 0o777 } else { 0o666 };
    // SAFETY: valid descriptor and NUL-terminated name; the mode is the variadic argument.
    let fd = unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            git_mode,
        )
    };
    if fd < 0 {
        return Err(io_err(errno(), "create reference file"));
    }
    // SAFETY: fresh descriptor we own.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let meta = file_meta(fd.as_raw_fd());
    unlink(dir, &name);
    meta.map_err(|e| io_err(e, "read reference metadata"))
}

/// Reads the whole file and checks length and Git blob hash.
fn content_matches(file: File, expect: &BlobExpect) -> Result<bool, CloneError> {
    let mut file = file;
    let mut hasher = Hasher::blob(&expect.oid, expect.size);
    let mut buf = vec![0u8; READ_CHUNK];
    let mut total: u64 = 0;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(CloneError::Io {
                    kind: e.kind(),
                    context: "read staged file",
                })
            }
        };
        total += n as u64;
        if total > expect.size {
            return Ok(false);
        }
        hasher.update(&buf[..n]);
    }
    Ok(total == expect.size && hasher.matches(&expect.oid))
}

fn unlink(dir: RawFd, name: &CStr) {
    // SAFETY: valid descriptor and NUL-terminated name. Best effort.
    unsafe { libc::unlinkat(dir, name.as_ptr(), 0) };
}

pub(crate) fn clone_file_inner(
    src: &Dir,
    rel: &Path,
    dst: &Dir,
    expect: &BlobExpect,
    hook: &mut dyn FnMut(Stage),
) -> Result<Cloned, CloneError> {
    clone_file_with(
        &mut DirWalk::new(),
        src,
        rel,
        &mut DirWalk::new(),
        dst,
        expect,
        &CloneOpts::default(),
        hook,
    )
}

/// [`clone_file`] with kept directory walks and options. `src_walk` must only
/// ever be used with `src`, and `dst_walk` with `dst` (a different root starts
/// a new chain).
#[allow(clippy::too_many_arguments)]
pub fn clone_file_walked(
    src_walk: &mut DirWalk,
    src: &Dir,
    rel: &Path,
    dst_walk: &mut DirWalk,
    dst: &Dir,
    expect: &BlobExpect,
    opts: &CloneOpts<'_>,
) -> Result<Cloned, CloneError> {
    clone_file_with(src_walk, src, rel, dst_walk, dst, expect, opts, &mut |_| {})
}

#[allow(clippy::too_many_arguments)]
fn clone_file_with(
    src_walk: &mut DirWalk,
    src: &Dir,
    rel: &Path,
    dst_walk: &mut DirWalk,
    dst: &Dir,
    expect: &BlobExpect,
    opts: &CloneOpts<'_>,
    hook: &mut dyn FnMut(Stage),
) -> Result<Cloned, CloneError> {
    let mut moved = false;
    let first = clone_attempt(
        src_walk, src, rel, dst_walk, dst, expect, opts, hook, &mut moved,
    );
    if !moved {
        return first;
    }
    // The source changed while a trusted clone was made: the clone was removed.
    // Do it again the slow way, reading the bytes.
    let slow = CloneOpts {
        trust: None,
        ..*opts
    };
    clone_attempt(
        src_walk, src, rel, dst_walk, dst, expect, &slow, hook, &mut false,
    )
}

#[allow(clippy::too_many_arguments)]
fn clone_attempt(
    src_walk: &mut DirWalk,
    src: &Dir,
    rel: &Path,
    dst_walk: &mut DirWalk,
    dst: &Dir,
    expect: &BlobExpect,
    opts: &CloneOpts<'_>,
    hook: &mut dyn FnMut(Stage),
    moved: &mut bool,
) -> Result<Cloned, CloneError> {
    let parts = split_rel(rel)?;
    let (name, dirs) = parts.split_last().ok_or(CloneError::InvalidPath)?;

    // Source: walk by descriptor, refusing symlinks.
    hook(Stage::BeforeSrcOpen);
    let src_parent = src_walk.descend(src.raw(), dirs, &mut |parent, comp| {
        open_src_dir(parent, comp).map(|fd| (fd, false))
    })?;
    hook(Stage::AfterSrcDirOpen);

    // Refuse anything but a regular file before opening it (a device or FIFO
    // must never be opened), then open without following and re-check.
    match stat_at(src_parent, name) {
        Ok(st) if is_kind(&st, libc::S_IFLNK) => return Err(CloneError::SymlinkRefused),
        Ok(st) if !is_kind(&st, libc::S_IFREG) => return Err(CloneError::NotRegularFile),
        Ok(_) => {}
        Err(libc::ENOENT) => return Err(CloneError::SourceMissing),
        Err(e) => return Err(io_err(e, "stat source file")),
    }
    let src_file = match openat(src_parent, name, libc::O_RDONLY | libc::O_NONBLOCK) {
        Ok(fd) => fd,
        Err(libc::ENOENT) => return Err(CloneError::SourceMissing),
        Err(libc::ELOOP) => return Err(CloneError::SymlinkRefused),
        Err(e) => return Err(io_err(e, "open source file")),
    };
    let st = stat_fd(src_file.as_raw_fd()).map_err(|e| io_err(e, "stat source file"))?;
    if !is_kind(&st, libc::S_IFREG) {
        return Err(CloneError::NotRegularFile);
    }
    // Cheap early refusals. The authoritative checks run on the clone below.
    if st.st_size as u64 != expect.size {
        return Err(CloneError::ContentMismatch);
    }
    if !mode_matches(st.st_mode, expect) {
        return Err(CloneError::ModeMismatch);
    }
    // Git's own rule: a file whose stat equals its index entry is the entry's
    // blob. The caller vouches the entry names the wanted blob and is not racy.
    let trust = opts.trust.filter(|t| t.matches(&st));
    hook(Stage::AfterSrcFileOpen);

    // Destination: create and walk staging directories by descriptor.
    let dir_mode = opts.dir_mode;
    let dst_parent = dst_walk.descend(dst.raw(), dirs, &mut |parent, comp| {
        open_dst_dir(parent, comp, dir_mode)
    })?;
    hook(Stage::AfterDstDirOpen);

    // Clone the descriptor we checked. Never overwrites: EEXIST is a collision.
    // SAFETY: valid descriptors and NUL-terminated name.
    let rc = unsafe {
        libc::fclonefileat(
            src_file.as_raw_fd(),
            dst_parent,
            name.as_ptr(),
            CLONE_NOOWNERCOPY,
        )
    };
    if rc != 0 {
        return Err(match errno() {
            libc::EEXIST => collision(dst_parent, name)?,
            libc::EXDEV => CloneError::CrossVolume,
            libc::ENOTSUP => CloneError::Unsupported,
            e => io_err(e, "clone file"),
        });
    }
    hook(Stage::AfterClone);

    // Verify what was staged. If the name no longer holds the file we created,
    // report it and leave the replacement alone.
    let staged = match openat(dst_parent, name, libc::O_RDONLY | libc::O_NONBLOCK) {
        Ok(fd) => fd,
        Err(libc::ELOOP) => return Err(CloneError::SymlinkRefused),
        Err(libc::ENOENT) => return Err(CloneError::DestinationChanged),
        Err(e) => return Err(io_err(e, "open staged file")),
    };
    let staged_st = stat_fd(staged.as_raw_fd()).map_err(|e| io_err(e, "stat staged file"))?;
    match stat_at(dst_parent, name) {
        Ok(now) if now.st_dev == staged_st.st_dev && now.st_ino == staged_st.st_ino => {}
        _ => return Err(CloneError::DestinationChanged),
    }
    if !is_kind(&staged_st, libc::S_IFREG) {
        return Err(CloneError::DestinationChanged);
    }
    if !mode_matches(staged_st.st_mode, expect) {
        unlink(dst_parent, name);
        return Err(CloneError::ModeMismatch);
    }
    // Metadata plain Git would write differently: leave the file for Git.
    let reference = git_reference_meta(dst_parent, expect.executable)?;
    let actual = file_meta(staged.as_raw_fd()).map_err(|e| io_err(e, "read staged metadata"))?;
    if actual != reference {
        unlink(dst_parent, name);
        return Err(CloneError::ModeMismatch);
    }
    if staged_st.st_size as u64 != expect.size {
        unlink(dst_parent, name);
        return Err(CloneError::ContentMismatch);
    }
    match trust {
        Some(t) => {
            // The clone is a snapshot of the source as it was when cloned. If
            // the source still has the stat the index vouched for, nothing
            // wrote it in the window.
            let after = stat_fd(src_file.as_raw_fd()).map_err(|e| io_err(e, "restat source"))?;
            if !t.matches(&after) {
                unlink(dst_parent, name);
                *moved = true;
                return Err(CloneError::ContentMismatch);
            }
        }
        None => {
            if !content_matches(File::from(staged), expect)
                .inspect_err(|_| unlink(dst_parent, name))?
            {
                unlink(dst_parent, name);
                return Err(CloneError::ContentMismatch);
            }
        }
    }
    Ok(Cloned {
        rel: rel.to_path_buf(),
        bytes: expect.size,
        by_stat: trust.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use std::process::{Command, Stdio};
    use tempfile::TempDir;

    // ---- helpers ---------------------------------------------------------

    /// The expected blob, computed by real Git so the oid format is pinned to Git's.
    fn expect_for(bytes: &[u8], executable: bool) -> BlobExpect {
        let mut child = Command::new("git")
            .args(["hash-object", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("git hash-object");
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let out = child.wait_with_output().unwrap();
        let hex = String::from_utf8(out.stdout).unwrap();
        BlobExpect {
            oid: Oid::from_hex(hex.trim()).expect("hex oid"),
            size: bytes.len() as u64,
            executable,
        }
    }

    fn write(root: &Path, rel: &str, bytes: &[u8], mode: u32) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Every entry under `root`, relative, sorted. Directories end with `/`.
    fn tree(root: &Path) -> Vec<String> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let p = e.path();
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                if e.file_type().unwrap().is_dir() {
                    out.push(format!("{rel}/"));
                    walk(&p, base, out);
                } else {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    struct Fx {
        _tmp: TempDir,
        src: PathBuf,
        dst: PathBuf,
        outside: PathBuf,
    }

    impl Fx {
        fn new() -> Fx {
            let tmp = tempfile::Builder::new()
                .prefix("tp-prim-")
                .tempdir()
                .unwrap();
            let src = tmp.path().join("src");
            let dst = tmp.path().join("dst");
            let outside = tmp.path().join("outside");
            for d in [&src, &dst, &outside] {
                fs::create_dir(d).unwrap();
            }
            fs::set_permissions(&dst, fs::Permissions::from_mode(0o700)).unwrap();
            Fx {
                _tmp: tmp,
                src,
                dst,
                outside,
            }
        }

        fn clone(&self, rel: &str, expect: &BlobExpect) -> Result<Cloned, CloneError> {
            self.clone_hooked(rel, expect, &mut |_| {})
        }

        fn clone_hooked(
            &self,
            rel: &str,
            expect: &BlobExpect,
            hook: &mut dyn FnMut(Stage),
        ) -> Result<Cloned, CloneError> {
            let s = Dir::open(&self.src).unwrap();
            let d = Dir::open(&self.dst).unwrap();
            clone_file_inner(&s, Path::new(rel), &d, expect, hook)
        }
    }

    /// A mounted disk image (default APFS is case-insensitive). Detached on drop.
    struct Image {
        mount: PathBuf,
        _dir: TempDir,
    }

    impl Image {
        fn apfs() -> Image {
            let dir = tempfile::Builder::new()
                .prefix("tp-prim-img-")
                .tempdir()
                .unwrap();
            let img = dir.path().join("vol.dmg");
            let mount = dir.path().join("mnt");
            fs::create_dir(&mount).unwrap();
            let ok = Command::new("hdiutil")
                .args(["create", "-quiet", "-size", "16m", "-fs", "APFS"])
                .args(["-volname", "tpprim"])
                .arg(&img)
                .status()
                .unwrap()
                .success();
            assert!(ok, "hdiutil create");
            let ok = Command::new("hdiutil")
                .args(["attach", "-quiet", "-nobrowse", "-noverify", "-mountpoint"])
                .arg(&mount)
                .arg(&img)
                .status()
                .unwrap()
                .success();
            assert!(ok, "hdiutil attach");
            Image { mount, _dir: dir }
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            let _ = Command::new("hdiutil")
                .args(["detach", "-quiet", "-force"])
                .arg(&self.mount)
                .status();
        }
    }

    // ---- happy path ------------------------------------------------------

    #[test]
    fn oid_matches_git_hash_object() {
        let e = expect_for(b"hello\n", false);
        assert_eq!(
            e.oid,
            Oid::from_hex("ce013625030ba8dba906f756967f9e9ca394464a").unwrap()
        );
    }

    #[test]
    fn clones_a_nested_file_with_bytes_and_mode() {
        let fx = Fx::new();
        write(&fx.src, "a/b/run.sh", b"#!/bin/sh\necho hi\n", 0o755);
        let e = expect_for(b"#!/bin/sh\necho hi\n", true);
        let c = fx.clone("a/b/run.sh", &e).unwrap();
        assert_eq!(c.bytes, 18);
        assert_eq!(c.rel, Path::new("a/b/run.sh"));
        let staged = fx.dst.join("a/b/run.sh");
        assert_eq!(fs::read(&staged).unwrap(), b"#!/bin/sh\necho hi\n");
        assert_ne!(fs::metadata(&staged).unwrap().mode() & 0o111, 0);
        assert_ne!(
            fs::metadata(&staged).unwrap().ino(),
            fs::metadata(fx.src.join("a/b/run.sh")).unwrap().ino(),
            "a clone is a new inode"
        );
    }

    #[test]
    fn clone_is_an_independent_snapshot() {
        let fx = Fx::new();
        write(&fx.src, "f", b"one", 0o644);
        fx.clone("f", &expect_for(b"one", false)).unwrap();
        fs::write(fx.src.join("f"), b"two").unwrap();
        assert_eq!(fs::read(fx.dst.join("f")).unwrap(), b"one");
    }

    #[test]
    fn paths_with_spaces_clone() {
        let fx = Fx::new();
        write(&fx.src, "my dir/my file.txt", b"x", 0o644);
        fx.clone("my dir/my file.txt", &expect_for(b"x", false))
            .unwrap();
        assert!(fx.dst.join("my dir/my file.txt").exists());
    }

    // ---- verification ----------------------------------------------------

    #[test]
    fn changed_source_content_is_rejected_and_nothing_is_left() {
        let fx = Fx::new();
        write(&fx.src, "f", b"actual", 0o644);
        // Same size, different bytes.
        let e = expect_for(b"expect", false);
        assert_eq!(fx.clone("f", &e), Err(CloneError::ContentMismatch));
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
        // Different size.
        let e = expect_for(b"much longer expectation", false);
        assert_eq!(fx.clone("f", &e), Err(CloneError::ContentMismatch));
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn source_rewritten_between_open_and_clone_is_rejected() {
        let fx = Fx::new();
        write(&fx.src, "f", b"original", 0o644);
        let e = expect_for(b"original", false);
        let src = fx.src.join("f");
        let r = fx.clone_hooked("f", &e, &mut |st| {
            if st == Stage::AfterSrcFileOpen {
                fs::write(&src, b"tampered").unwrap();
            }
        });
        assert_eq!(r, Err(CloneError::ContentMismatch));
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn source_rewritten_after_clone_does_not_touch_the_staged_bytes() {
        let fx = Fx::new();
        write(&fx.src, "f", b"original", 0o644);
        let e = expect_for(b"original", false);
        let src = fx.src.join("f");
        fx.clone_hooked("f", &e, &mut |st| {
            if st == Stage::AfterClone {
                fs::write(&src, b"tampered").unwrap();
            }
        })
        .unwrap();
        assert_eq!(fs::read(fx.dst.join("f")).unwrap(), b"original");
    }

    #[test]
    fn wrong_exec_bit_is_a_mode_mismatch_and_nothing_is_left() {
        let fx = Fx::new();
        write(&fx.src, "tool", b"x", 0o755);
        assert_eq!(
            fx.clone("tool", &expect_for(b"x", false)),
            Err(CloneError::ModeMismatch)
        );
        write(&fx.src, "plain", b"x", 0o644);
        assert_eq!(
            fx.clone("plain", &expect_for(b"x", true)),
            Err(CloneError::ModeMismatch)
        );
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn setuid_bit_is_a_mode_mismatch() {
        let fx = Fx::new();
        write(&fx.src, "f", b"x", 0o4755);
        assert_eq!(
            fx.clone("f", &expect_for(b"x", true)),
            Err(CloneError::ModeMismatch)
        );
    }

    // ---- symlinks and swaps ---------------------------------------------

    #[test]
    fn source_that_is_a_symlink_is_refused() {
        let fx = Fx::new();
        write(&fx.outside, "secret", b"data", 0o644);
        symlink(fx.outside.join("secret"), fx.src.join("f")).unwrap();
        assert_eq!(
            fx.clone("f", &expect_for(b"data", false)),
            Err(CloneError::SymlinkRefused)
        );
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn source_directory_component_that_is_a_symlink_is_refused() {
        let fx = Fx::new();
        write(&fx.outside, "f", b"data", 0o644);
        symlink(&fx.outside, fx.src.join("d")).unwrap();
        assert_eq!(
            fx.clone("d/f", &expect_for(b"data", false)),
            Err(CloneError::SymlinkRefused)
        );
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn file_swapped_for_a_symlink_during_the_call_is_refused() {
        let fx = Fx::new();
        write(&fx.src, "d/f", b"data", 0o644);
        write(&fx.outside, "secret", b"data", 0o644);
        let e = expect_for(b"data", false);
        let (f, target) = (fx.src.join("d/f"), fx.outside.join("secret"));
        let r = fx.clone_hooked("d/f", &e, &mut |st| {
            if st == Stage::AfterSrcDirOpen {
                fs::remove_file(&f).unwrap();
                symlink(&target, &f).unwrap();
            }
        });
        assert_eq!(r, Err(CloneError::SymlinkRefused));
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn source_dir_swapped_for_a_symlink_after_open_still_reads_the_original() {
        let fx = Fx::new();
        write(&fx.src, "d/f", b"original", 0o644);
        write(&fx.outside, "f", b"EVIL-bytes", 0o644);
        let e = expect_for(b"original", false);
        let (d, moved, out) = (fx.src.join("d"), fx.src.join("d-moved"), fx.outside.clone());
        let r = fx.clone_hooked("d/f", &e, &mut |st| {
            if st == Stage::AfterSrcDirOpen {
                fs::rename(&d, &moved).unwrap();
                symlink(&out, &d).unwrap();
            }
        });
        r.unwrap();
        assert_eq!(fs::read(fx.dst.join("d/f")).unwrap(), b"original");
    }

    #[test]
    fn destination_dir_swapped_for_a_symlink_before_descent_is_refused() {
        let fx = Fx::new();
        write(&fx.src, "sub/f", b"data", 0o644);
        fs::create_dir(fx.dst.join("sub")).unwrap();
        let (sub, out) = (fx.dst.join("sub"), fx.outside.clone());
        let e = expect_for(b"data", false);
        let r = fx.clone_hooked("sub/f", &e, &mut |st| {
            if st == Stage::AfterSrcFileOpen {
                fs::remove_dir(&sub).unwrap();
                symlink(&out, &sub).unwrap();
            }
        });
        assert_eq!(r, Err(CloneError::SymlinkRefused));
        assert_eq!(tree(&fx.outside), Vec::<String>::new());
    }

    #[test]
    fn destination_dir_swapped_for_a_symlink_after_open_never_writes_outside() {
        let fx = Fx::new();
        write(&fx.src, "sub/f", b"data", 0o644);
        let (sub, moved, out) = (
            fx.dst.join("sub"),
            fx.dst.join("sub-moved"),
            fx.outside.clone(),
        );
        let e = expect_for(b"data", false);
        fx.clone_hooked("sub/f", &e, &mut |st| {
            if st == Stage::AfterDstDirOpen {
                fs::rename(&sub, &moved).unwrap();
                symlink(&out, &sub).unwrap();
            }
        })
        .unwrap();
        assert_eq!(tree(&fx.outside), Vec::<String>::new());
        assert_eq!(fs::read(moved.join("f")).unwrap(), b"data");
    }

    #[test]
    fn staged_file_swapped_for_a_symlink_after_clone_is_refused_and_target_untouched() {
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o644);
        write(&fx.outside, "secret", b"data", 0o644);
        let (staged, target) = (fx.dst.join("f"), fx.outside.join("secret"));
        let e = expect_for(b"data", false);
        let r = fx.clone_hooked("f", &e, &mut |st| {
            if st == Stage::AfterClone {
                fs::remove_file(&staged).unwrap();
                symlink(&target, &staged).unwrap();
            }
        });
        assert!(
            matches!(
                r,
                Err(CloneError::SymlinkRefused | CloneError::DestinationChanged)
            ),
            "{r:?}"
        );
        assert_eq!(fs::read(&target).unwrap(), b"data");
        assert!(fs::symlink_metadata(&target).unwrap().is_file());
    }

    // ---- paths -----------------------------------------------------------

    #[test]
    fn missing_source_is_reported_as_missing() {
        let fx = Fx::new();
        assert_eq!(
            fx.clone("nope", &expect_for(b"x", false)),
            Err(CloneError::SourceMissing)
        );
        assert_eq!(
            fx.clone("nope/deeper", &expect_for(b"x", false)),
            Err(CloneError::SourceMissing)
        );
    }

    #[test]
    fn directory_as_source_is_not_a_regular_file() {
        let fx = Fx::new();
        fs::create_dir(fx.src.join("d")).unwrap();
        assert_eq!(
            fx.clone("d", &expect_for(b"x", false)),
            Err(CloneError::NotRegularFile)
        );
    }

    #[test]
    fn unsafe_relative_paths_are_rejected_before_touching_anything() {
        let fx = Fx::new();
        write(&fx.src, "f", b"x", 0o644);
        let e = expect_for(b"x", false);
        for bad in [
            "", "/f", "../f", "a/../f", "./f", "a/./f", "a//f", "a/", "a\0b",
        ] {
            assert_eq!(fx.clone(bad, &e), Err(CloneError::InvalidPath), "{bad:?}");
        }
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    // ---- collisions and Unicode (case-insensitive APFS image) ------------

    fn is_case_insensitive(dir: &Path) -> bool {
        let probe = dir.join("CaSeProbe");
        fs::write(&probe, b"").unwrap();
        let ci = dir.join("caseprobe").exists();
        fs::remove_file(&probe).unwrap();
        ci
    }

    fn image_fx() -> (Image, PathBuf, PathBuf) {
        let img = Image::apfs();
        assert!(
            is_case_insensitive(&img.mount),
            "default APFS is case-insensitive"
        );
        let src = img.mount.join("src");
        let dst = img.mount.join("dst");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dst).unwrap();
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o700)).unwrap();
        (img, src, dst)
    }

    #[test]
    fn case_only_file_collision_is_rejected_and_first_name_is_kept() {
        let (_img, src, dst) = image_fx();
        write(&src, "one/dir/Foo.txt", b"first", 0o644);
        write(&src, "two/dir/foo.txt", b"second", 0o644);
        let s1 = Dir::open(&src.join("one")).unwrap();
        let s2 = Dir::open(&src.join("two")).unwrap();
        let d = Dir::open(&dst).unwrap();
        clone_file(
            &s1,
            Path::new("dir/Foo.txt"),
            &d,
            &expect_for(b"first", false),
        )
        .unwrap();
        let r = clone_file(
            &s2,
            Path::new("dir/foo.txt"),
            &d,
            &expect_for(b"second", false),
        );
        assert_eq!(
            r,
            Err(CloneError::Collision(CollisionKind::CaseOrNormalization))
        );
        assert_eq!(tree(&dst), vec!["dir/", "dir/Foo.txt"]);
        assert_eq!(fs::read(dst.join("dir/Foo.txt")).unwrap(), b"first");
    }

    #[test]
    fn case_only_directory_collision_is_rejected() {
        let (_img, src, dst) = image_fx();
        write(&src, "one/Dir/a", b"a", 0o644);
        write(&src, "two/dir/b", b"b", 0o644);
        let s1 = Dir::open(&src.join("one")).unwrap();
        let s2 = Dir::open(&src.join("two")).unwrap();
        let d = Dir::open(&dst).unwrap();
        clone_file(&s1, Path::new("Dir/a"), &d, &expect_for(b"a", false)).unwrap();
        let r = clone_file(&s2, Path::new("dir/b"), &d, &expect_for(b"b", false));
        assert_eq!(
            r,
            Err(CloneError::Collision(CollisionKind::CaseOrNormalization))
        );
        assert_eq!(tree(&dst), vec!["Dir/", "Dir/a"]);
    }

    #[test]
    fn same_name_twice_is_a_same_name_collision() {
        let fx = Fx::new();
        write(&fx.src, "f", b"x", 0o644);
        let e = expect_for(b"x", false);
        fx.clone("f", &e).unwrap();
        assert_eq!(
            fx.clone("f", &e),
            Err(CloneError::Collision(CollisionKind::SameName))
        );
        assert_eq!(fs::read(fx.dst.join("f")).unwrap(), b"x");
    }

    #[test]
    fn nfd_request_finds_an_nfc_source_and_verifies_its_bytes() {
        let fx = Fx::new();
        let nfc = "caf\u{e9}.txt";
        let nfd = "cafe\u{301}.txt";
        assert_ne!(nfc.as_bytes(), nfd.as_bytes());
        write(&fx.src, nfc, b"unicode", 0o644);
        let e = expect_for(b"unicode", false);
        fx.clone(nfd, &e).unwrap();
        assert_eq!(fs::read(fx.dst.join(nfd)).unwrap(), b"unicode");
        // Exactly one entry, whichever normalization the volume stored.
        let names: Vec<_> = fs::read_dir(&fx.dst)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn nfc_and_nfd_spellings_of_one_name_collide_in_staging() {
        let fx = Fx::new();
        let nfc = "caf\u{e9}.txt";
        let nfd = "cafe\u{301}.txt";
        write(&fx.src, nfc, b"unicode", 0o644);
        let e = expect_for(b"unicode", false);
        fx.clone(nfc, &e).unwrap();
        let r = fx.clone(nfd, &e);
        assert_eq!(
            r,
            Err(CloneError::Collision(CollisionKind::CaseOrNormalization))
        );
        let names: Vec<_> = fs::read_dir(&fx.dst)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![OsStr::from_bytes(nfc.as_bytes()).to_owned()]);
    }

    // ---- metadata parity with plain Git (E23, review focus 9) -------------

    fn cpath(p: &Path) -> CString {
        CString::new(p.as_os_str().as_bytes()).unwrap()
    }

    fn set_xattr(p: &Path, name: &str, value: &[u8]) {
        let (c, n) = (cpath(p), CString::new(name).unwrap());
        // SAFETY: valid NUL-terminated strings and a valid value buffer.
        let rc = unsafe {
            libc::setxattr(
                c.as_ptr(),
                n.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        assert_eq!(rc, 0, "setxattr: {}", io::Error::last_os_error());
    }

    /// xattr names on `p`, sorted, `com.apple.provenance` left out (the kernel
    /// attaches it to files a process creates, Git's and ours alike).
    fn xattr_names(p: &Path) -> Vec<String> {
        let c = cpath(p);
        // SAFETY: size query with a null buffer is allowed.
        let n = unsafe { libc::listxattr(c.as_ptr(), std::ptr::null_mut(), 0, 0) };
        assert!(n >= 0);
        let mut buf = vec![0u8; n as usize];
        // SAFETY: `buf` holds `n` bytes.
        let n = unsafe { libc::listxattr(c.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        assert!(n >= 0);
        let mut names: Vec<String> = buf[..n as usize]
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .filter(|s| s != "com.apple.provenance")
            .collect();
        names.sort();
        names
    }

    /// ACL entries of `p` as `ls -le` prints them (empty when there is none).
    fn acl_lines(p: &Path) -> String {
        let out = Command::new("/bin/ls").arg("-le").arg(p).output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn chmod_acl(p: &Path, ace: &str) {
        let ok = Command::new("/bin/chmod")
            .arg("+a")
            .arg(ace)
            .arg(p)
            .status()
            .unwrap()
            .success();
        assert!(ok, "chmod +a {ace}");
    }

    /// What plain Git writes in `dir`: `open(O_CREAT | O_EXCL, 0666 or 0777)`,
    /// so umask, group and ACL inheritance come from the real create path.
    fn git_style_file(dir: &Path, name: &str, executable: bool) -> PathBuf {
        use std::os::unix::fs::OpenOptionsExt;
        let p = dir.join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if executable { 0o777 } else { 0o666 })
            .open(&p)
            .unwrap();
        p
    }

    type Meta = (u32, u32, u32, u32, Vec<String>, String);

    /// Everything E23 compares between a clone and a Git-written file.
    fn meta_of(p: &Path) -> Meta {
        use std::os::macos::fs::MetadataExt as _;
        let m = fs::metadata(p).unwrap();
        (
            m.mode() & 0o7777,
            m.uid(),
            m.gid(),
            m.st_flags(),
            xattr_names(p),
            acl_lines(p),
        )
    }

    #[test]
    fn source_with_an_extended_attribute_is_left_for_git() {
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o644);
        set_xattr(&fx.src.join("f"), "com.example.probe", b"synthetic");
        assert_eq!(
            fx.clone("f", &expect_for(b"data", false)),
            Err(CloneError::ModeMismatch)
        );
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn read_only_source_is_left_for_git() {
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o444);
        assert_eq!(
            fx.clone("f", &expect_for(b"data", false)),
            Err(CloneError::ModeMismatch)
        );
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn group_writable_and_private_sources_are_left_for_git() {
        // Under the test umask (022) Git writes 0644 and 0755.
        let fx = Fx::new();
        write(&fx.src, "g", b"data", 0o664);
        write(&fx.src, "p", b"data", 0o600);
        write(&fx.src, "x", b"data", 0o775);
        let plain = expect_for(b"data", false);
        let exec = expect_for(b"data", true);
        assert_eq!(fx.clone("g", &plain), Err(CloneError::ModeMismatch));
        assert_eq!(fx.clone("p", &plain), Err(CloneError::ModeMismatch));
        assert_eq!(fx.clone("x", &exec), Err(CloneError::ModeMismatch));
        assert_eq!(tree(&fx.dst), Vec::<String>::new());
    }

    #[test]
    fn accepted_clone_has_the_metadata_plain_git_writes() {
        let fx = Fx::new();
        write(&fx.src, "plain", b"data", 0o644);
        write(&fx.src, "exec", b"data", 0o755);
        fx.clone("plain", &expect_for(b"data", false)).unwrap();
        fx.clone("exec", &expect_for(b"data", true)).unwrap();
        let git_plain = git_style_file(&fx.outside, "plain", false);
        let git_exec = git_style_file(&fx.outside, "exec", true);
        assert_eq!(meta_of(&fx.dst.join("plain")), meta_of(&git_plain));
        assert_eq!(meta_of(&fx.dst.join("exec")), meta_of(&git_exec));
    }

    #[test]
    fn source_in_another_group_clones_into_the_destination_group() {
        use std::os::unix::fs::MetadataExt as _;
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o644);
        let dst_gid = fs::metadata(&fx.dst).unwrap().gid();
        // A group the caller belongs to, other than the destination's.
        let mut groups = [0 as libc::gid_t; 64];
        // SAFETY: `groups` has room for the 64 entries announced.
        let n = unsafe { libc::getgroups(64, groups.as_mut_ptr()) };
        let Some(other) = groups[..n.max(0) as usize]
            .iter()
            .copied()
            .find(|g| *g != dst_gid)
        else {
            eprintln!("skip: caller has no second group");
            return;
        };
        let c = cpath(&fx.src.join("f"));
        // SAFETY: valid path.
        assert_eq!(unsafe { libc::chown(c.as_ptr(), u32::MAX, other) }, 0);
        assert_ne!(fs::metadata(fx.src.join("f")).unwrap().gid(), dst_gid);
        fx.clone("f", &expect_for(b"data", false)).unwrap();
        let git = git_style_file(&fx.dst, "git-made", false);
        assert_eq!(fs::metadata(fx.dst.join("f")).unwrap().gid(), dst_gid);
        assert_eq!(meta_of(&fx.dst.join("f")).2, meta_of(&git).2);
    }

    #[test]
    fn explicit_source_acl_is_not_carried_and_inherited_acl_matches_git() {
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o644);
        chmod_acl(&fx.src.join("f"), "group:everyone deny write");
        chmod_acl(&fx.dst, "group:everyone allow read,file_inherit");
        let git = git_style_file(&fx.dst, "git-made", false);
        fx.clone("f", &expect_for(b"data", false)).unwrap();
        let cloned = acl_lines(&fx.dst.join("f"));
        assert!(!cloned.contains("deny"), "source ACL leaked: {cloned}");
        assert!(cloned.contains("inherited"), "no inherited ACL: {cloned}");
        assert_eq!(meta_of(&fx.dst.join("f")), meta_of(&git));
    }

    #[test]
    fn a_directory_acl_added_between_clones_is_not_masked_by_a_cached_reference() {
        let fx = Fx::new();
        write(&fx.src, "a", b"data", 0o644);
        write(&fx.src, "b", b"data", 0o644);
        fx.clone("a", &expect_for(b"data", false)).unwrap();
        chmod_acl(&fx.dst, "group:everyone allow read,file_inherit");
        fx.clone("b", &expect_for(b"data", false)).unwrap();
        let git = git_style_file(&fx.dst, "git-made", false);
        assert_eq!(meta_of(&fx.dst.join("b")), meta_of(&git));
        assert_ne!(meta_of(&fx.dst.join("a")), meta_of(&git));
    }

    /// Canary for D4. No `clonefile` flag strips extended attributes on this
    /// macOS: every accepted flag keeps them. If this fails, a flag now exists.
    /// Record it in docs/gates/evidence/e23.md and have the primitive use it.
    #[test]
    fn no_clonefile_flag_bit_strips_extended_attributes() {
        let fx = Fx::new();
        write(&fx.src, "f", b"data", 0o644);
        set_xattr(&fx.src.join("f"), "com.example.probe", b"synthetic");
        let src_dir = Dir::open(&fx.src).unwrap();
        let src = openat(src_dir.raw(), c"f", libc::O_RDONLY | libc::O_NONBLOCK).unwrap();
        let dst = Dir::open(&fx.dst).unwrap();
        for bit in 0..8u32 {
            let flags = 1u32 << bit;
            let name = CString::new(format!("c{flags:02x}")).unwrap();
            // SAFETY: valid descriptors and NUL-terminated name.
            let rc =
                unsafe { libc::fclonefileat(src.as_raw_fd(), dst.raw(), name.as_ptr(), flags) };
            if rc != 0 {
                continue; // an unknown or unusable flag
            }
            let names = xattr_names(&fx.dst.join(name.to_str().unwrap()));
            assert!(
                names.iter().any(|n| n == "com.example.probe"),
                "flag {flags:#x} stripped xattrs"
            );
        }
    }

    /// Body of the child process of `umask_077_matches_plain_git`; a no-op
    /// unless that test started it under `umask 077`.
    #[test]
    fn umask_077_child() {
        if std::env::var_os("TREEPOOL_E23_UMASK_CHILD").is_none() {
            return;
        }
        let fx = Fx::new();
        // Git writes 0600 and 0700 under umask 077.
        write(&fx.src, "private", b"data", 0o600);
        write(&fx.src, "private-x", b"data", 0o700);
        write(&fx.src, "open", b"data", 0o644);
        fx.clone("private", &expect_for(b"data", false)).unwrap();
        fx.clone("private-x", &expect_for(b"data", true)).unwrap();
        assert_eq!(
            fx.clone("open", &expect_for(b"data", false)),
            Err(CloneError::ModeMismatch)
        );
        let git = git_style_file(&fx.outside, "private", false);
        let git_x = git_style_file(&fx.outside, "private-x", true);
        assert_eq!(meta_of(&fx.dst.join("private")).0, 0o600);
        assert_eq!(meta_of(&fx.dst.join("private")), meta_of(&git));
        assert_eq!(meta_of(&fx.dst.join("private-x")), meta_of(&git_x));
    }

    #[test]
    fn umask_077_matches_plain_git() {
        let exe = std::env::current_exe().unwrap();
        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg("umask 077; exec \"$0\" --exact clone::primitive::tests::umask_077_child --test-threads=1")
            .arg(&exe)
            .env("TREEPOOL_E23_UMASK_CHILD", "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "child failed:\n{text}");
        assert!(text.contains("1 passed"), "child did not run:\n{text}");
    }

    /// Cost of the E23 metadata check against the whole call, for
    /// docs/gates/evidence/e23.md. Run by hand:
    /// `cargo test -p treepool-core --lib --release measure_metadata_check -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement, run by hand"]
    fn measure_metadata_check_overhead() {
        use std::time::Instant;
        const FILES: usize = 2000;
        const ROUNDS: usize = 7;
        let per_file = |t: Instant| t.elapsed().as_secs_f64() * 1e6 / FILES as f64;
        let body = vec![b'x'; 2048];
        let expect = expect_for(&body, false);
        let (mut whole, mut check, mut cached, mut create_unlink, mut read_meta) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..ROUNDS {
            let fx = Fx::new();
            for i in 0..FILES {
                write(
                    &fx.src,
                    &format!("d{:02}/f{i:04}.txt", i % 20),
                    &body,
                    0o644,
                );
            }
            let (s, d) = (Dir::open(&fx.src).unwrap(), Dir::open(&fx.dst).unwrap());
            let t = Instant::now();
            for i in 0..FILES {
                let rel = format!("d{:02}/f{i:04}.txt", i % 20);
                clone_file(&s, Path::new(&rel), &d, &expect).unwrap();
            }
            whole.push(per_file(t));
            let dir = Dir::open(&fx.dst.join("d00")).unwrap();
            let staged = openat(dir.raw(), c"f0000.txt", libc::O_RDONLY).unwrap();
            let t = Instant::now();
            for _ in 0..FILES {
                let r = probe_git_reference_meta(dir.raw(), false).unwrap();
                let a = file_meta(staged.as_raw_fd()).unwrap();
                assert_eq!(r, a);
            }
            check.push(per_file(t));
            let t = Instant::now();
            for _ in 0..FILES {
                let r = git_reference_meta(dir.raw(), false).unwrap();
                let a = file_meta(staged.as_raw_fd()).unwrap();
                assert_eq!(r, a);
            }
            cached.push(per_file(t));
            let t = Instant::now();
            for i in 0..FILES {
                let n = CString::new(format!(".probe-{i}")).unwrap();
                let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
                // SAFETY: valid descriptor and NUL-terminated name.
                let fd =
                    unsafe { libc::openat(dir.raw(), n.as_ptr(), flags, 0o666 as libc::c_uint) };
                assert!(fd >= 0);
                // SAFETY: fresh descriptor.
                unsafe { libc::close(fd) };
                unlink(dir.raw(), &n);
            }
            create_unlink.push(per_file(t));
            let t = Instant::now();
            for _ in 0..FILES {
                file_meta(staged.as_raw_fd()).unwrap();
            }
            read_meta.push(per_file(t));
        }
        for (label, v) in [
            ("clone_file, whole call", &mut whole),
            ("metadata check, probe every file (no reuse)", &mut check),
            ("metadata check, reference reused (as shipped)", &mut cached),
            ("  create and remove the probe file", &mut create_unlink),
            ("  read metadata once", &mut read_meta),
        ] {
            v.sort_by(f64::total_cmp);
            println!("{label}, us per file, sorted over {ROUNDS} rounds of {FILES}: {v:.1?}");
        }
    }

    // ---- E1b: kept directory walks and stat trust ------------------------

    fn trust_of(path: &Path) -> StatTrust {
        let st = fs::symlink_metadata(path).unwrap();
        StatTrust {
            mtime: (st.mtime(), st.mtime_nsec()),
            ctime: (st.ctime(), st.ctime_nsec()),
            dev: st.dev() & 0xFFFF_FFFF,
            ino: st.ino() & 0xFFFF_FFFF,
            uid: st.uid(),
            gid: st.gid(),
            size: st.size() & 0xFFFF_FFFF,
        }
    }

    #[test]
    fn files_of_one_directory_share_a_walk_and_directories_are_made_like_git() {
        let fx = Fx::new();
        let names = ["a/b/one", "a/b/two", "a/c/three", "a/four", "five"];
        let s = Dir::open(&fx.src).unwrap();
        let d = Dir::open(&fx.dst).unwrap();
        let (mut sw, mut dw) = (DirWalk::new(), DirWalk::new());
        let opts = CloneOpts {
            dir_mode: 0o777,
            trust: None,
        };
        for n in names {
            let bytes = format!("content of {n}\n").into_bytes();
            write(&fx.src, n, &bytes, 0o644);
            let e = expect_for(&bytes, false);
            let done =
                clone_file_walked(&mut sw, &s, Path::new(n), &mut dw, &d, &e, &opts).unwrap();
            assert!(!done.by_stat);
            assert_eq!(fs::read(fx.dst.join(n)).unwrap(), bytes);
        }
        assert_eq!(
            dw.created(),
            [
                PathBuf::from("a"),
                PathBuf::from("a/b"),
                PathBuf::from("a/c")
            ]
        );
        // As `mkdir(2)` with 0777 under the umask, not the primitive's 0700.
        let mut probe = fx.dst.join("probe-dir");
        fs::create_dir(&mut probe).unwrap();
        assert_eq!(
            fs::metadata(fx.dst.join("a/b")).unwrap().mode() & 0o7777,
            fs::metadata(&probe).unwrap().mode() & 0o7777
        );
    }

    #[test]
    fn a_walk_never_follows_a_directory_swapped_for_a_symlink_before_it_is_first_opened() {
        let fx = Fx::new();
        write(&fx.src, "d/one", b"one\n", 0o644);
        let s = Dir::open(&fx.src).unwrap();
        let d = Dir::open(&fx.dst).unwrap();
        let (mut sw, mut dw) = (DirWalk::new(), DirWalk::new());
        let opts = CloneOpts::default();
        let e = expect_for(b"one\n", false);
        clone_file_walked(&mut sw, &s, Path::new("d/one"), &mut dw, &d, &e, &opts).unwrap();
        // Swapped after the walk holds it: later files still use the directory
        // that was checked.
        write(&fx.src, "d/two", b"two\n", 0o644);
        let moved = fx.src.join("d-real");
        fs::rename(fx.src.join("d"), &moved).unwrap();
        symlink(&fx.outside, fx.src.join("d")).unwrap();
        let e2 = expect_for(b"two\n", false);
        clone_file_walked(&mut sw, &s, Path::new("d/two"), &mut dw, &d, &e2, &opts).unwrap();
        // A fresh walk refuses the symlink.
        let mut fresh = DirWalk::new();
        assert_eq!(
            clone_file_walked(&mut fresh, &s, Path::new("d/two"), &mut dw, &d, &e2, &opts)
                .unwrap_err(),
            CloneError::SymlinkRefused
        );
        assert!(tree(&fx.outside).is_empty());
    }

    #[test]
    fn a_matching_stat_skips_the_read_and_any_other_stat_does_not() {
        let fx = Fx::new();
        write(&fx.src, "f", b"real bytes\n", 0o644);
        let s = Dir::open(&fx.src).unwrap();
        let d = Dir::open(&fx.dst).unwrap();
        // A WRONG blob id: only a clone that skipped hashing can succeed.
        let wrong = expect_for(b"other bytes\n", false);
        let wrong = BlobExpect {
            size: b"real bytes\n".len() as u64,
            ..wrong
        };
        let trust = trust_of(&fx.src.join("f"));
        let by = |t: Option<&StatTrust>, name: &str| {
            let _ = name;
            let opts = CloneOpts {
                dir_mode: 0o700,
                trust: t,
            };
            clone_file_walked(
                &mut DirWalk::new(),
                &s,
                Path::new("f"),
                &mut DirWalk::new(),
                &d,
                &wrong,
                &opts,
            )
        };
        assert!(by(Some(&trust), "match").unwrap().by_stat);
        fs::remove_file(fx.dst.join("f")).unwrap();
        // One field off in any way and the file is hashed, and refused.
        for field in 0..7 {
            let mut t = trust;
            match field {
                0 => t.mtime.1 += 1,
                1 => t.ctime.1 += 1,
                2 => t.ino += 1,
                3 => t.dev += 1,
                4 => t.uid += 1,
                5 => t.gid += 1,
                _ => t.size += 1,
            }
            assert_eq!(
                by(Some(&t), "off").unwrap_err(),
                CloneError::ContentMismatch,
                "field {field}"
            );
            assert!(!fx.dst.join("f").exists());
        }
        assert_eq!(by(None, "none").unwrap_err(), CloneError::ContentMismatch);
    }

    #[test]
    fn a_source_written_during_a_trusted_clone_is_hashed_and_its_bytes_are_never_passed_off() {
        let fx = Fx::new();
        write(&fx.src, "f", b"committed\n", 0o644);
        let want = expect_for(b"committed\n", false);
        let trust = trust_of(&fx.src.join("f"));
        let s = Dir::open(&fx.src).unwrap();
        let d = Dir::open(&fx.dst).unwrap();
        let opts = CloneOpts {
            dir_mode: 0o700,
            trust: Some(&trust),
        };
        // The file is rewritten (same size) right after the clone is made.
        let src_path = fx.src.join("f");
        let mut hook = |stage: Stage| {
            if stage == Stage::AfterClone {
                fs::write(&src_path, b"DIRTYDATA\n").unwrap();
            }
        };
        let err = clone_file_with(
            &mut DirWalk::new(),
            &s,
            Path::new("f"),
            &mut DirWalk::new(),
            &d,
            &want,
            &opts,
            &mut hook,
        )
        .unwrap_err();
        // The retry hashed the new bytes, which are not the committed blob.
        assert_eq!(err, CloneError::ContentMismatch);
        assert!(!fx.dst.join("f").exists(), "nothing is left in staging");
    }
}
