//! Tree walking, the shape hash and the content hash (design 4.1 marker, 4.2 step 7).
//!
//! Both hashes are taken over a **base directory and a list of target directories** relative
//! to it (`node_modules`, `packages/a/node_modules`): the base is a project directory for a
//! source or a worktree, and a seed's `tree/` directory for a seed. The same relative paths
//! therefore hash the same in both places, which is what lets a clone be compared with its
//! seed and a seed with its source.
//!
//! * **Shape**: for every entry, in a fixed order, its relative path, kind, permission bits
//!   and size (a symlink's target instead of a size). No time, no content.
//! * **Content**: the same walk; for every regular file, its path and the SHA-256 of its bytes
//!   (a Merkle-style roll-up). The spike's one accepted flipped bit is exactly what the shape
//!   hash cannot see and this one can.
//!
//! The walk never follows a symlink, never opens anything but regular files (for the content
//! hash), and skips a top-level `.cache` of each target when asked: the seed excludes
//! `node_modules/.cache` (tool caches that may hold absolute paths).

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::hex;

/// The directory name excluded from every seed, directly under a target.
pub const CACHE_DIR: &str = ".cache";

/// What a walk saw that makes a tree unfit to share.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Findings {
    /// Absolute symlinks, symlinks that leave the project, and non-canonical spellings.
    pub unsafe_symlinks: u64,
    /// Regular files with more than one hard link.
    pub hard_links: u64,
    /// Devices, sockets and fifos.
    pub special: u64,
}

/// The result of a shape walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub hash: String,
    /// Entries visited, targets included.
    pub entries: u64,
    /// Sum of the sizes of regular files.
    pub bytes: u64,
    pub findings: Findings,
}

/// One entry handed to a walk's visitor.
pub struct Visit<'a> {
    /// Path relative to the walk's base, for example `node_modules/a/index.js`.
    pub rel: &'a Path,
    pub abs: &'a Path,
    pub meta: &'a Metadata,
}

/// Walks every target under `base`, depth first, children sorted by name bytes. A target that
/// is missing or not a real directory is an error. With `skip_cache`, a directory named
/// [`CACHE_DIR`] directly under a target is not visited.
pub fn walk(
    base: &Path,
    targets: &[String],
    skip_cache: bool,
    f: &mut dyn FnMut(Visit<'_>) -> io::Result<()>,
) -> io::Result<()> {
    for t in targets {
        let abs = base.join(t);
        let meta = fs::symlink_metadata(&abs)?;
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a target is not a real directory",
            ));
        }
        f(Visit {
            rel: Path::new(t),
            abs: &abs,
            meta: &meta,
        })?;
        children(&abs, Path::new(t), skip_cache, true, f)?;
    }
    Ok(())
}

fn children(
    abs: &Path,
    rel: &Path,
    skip_cache: bool,
    is_target: bool,
    f: &mut dyn FnMut(Visit<'_>) -> io::Result<()>,
) -> io::Result<()> {
    let mut names: Vec<_> = fs::read_dir(abs)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<io::Result<_>>()?;
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    for name in names {
        if skip_cache && is_target && name == OsStr::new(CACHE_DIR) {
            continue;
        }
        let child_abs = abs.join(&name);
        let child_rel = rel.join(&name);
        let meta = fs::symlink_metadata(&child_abs)?;
        f(Visit {
            rel: &child_rel,
            abs: &child_abs,
            meta: &meta,
        })?;
        if meta.is_dir() {
            children(&child_abs, &child_rel, skip_cache, false, f)?;
        }
    }
    Ok(())
}

fn kind_byte(m: &Metadata) -> u8 {
    let t = m.file_type();
    if t.is_dir() {
        b'd'
    } else if t.is_file() {
        b'f'
    } else if t.is_symlink() {
        b'l'
    } else {
        b'x'
    }
}

/// `true` when `target` is a relative symlink spelled `..`s then plain names (what npm and
/// yarn write) whose leading `..`s do not climb above the project root. `parent_depth` is the
/// number of components of the link's own directory, relative to the project root (the walk's
/// base for a source, or the seed's `tree/` for a seed: both are project-relative).
pub fn symlink_target_ok(target: &Path, parent_depth: usize) -> bool {
    let Some(t) = target.to_str() else {
        return false;
    };
    if t.is_empty() || t.starts_with('/') {
        return false;
    }
    let (mut ups, mut seen_name) = (0usize, false);
    for c in t.split('/') {
        match c {
            "" | "." => return false,
            ".." if seen_name => return false,
            ".." => ups += 1,
            _ => seen_name = true,
        }
    }
    ups <= parent_depth
}

/// The shape hash of the targets under `base`, with counts and findings.
pub fn shape(base: &Path, targets: &[String], skip_cache: bool) -> io::Result<Shape> {
    let mut h = Sha256::new();
    let (mut entries, mut bytes) = (0u64, 0u64);
    let mut findings = Findings::default();
    walk(base, targets, skip_cache, &mut |v| {
        entries += 1;
        let m = v.meta;
        let kind = kind_byte(m);
        h.update((v.rel.as_os_str().len() as u64).to_le_bytes());
        h.update(v.rel.as_os_str().as_bytes());
        h.update([kind]);
        h.update((m.mode() & 0o7777).to_le_bytes());
        match kind {
            b'f' => {
                bytes += m.len();
                h.update(m.len().to_le_bytes());
                if m.nlink() > 1 {
                    findings.hard_links += 1;
                }
            }
            b'l' => {
                let target = fs::read_link(v.abs)?;
                h.update((target.as_os_str().len() as u64).to_le_bytes());
                h.update(target.as_os_str().as_bytes());
                // The link's directory is one component shorter than the link's own path.
                let depth = v.rel.components().count().saturating_sub(1);
                if !symlink_target_ok(&target, depth) {
                    findings.unsafe_symlinks += 1;
                }
            }
            b'd' => {}
            _ => findings.special += 1,
        }
        Ok(())
    })?;
    Ok(Shape {
        hash: hex(&h.finalize()),
        entries,
        bytes,
        findings,
    })
}

/// The content hash: path and SHA-256 of the bytes of every regular file, in walk order.
pub fn content(base: &Path, targets: &[String], skip_cache: bool) -> io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 << 10];
    walk(base, targets, skip_cache, &mut |v| {
        if !v.meta.file_type().is_file() {
            return Ok(());
        }
        let mut file_hash = Sha256::new();
        let mut f = File::open(v.abs)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file_hash.update(&buf[..n]);
        }
        h.update((v.rel.as_os_str().len() as u64).to_le_bytes());
        h.update(v.rel.as_os_str().as_bytes());
        h.update(file_hash.finalize());
        Ok(())
    })?;
    Ok(hex(&h.finalize()))
}

/// The names of the top-level dot entries directly under `dir`, sorted.
pub fn dot_entries(dir: &Path) -> io::Result<Vec<String>> {
    let mut v: Vec<String> = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|n| n.starts_with('.'))
        .collect();
    v.sort();
    Ok(v)
}

/// A fingerprint of one target: path, kind, size, inode and modification time of every
/// entry. Unlike the shape it changes when a file is replaced or written in place, even to
/// the same size, so it is the "nothing touched this since we published it" test for
/// rollback and for the check-did-not-write test. Metadata only; no content is read.
pub fn fingerprint(base: &Path, rel: &str) -> io::Result<String> {
    let mut h = Sha256::new();
    walk(base, &[rel.to_string()], false, &mut |v| {
        h.update((v.rel.as_os_str().len() as u64).to_le_bytes());
        h.update(v.rel.as_os_str().as_bytes());
        h.update([kind_byte(v.meta)]);
        h.update(v.meta.len().to_le_bytes());
        h.update(v.meta.ino().to_le_bytes());
        h.update(v.meta.mtime().to_le_bytes());
        h.update(v.meta.mtime_nsec().to_le_bytes());
        Ok(())
    })?;
    Ok(hex(&h.finalize()))
}

/// The shape of each target on its own, and one hash over all of them.
///
/// The per-target hashes are what lets one published directory be compared with its seed
/// (the path is part of each hash, so a target hashes the same under any base).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shapes {
    pub per_target: std::collections::BTreeMap<String, String>,
    /// SHA-256 over the per-target hashes in order, lowercase hex.
    pub combined: String,
    pub entries: u64,
    pub bytes: u64,
    pub findings: Findings,
}

/// [`shape`] for each target separately, combined.
pub fn shapes(base: &Path, targets: &[String], skip_cache: bool) -> io::Result<Shapes> {
    let mut per_target = std::collections::BTreeMap::new();
    let mut all = Sha256::new();
    let (mut entries, mut bytes) = (0u64, 0u64);
    let mut findings = Findings::default();
    for t in targets {
        let s = shape(base, std::slice::from_ref(t), skip_cache)?;
        all.update((t.len() as u64).to_le_bytes());
        all.update(t.as_bytes());
        all.update(s.hash.as_bytes());
        entries += s.entries;
        bytes += s.bytes;
        findings.unsafe_symlinks += s.findings.unsafe_symlinks;
        findings.hard_links += s.findings.hard_links;
        findings.special += s.findings.special;
        per_target.insert(t.clone(), s.hash);
    }
    Ok(Shapes {
        per_target,
        combined: hex(&all.finalize()),
        entries,
        bytes,
        findings,
    })
}
