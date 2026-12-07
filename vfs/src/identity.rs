//! V.2 prototype: restart-stable identity for the passthrough server.
//!
//! Three pieces, all on disk in one private "state directory" that is never
//! inside an exported source tree:
//!
//! * `key`: 32 random bytes, the per-export HMAC key. Created once.
//! * `journal`: an append-only log of the logical-id table (id to view, parent,
//!   relative path and identity stamp). Every id is in the journal before any
//!   reply that carries it is sent.
//! * the handle format: `version(1) || view-id(2) || logical-id(8) || tag(16)`,
//!   where `tag` is HMAC-SHA256 over the same fields plus the identity stamp
//!   (inode, size, mtime, ctime, type) that the table holds for that id.
//!
//! See docs/gates/evidence/v2-prototype.md for the scheme, failure modes and
//! what is not covered. This is a prototype: no fsync, no compaction.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

pub const HANDLE_VERSION: u8 = 1;
pub const TAG_LEN: usize = 16;
/// Length of every handle this server issues.
pub const HANDLE_LEN: usize = 1 + 2 + 8 + TAG_LEN;
/// View id used in the handle of the synthetic export root.
pub const ROOT_VID: u16 = 0xFFFF;

const JOURNAL_MAGIC: &[u8; 4] = b"TPJ1";
const CHK_LEN: usize = 4;
/// A record body larger than this is treated as corruption.
const MAX_BODY: usize = 1 << 20;

type HmacSha256 = Hmac<Sha256>;

/// What identifies one file's content and place, for the pinned-source check.
/// Everything here must be unchanged for a handle to keep resolving.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Stamp {
    pub ino: u64,
    pub size: u64,
    pub mtime_s: i64,
    pub mtime_ns: u32,
    pub ctime_s: i64,
    pub ctime_ns: u32,
    /// `st_mode >> 12` (the file type nibble).
    pub ftype: u8,
}

impl Stamp {
    pub fn from_md(md: &std::fs::Metadata) -> Stamp {
        if md.is_dir() {
            // A directory's identity is its inode. Its size and times change
            // whenever an entry is added or removed, and its listing is always
            // read live, so they are not part of what a handle vouches for.
            return Stamp {
                ino: md.ino(),
                ftype: ((md.mode() >> 12) & 0xf) as u8,
                ..Stamp::default()
            };
        }
        Stamp {
            ino: md.ino(),
            size: md.size(),
            mtime_s: md.mtime(),
            mtime_ns: md.mtime_nsec() as u32,
            ctime_s: md.ctime(),
            ctime_ns: md.ctime_nsec() as u32,
            ftype: ((md.mode() >> 12) & 0xf) as u8,
        }
    }

    /// Stamp of a synthetic file: identity is a hash of its content.
    pub fn synthetic(content: &[u8]) -> Stamp {
        let h = Sha256::digest(content);
        Stamp {
            ino: u64::from_le_bytes(h[..8].try_into().unwrap()),
            size: content.len() as u64,
            ftype: 8, // regular
            ..Stamp::default()
        }
    }

    fn encode(&self, w: &mut Vec<u8>) {
        w.extend_from_slice(&self.ino.to_le_bytes());
        w.extend_from_slice(&self.size.to_le_bytes());
        w.extend_from_slice(&self.mtime_s.to_le_bytes());
        w.extend_from_slice(&self.mtime_ns.to_le_bytes());
        w.extend_from_slice(&self.ctime_s.to_le_bytes());
        w.extend_from_slice(&self.ctime_ns.to_le_bytes());
        w.push(self.ftype);
    }

    fn decode(r: &mut Reader) -> Option<Stamp> {
        Some(Stamp {
            ino: r.u64()?,
            size: r.u64()?,
            mtime_s: r.u64()? as i64,
            mtime_ns: r.u32()?,
            ctime_s: r.u64()? as i64,
            ctime_ns: r.u32()?,
            ftype: r.u8()?,
        })
    }
}

/// One row of the logical-id table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rec {
    pub id: u64,
    pub vid: u16,
    pub parent: u64,
    /// 0 = directory, 1 = anything else.
    pub kind: u8,
    /// `st_dev` when the row was written. Informational: macOS may renumber
    /// devices across reboots, so it is never part of identity.
    pub dev: u64,
    pub stamp: Stamp,
    /// Path relative to the view's source root, raw bytes, no leading slash.
    pub path: Vec<u8>,
}

/// A view as the journal knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewRec {
    pub vid: u16,
    pub name: Vec<u8>,
    pub src: Vec<u8>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        Some(self.take(n)?.to_vec())
    }
}

fn put_bytes(w: &mut Vec<u8>, b: &[u8]) {
    w.extend_from_slice(&(b.len() as u32).to_le_bytes());
    w.extend_from_slice(b);
}

/// Frames a record body: `len(4) || body || sha256(body)[..4]`.
fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4 + CHK_LEN);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&Sha256::digest(body)[..CHK_LEN]);
    out
}

fn header_body(key_fp: &[u8; 8], created_s: i64, created_ns: u32) -> Vec<u8> {
    let mut b = vec![b'H'];
    b.extend_from_slice(JOURNAL_MAGIC);
    b.push(HANDLE_VERSION);
    b.extend_from_slice(key_fp);
    b.extend_from_slice(&created_s.to_le_bytes());
    b.extend_from_slice(&created_ns.to_le_bytes());
    b
}

fn view_body(v: &ViewRec) -> Vec<u8> {
    let mut b = vec![b'V'];
    b.extend_from_slice(&v.vid.to_le_bytes());
    put_bytes(&mut b, &v.name);
    put_bytes(&mut b, &v.src);
    b
}

fn rec_body(r: &Rec) -> Vec<u8> {
    let mut b = vec![b'N'];
    b.extend_from_slice(&r.id.to_le_bytes());
    b.extend_from_slice(&r.vid.to_le_bytes());
    b.extend_from_slice(&r.parent.to_le_bytes());
    b.push(r.kind);
    b.extend_from_slice(&r.dev.to_le_bytes());
    r.stamp.encode(&mut b);
    put_bytes(&mut b, &r.path);
    b
}

/// The per-export HMAC key, with the keyed state precomputed.
#[derive(Clone)]
pub struct Key {
    mac: HmacSha256,
    fp: [u8; 8],
}

impl Key {
    pub fn from_bytes(k: &[u8; 32]) -> Key {
        let mut fp = [0u8; 8];
        fp.copy_from_slice(&Sha256::digest(k)[..8]);
        Key {
            mac: HmacSha256::new_from_slice(k).expect("hmac accepts any key length"),
            fp,
        }
    }

    fn mac_for(&self, vid: u16, id: u64, stamp: &Stamp) -> HmacSha256 {
        let mut m = self.mac.clone();
        let mut b = Vec::with_capacity(64);
        b.push(HANDLE_VERSION);
        b.extend_from_slice(&vid.to_be_bytes());
        b.extend_from_slice(&id.to_be_bytes());
        stamp.encode(&mut b);
        m.update(&b);
        m
    }

    /// Builds the handle for `(vid, id)` whose table stamp is `stamp`.
    pub fn issue(&self, vid: u16, id: u64, stamp: &Stamp) -> Vec<u8> {
        let tag = self.mac_for(vid, id, stamp).finalize().into_bytes();
        let mut h = Vec::with_capacity(HANDLE_LEN);
        h.push(HANDLE_VERSION);
        h.extend_from_slice(&vid.to_be_bytes());
        h.extend_from_slice(&id.to_be_bytes());
        h.extend_from_slice(&tag[..TAG_LEN]);
        h
    }

    /// Splits a handle into `(vid, id, tag)`. `None` if it is not one of ours
    /// in shape (length or version).
    pub fn parse(h: &[u8]) -> Option<(u16, u64, &[u8])> {
        if h.len() != HANDLE_LEN || h[0] != HANDLE_VERSION {
            return None;
        }
        let vid = u16::from_be_bytes([h[1], h[2]]);
        let id = u64::from_be_bytes(h[3..11].try_into().unwrap());
        Some((vid, id, &h[11..]))
    }

    /// Constant-time tag check against the table's stamp.
    pub fn verify(&self, vid: u16, id: u64, stamp: &Stamp, tag: &[u8]) -> bool {
        self.mac_for(vid, id, stamp)
            .verify_truncated_left(tag)
            .is_ok()
    }
}

/// Why a state directory or an export was refused.
#[derive(Debug)]
pub enum ExportError {
    /// The source root cannot be pinned (symlink, not a directory, not APFS or
    /// HFS+, unreadable).
    UnsupportedRoot {
        path: PathBuf,
        reason: String,
    },
    /// The state directory or a git dir is inside an exported source: writing
    /// it would mutate a pinned source.
    InsideSource {
        path: PathBuf,
        src: PathBuf,
    },
    /// Another process holds the state directory.
    StateInUse(PathBuf),
    /// The state directory is unusable (wrong owner or mode, bad key file, a
    /// journal that belongs to another key).
    StateInvalid(String),
    Io(std::io::Error),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::UnsupportedRoot { path, reason } => {
                write!(f, "unsupported export root {}: {reason}", path.display())
            }
            ExportError::InsideSource { path, src } => write!(
                f,
                "{} is inside the pinned source {}",
                path.display(),
                src.display()
            ),
            ExportError::StateInUse(p) => write!(f, "state directory {} is in use", p.display()),
            ExportError::StateInvalid(s) => write!(f, "invalid state directory: {s}"),
            ExportError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

/// What opening the state directory found. For the evidence file.
#[derive(Clone, Debug, Default)]
pub struct Recovery {
    /// True when there was no usable journal and a new one was started.
    pub fresh: bool,
    /// True when the key was replaced (the journal was missing but a key was
    /// present). Every handle issued under the old key is dead.
    pub key_rotated: bool,
    pub recs_loaded: usize,
    /// Bytes cut from the journal tail because a record was torn or failed its
    /// checksum.
    pub torn_tail_bytes: u64,
    pub load_micros: u64,
    /// Rows whose recorded `st_dev` differs from the view root's current one
    /// (macOS may renumber devices across reboots). Informational.
    pub dev_changed_recs: usize,
}

/// The opened state directory.
pub struct Persisted {
    pub key: Key,
    pub created: (i64, u32),
    pub views: Vec<ViewRec>,
    pub recs: Vec<Rec>,
    pub journal: Journal,
    pub recovery: Recovery,
    pub dir: PathBuf,
}

/// Append handle on the journal. Holds an exclusive `flock` for its lifetime,
/// so two servers cannot share one state directory; the lock dies with the
/// process, including on SIGKILL.
pub struct Journal {
    file: File,
}

impl Journal {
    pub fn append_rec(&mut self, r: &Rec) -> std::io::Result<()> {
        self.file.write_all(&frame(&rec_body(r)))
    }
    pub fn append_view(&mut self, v: &ViewRec) -> std::io::Result<()> {
        self.file.write_all(&frame(&view_body(v)))
    }
}

fn now() -> (i64, u32) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (d.as_secs() as i64, d.subsec_nanos())
}

fn random32() -> [u8; 32] {
    let mut k = [0u8; 32];
    crate::random_bytes(&mut k);
    k
}

fn check_private(dir: &Path) -> Result<(), ExportError> {
    let md = std::fs::symlink_metadata(dir)?;
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    if !md.is_dir() || md.uid() != uid || md.permissions().mode() & 0o077 != 0 {
        return Err(ExportError::StateInvalid(format!(
            "{} must be a directory owned by the server user with mode 0700",
            dir.display()
        )));
    }
    Ok(())
}

fn write_key_file(path: &Path, k: &[u8; 32]) -> Result<(), ExportError> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(k)?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Opens (or creates) the state directory `dir`.
pub fn open_state(dir: &Path) -> Result<Persisted, ExportError> {
    let t0 = std::time::Instant::now();
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let dir = std::fs::canonicalize(dir)?;
    check_private(&dir)?;

    let key_path = dir.join("key");
    let jpath = dir.join("journal");

    // Open the journal first and take the lock, so the key is never rewritten
    // under a live server.
    let mut jf = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&jpath)?;
    // SAFETY: valid fd.
    if unsafe {
        libc::flock(
            std::os::fd::AsRawFd::as_raw_fd(&jf),
            libc::LOCK_EX | libc::LOCK_NB,
        )
    } != 0
    {
        return Err(ExportError::StateInUse(dir));
    }
    let mut buf = Vec::new();
    jf.read_to_end(&mut buf)?;

    let mut recovery = Recovery::default();
    let mut key_existed = true;
    let key_bytes: [u8; 32] = match std::fs::read(&key_path) {
        Ok(b) => b
            .try_into()
            .map_err(|_| ExportError::StateInvalid("key file is not 32 bytes".into()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            key_existed = false;
            let k = random32();
            write_key_file(&key_path, &k)?;
            k
        }
        Err(e) => return Err(e.into()),
    };
    let mut key = Key::from_bytes(&key_bytes);
    let mut created = now();
    let mut views: Vec<ViewRec> = Vec::new();
    let mut recs: HashMap<u64, Rec> = HashMap::new();
    let mut order: Vec<u64> = Vec::new();

    // Parse. `good` is the byte length of the valid prefix.
    let mut good = 0usize;
    let mut header_ok = false;
    let mut at = 0usize;
    while at + 4 <= buf.len() {
        let n = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
        if n == 0 || n > MAX_BODY || at + 4 + n + CHK_LEN > buf.len() {
            break;
        }
        let body = &buf[at + 4..at + 4 + n];
        if Sha256::digest(body)[..CHK_LEN] != buf[at + 4 + n..at + 4 + n + CHK_LEN] {
            break;
        }
        let mut r = Reader { b: body, at: 1 };
        let ok = match body[0] {
            b'H' if !header_ok => {
                let m = r.take(4);
                let v = r.u8();
                let fp = r.take(8);
                let cs = r.u64();
                let cn = r.u32();
                match (m, v, fp, cs, cn) {
                    (Some(m), Some(HANDLE_VERSION), Some(fp), Some(cs), Some(cn))
                        if m == JOURNAL_MAGIC =>
                    {
                        if fp != key.fp {
                            return Err(ExportError::StateInvalid(
                                "journal belongs to a different key; remove the state directory to start over"
                                    .into(),
                            ));
                        }
                        created = (cs as i64, cn);
                        header_ok = true;
                        true
                    }
                    _ => false,
                }
            }
            b'V' if header_ok => match (r.u16(), r.bytes(), r.bytes()) {
                (Some(vid), Some(name), Some(src)) => {
                    views.push(ViewRec { vid, name, src });
                    true
                }
                _ => false,
            },
            b'N' if header_ok => {
                let rec = (|| {
                    Some(Rec {
                        id: r.u64()?,
                        vid: r.u16()?,
                        parent: r.u64()?,
                        kind: r.u8()?,
                        dev: r.u64()?,
                        stamp: Stamp::decode(&mut r)?,
                        path: r.bytes()?,
                    })
                })();
                match rec {
                    Some(rec) => {
                        if !recs.contains_key(&rec.id) {
                            order.push(rec.id);
                        }
                        recs.insert(rec.id, rec);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        };
        if !ok {
            break;
        }
        at += 4 + n + CHK_LEN;
        good = at;
    }

    if !header_ok {
        // No usable journal. Anything after a bad first record is unreadable.
        // If a key already existed it is replaced: ids will restart, and the
        // old key must not be able to vouch for them.
        recovery.fresh = true;
        if key_existed {
            // A key with no usable journal: rotate.
            let k = random32();
            write_key_file(&key_path, &k)?;
            key = Key::from_bytes(&k);
            recovery.key_rotated = true;
        }
        views.clear();
        recs.clear();
        order.clear();
        created = now();
        jf.set_len(0)?;
        jf.seek(SeekFrom::Start(0))?;
        jf.write_all(&frame(&header_body(&key.fp, created.0, created.1)))?;
        good = 0;
    } else if good < buf.len() {
        recovery.torn_tail_bytes = (buf.len() - good) as u64;
        jf.set_len(good as u64)?;
        jf.seek(SeekFrom::Start(good as u64))?;
    } else {
        jf.seek(SeekFrom::End(0))?;
    }
    let _ = good;

    let recs: Vec<Rec> = order.into_iter().filter_map(|i| recs.remove(&i)).collect();
    recovery.recs_loaded = recs.len();
    recovery.load_micros = t0.elapsed().as_micros() as u64;
    Ok(Persisted {
        key,
        created,
        views,
        recs,
        journal: Journal { file: jf },
        recovery,
        dir,
    })
}

/// A state that lives only in memory: a fresh random key, no journal.
pub fn ephemeral_key() -> Key {
    Key::from_bytes(&random32())
}

pub fn now_pair() -> (i64, u32) {
    now()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(n: u64) -> Stamp {
        Stamp {
            ino: n,
            size: 10,
            mtime_s: 5,
            mtime_ns: 6,
            ctime_s: 7,
            ctime_ns: 8,
            ftype: 8,
        }
    }

    #[test]
    fn handle_roundtrip_and_stamp_binding() {
        let k = Key::from_bytes(&[7u8; 32]);
        let h = k.issue(3, 42, &stamp(9));
        assert_eq!(h.len(), HANDLE_LEN);
        let (vid, id, tag) = Key::parse(&h).unwrap();
        assert_eq!((vid, id), (3, 42));
        assert!(k.verify(vid, id, &stamp(9), tag));
        // a different file behind the same id (inode reuse or journal rollback)
        assert!(!k.verify(vid, id, &stamp(10), tag));
        // a different key
        let k2 = Key::from_bytes(&[8u8; 32]);
        assert!(!k2.verify(vid, id, &stamp(9), tag));
        // a tampered id
        assert!(!k.verify(vid, 43, &stamp(9), tag));
        assert!(Key::parse(&h[..26]).is_none());
    }

    #[test]
    fn journal_roundtrip_torn_tail_and_lock() {
        let d = std::env::temp_dir().join(format!("tpv2-id-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let rec = |id: u64| Rec {
            id,
            vid: 1,
            parent: 1,
            kind: 1,
            dev: 5,
            stamp: stamp(id),
            path: format!("a/{id}").into_bytes(),
        };
        {
            let mut p = open_state(&d).unwrap();
            assert!(p.recovery.fresh);
            p.journal
                .append_view(&ViewRec {
                    vid: 1,
                    name: b"v".to_vec(),
                    src: b"/s".to_vec(),
                })
                .unwrap();
            for i in 100..110 {
                p.journal.append_rec(&rec(i)).unwrap();
            }
            // a second opener is refused while the first is alive
            assert!(matches!(open_state(&d), Err(ExportError::StateInUse(_))));
        }
        // simulate a torn final record
        let jp = d.join("journal");
        let len = std::fs::metadata(&jp).unwrap().len();
        let f = OpenOptions::new().write(true).open(&jp).unwrap();
        f.set_len(len - 3).unwrap();
        drop(f);
        let p = open_state(&d).unwrap();
        assert!(!p.recovery.fresh);
        assert_eq!(p.recovery.recs_loaded, 9);
        assert!(p.recovery.torn_tail_bytes > 0);
        assert_eq!(p.views.len(), 1);
        assert_eq!(p.recs[0], rec(100));
        drop(p);
        // a key with no journal rotates the key
        let kb = std::fs::read(d.join("key")).unwrap();
        std::fs::remove_file(&jp).unwrap();
        let p = open_state(&d).unwrap();
        assert!(p.recovery.fresh && p.recovery.key_rotated);
        assert_ne!(std::fs::read(d.join("key")).unwrap(), kb);
        drop(p);
        // a journal from another key is refused
        let kb2 = std::fs::read(d.join("key")).unwrap();
        std::fs::write(d.join("key"), [1u8; 32]).unwrap();
        assert!(matches!(open_state(&d), Err(ExportError::StateInvalid(_))));
        std::fs::write(d.join("key"), kb2).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
