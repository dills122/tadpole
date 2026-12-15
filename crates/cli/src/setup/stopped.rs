//! Upgrade's stop barrier. A pathname alone never means a service is alive or dead.
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) const LIMIT: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_millis(100);

pub(super) fn wait(
    mut check: impl FnMut() -> Result<(), String>,
    mut elapsed: impl FnMut() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> Result<(), String> {
    loop {
        let why = match check() {
            Ok(()) => return Ok(()),
            Err(why) => why,
        };
        let remaining = LIMIT.saturating_sub(elapsed());
        if remaining.is_zero() {
            return Err(format!(
                "The service has not stopped after 10 seconds: {why}"
            ));
        }
        sleep(INTERVAL.min(remaining));
    }
}

fn process_alive(pid: u32) -> bool {
    // Reject special kill targets (zero and negative process-group ids).
    let Some(pid) = i32::try_from(pid).ok().filter(|p| *p > 0) else {
        return false;
    };
    // SAFETY: signal zero checks one positive pid; it sends no signal.
    unsafe {
        libc::kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

/// Nonblocking connect keeps a full accept queue from hanging the stop barrier.
fn connect(socket: &Path) -> io::Result<()> {
    let name = socket.as_os_str().as_bytes();
    // SAFETY: sockaddr_un is a C value whose all-zero representation is valid.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if name.len() >= addr.sun_path.len() || name.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid service socket path",
        ));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (out, byte) in addr.sun_path.iter_mut().zip(name) {
        *out = *byte as libc::c_char;
    }
    let len =
        (std::mem::offset_of!(libc::sockaddr_un, sun_path) + name.len() + 1) as libc::socklen_t;
    #[cfg(target_os = "macos")]
    {
        addr.sun_len = len as u8;
    }
    // SAFETY: socket has no pointer arguments and returns a new descriptor or -1.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: raw is a newly created, owned descriptor, closed on every return.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: fcntl acts on our newly owned descriptor with integer flags.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fcntl acts on our descriptor; these commands take integer flags.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: addr is initialized, with a terminated path and an in-bounds length.
    let result = unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&addr as *const libc::sockaddr_un).cast(),
            len,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn wait_for_holders(
    budget: Duration,
    mut finished: impl FnMut() -> io::Result<bool>,
    mut elapsed: impl FnMut() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> Result<(), String> {
    loop {
        if finished().map_err(|e| format!("Could not check who holds the socket: {e}"))? {
            return Ok(());
        }
        let remaining = budget.saturating_sub(elapsed());
        if remaining.is_zero() {
            return Err("The socket holder check did not finish within the shutdown wait.".into());
        }
        sleep(Duration::from_millis(10).min(remaining));
    }
}

/// Read only the holders of this exact Unix socket; never inspect repository files.
/// Exit 1 with no output means lsof found no holder; all other failures are unknown.
pub(super) fn holders(socket: &Path, deadline: Instant) -> Result<String, String> {
    holders_using(Path::new("/usr/sbin/lsof"), socket, deadline)
}

fn holders_using(program: &Path, socket: &Path, deadline: Instant) -> Result<String, String> {
    // lsof matches Unix sockets by the bound path string, so a listener bound as /tmp/x is not
    // found when queried as /private/tmp/x (and a listener bound as /var/folders/x is not found
    // as /private/var/folders/x). Ask under both spellings so either one finds the holder
    // (#655); when the path is gone it cannot be resolved, and the given spelling still
    // answers "no holder" honestly.
    let mut spellings = vec![socket.to_path_buf()];
    if let Ok(resolved) = fs::canonicalize(socket) {
        if resolved != socket {
            spellings.push(resolved);
        }
    }
    // Suppress nonfatal mount warnings; ordinary errors still fail the checks below.
    let mut child = Command::new(program)
        .args(["-w", "-nP", "-a", "-U", "-Fpc", "--"])
        .args(&spellings)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not check who holds the socket: {e}"))?;
    let start = Instant::now();
    if let Err(why) = wait_for_holders(
        deadline.saturating_duration_since(start),
        || child.try_wait().map(|status| status.is_some()),
        || start.elapsed(),
        std::thread::sleep,
    ) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(why);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Could not read socket holders: {e}"))?;
    if out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty() {
        return Ok(String::new());
    }
    // Exit 1 with process lines still names the holder: lsof reports it when one of the two
    // spellings does not exist. A real failure writes to stderr, which is still refused.
    if !(out.status.success() || out.status.code() == Some(1)) || !out.stderr.is_empty() {
        return Err(format!(
            "Could not check socket holders: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8(out.stdout)
        .map_err(|_| "Could not read socket holder names.".to_string())?;
    if !text.lines().any(|l| l.starts_with('p')) {
        return Err("Socket holder check returned no process information.".into());
    }
    Ok(text
        .lines()
        .map(|l| {
            if let Some(pid) = l.strip_prefix('p') {
                format!("process {pid}")
            } else if let Some(name) = l.strip_prefix('c') {
                name.to_string()
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// Remove the stale socket only if the pathname still names the inode that was checked: a
/// daemon that starts in the meantime and binds its own socket keeps it. The re-check and the
/// unlink are two system calls, so a start in that microsecond gap could still lose its socket;
/// after bootout nothing restarts the service, so that residue is theoretical (#655).
fn remove_if_same_inode(socket: &Path, expected: (u64, u64)) -> Result<(), String> {
    let now = match fs::symlink_metadata(socket) {
        Ok(m) if m.file_type().is_socket() => m,
        Ok(_) => {
            return Err(format!(
                "The service socket {} changed while checking it; it was left alone.",
                socket.display()
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Cannot recheck {}: {e}", socket.display())),
    };
    if (now.dev(), now.ino()) != expected {
        return Err("The service socket changed while checking it; it was left alone.".into());
    }
    fs::remove_file(socket)
        .map_err(|e| format!("Cannot remove the stale socket {}: {e}", socket.display()))
}

pub(super) fn probe(
    socket: &Path,
    stopped_pid: Option<u32>,
    mut holders: impl FnMut(&Path) -> Result<String, String>,
) -> Result<(), String> {
    if let Some(pid) = stopped_pid.filter(|p| process_alive(*p)) {
        return Err(format!("Service process {pid} is still running."));
    }
    // Plain-process service and a rerun from a half-stopped state have a pid file.
    let pid_file = socket.with_file_name("tadpoled.pid");
    match fs::read_to_string(&pid_file) {
        Ok(text) => {
            if let Ok(pid) = text.trim().parse::<u32>() {
                if process_alive(pid) && crate::service::daemon_identity(pid)? {
                    return Err(format!(
                        "Process {pid} from {} is still running.",
                        pid_file.display()
                    ));
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot read {}: {e}", pid_file.display())),
    }
    let before = match fs::symlink_metadata(socket) {
        Ok(m) if m.file_type().is_socket() => m,
        Ok(_) => {
            return Err(format!(
                "{} is not a socket; it was left alone.",
                socket.display()
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Cannot inspect {}: {e}", socket.display())),
    };
    match connect(socket) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) => {}
        result => {
            let who = holders(socket).unwrap_or_else(|e| e);
            let seen = match result {
                Ok(()) => "a connection still succeeds".to_string(),
                Err(e) => format!("the connection check failed: {e}"),
            };
            return Err(format!(
                "At {}, {seen}; socket holders: {}.",
                socket.display(),
                if who.is_empty() {
                    "not identified"
                } else {
                    &who
                }
            ));
        }
    }
    let who = holders(socket)?;
    if !who.is_empty() {
        return Err(format!("{} is still held by {who}.", socket.display()));
    }
    // Do not unlink a replacement pathname that appeared during the holder check.
    let after = match fs::symlink_metadata(socket) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Cannot recheck {}: {e}", socket.display())),
    };
    if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
        return Err("The service socket changed while checking it; it was left alone.".into());
    }
    match connect(socket) {
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            remove_if_same_inode(socket, (after.dev(), after.ino()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => Err(format!(
            "The service socket changed while checking it ({result:?}); it was left alone."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::net::UnixListener;

    // macOS cannot atomically mark a new socket close-on-exec. A concurrent test's
    // fork may inherit it; build a fresh fixture until refusal proves it is stale,
    // as service::tests::settle_stale_socket does. Never wait on wall-clock time.
    fn stale_socket(socket: &Path, keep_client: bool) -> Option<std::os::unix::net::UnixStream> {
        for _ in 0..100 {
            let listener = UnixListener::bind(socket).unwrap();
            let client = keep_client.then(|| {
                let client = std::os::unix::net::UnixStream::connect(socket).unwrap();
                let (server, _) = listener.accept().unwrap();
                drop(server);
                client
            });
            drop(listener);
            let refused =
                matches!(connect(socket), Err(e) if e.kind() == io::ErrorKind::ConnectionRefused);
            #[cfg(target_os = "macos")]
            let no_holder = refused && holders(socket, Instant::now() + LIMIT).unwrap().is_empty();
            #[cfg(not(target_os = "macos"))]
            let no_holder = refused;
            if no_holder {
                return client;
            }
            drop(client);
            fs::remove_file(socket).unwrap();
        }
        panic!("could not build a socket fixture without an inherited server descriptor");
    }

    fn clocked(check: impl FnMut() -> Result<(), String>) -> Result<(), String> {
        let time = Cell::new(Duration::ZERO);
        wait(check, || time.get(), |d| time.set(time.get() + d))
    }

    #[test]
    fn retries_until_shutdown_finishes_and_reports_the_last_holder_at_the_bound() {
        let polls = Cell::new(0);
        clocked(|| {
            polls.set(polls.get() + 1);
            if polls.get() < 4 {
                Err("process 42 still running".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(polls.get(), 4);
        polls.set(0);
        let err = clocked(|| {
            polls.set(polls.get() + 1);
            Err(format!(
                "process {} fixture-service still holds socket",
                polls.get()
            ))
        })
        .unwrap_err();
        assert_eq!(polls.get(), 101);
        assert!(err.contains("process 101 fixture-service"), "{err}");
    }

    #[test]
    fn holder_lookup_uses_the_remaining_shutdown_budget() {
        let elapsed = Cell::new(Duration::ZERO);
        wait_for_holders(
            Duration::from_secs(10),
            || Ok(elapsed.get() >= Duration::from_secs(2)),
            || elapsed.get(),
            |d| elapsed.set(elapsed.get() + d),
        )
        .unwrap();
    }

    #[test]
    fn holder_lookup_refuses_a_hang_at_the_remaining_deadline() {
        let elapsed = Cell::new(Duration::ZERO);
        let result = wait_for_holders(
            Duration::from_millis(250),
            || Ok(false),
            || elapsed.get(),
            |d| elapsed.set(elapsed.get() + d),
        );
        assert!(result.is_err());
        assert_eq!(elapsed.get(), Duration::from_millis(250));
    }

    fn tool(dir: &Path, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("holder-tool");
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn unrelated_mount_warnings_do_not_block_proven_stale_socket_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let program = tool(
            dir.path(),
            r#"#!/bin/sh
warnings=yes
for arg in "$@"; do
    if [ "$arg" = '-w' ]; then warnings=no; fi
done
if [ "$warnings" = yes ]; then
    echo "lsof: WARNING: can't stat() disconnected file system" >&2
fi
exit 1
"#,
        );
        drop(stale_socket(&socket, false));
        probe(&socket, None, |socket| {
            holders_using(&program, socket, Instant::now() + LIMIT)
        })
        .unwrap();
        assert!(!socket.exists());
    }

    #[test]
    fn holder_lookup_resolves_the_socket_path_before_querying() {
        // lsof matches Unix sockets by the bound path string: a listener bound as /tmp/x is
        // not found when queried as /private/tmp/x. Both spellings are queried so a holder
        // bound under either one is found (#655). /tmp is a symlink on macOS, so it exercises
        // the difference.
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("s");
        drop(stale_socket(&socket, false));
        let seen = dir.path().join("queried");
        let body = format!(
            "#!/bin/sh\nshift 6\nprintf '%s\\n' \"$@\" > '{}'\nprintf 'p1\\ncfixture\\n'\n",
            seen.display()
        );
        let program = tool(dir.path(), &body);
        holders_using(&program, &socket, Instant::now() + LIMIT).unwrap();
        let queried: Vec<String> = fs::read_to_string(&seen)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        let resolved = fs::canonicalize(&socket).unwrap().display().to_string();
        assert!(
            queried.iter().any(|q| q == &resolved),
            "the resolved spelling must be queried: {queried:?}"
        );
        assert!(
            queried.iter().any(|q| q == &socket.display().to_string()),
            "the given spelling must be queried too: {queried:?}"
        );
        #[cfg(target_os = "macos")]
        assert!(
            resolved.starts_with("/private/tmp/"),
            "the /tmp spelling resolves to /private/tmp: {resolved}"
        );
    }

    #[test]
    fn a_holder_tool_error_still_refuses_and_keeps_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let program = tool(
            dir.path(),
            "#!/bin/sh\necho 'cannot inspect service socket' >&2\nexit 2\n",
        );
        drop(stale_socket(&socket, false));
        let err = probe(&socket, None, |socket| {
            holders_using(&program, socket, Instant::now() + LIMIT)
        })
        .unwrap_err();
        assert!(err.contains("cannot inspect service socket"), "{err}");
        assert!(socket.exists());
    }

    #[test]
    fn refused_socket_with_no_process_is_removed_and_a_rerun_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        drop(stale_socket(&socket, false));
        // Prove the fixture is stale, rather than relying on a pathname assertion.
        assert_eq!(
            connect(&socket).unwrap_err().kind(),
            io::ErrorKind::ConnectionRefused
        );
        probe(&socket, None, |_| Ok(String::new())).unwrap();
        assert!(!socket.exists());
        probe(&socket, None, |_| {
            panic!("missing socket needs no holder lookup")
        })
        .unwrap();
    }

    #[test]
    fn live_socket_and_unknown_or_present_holders_never_allow_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket).unwrap();
        let err = probe(&socket, None, |_| Ok("process 42 fixture-service".into())).unwrap_err();
        assert!(err.contains("process 42 fixture-service"), "{err}");
        assert!(socket.exists());
        drop(listener);
        for result in [
            Ok("process 42 fixture-service".to_string()),
            Err("holder check unavailable".to_string()),
        ] {
            let err = probe(&socket, None, |_| result.clone()).unwrap_err();
            assert!(err.contains("42") || err.contains("unavailable"), "{err}");
            assert!(socket.exists());
        }
    }

    #[test]
    fn a_process_that_closed_its_socket_still_blocks_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let pid = std::process::id();
        let err = probe(&socket, Some(pid), |_| Ok(String::new())).unwrap_err();
        assert!(err.contains(&pid.to_string()), "{err}");
        // A pid file needs an identified daemon, unlike the pid captured from our own job.
        use std::io::BufRead;
        use std::os::unix::fs::PermissionsExt;
        struct Daemon(std::process::Child);
        impl Drop for Daemon {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let program = dir.path().join("tadpoled");
        fs::write(&program, "#!/bin/sh\nprintf 'ready\\n'\nread line\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let mut daemon = Daemon(
            Command::new(&program)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut ready = String::new();
        std::io::BufReader::new(daemon.0.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready, "ready\n");
        let daemon_pid = daemon.0.id();
        fs::write(
            socket.with_file_name("tadpoled.pid"),
            daemon_pid.to_string(),
        )
        .unwrap();
        let err = probe(&socket, None, |_| Ok(String::new())).unwrap_err();
        assert!(err.contains(&daemon_pid.to_string()), "{err}");
    }

    #[test]
    fn a_foreign_live_pid_file_does_not_block_stale_socket_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        drop(stale_socket(&socket, false));
        fs::write(
            socket.with_file_name("tadpoled.pid"),
            std::process::id().to_string(),
        )
        .unwrap();
        probe(&socket, None, |_| Ok(String::new())).unwrap();
        assert!(!socket.exists());
    }

    #[test]
    fn a_replacement_socket_is_kept_by_the_final_inode_check() {
        // Between the last refused connect and the unlink, a daemon that starts can unlink the
        // old path and bind a new socket. The final check compares the inode again and leaves
        // the replacement alone (#655).
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        drop(stale_socket(&socket, false));
        let stale = fs::symlink_metadata(&socket).unwrap();
        fs::rename(&socket, dir.path().join("old")).unwrap();
        drop(UnixListener::bind(&socket).unwrap());
        let err = remove_if_same_inode(&socket, (stale.dev(), stale.ino())).unwrap_err();
        assert!(err.contains("changed"), "{err}");
        assert!(socket.exists(), "the replacement socket was removed");
        // The same inode still goes: prove the fixture is the stale one.
        let old = dir.path().join("old");
        remove_if_same_inode(&old, (stale.dev(), stale.ino())).unwrap();
        assert!(!old.exists());
        // A path that vanished needs no unlink.
        remove_if_same_inode(&old, (stale.dev(), stale.ino())).unwrap();
    }

    #[test]
    fn files_and_replaced_socket_paths_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        fs::write(&socket, "keep").unwrap();
        assert!(probe(&socket, None, |_| Ok(String::new())).is_err());
        assert_eq!(fs::read(&socket).unwrap(), b"keep");
        fs::remove_file(&socket).unwrap();
        drop(stale_socket(&socket, false));
        // Keep the old inode allocated so the new path cannot reuse it.
        let old = dir.path().join("old");
        assert!(probe(&socket, None, |_| {
            fs::rename(&socket, &old).unwrap();
            fs::write(&socket, "replacement").unwrap();
            Ok(String::new())
        })
        .is_err());
        assert_eq!(fs::read(&socket).unwrap(), b"replacement");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_remaining_client_does_not_keep_the_stopped_servers_socket_live() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let client = stale_socket(&socket, true).unwrap();
        probe(&socket, None, |socket| {
            holders(socket, Instant::now() + LIMIT)
        })
        .unwrap();
        assert!(!socket.exists());
        drop(client);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_holder_check_identifies_a_listener_and_accepts_a_stale_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket).unwrap();
        let who = holders(&socket, Instant::now() + LIMIT).unwrap();
        assert!(
            who.contains(&format!("process {}", std::process::id())),
            "{who}"
        );
        assert!(probe(&socket, None, |socket| holders(
            socket,
            Instant::now() + LIMIT
        ))
        .is_err());
        drop(listener);
        // Dropping the listener does not close it while a concurrent test's fork still holds the descriptor
        // (macOS cannot mark a new socket close-on-exec atomically; see `stale_socket`). The probe then sees a live
        // holder, and was right to. Build the stale fixture the way the other tests do: until refusal proves it.
        fs::remove_file(&socket).unwrap();
        drop(stale_socket(&socket, false));
        probe(&socket, None, |socket| {
            holders(socket, Instant::now() + LIMIT)
        })
        .unwrap();
        assert!(!socket.exists());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod launchd_tests {
    use super::*;
    use crate::launchd::{self, testing::*, SERVICE_LABEL};
    use std::cell::{Cell, RefCell};
    use std::os::unix::net::UnixListener;

    // macOS cannot mark a new socket close-on-exec atomically: a concurrent test's fork may
    // inherit a just-bound listener's descriptor, leaving the dropped socket still answering
    // (#533). Rebuild the leftover socket until refusal and an empty holder check prove it stale,
    // as `stale_socket` in the tests above does. Never wait on wall-clock time.
    fn leftover_stale_socket(socket: &Path) {
        for _ in 0..100 {
            drop(UnixListener::bind(socket).unwrap());
            let refused =
                matches!(connect(socket), Err(e) if e.kind() == io::ErrorKind::ConnectionRefused);
            if refused && holders(socket, Instant::now() + LIMIT).unwrap().is_empty() {
                return;
            }
            fs::remove_file(socket).unwrap();
        }
        panic!("could not build a stale socket fixture without an inherited server descriptor");
    }

    #[test]
    fn fake_bootout_returns_before_listener_closes_and_barrier_waits() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let dir = home.path().join("Library/Application Support/Tadpole");
        fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("tadpole.sock");
        let plist = env.plist_path(SERVICE_LABEL).unwrap();
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        fs::write(
            &plist,
            launchd::service_plist(
                &home.path().join("bin/tadpoled"),
                &socket,
                &dir.join("registry.db"),
                &dir.join("log"),
            ),
        )
        .unwrap();
        host.load(SERVICE_LABEL, None);
        let listener = RefCell::new(Some(UnixListener::bind(&socket).unwrap()));
        crate::service::stop_for_upgrade(&env).unwrap();
        assert_eq!(host.calls(), [format!("bootout gui/501/{SERVICE_LABEL}")]);
        assert!(
            connect(&socket).is_ok(),
            "bootout returned while the listener still answers"
        );
        let time = Cell::new(Duration::ZERO);
        wait(
            || {
                probe(&socket, None, |socket| {
                    holders(socket, Instant::now() + LIMIT)
                })
            },
            || time.get(),
            |d| {
                assert!(socket.exists(), "never unlink a live listener");
                time.set(time.get() + d);
                if time.get() >= Duration::from_millis(300) {
                    listener.borrow_mut().take();
                }
            },
        )
        .unwrap();
        // `wait` runs on the virtual clock, but each probe inspects the real socket. After the
        // listener is dropped at 300 ms, the next probe can still see a concurrent test's fork
        // holding the inherited descriptor (#533) and need an extra step before the socket is
        // proven stale. The barrier must not end before the drop, and must settle within three
        // extra 100 ms steps rather than run on toward LIMIT.
        let dropped_at = Duration::from_millis(300);
        assert!(
            time.get() >= dropped_at,
            "the wait ended before the listener was dropped: {:?}",
            time.get()
        );
        assert!(
            time.get() <= dropped_at + 3 * INTERVAL,
            "the wait took more than three extra steps after the drop: {:?}",
            time.get()
        );
        assert!(!socket.exists());
        // A half-stopped rerun: a leftover socket and an already unloaded agent.
        leftover_stale_socket(&socket);
        crate::service::stop_for_upgrade(&env).unwrap();
        assert!(
            socket.exists(),
            "stop must defer cleanup to the holder-checked barrier"
        );
        probe(&socket, None, |socket| {
            holders(socket, Instant::now() + LIMIT)
        })
        .unwrap();
        assert!(!socket.exists());
    }
}

#[cfg(test)]
mod isolation_tests {
    use crate::launchd::{AgentEnv, Host, LoadedJob};
    use crate::setup::{steps_service::RealServices, Services};
    use std::path::Path;
    use std::time::Duration;

    struct NoLaunchd;
    impl Host for NoLaunchd {
        fn bootstrap(&self, _: &str, _: &Path) -> Result<(), String> {
            panic!("must not register anything")
        }
        fn bootout(&self, _: &str, _: &str) -> Result<(), String> {
            panic!("must not stop another home's agent")
        }
        fn kickstart(&self, _: &str, _: &str) -> Result<(), String> {
            panic!("must not start anything")
        }
        fn print(&self, _: &str, _: &str) -> Option<LoadedJob> {
            panic!("must not read another home's agent")
        }
        fn process_started(&self, _: u32) -> Option<String> {
            None
        }
    }
    #[test]
    fn a_scratch_home_without_a_plist_never_queries_the_real_agents_pid() {
        let home = tempfile::tempdir().unwrap();
        let env = AgentEnv {
            home: Some(home.path().to_path_buf()),
            uid: Some(501),
            is_macos: true,
            host: &NoLaunchd,
            ready_wait: Duration::ZERO,
        };
        RealServices { env: &env }.stop_service().unwrap();
    }
}
