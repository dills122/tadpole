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
//! The file hash uses the Git object format (`blob <len>\0` + bytes) so the
//! expectation is the blob id Git already knows. SHA-1 here guards against
//! accidental change, not an adversary able to craft collisions.
//!
//! Nothing here logs or returns file contents.

use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// `CLONE_NOOWNERCOPY` from `<sys/clonefile.h>`: the clone is owned by the caller.
const CLONE_NOOWNERCOPY: u32 = 0x0002;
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
    /// Not a regular file mode with the expected exec bit and no setuid, setgid
    /// or sticky bit.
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
            Self::ModeMismatch => f.write_str("mode differs from the expected blob"),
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

/// Opens (creating at `0700` if absent) destination directory `name` under `parent`.
fn open_dst_dir(parent: RawFd, name: &CStr) -> Result<OwnedFd, CloneError> {
    // SAFETY: valid descriptor and NUL-terminated name.
    if unsafe { libc::mkdirat(parent, name.as_ptr(), 0o700) } != 0 {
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
        Ok(fd) => Ok(fd),
        Err(libc::ELOOP) => Err(CloneError::SymlinkRefused),
        Err(libc::ENOTDIR) => match stat_at(parent, name) {
            Ok(st) if is_kind(&st, libc::S_IFLNK) => Err(CloneError::SymlinkRefused),
            _ => Err(CloneError::Collision(CollisionKind::SameName)),
        },
        Err(e) => Err(io_err(e, "open staging directory")),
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
    let parts = split_rel(rel)?;
    let (name, dirs) = parts.split_last().ok_or(CloneError::InvalidPath)?;

    // Source: walk by descriptor, refusing symlinks.
    hook(Stage::BeforeSrcOpen);
    let mut src_dirs: Vec<OwnedFd> = Vec::new();
    for comp in dirs {
        let parent = src_dirs.last().map_or(src.raw(), |d| d.as_raw_fd());
        let fd = open_src_dir(parent, comp)?;
        src_dirs.push(fd);
    }
    let src_parent = src_dirs.last().map_or(src.raw(), |d| d.as_raw_fd());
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
    hook(Stage::AfterSrcFileOpen);

    // Destination: create and walk staging directories by descriptor.
    let mut dst_dirs: Vec<OwnedFd> = Vec::new();
    for comp in dirs {
        let parent = dst_dirs.last().map_or(dst.raw(), |d| d.as_raw_fd());
        let fd = open_dst_dir(parent, comp)?;
        dst_dirs.push(fd);
    }
    let dst_parent = dst_dirs.last().map_or(dst.raw(), |d| d.as_raw_fd());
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
    if staged_st.st_size as u64 != expect.size
        || !content_matches(File::from(staged), expect).inspect_err(|_| unlink(dst_parent, name))?
    {
        unlink(dst_parent, name);
        return Err(CloneError::ContentMismatch);
    }
    Ok(Cloned {
        rel: rel.to_path_buf(),
        bytes: expect.size,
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
}
