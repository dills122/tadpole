//! The `treepoold` background service.

#[allow(dead_code)] // Wired into the server by item 2.2; handlers use more of it over time.
mod registry;
mod server;

use std::path::PathBuf;
use std::sync::Arc;

/// Where the daemon keeps its files.
#[derive(Debug, PartialEq, Eq)]
struct Config {
    socket: PathBuf,
    database: PathBuf,
}

const USAGE: &str = "usage: treepoold [--socket <path>] [--db <path>]";

/// `~/Library/Application Support/Treepool`, the per-user location the API docs show.
fn default_dir(home: Option<PathBuf>) -> Result<PathBuf, String> {
    let home = home.ok_or("HOME is not set; pass --socket and --db")?;
    Ok(home.join("Library/Application Support/Treepool"))
}

fn parse_args(
    args: impl IntoIterator<Item = String>,
    home: Option<PathBuf>,
) -> Result<Config, String> {
    let (mut socket, mut database) = (None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = args.next().map(PathBuf::from);
        match (arg.as_str(), value) {
            ("--socket", Some(v)) => socket = Some(v),
            ("--db", Some(v)) => database = Some(v),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let defaults = || default_dir(home.clone());
    Ok(Config {
        socket: match socket {
            Some(s) => s,
            None => defaults()?.join("treepool.sock"),
        },
        database: match database {
            Some(d) => d,
            None => defaults()?.join("registry.db"),
        },
    })
}

fn run(config: Config) -> Result<(), String> {
    if let Some(dir) = config
        .database
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let registry = registry::Registry::open(&config.database)
        .map_err(|e| format!("registry {}: {e}", config.database.display()))?;
    let listener = server::bind(&config.socket)
        .map_err(|e| format!("socket {}: {e}", config.socket.display()))?;
    eprintln!(
        "treepoold: serving {} on {}",
        server::API_VERSION,
        config.socket.display()
    );
    Arc::new(server::Server::new(registry)).serve(listener);
    Ok(())
}

fn main() -> std::process::ExitCode {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let config = match parse_args(std::env::args().skip(1), home) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("treepoold: {e}");
            return std::process::ExitCode::from(2);
        }
    };
    match run(config) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("treepoold: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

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
            PathBuf::from("/Users/u/Library/Application Support/Treepool/treepool.sock")
        );
        assert!(c.database.ends_with("Treepool/registry.db"));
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
