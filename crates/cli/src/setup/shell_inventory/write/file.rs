//! Snapshot and publish at the reviewed target. File contents never enter a report.
use super::*;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::PermissionsExt;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub target: PathBuf,
    pub linked: bool,
    pub identity: Option<(u64, u64)>,
    pub body: Vec<u8>,
    chain: Vec<(u64, u64, u32)>,
}

const REVIEW: &str = "The startup path changed or is unsafe. Review it manually.";
fn checked_path(home: &Path, path: &Path) -> Result<PathBuf, String> {
    let relative = path.strip_prefix(home).map_err(|_| REVIEW)?;
    if relative.starts_with(".tadpole")
        || relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        || path
            .to_str()
            .is_none_or(|s| s.chars().any(char::is_control))
    {
        return Err(REVIEW.into());
    }
    Ok(relative.to_owned())
}

impl Snapshot {
    pub fn read(home: &Path, file: &Path) -> Result<Self, String> {
        let root = fs::canonicalize(home).map_err(|_| REVIEW)?;
        let relative = checked_path(home, file)?;
        let mut path = root.clone();
        let mut linked = false;
        let mut chain = Vec::new();
        let mut identity = None;
        let mut pieces = relative
            .components()
            .map(|c| c.as_os_str().to_owned())
            .collect::<std::collections::VecDeque<_>>();
        while let Some(name) = pieces.pop_front() {
            path.push(name);
            let m = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if linked {
                        return Err(REVIEW.into());
                    }
                    for c in pieces {
                        path.push(c);
                    }
                    break;
                }
                Err(_) => return Err(REVIEW.into()),
            };
            // SAFETY: geteuid takes no arguments.
            if m.uid() != unsafe { libc::geteuid() } {
                return Err(REVIEW.into());
            }
            chain.push((m.dev(), m.ino(), m.mode()));
            if m.is_symlink() {
                if chain.len() > 32 {
                    return Err(REVIEW.into());
                }
                linked = true;
                let dest = fs::read_link(&path).map_err(|_| REVIEW)?;
                let dest = if dest.is_absolute() {
                    dest.strip_prefix(home)
                        .map(|p| root.join(p))
                        .unwrap_or(dest)
                } else {
                    path.parent().ok_or(REVIEW)?.join(dest)
                };
                let dest = checked_path(&root, &dest)?;
                for c in dest.components().rev() {
                    pieces.push_front(c.as_os_str().to_owned());
                }
                path = root.clone();
                continue;
            }
            if m.mode() & 0o6022 != 0 || m.mode() & 0o600 != 0o600 {
                return Err(REVIEW.into());
            }
            if pieces.is_empty() {
                if !m.is_file() || m.nlink() != 1 || m.len() > 1024 * 1024 {
                    return Err(REVIEW.into());
                }
                identity = Some((m.dev(), m.ino()));
            } else if !m.is_dir() || m.mode() & 0o100 == 0 {
                return Err(REVIEW.into());
            }
        }
        if linked && identity.is_none() {
            return Err(REVIEW.into());
        }
        let mut snapshot = Self {
            target: path,
            linked,
            identity,
            chain,
            body: Vec::new(),
        };
        if identity.is_some() {
            let mut body = Vec::new();
            snapshot
                .open()?
                .take(1024 * 1024 + 1)
                .read_to_end(&mut body)
                .map_err(|_| REVIEW)?;
            if body.len() > 1024 * 1024 {
                return Err(REVIEW.into());
            }
            snapshot.body = body;
        }
        Ok(snapshot)
    }

    fn open(&self) -> Result<fs::File, String> {
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.target)
            .map_err(|_| REVIEW)?;
        let m = f.metadata().map_err(|_| REVIEW)?;
        if !m.is_file() || m.nlink() != 1 || self.identity != Some((m.dev(), m.ino())) {
            return Err(REVIEW.into());
        }
        Ok(f)
    }

    pub fn signature(&self) -> Value {
        json!([
            self.target,
            self.linked,
            self.identity,
            self.chain,
            sha256::hex(&self.body)
        ])
    }

    pub fn check(&self, home: &Path, file: &Path) -> Result<(), String> {
        if *self != Self::read(home, file)? {
            return Err(REVIEW.into());
        }
        Ok(())
    }
}

fn message(e: io::Error) -> String {
    format!("Cannot update the startup file ({}).", manifest::plain(&e))
}

/// Keep a descriptor for the reviewed parent. Renaming a parent to a link cannot
/// redirect the sibling, its publication or its cleanup into another directory.
pub(super) struct Stage {
    dir: fs::File,
    name: CString,
    temp: CString,
    pub identity: Option<(u64, u64)>,
    owned: bool,
    digest: Option<String>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.owned && self.staged_file().is_ok() {
            // SAFETY: the directory is held open and the basename is NUL terminated.
            unsafe {
                libc::unlinkat(self.dir.as_raw_fd(), self.temp.as_ptr(), 0);
            }
        }
    }
}

impl Stage {
    fn staged_file(&self) -> Result<fs::File, String> {
        // SAFETY: the pinned directory and basename live through openat.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                self.temp.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(REVIEW.into());
        }
        // SAFETY: this successful openat returned a new descriptor owned here.
        let f = unsafe { fs::File::from_raw_fd(fd) };
        let m = f.metadata().map_err(message)?;
        if !m.is_file() || m.nlink() != 1 || Some((m.dev(), m.ino())) != self.identity {
            return Err(REVIEW.into());
        }
        Ok(f)
    }

    pub fn new(
        home: &Path,
        file: &Path,
        before: &Snapshot,
        bytes: Option<&[u8]>,
    ) -> Result<Self, String> {
        before.check(home, file)?;
        let parent = before.target.parent().ok_or(REVIEW)?;
        let root = home.canonicalize().map_err(message)?;
        let mut dir = fs::File::open(&root).map_err(message)?;
        for component in parent.strip_prefix(&root).map_err(|_| REVIEW)?.components() {
            let name = CString::new(component.as_os_str().as_bytes()).map_err(|_| REVIEW)?;
            let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let fd = dir.as_raw_fd();
            // SAFETY: each syscall uses a live directory and a single NUL-terminated name.
            let next = unsafe {
                let mut next = libc::openat(fd, name.as_ptr(), flags);
                if next < 0
                    && io::Error::last_os_error().kind() == io::ErrorKind::NotFound
                    && before.identity.is_none()
                {
                    if libc::mkdirat(fd, name.as_ptr(), 0o700) != 0 {
                        return Err(message(io::Error::last_os_error()));
                    }
                    dir.sync_all().map_err(message)?;
                    next = libc::openat(fd, name.as_ptr(), flags);
                }
                if next < 0 {
                    return Err(message(io::Error::last_os_error()));
                }
                fs::File::from_raw_fd(next)
            };
            dir = next;
        }
        let name = CString::new(before.target.file_name().ok_or(REVIEW)?.as_bytes())
            .map_err(|_| REVIEW)?;
        let temp =
            CString::new(format!(".tadpole-shell-{}", std::process::id())).expect("numeric suffix");
        let mut stage = Self {
            dir,
            name,
            temp,
            identity: None,
            owned: false,
            digest: bytes.map(sha256::hex),
        };
        if let Some(bytes) = bytes {
            // SAFETY: the live directory and CString outlive openat. O_EXCL grants sole creation.
            let fd = unsafe {
                libc::openat(
                    stage.dir.as_raw_fd(),
                    stage.temp.as_ptr(),
                    libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | libc::O_CLOEXEC,
                    0o600 as libc::c_int,
                )
            };
            if fd < 0 {
                return Err(message(io::Error::last_os_error()));
            }
            stage.owned = true;
            // SAFETY: openat returned this new descriptor and it has no other owner.
            let mut f = unsafe { fs::File::from_raw_fd(fd) };
            let m = f.metadata().map_err(message)?;
            stage.identity = Some((m.dev(), m.ino()));
            f.write_all(bytes).map_err(message)?;
            if before.identity.is_some() {
                let src = before.open()?;
                let mode = src.metadata().map_err(message)?.mode() & 0o777;
                #[cfg(target_os = "macos")]
                // SAFETY: both descriptors stay open. Copy metadata only, never the profile body.
                if unsafe {
                    libc::fcopyfile(
                        src.as_raw_fd(),
                        fd,
                        std::ptr::null_mut(),
                        libc::COPYFILE_METADATA,
                    )
                } != 0
                {
                    return Err(message(io::Error::last_os_error()));
                }
                f.set_permissions(fs::Permissions::from_mode(mode))
                    .map_err(message)?;
            }
            f.sync_all().map_err(message)?;
        }
        Ok(stage)
    }

    pub fn publish(self, home: &Path, file: &Path, before: &Snapshot) -> Result<(), String> {
        self.publish_tracked(home, file, before)
            .map_err(|(why, _)| why)
    }

    /// A directory sync can fail after the rename. Tell single-file callers
    /// whether the change went live so they retain its undo record.
    pub fn publish_tracked(
        mut self,
        home: &Path,
        file: &Path,
        before: &Snapshot,
    ) -> Result<(), (String, bool)> {
        self.commit(home, file, before)
            .map_err(|why| (why, self.identity.is_some() && !self.owned))
    }

    fn commit(&mut self, home: &Path, file: &Path, before: &Snapshot) -> Result<(), String> {
        let now = Snapshot::read(home, file)?;
        if now != *before
            && !(before.identity.is_none()
                && now.identity.is_none()
                && now.target == before.target
                && now.chain.starts_with(&before.chain))
        {
            return Err(REVIEW.into());
        }
        let parent = fs::metadata(before.target.parent().ok_or(REVIEW)?).map_err(message)?;
        let held = self.dir.metadata().map_err(message)?;
        if (parent.dev(), parent.ino()) != (held.dev(), held.ino()) {
            return Err(REVIEW.into());
        }
        let fd = self.dir.as_raw_fd();
        if self.owned {
            let mut bytes = Vec::new();
            self.staged_file()?
                .take(1024 * 1024 + 256)
                .read_to_end(&mut bytes)
                .map_err(message)?;
            if Some(sha256::hex(&bytes)) != self.digest {
                return Err(REVIEW.into());
            }
        }
        let tmp = self.temp.as_ptr();
        let name = self.name.as_ptr();
        // SAFETY: all basenames remain alive, relative to the pinned parent descriptor.
        let rc = unsafe {
            if !self.owned {
                libc::unlinkat(fd, name, 0)
            } else if before.identity.is_some() {
                libc::renameat(fd, tmp, fd, name)
            } else {
                #[cfg(target_os = "macos")]
                {
                    libc::renameatx_np(fd, tmp, fd, name, libc::RENAME_EXCL)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    if libc::linkat(fd, tmp, fd, name, 0) != 0 {
                        -1
                    } else {
                        libc::unlinkat(fd, tmp, 0)
                    }
                }
            }
        };
        if rc != 0 {
            return Err(message(io::Error::last_os_error()));
        }
        self.owned = false;
        #[cfg(test)]
        if super::FAIL_DIR_SYNC.with(|fail| fail.replace(false)) {
            return Err(message(io::ErrorKind::StorageFull.into()));
        }
        self.dir.sync_all().map_err(message)
    }
}
