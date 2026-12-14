//! The `tadpoled` background service.

#[allow(dead_code)] // The live loop uses refresh and to_value; the rest is for tests.
mod adopt;
mod cleanup;
mod collect;
mod coverage;
mod deps_report;
#[allow(dead_code)] // confirm_move and allows_new_work are not exposed over RPC yet.
mod enroll;
mod force;
mod install_epoch;
mod leave;
#[allow(dead_code)] // read is for tests and the shim; the daemon only writes.
mod marker;
mod migrate;
mod reconcile;
mod recovery;
#[allow(dead_code)] // In use by the server and reconcile; some of the API is only used by tests.
mod registry;
mod removal_journal;
mod remove;
mod server;
#[allow(dead_code)] // The admission call site lands with the create path; tests use it.
mod space_policy;
mod space_report;
mod spool;
#[cfg(test)]
#[path = "../../test_child.rs"]
mod test_child;
#[cfg(test)]
mod testsupport;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Where the daemon keeps its files.
#[derive(Debug, PartialEq, Eq)]
struct Config {
    socket: PathBuf,
    database: PathBuf,
    live: server::LiveConfig,
}

const USAGE: &str = "usage: tadpoled [--socket <path>] [--db <path>] \
[--reconcile-secs <n>] [--spool-ms <n>]";

/// `~/Library/Application Support/Tadpole`, the per-user location the API docs show.
fn default_dir(home: Option<PathBuf>) -> Result<PathBuf, String> {
    let home = home.ok_or("HOME is not set; pass --socket and --db")?;
    Ok(home.join("Library/Application Support/Tadpole"))
}

fn positive(v: &std::path::Path) -> Result<u64, String> {
    v.to_str()
        .and_then(|t| t.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| USAGE.to_owned())
}

fn parse_args(
    args: impl IntoIterator<Item = String>,
    home: Option<PathBuf>,
) -> Result<Config, String> {
    let (mut socket, mut database) = (None, None);
    let mut live = server::LiveConfig::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = args.next().map(PathBuf::from);
        match (arg.as_str(), value) {
            ("--socket", Some(v)) => socket = Some(v),
            ("--db", Some(v)) => database = Some(v),
            // How often the live loops work; the defaults suit people, tests go faster.
            ("--reconcile-secs", Some(v)) => {
                live.reconcile_every = Duration::from_secs(positive(&v)?);
            }
            ("--spool-ms", Some(v)) => live.spool_every = Duration::from_millis(positive(&v)?),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let defaults = || default_dir(home.clone());
    Ok(Config {
        socket: match socket {
            Some(s) => s,
            None => defaults()?.join("tadpole.sock"),
        },
        database: match database {
            Some(d) => d,
            None => defaults()?.join("registry.db"),
        },
        live,
    })
}

/// Bind the socket and open the registry. Split from `run` so tests can start a daemon
/// without blocking in `serve`.
fn prepare(
    config: &Config,
) -> Result<(std::os::unix::net::UnixListener, registry::Registry), String> {
    // Bind first: a second daemon learns the socket is taken before it touches the
    // database. Both directories are created private (0700), never with the umask.
    let listener = server::bind(&config.socket)
        .map_err(|e| format!("socket {}: {e}", config.socket.display()))?;
    if let Some(dir) = config
        .database
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        server::ensure_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Taken before the open creates the file: an upgrade from a build that recorded no
    // install date dates it from the registry's own age, not from the upgrade.
    let prior_birth = install_epoch::db_birth(&config.database);
    let mut registry = registry::Registry::open(&config.database)
        .map_err(|e| format!("registry {}: {e}", config.database.display()))?;
    // The install date is set once, at the first start ever, and never changes (item
    // INSTALL-EPOCH). Failing to record it only means today's behavior, so it is not fatal.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    if let Err(e) = install_epoch::ensure(&config.database, &mut registry, now, prior_birth) {
        eprintln!("tadpoled: install date not recorded: {e}");
    }
    Ok((listener, registry))
}

/// Move old-name per-user state first (CR 7.6: only for the default directory), then bind
/// and open the registry. Split from `run` so tests can start without blocking in `serve`.
fn start(
    config: &Config,
    home: Option<&std::path::Path>,
) -> Result<(std::os::unix::net::UnixListener, registry::Registry), String> {
    if let Some(home) = home {
        match migrate::migrate_if_default(home, &config.socket, &config.database)? {
            migrate::UserDirMove::Moved => {
                eprintln!("tadpoled: moved the per-user directory to its new name");
            }
            migrate::UserDirMove::NothingToDo => {}
            migrate::UserDirMove::Refused(why) | migrate::UserDirMove::NeedsAttention(why) => {
                return Err(format!(
                    "not starting, the old per-user directory was not moved: {why}"
                ));
            }
        }
    }
    prepare(config)
}

fn run(config: Config, home: Option<PathBuf>) -> Result<(), String> {
    let (listener, registry) = start(&config, home.as_deref())?;
    for (repo, why) in migrate::migrate_registered(&registry) {
        eprintln!("tadpoled: repository {repo}: state not migrated: {why}");
    }
    eprintln!(
        "tadpoled: serving {} on {}",
        server::API_VERSION,
        config.socket.display()
    );
    // The socket path is reported by diagnostics.status; the schema wants it absolute.
    let socket = std::path::absolute(&config.socket).unwrap_or_else(|_| config.socket.clone());
    // Settle anything a crash or a kill left half-done (item 2.8) before serving: the
    // backend finishes or rolls back from the journal and the disk, and keeps what it
    // cannot prove safe to remove. One line of counts is logged if anything happened.
    recovery::at_startup(&registry, &tadpole_core::git::Git::new());
    let server = server::Server::new(registry)
        .with_socket_path(socket.clone())
        .with_epochs_file(install_epoch::export_path(&socket));
    server.export_epochs();
    // Make every repository's shim marker agree with the registry before serving.
    let failed = server.sync_markers();
    if failed > 0 {
        eprintln!("tadpoled: {failed} repository marker(s) could not be written");
    }
    // The reconcile loop and the spool watcher: worktrees the shim makes show up without
    // a pause and resume, and coverage is settled.
    server.start_live(config.live, tadpole_core::git::Git::new());
    // Make the first look of every worktree now, so the first screen finds them done.
    server.prewarm_looks();
    Arc::new(server).serve(listener);
    Ok(())
}

fn main() -> std::process::ExitCode {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let config = match parse_args(std::env::args().skip(1), home.clone()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("tadpoled: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    match run(config, home) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tadpoled: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod legacy_names_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn explicit_paths_need_no_home() {
        let c = parse_args(args(&["--socket", "/t/s.sock", "--db", "/t/r.db"]), None).unwrap();
        assert_eq!(c.socket, PathBuf::from("/t/s.sock"));
        assert_eq!(c.database, PathBuf::from("/t/r.db"));
    }

    #[test]
    fn defaults_live_under_application_support() {
        let c = parse_args(args(&[]), Some(PathBuf::from("/Users/u"))).unwrap();
        assert_eq!(
            c.socket,
            PathBuf::from("/Users/u/Library/Application Support/Tadpole/tadpole.sock")
        );
        assert!(c.database.ends_with("Tadpole/registry.db"));
    }

    #[test]
    fn startup_creates_private_directories_and_a_second_daemon_stops_early() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            socket: dir.path().join("run/d/t.sock"),
            database: dir.path().join("data/x/r.db"),
            live: server::LiveConfig::default(),
        };
        let first = prepare(&config).expect("first daemon starts");
        for d in ["run", "run/d", "data", "data/x"] {
            assert_eq!(mode(&dir.path().join(d)), 0o700, "{d}");
        }
        let other = Config {
            socket: config.socket.clone(),
            database: dir.path().join("other/r.db"),
            live: server::LiveConfig::default(),
        };
        let Err(err) = prepare(&other) else {
            panic!("second daemon must be refused");
        };
        assert!(err.contains("already listening"), "{err}");
        assert!(
            !dir.path().join("other").exists(),
            "database path untouched"
        );
        drop(first);
    }

    #[test]
    fn live_intervals_are_flags_and_must_be_positive_numbers() {
        let c = parse_args(
            args(&[
                "--socket",
                "/s",
                "--db",
                "/d",
                "--reconcile-secs",
                "2",
                "--spool-ms",
                "50",
            ]),
            None,
        )
        .unwrap();
        assert_eq!(c.live.reconcile_every, Duration::from_secs(2));
        assert_eq!(c.live.spool_every, Duration::from_millis(50));
        for bad in ["0", "x", "-1"] {
            assert!(
                parse_args(
                    args(&["--socket", "/s", "--db", "/d", "--spool-ms", bad]),
                    None
                )
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn missing_home_without_paths_is_an_error() {
        assert!(parse_args(args(&[]), None).is_err());
    }

    #[test]
    fn unknown_or_dangling_flags_print_usage() {
        assert_eq!(parse_args(args(&["--bogus", "x"]), None), Err(USAGE.into()));
        assert_eq!(parse_args(args(&["--socket"]), None), Err(USAGE.into()));
    }
}
