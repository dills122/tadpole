//! `tadpole service start|stop|status|install|uninstall`.
//!
//! By default `start` runs `tadpoled` as an ordinary background child process: no launchd, no
//! login item, never started on its own. Only after the owner opts in with `service install`
//! (a launchd user agent, see `launchd.rs`) do `start` and `stop` go through that agent, and
//! they say so. Everything the service
//! writes lives in one directory the user can see and delete: its socket, registry, log and
//! the pid file this module keeps. The default directory is `~/Library/Application Support/Tadpole`,
//! the same place the CLI and the app look for the socket, so `status` finds a service started
//! without `--dir`. `--dir` still picks another directory (tests and disposable runs).
//!
//! # Where things are
//!
//! - `paths`: the files of one service and the directory they are in;
//! - `probe`: what runs or is installed there, and clearing what a dead service left;
//! - `start_stop`: start and stop, by hand or through the agent;
//! - `login_agent`: install and uninstall the agent;
//! - `status`: is it running, how, and since when.
//!
//! Dependencies go one way: the last three use `probe` and `paths`, and not each other.
//! `login_agent` reads setup's record, and `setup` calls this module: the two used each other
//! before this file was split.

use crate::error::CliError;

mod login_agent;
mod paths;
mod probe;
mod start_stop;
mod status;
#[cfg(test)]
mod tests;

pub(crate) use login_agent::installed_daemon;
pub use login_agent::{install, uninstall};
#[cfg(test)]
pub(crate) use paths::{resolve_dir_with, Paths};
pub(crate) use probe::daemon_identity;
pub(crate) use start_stop::stop_for_upgrade;
pub use start_stop::{start, stop};
pub use status::status;

const DAEMON_NAME: &str = "tadpoled";

fn local(message: String) -> CliError {
    CliError::Local(message)
}
