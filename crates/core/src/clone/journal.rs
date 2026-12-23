//! The file journal and operation records of one repository (item E21).
//!
//! # Authority (answers U10)
//!
//! `<common>/tadpole/journal.log` and `<common>/tadpole/ops/<op id>` are the
//! authority for every operation the shim or the library runs, with or without
//! the daemon. The daemon's SQLite `journal` table is a **mirror**: it copies
//! entries in file order, keyed by operation id, and is never read to decide
//! what an interrupted operation did. [`FileJournal::entries`] is the mirror's
//! source. The mirror itself belongs to items 2.1, 1.11 and 2.8.
//!
//! # What is on disk
//!
//! - The journal: one `op_id TAB step TAB state` line per entry, appended under
//!   an exclusive `flock` and flushed before `append` returns. An `Intent` is on
//!   disk before the step it announces runs.
//! - The op record `ops/<op id>`: the operation's worktree, staging directory,
//!   kind (`create` or `reshare`) and the relative paths of its files. It
//!   exists from before registration until the operation ends, so an operation
//!   with a record is unfinished by definition. It is written to a temporary
//!   name, flushed, renamed into place and the directory flushed.
//!
//! # Guarantees, stated separately
//!
//! **Process crash** (kill, panic, `SIGKILL`; the machine keeps running). Every
//! acknowledged entry is in the kernel's file cache and survives. An entry cut
//! by the crash is a torn tail: [`FileJournal::entries`] ignores it and the
//! next `append` removes it. Damage anywhere else is an error, never guessed
//! at. A record that cannot be parsed is `Unknown`, never dropped.
//!
//! **Power loss or kernel panic.** Journal entries, op records, the managed
//! marker and the directory entries that name them are flushed with
//! `F_FULLFSYNC` (the plain `fsync` of macOS does not reach stable storage).
//! After power loss an acknowledged entry is on disk; an entry whose `append`
//! never returned may be absent or torn. [unverified]: no test cuts power, and
//! the guarantee is only as good as the drive honouring `F_FULLFSYNC`.
//!
//! **Full volume.** A failed append reports `NoSpace`, removes its own partial
//! line when it can, and otherwise leaves a torn tail the next append repairs.
//!
//! # Recovery rule
//!
//! An operation is complete only when its last entry is the `Done` of a
//! terminal step (`finish`, `release`, `verify`). A step `Done` with no next
//! `Intent` means the process died between steps, and the operation is
//! unfinished.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::backend::JournalReader;
use crate::clone::backend::canon;
use crate::types::{BackendError, CommitId, JournalEntry, JournalState, OpId, RecoveryReport};

static OP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `<common>/tadpole`, invisible to Git.
pub(crate) fn state_dir(common: &Path) -> PathBuf {
    common.join("tadpole")
}

/// The append-only, file-backed journal of one repository
/// (`<common>/tadpole/journal.log`): one `op_id TAB step TAB state` line per
/// entry. Ids, step names and states only.
#[derive(Debug, Clone)]
pub struct FileJournal {
    path: PathBuf,
}

impl FileJournal {
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one entry and makes it durable (`F_FULLFSYNC`) before returning,
    /// so an `Intent` is on disk before the step it announces runs. A previous
    /// torn tail (a crash or a full disk left an unterminated line) is removed
    /// first, so the new entry never glues onto it. A full volume is
    /// `BackendError::NoSpace`.
    pub fn append(&self, op: &OpId, step: &str, state: JournalState) -> Result<(), BackendError> {
        let word = match state {
            JournalState::Intent => "intent",
            JournalState::Done => "done",
            JournalState::Undone => "undone",
        };
        let io = |what: &'static str| {
            move |e: io::Error| {
                if is_full(&e) {
                    BackendError::NoSpace
                } else {
                    BackendError::Journal(format!("{what}: {}", e.kind()))
                }
            }
        };
        let line = format!("{op}\t{step}\t{word}\n");
        append_line(&self.path, line.as_bytes(), "journal", "journal-dir")
            .map_err(|(what, e)| io(what)(e))
    }
}

/// Appends one whole `line` to the file at `path` and makes it durable before returning:
/// under an exclusive `flock`, after cutting off a torn tail (an unterminated last line a
/// crash or a full disk left), in one write call, then `F_FULLFSYNC`, and the directory too
/// while the file holds no acknowledged line, so a new file's name survives power loss.
/// `kind` and `dir_kind` label the two flushes for tests. The error names the stage that
/// failed. The journal and the removal path record (`removals.paths`, #512 F6) both append
/// through here.
pub(crate) fn append_line(
    path: &Path,
    line: &[u8],
    kind: &'static str,
    dir_kind: &'static str,
) -> Result<(), (&'static str, io::Error)> {
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .map_err(|e| ("open", e))?;
    // Appenders take turns (and so can repair a torn tail without cutting
    // off each other's entries).
    loop {
        // SAFETY: valid descriptor owned by `f`.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
            break;
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(("lock", e));
        }
    }
    let mut len = f.metadata().map_err(|e| ("stat", e))?.len();
    if len > 0 {
        let mut last = [0u8; 1];
        // `read_at` leaves the append offset alone.
        let got = std::os::unix::fs::FileExt::read_at(&f, &mut last, len - 1)
            .map_err(|e| ("read tail", e))?;
        if got == 1 && last[0] != b'\n' {
            // A crash or a full disk cut the last line. It was never
            // acknowledged: drop it so the new entry starts a clean line.
            let mut all = Vec::new();
            f.read_to_end(&mut all).map_err(|e| ("read", e))?;
            len = all.iter().rposition(|b| *b == b'\n').map_or(0, |p| p + 1) as u64;
            f.set_len(len).map_err(|e| ("repair tail", e))?;
        }
    }
    // Seen under the lock, after any repair: a file with no acknowledged
    // entry may have been created by this very call, by an earlier call that
    // failed, or by a racing first appender. Whichever, nobody has flushed
    // its name yet.
    let was_empty = len == 0;
    // One write call: an entry is whole or absent.
    if let Err(e) = write_line(&mut f, line) {
        // Take the partial line back out if the volume lets us; if not, the
        // next append repairs it.
        let _ = f.set_len(len);
        return Err(("append", e));
    }
    full_sync(&f, kind).map_err(|e| ("sync", e))?;
    if was_empty {
        // The file's own name must survive power loss too.
        sync_parent(path, dir_kind).map_err(|e| ("sync directory", e))?;
    }
    Ok(())
}

impl JournalReader for FileJournal {
    /// All entries, oldest first. The file's lines come after one synthetic
    /// `record` `Intent` entry for each operation record found next to the
    /// journal (`<dir>/ops/<op id>`): a record exists exactly while its
    /// operation is unfinished, so it can never be dropped from view, even when
    /// the journal has no line for it or the record itself is unparsable.
    fn entries(&self) -> Result<Vec<JournalEntry>, BackendError> {
        let mut out = Vec::new();
        if let Some(dir) = self.path.parent() {
            let scan = scan_ops_dir(&dir.join("ops"));
            if scan.unreadable_dir {
                return Err(BackendError::Journal("read: operation records".into()));
            }
            out.extend(scan.records.into_iter().map(|(op_id, _)| JournalEntry {
                op_id,
                step: "record".to_owned(),
                state: JournalState::Intent,
            }));
        }
        out.extend(self.logged()?);
        Ok(out)
    }
}

impl FileJournal {
    /// The acknowledged lines of the file, oldest first, and nothing else: the
    /// source a SQLite mirror copies, by operation id, in file order. A torn
    /// tail is left out; damage elsewhere is an error.
    pub fn logged(&self) -> Result<Vec<JournalEntry>, BackendError> {
        let text = match fs::read(&self.path) {
            Ok(t) => t,
            // No file yet means nothing was ever journaled.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(BackendError::Journal(format!("read: {}", e.kind()))),
        };
        let mut lines: Vec<&[u8]> = text.split(|b| *b == b'\n').collect();
        // The bytes after the last newline are a torn tail (or empty): a crash
        // or a full disk cut the line. It was never acknowledged, so it is
        // dropped.
        lines.pop();
        let mut out = Vec::new();
        for (n, line) in lines.into_iter().enumerate() {
            let bad = || BackendError::Journal(format!("malformed journal line {}", n + 1));
            // Bytes that are not UTF-8 are damage, not a different id.
            let line = std::str::from_utf8(line).map_err(|_| bad())?;
            let mut it = line.split('\t');
            let (Some(op), Some(step), Some(state), None) =
                (it.next(), it.next(), it.next(), it.next())
            else {
                return Err(bad());
            };
            let state = match state {
                "intent" => JournalState::Intent,
                "done" => JournalState::Done,
                "undone" => JournalState::Undone,
                _ => return Err(bad()),
            };
            if op.is_empty() || step.is_empty() {
                return Err(bad());
            }
            out.push(JournalEntry {
                op_id: OpId::new(op),
                step: step.to_owned(),
                state,
            });
        }
        Ok(out)
    }
}

/// A fresh operation id: process id, time and a counter, so two operations never share one.
pub fn new_op_id() -> OpId {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    OpId::new(format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        nanos,
        OP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The name prefix of a record being written (`ops/.tmp-<op id>`). Until it is renamed into
/// place it is not a record: nothing reads it, and recovery removes a dead writer's.
const TMP_PREFIX: &str = ".tmp-";
pub(crate) const TMP_RECORD_PREFIX: &[u8] = TMP_PREFIX.as_bytes();

pub(crate) fn op_record(common: &Path, op: &OpId) -> PathBuf {
    state_dir(common).join("ops").join(op.as_str())
}

/// Where and at what commit a creation builds, for its operation record.
/// Both `None` in a record that does not need them.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Anchors<'a> {
    /// UUID of the volume the worktree's parent is on.
    pub volume_uuid: Option<u128>,
    /// The commit the worktree is registered at.
    pub commit: Option<&'a CommitId>,
}

/// `worktree NUL <path> NUL staging NUL <path> NUL kind NUL create|reshare NUL`,
/// then `volume_uuid NUL <32 hex digits> NUL` when the caller knows the volume
/// of the worktree's parent (#510, #935), then any `file NUL <relative path> NUL` pairs
/// a re-share batch adds. Written
/// to a temporary name, synced and renamed into place, so a reader sees the old
/// record or the new one and never half of one.
pub(crate) fn write_op_record(
    common: &Path,
    op: &OpId,
    wt: &Path,
    staging: &Path,
    kind: &str,
    files: &[&Path],
    about: Anchors<'_>,
) -> Result<(), BackendError> {
    let Anchors {
        volume_uuid,
        commit,
    } = about;
    let mut bytes = Vec::new();
    let mut put = |k: &str, v: &[u8]| {
        bytes.extend_from_slice(k.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(v);
        bytes.push(0);
    };
    put("worktree", wt.as_os_str().as_bytes());
    put("staging", staging.as_os_str().as_bytes());
    put("kind", kind.as_bytes());
    if let Some(id) = volume_uuid {
        put("volume_uuid", format!("{id:032x}").as_bytes());
    }
    if let Some(c) = commit {
        put("commit", c.as_str().as_bytes());
    }
    for f in files {
        put("file", f.as_os_str().as_bytes());
    }
    let io = |e: io::Error| {
        if is_full(&e) {
            BackendError::NoSpace
        } else {
            BackendError::Io {
                kind: e.kind(),
                context: "write operation record".into(),
            }
        }
    };
    #[cfg(test)]
    if seam::next_record_fault() {
        return Err(io(io::Error::from_raw_os_error(libc::ENOSPC)));
    }
    let dir = state_dir(common).join("ops");
    let tmp = dir.join(format!("{}{op}", TMP_PREFIX));
    let target = op_record(common, op);
    let result = File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(&bytes)?;
            full_sync(&f, "op-record")
        })
        .and_then(|()| fs::rename(&tmp, &target))
        // The new name must survive power loss too.
        .and_then(|()| sync_parent(&target, "ops-dir"));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(io)
}

/// Removes the record: the operation is over. The removal is flushed, so a
/// finished operation does not reappear as unfinished after power loss.
pub(crate) fn remove_op_record(common: &Path, op: &OpId) -> io::Result<()> {
    let target = op_record(common, op);
    fs::remove_file(&target)?;
    sync_parent(&target, "ops-dir")
}

/// `<common>/tadpole/failures/<op id>`: why an operation stopped, in words.
/// Diagnostic only. Nothing reads it to decide what to do; a missing or odd
/// file changes nothing. It is written when an operation fails after it
/// registered a worktree and removed when recovery settles the operation.
pub(crate) fn failure_path(common: &Path, op: &OpId) -> PathBuf {
    state_dir(common).join("failures").join(op.as_str())
}

/// Longest cause kept, in bytes.
const CAUSE_MAX: usize = 800;

/// Best effort: a cause that cannot be written is not worth failing for.
pub(crate) fn write_failure_cause(common: &Path, op: &OpId, cause: &str) {
    let path = failure_path(common, op);
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    let clean: String = cause
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut end = clean.len().min(CAUSE_MAX);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    let _ = fs::write(path, clean[..end].trim());
}

/// The cause recorded for `op`, if any.
pub fn read_failure_cause(common: &Path, op: &OpId) -> Option<String> {
    let text = fs::read_to_string(failure_path(common, op)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn remove_failure_cause(common: &Path, op: &OpId) {
    let _ = fs::remove_file(failure_path(common, op));
}

/// Creates `<common>/tadpole/ops` and flushes the new directories' names.
pub(crate) fn ensure_state_dirs(common: &Path) -> io::Result<()> {
    let ops = state_dir(common).join("ops");
    if ops.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(&ops)?;
    sync_parent(&ops, "state-dir")?;
    sync_parent(&state_dir(common), "state-dir")
}

/// Writes `bytes` to `path` and flushes the file and its directory entry.
pub(crate) fn write_durable(path: &Path, bytes: &[u8], kind: &'static str) -> io::Result<()> {
    let mut f = File::create(path)?;
    f.write_all(bytes)?;
    full_sync(&f, kind)?;
    sync_parent(path, "marker-dir")
}

/// What an operation record says about its operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpRecord {
    pub worktree: PathBuf,
    pub staging: PathBuf,
    /// `create` or `reshare`.
    pub kind: String,
    /// Relative paths of the files the operation works on.
    pub files: Vec<PathBuf>,
    /// UUID of the volume the worktree's parent was on when the operation
    /// started (its nearest existing ancestor's, when the parent did not exist
    /// yet). `None` when it could not be read, and in a record an older build
    /// wrote: those name at most a device number, which macOS does not keep
    /// across a remount and hands to other volumes (#935), so it is dropped.
    pub volume_uuid: Option<u128>,
    /// The commit a creation registers its worktree at, so recovery can tell
    /// that the worktree's `HEAD` moved since (a commit made in it, #629).
    /// `None` in a record an older build wrote.
    pub commit: Option<CommitId>,
}

/// A record found on disk. `Unknown` is a record that is unreadable or does not
/// parse: it is never dropped, because it may belong to a half-built worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecordState {
    Known(OpRecord),
    Unknown,
}

/// Every operation record of one repository.
#[derive(Debug, Default)]
pub(crate) struct OpScan {
    pub records: Vec<(OpId, RecordState)>,
    /// The directory itself could not be listed.
    pub unreadable_dir: bool,
}

impl OpScan {
    /// Canonical worktree paths of the operations that have not finished.
    pub(crate) fn busy_paths(&self) -> HashSet<PathBuf> {
        self.records
            .iter()
            .filter_map(|(_, r)| match r {
                RecordState::Known(r) => Some(canon(&r.worktree)),
                RecordState::Unknown => None,
            })
            .collect()
    }

    /// Some operation cannot be tied to a worktree.
    pub(crate) fn has_unknown(&self) -> bool {
        self.unreadable_dir || self.records.iter().any(|(_, r)| *r == RecordState::Unknown)
    }
}

pub(crate) fn parse_op_record(bytes: &[u8]) -> Option<OpRecord> {
    // `key NUL value NUL` pairs, nothing after the last NUL.
    let body = bytes.strip_suffix(&[0])?;
    let mut fields = body.split(|b| *b == 0);
    let (mut wt, mut staging, mut kind, mut commit) = (None, None, None, None);
    let (mut device, mut volume_uuid) = (None, None);
    let mut files = Vec::new();
    while let Some(k) = fields.next() {
        let v = fields.next()?;
        let p = || PathBuf::from(OsString::from_vec(v.to_vec()));
        match k {
            b"worktree" if wt.is_none() => wt = Some(p()),
            b"staging" if staging.is_none() => staging = Some(p()),
            b"kind" if kind.is_none() => kind = Some(String::from_utf8(v.to_vec()).ok()?),
            // An older build's device number: checked for shape, never used.
            b"volume" if device.is_none() => {
                device = Some(std::str::from_utf8(v).ok()?.parse::<u64>().ok()?);
            }
            b"volume_uuid" if volume_uuid.is_none() => {
                if v.len() != 32 || !v.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                let id = u128::from_str_radix(std::str::from_utf8(v).ok()?, 16).ok()?;
                if id == 0 {
                    return None;
                }
                volume_uuid = Some(id);
            }
            b"commit" if commit.is_none() => {
                let hex = std::str::from_utf8(v).ok()?;
                if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                commit = Some(CommitId::new(hex));
            }
            b"file" if !v.is_empty() => files.push(p()),
            _ => return None,
        }
    }
    let (worktree, staging, kind) = (wt?, staging?, kind?);
    if !worktree.is_absolute() || !matches!(kind.as_str(), "create" | "reshare") {
        return None;
    }
    Some(OpRecord {
        worktree,
        staging,
        kind,
        files,
        volume_uuid,
        commit,
    })
}

/// Reads one record file.
pub(crate) fn read_op_record(path: &Path) -> RecordState {
    match fs::read(path).ok().as_deref().and_then(parse_op_record) {
        Some(r) => RecordState::Known(r),
        None => RecordState::Unknown,
    }
}

/// Lists and reads every operation record. Nothing is dropped.
pub(crate) fn scan_op_records(common: &Path) -> OpScan {
    scan_ops_dir(&state_dir(common).join("ops"))
}

fn scan_ops_dir(dir: &Path) -> OpScan {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return OpScan::default(),
        Err(_) => {
            return OpScan {
                records: Vec::new(),
                unreadable_dir: true,
            }
        }
    };
    let mut scan = OpScan::default();
    for e in rd {
        let Ok(e) = e else {
            scan.unreadable_dir = true;
            continue;
        };
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            // A name that is not an operation id: still an operation we cannot read.
            scan.records
                .push((OpId::new(name.to_string_lossy()), RecordState::Unknown));
            continue;
        };
        if name.as_bytes().starts_with(TMP_RECORD_PREFIX) {
            continue;
        }
        scan.records
            .push((OpId::new(name), read_op_record(&e.path())));
    }
    scan.records.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    scan
}

/// Steps after which an operation is over. Any other step ending in `Done`
/// has a next step that has not been announced.
const TERMINAL_STEPS: [&str; 3] = ["finish", "release", "verify"];

/// Classifies every operation in `entries`. Complete only if its last entry is
/// the `Done` of a terminal step and no step is left at `Intent`; rolled back
/// only if nothing but `Undone` remains. Everything else, including a step
/// `Done` with no next `Intent`, needs attention.
pub(crate) fn classify(entries: &[JournalEntry]) -> RecoveryReport {
    let mut order: Vec<&OpId> = Vec::new();
    let mut ops: HashMap<&OpId, (HashMap<&str, JournalState>, &JournalEntry)> = HashMap::new();
    for e in entries {
        match ops.get_mut(&e.op_id) {
            Some((steps, last)) => {
                steps.insert(e.step.as_str(), e.state);
                *last = e;
            }
            None => {
                order.push(&e.op_id);
                ops.insert(&e.op_id, (HashMap::from([(e.step.as_str(), e.state)]), e));
            }
        }
    }
    let mut report = RecoveryReport::default();
    for op in order {
        let (steps, last) = &ops[op];
        let has = |s| steps.values().any(|v| *v == s);
        let terminal =
            last.state == JournalState::Done && TERMINAL_STEPS.contains(&last.step.as_str());
        if has(JournalState::Intent) || (has(JournalState::Done) && has(JournalState::Undone)) {
            report.needs_attention.push(op.clone());
        } else if has(JournalState::Done) {
            if terminal {
                report.completed.push(op.clone());
            } else {
                report.needs_attention.push(op.clone());
            }
        } else {
            report.rolled_back.push(op.clone());
        }
    }
    report
}

/// Flushes `f` to stable storage. On macOS `fsync` only reaches the drive's
/// cache; `F_FULLFSYNC` asks the drive to write through. `kind` labels the call
/// for tests.
pub(crate) fn full_sync(f: &File, kind: &'static str) -> io::Result<()> {
    #[cfg(test)]
    seam::note_sync(kind);
    #[cfg(not(test))]
    let _ = kind;
    let fd = f.as_raw_fd();
    loop {
        // SAFETY: valid descriptor owned by `f`.
        if unsafe { libc::fcntl(fd, libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) => continue,
            // A volume that cannot write through: the best there is.
            Some(libc::ENOTSUP | libc::ENOTTY | libc::EINVAL | libc::ENODEV) => {
                // SAFETY: as above.
                return if unsafe { libc::fsync(fd) } == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                };
            }
            _ => return Err(e),
        }
    }
}

/// Flushes the directory `dir` itself (the names inside it) to stable storage, with the
/// same `F_FULLFSYNC` the journal uses. `create_dir_all` alone does not make a new
/// directory's name survive power loss: the directory that holds it must be flushed.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    full_sync(&File::open(dir)?, "dir")
}

/// Flushes the directory that holds `path`, so the name survives power loss.
fn sync_parent(path: &Path, kind: &'static str) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    full_sync(&File::open(dir)?, kind)
}

fn is_full(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT))
}

fn write_line(f: &mut File, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if let Some(partial) = seam::next_fault() {
        f.write_all(&bytes[..partial.min(bytes.len())])?;
        return Err(io::Error::from_raw_os_error(libc::ENOSPC));
    }
    f.write_all(bytes)
}

/// Test seams, per thread so parallel tests do not see each other.
#[cfg(test)]
pub(crate) mod seam {
    use std::cell::{Cell, RefCell};

    thread_local! {
        static SYNCS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        static FAULT: Cell<Option<(u32, usize)>> = const { Cell::new(None) };
        static RECORD_FAULT: Cell<Option<u32>> = const { Cell::new(None) };
    }

    /// After `skip` more op-record writes on this thread, the next one fails
    /// with `ENOSPC`.
    pub(crate) fn fail_record_write(skip: u32) {
        RECORD_FAULT.with(|f| f.set(Some(skip)));
    }

    pub(super) fn next_record_fault() -> bool {
        RECORD_FAULT.with(|f| match f.get() {
            Some(0) => {
                f.set(None);
                true
            }
            Some(n) => {
                f.set(Some(n - 1));
                false
            }
            None => false,
        })
    }

    pub(super) fn note_sync(kind: &'static str) {
        SYNCS.with(|s| s.borrow_mut().push(kind));
    }

    /// The sync calls made on this thread since the last call.
    pub(crate) fn take_syncs() -> Vec<&'static str> {
        SYNCS.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    /// After `skip` more appends on this thread, the next one writes only
    /// `partial` bytes and then fails with `ENOSPC`, as a full volume does.
    pub(crate) fn fail_append(skip: u32, partial: usize) {
        FAULT.with(|f| f.set(Some((skip, partial))));
    }

    pub(super) fn next_fault() -> Option<usize> {
        FAULT.with(|f| match f.get() {
            Some((0, partial)) => {
                f.set(None);
                Some(partial)
            }
            Some((n, partial)) => {
                f.set(Some((n - 1, partial)));
                None
            }
            None => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal_with(text: &[u8]) -> (tempfile::TempDir, FileJournal) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.log");
        fs::write(&path, text).unwrap();
        (dir, FileJournal::at(path))
    }

    /// Audit E J03, J04 (#573): `run()` says a damaged journal is an error and nothing is
    /// guessed from it. Every malformed line, between two good ones, fails the read; none is
    /// skipped and none is read as something else.
    #[test]
    fn every_malformed_journal_line_is_an_error_never_skipped() {
        let good = b"a\tregister\tintent\n".as_slice();
        let (_d, j) = journal_with(&[good, b"b\tregister\tdone\n"].concat());
        assert_eq!(j.logged().unwrap().len(), 2, "the control reads");
        let bad: &[(&str, &[u8])] = &[
            ("unknown state word", b"op\tregister\tpending\n"),
            ("state in capitals", b"op\tregister\tINTENT\n"),
            ("empty state", b"op\tregister\t\n"),
            ("empty operation id", b"\tregister\tintent\n"),
            ("empty step", b"op\t\tintent\n"),
            ("two fields", b"op\tregister\n"),
            ("four fields", b"op\tregister\tintent\tmore\n"),
            ("empty line", b"\n"),
            ("not UTF-8", b"op\tregi\xffster\tintent\n"),
        ];
        for (label, line) in bad {
            let (_d, j) = journal_with(&[good, line, good].concat());
            assert!(
                matches!(j.logged(), Err(BackendError::Journal(_))),
                "{label}: {:?}",
                j.logged()
            );
            assert!(j.entries().is_err(), "{label}: entries() too");
        }
    }

    fn record(pairs: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (k, v) in pairs {
            out.extend_from_slice(k.as_bytes());
            out.push(0);
            out.extend_from_slice(v);
            out.push(0);
        }
        out
    }

    const WT: (&str, &[u8]) = ("worktree", b"/w/a");
    const STAGE: (&str, &[u8]) = ("staging", b"/w/.tadpole-stage-x");
    const KIND: (&str, &[u8]) = ("kind", b"create");

    /// Audit E J07, J08 (#573): an op record is read strictly. Anything but exactly one
    /// absolute worktree, one staging path, one known kind and at most one numeric volume is
    /// `None` (then `RecordState::Unknown`, which is kept and reported, never dropped).
    #[test]
    fn every_malformed_operation_record_is_unknown() {
        let ok = record(&[WT, STAGE, KIND, ("volume", b"7"), ("file", b"src/a")]);
        let r = parse_op_record(&ok).expect("the control parses");
        assert_eq!(r.worktree, PathBuf::from("/w/a"));
        assert_eq!(r.volume_uuid, None, "a device number is no identity");
        assert_eq!(r.files, vec![PathBuf::from("src/a")]);
        let id = "000102030405060708090a0b0c0d0e0f";
        let r = parse_op_record(&record(&[WT, STAGE, KIND, ("volume_uuid", id.as_bytes())]))
            .expect("a volume uuid");
        assert_eq!(
            r.volume_uuid,
            Some(0x0001_0203_0405_0607_0809_0a0b_0c0d_0e0f)
        );
        assert!(parse_op_record(&record(&[WT, STAGE, ("kind", b"reshare")])).is_some());

        let mut no_final_nul = record(&[WT, STAGE, KIND]);
        no_final_nul.pop();
        let mut odd_fields = record(&[WT, STAGE, KIND]);
        odd_fields.extend_from_slice(b"file\0");
        let bad: &[(&str, Vec<u8>)] = &[
            (
                "duplicate worktree",
                record(&[WT, ("worktree", b"/w/b"), STAGE, KIND]),
            ),
            ("duplicate staging", record(&[WT, STAGE, STAGE, KIND])),
            ("duplicate kind", record(&[WT, STAGE, KIND, KIND])),
            (
                "duplicate volume",
                record(&[WT, STAGE, KIND, ("volume", b"1"), ("volume", b"2")]),
            ),
            (
                "relative worktree",
                record(&[("worktree", b"w/a"), STAGE, KIND]),
            ),
            ("empty worktree", record(&[("worktree", b""), STAGE, KIND])),
            ("unknown kind", record(&[WT, STAGE, ("kind", b"move")])),
            (
                "unknown key",
                record(&[WT, STAGE, KIND, ("colour", b"red")]),
            ),
            ("no worktree", record(&[STAGE, KIND])),
            ("no staging", record(&[WT, KIND])),
            ("no kind", record(&[WT, STAGE])),
            (
                "duplicate volume uuid",
                record(&[
                    WT,
                    STAGE,
                    KIND,
                    ("volume_uuid", b"000102030405060708090a0b0c0d0e0f"),
                    ("volume_uuid", b"000102030405060708090a0b0c0d0e0f"),
                ]),
            ),
            (
                "short volume uuid",
                record(&[WT, STAGE, KIND, ("volume_uuid", b"1")]),
            ),
            (
                "signed volume uuid",
                record(&[
                    WT,
                    STAGE,
                    KIND,
                    ("volume_uuid", b"+00102030405060708090a0b0c0d0e0f"),
                ]),
            ),
            (
                "zero volume uuid",
                record(&[
                    WT,
                    STAGE,
                    KIND,
                    ("volume_uuid", b"00000000000000000000000000000000"),
                ]),
            ),
            (
                "volume not a number",
                record(&[WT, STAGE, KIND, ("volume", b"sda")]),
            ),
            ("empty file", record(&[WT, STAGE, KIND, ("file", b"")])),
            ("no final NUL", no_final_nul),
            ("a key without a value", odd_fields),
            ("empty", Vec::new()),
        ];
        for (label, bytes) in bad {
            assert_eq!(parse_op_record(bytes), None, "{label}");
        }
    }

    /// Audit E J02 (#573): appends take turns under the file's `flock`. With the lock held
    /// elsewhere, `append_line` must not finish; once released it must write its one line.
    /// Without the lock it would write straight through a holder and could cut off another
    /// appender's entry while repairing a torn tail.
    #[test]
    fn an_append_waits_for_another_lock_holder_and_then_writes_its_line() {
        use std::os::unix::io::AsRawFd;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal.log");
        fs::write(&path, b"").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        // SAFETY: `held` owns a valid descriptor.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let appending = path.clone();
        let t = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let r = append_line(&appending, b"op\tstep\tintent\n", "journal", "journal-dir");
            done_tx.send(r).unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_millis(500))
                .is_err(),
            "append_line wrote while another writer held the lock"
        );
        // SAFETY: same descriptor, still owned by `held`.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_UN) }, 0);
        let result = done_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("append_line finished after the lock was released");
        t.join().unwrap();
        assert!(result.is_ok());
        assert_eq!(fs::read(&path).unwrap(), b"op\tstep\tintent\n");
    }
}
