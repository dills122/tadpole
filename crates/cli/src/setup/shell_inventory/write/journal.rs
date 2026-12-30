//! Only one intent is outstanding. An interrupted write is classified by both
//! digest and inode. Reading a plan never repairs, edits or replays a profile.
use super::*;
use file::{Snapshot, Stage};
use manifest::records::{Dependency, Line, Origin, Placement, Records};

fn signature(identity: Option<(u64, u64)>, bytes: &[u8]) -> Value {
    json!([identity, sha256::hex(bytes)])
}

/// Whether `found` is the state `recorded` describes: the same bytes in the same inode. The
/// device number is left out, because macOS renumbers it at a restart (#1058) and a power loss
/// is just what leaves an intent behind.
fn same_state(recorded: &Value, found: &Value) -> bool {
    recorded[1] == found[1] && recorded[0][1] == found[0][1]
}

const UNCERTAIN: &str =
    "A previous PATH change needs review. Check the recorded target before making another change.";

pub(super) fn recover(home: &Path, m: &Manifest) -> Result<Records, String> {
    let mut records = m.shell_records();
    let Some(intent) = records.pending.take() else {
        return Ok(records);
    };
    if intent["kind"] != "shell-delta-1" {
        return Err(UNCERTAIN.into());
    }
    let path = Path::new(intent["file"].as_str().ok_or(UNCERTAIN)?);
    if !allowed(home, path) {
        return Err(UNCERTAIN.into());
    }
    let now = Snapshot::read(home, path)?;
    if Some(now.target.as_path()) != intent["target"].as_str().map(Path::new) {
        return Err(UNCERTAIN.into());
    }
    let found = signature(now.identity, &now.body);
    if same_state(&intent["before"], &found) {
        return Ok(records);
    }
    if !same_state(&intent["after"], &found) {
        return Err(UNCERTAIN.into());
    }
    let next = Records::decode(&intent["records"])
        .filter(|v| v.pending.is_none())
        .ok_or(UNCERTAIN)?;
    Ok(next)
}

pub(super) fn allowed(home: &Path, path: &Path) -> bool {
    [
        ".zprofile",
        ".bash_profile",
        ".bash_login",
        ".profile",
        ".config/fish/config.fish",
    ]
    .iter()
    .any(|p| home.join(p) == path)
}

pub(super) fn save(home: &Path, m: &Manifest) -> Result<(), String> {
    let path = home.join(".tadpole/install.json");
    m.save(&path)
        .map_err(|e| format!("Cannot save the install record ({}).", manifest::plain(&e)))?;
    if Manifest::load(&path)?.as_ref() != Some(m) {
        return Err("The install record changed. Review it before retrying.".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn publish_backup(tmp: &Path, backup: &Path) -> io::Result<()> {
    let from = CString::new(tmp.as_os_str().as_bytes())?;
    let to = CString::new(backup.as_os_str().as_bytes())?;
    // SAFETY: the NUL-terminated paths outlive the call. No replace, no two-link window.
    if unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn publish_backup(tmp: &Path, backup: &Path) -> io::Result<()> {
    fs::hard_link(tmp, backup)?;
    fs::remove_file(tmp)
}

/// Never write into the permanent backup name. A failed or interrupted staging
/// attempt cannot poison a retry. Do not overwrite an unknown existing backup.
fn keep_backup(backup: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = backup.parent().ok_or_else(|| io::Error::other(UNCERTAIN))?;
    if !backup.try_exists()? {
        let (tmp, mut f) = (0..64)
            .find_map(|i| {
                let tmp = dir.join(format!(".install.v1-{}-{i}.tmp", std::process::id()));
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&tmp)
                {
                    Ok(f) => Some(Ok((tmp, f))),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                    Err(e) => Some(Err(e)),
                }
            })
            .ok_or_else(|| io::Error::other(UNCERTAIN))??;
        let staged = (|| {
            f.write_all(&bytes[..bytes.len() / 2])?;
            boundary(0, Boundary::Backup).map_err(io::Error::other)?;
            f.write_all(&bytes[bytes.len() / 2..])?;
            f.sync_all()?;
            publish_backup(&tmp, backup)
        })();
        if let Err(e) = staged {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }
    let mut f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(backup)?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.mode() & 0o077 != 0 || m.len() != bytes.len() as u64 {
        return Err(io::Error::other(UNCERTAIN));
    }
    let mut found = Vec::new();
    (&mut f)
        .take(bytes.len() as u64 + 1)
        .read_to_end(&mut found)?;
    if found != bytes {
        return Err(io::Error::other(UNCERTAIN));
    }
    f.sync_all()
}

pub(super) fn migrate(home: &Path, m: &mut Manifest, records: Records) -> Result<(), String> {
    if m.records.is_none() || m.carried() {
        keep_v1_copy(home, m)?;
        m.path_line = None;
        m.appended = false;
        m.launchers.clear();
        m.promote();
    }
    m.records = Some(records);
    save(home, m)
}

/// Before the first version-2 write over a version-1 record, keep the exact bytes privately.
/// The record on disk must still be the one this change was planned from.
fn keep_v1_copy(home: &Path, m: &Manifest) -> Result<(), String> {
    let dir = home.join(".tadpole");
    let path = dir.join("install.json");
    let bytes = fs::read(&path).map_err(|_| "Cannot read the old install record.")?;
    if Manifest::from_json(std::str::from_utf8(&bytes).map_err(|_| UNCERTAIN)?)? != *m {
        return Err(UNCERTAIN.into());
    }
    let backup = dir.join(format!("install.v1-{}.json", sha256::hex(&bytes)));
    keep_backup(&backup, &bytes)
        .map_err(|_| "Cannot keep a private recovery copy. No startup file was changed.")?;
    fs::File::open(&dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| "Cannot flush the private recovery copy.".into())
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Boundary {
    Backup,
    Intent,
    Synced,
    Published,
    Committed,
}
#[cfg(test)]
thread_local! {
    pub(super) static FAIL:std::cell::Cell<Option<(usize,Boundary)>>=const{std::cell::Cell::new(None)};
}
fn boundary(_i: usize, _at: Boundary) -> Result<(), String> {
    #[cfg(test)]
    if FAIL.with(|v| v.get() == Some((_i, _at))) {
        return Err("The disk is full.".into());
    }
    Ok(())
}

/// Whether `now` is the file the line was written to. The device number is left out: macOS
/// renumbers it at a restart (#1058).
pub(super) fn same_file(now: &Snapshot, line: &Placement) -> bool {
    now.identity.is_some_and(|(_, inode)| inode == line.inode)
}

/// Whether another file took the place of the one the line was written to, and it is not a
/// copy with the bytes Tadpole left. The line may be something else in it, such as text in a
/// here-document, so only a person can say that it is still Tadpole's.
pub(super) fn replaced(now: &Snapshot, line: &Placement) -> bool {
    !same_file(now, line) && sha256::hex(&now.body) != line.after
}

/// Build a reversible byte delta. Never infer a separator from the current
/// contents alone. An editor may have appended more lines since placement.
fn without(before: &Snapshot, line: &Line) -> Result<Option<Vec<u8>>, String> {
    let p = line.placement.as_ref().ok_or(UNCERTAIN)?;
    if line.origin != Origin::Tadpole || before.target != Path::new(&p.target) {
        return Err(UNCERTAIN.into());
    }
    // Setup made the file it wrote to, not one that took its place.
    let created = line.created && same_file(before, p);
    let mut count = 0;
    let mut bytes = Vec::new();
    for piece in before.body.split_inclusive(|b| *b == b'\n') {
        let body = piece.strip_suffix(b"\n").unwrap_or(piece);
        if body.strip_suffix(b"\r").unwrap_or(body) == line.line.as_bytes() {
            count += 1;
        } else {
            bytes.extend_from_slice(piece);
        }
    }
    if count != 1 {
        return Err(UNCERTAIN.into());
    }
    if p.separator
        && sha256::hex(&before.body) == p.after
        && bytes.last() == Some(&b'\n')
        && sha256::hex(&bytes[..bytes.len() - 1]) == p.before
    {
        bytes.pop();
    }
    Ok((!created || !bytes.is_empty() || before.linked).then_some(bytes))
}

pub(super) fn apply(
    home: &Path,
    m: &mut Manifest,
    r: &Choice,
    op: &Operation,
    index: usize,
) -> Result<(), String> {
    // #871: a record a rollback left in the version-1 layout takes the version-2 layout
    // before any shell change, so the journal never lives in the carrier.
    if m.carried() {
        keep_v1_copy(home, m)?;
        m.promote();
        save(home, m)?;
    }
    let mut records = m.shell_records();
    let file = r.file.to_str().ok_or(UNCERTAIN)?;
    let before = r.snapshot.as_ref().ok_or(UNCERTAIN)?;
    before.check(home, &r.file)?;
    let mut edit = None;
    match op {
        Operation::Setup | Operation::Launcher(..) => {
            let added = matches!(r.action, "append" | "create");
            let line = records.lines.entry(file.into()).or_insert_with(|| Line {
                shell: Some(r.shell),
                line: r.shell.line().into(),
                created: false,
                setup: false,
                origin: Origin::External,
                placement: None,
            });
            if added {
                let (body, separator) = super::with_line(&before.body, r.shell.line());
                line.origin = Origin::Tadpole;
                line.created = before.identity.is_none();
                line.placement = Some(Placement {
                    device: 0,
                    inode: 0,
                    target: before.target.to_str().ok_or(UNCERTAIN)?.into(),
                    separator,
                    before: sha256::hex(&before.body),
                    after: sha256::hex(&body),
                });
                edit = Some(Some(body));
            }
            if let Operation::Launcher(id, running) = op {
                let d = records
                    .launchers
                    .entry(id.clone())
                    .or_insert_with(|| Dependency {
                        files: BTreeSet::new(),
                        unresolved: None,
                        set_up_at: manifest::rfc3339_utc(std::time::SystemTime::now()),
                        relaunch_required: *running,
                    });
                d.files.insert(file.into());
                d.relaunch_required |= *running;
            } else {
                line.setup = true;
            }
        }
        Operation::Undo(id) | Operation::Uninstall(id) => {
            records.launchers.retain(|key, d| {
                if id == "all" || key == id {
                    d.files.remove(file);
                }
                !d.files.is_empty() || d.unresolved.is_some()
            });
            if matches!(op, Operation::Uninstall(_)) {
                records.lines.get_mut(file).ok_or(UNCERTAIN)?.setup = false;
            }
            if !records.lines[file].setup && records.dependants(file).is_empty() {
                let line = records.lines.remove(file).ok_or(UNCERTAIN)?;
                if r.action == "remove" {
                    edit = Some(without(before, &line)?);
                }
            }
        }
    }
    if let Some(body) = edit {
        let stage = Stage::new(home, &r.file, before, body.as_deref())?;
        boundary(index, Boundary::Synced)?;
        if let Some(p) = records
            .lines
            .get_mut(file)
            .and_then(|v| v.placement.as_mut())
        {
            (p.device, p.inode) = stage.identity.ok_or(UNCERTAIN)?;
        }
        let after = signature(stage.identity, body.as_deref().unwrap_or_default());
        m.records.as_mut().ok_or(UNCERTAIN)?.pending = Some(json!({
            "kind":"shell-delta-1","file":file,"target":before.target,
            "before":signature(before.identity,&before.body),"after":after,"records":records.json()
        }));
        save(home, m)?;
        boundary(index, Boundary::Intent)?;
        stage.publish(home, &r.file, before)?;
        boundary(index, Boundary::Published)?;
        let found = Snapshot::read(home, &r.file)?;
        if signature(found.identity, &found.body) != after || found.target != before.target {
            return Err(UNCERTAIN.into());
        }
    }
    m.records = Some(records);
    save(home, m)?;
    boundary(index, Boundary::Committed)
}
