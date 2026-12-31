//! The listening socket: its private folder, its mode, and what is done with a file already at
//! its path. The caller chooses the path; tests use temporary directories only.
//!
//! The service binds before it opens the registry (`prepare` in `main.rs`), so one that is
//! started while another listens stops before it touches the database. Nothing else in the
//! service keeps two apart. [`bind`] checks for a stale socket and replaces it in separate
//! steps, so two that start at the same moment could both go on.

use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

fn geteuid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Make sure `dir` exists and is private to this user.
///
/// Missing directories, including missing parents, are created with mode 0700. An
/// existing directory must be owned by the current user and not writable by group or
/// others, otherwise this fails with `PermissionDenied`. The daemon uses it for the
/// socket directory and the registry database directory, so neither is ever created with
/// the process umask.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let meta = std::fs::metadata(dir)?;
    if meta.uid() != geteuid() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "directory must be owned by the user and not writable by others",
        ));
    }
    Ok(())
}

/// Create the listening socket at `socket`.
///
/// The parent directory is prepared with [`ensure_private_dir`]. A socket file that
/// refuses connections is stale and replaced; one something answers on fails with
/// `AddrInUse`; any other kind of file fails with `AlreadyExists` and is never touched.
/// Any other connect error (for example a busy daemon) is returned, not treated as stale.
/// The socket gets mode 0600.
pub fn bind(socket: &Path) -> io::Result<UnixListener> {
    let parent = socket
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "socket path has no directory")
        })?;
    ensure_private_dir(parent)?;
    match std::fs::symlink_metadata(socket) {
        Ok(m) if m.file_type().is_socket() => match UnixStream::connect(socket) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another daemon is already listening",
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(socket)?;
            }
            Err(e) => return Err(e),
        },
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "path exists and is not a socket",
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}
