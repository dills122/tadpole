//! `service status`: is it running, how, and since when. It only reads.
//!
//! It looks at the agent's process first, then at the pid file, then at whether anything answers
//! on the socket. That last one is reported as a process this command did not start.

use serde_json::json;

use super::paths::{explain, resolve_dir_with, Paths};
use super::probe::{agent_for, can_connect, running_pid};
use crate::commands::Output;
use crate::error::{exit, CliError};
use crate::launchd::{AgentEnv, SERVICE_LABEL};

/// `tadpole service status`: is it running, how, and since when.
pub fn status(env: &AgentEnv, dir: Option<&str>) -> Result<Output, CliError> {
    let paths = Paths::new(resolve_dir_with(dir, env.home.clone())?);
    let agent = agent_for(env, &paths).is_some();
    let job = agent
        .then(|| env.host.print(&env.domain(), SERVICE_LABEL))
        .flatten();
    let agent_line = match (agent, &job) {
        (true, Some(_)) => "launchd agent: installed and loaded (starts at login)".to_string(),
        (true, None) => "launchd agent: installed but not loaded (after `tadpole service stop`; it loads at your next login, or run `tadpole service start`)".to_string(),
        _ => "launchd agent: not installed (`tadpole service install` makes the service start by itself after a restart)".to_string(),
    };
    let (running, how, pid, note): (bool, &str, Option<u32>, String) =
        if let Some(pid) = job.as_ref().and_then(|j| j.pid) {
            (true, "launchd_agent", Some(pid), "the launchd agent".into())
        } else if let Some(pid) = running_pid(&paths) {
            (
                true,
                "manual",
                Some(pid),
                "a manual background process (`tadpole service start` without the agent)".into(),
            )
        } else if can_connect(&paths.socket) {
            (
                true,
                "unknown",
                None,
                "a process this command did not start".into(),
            )
        } else {
            (false, "none", None, String::new())
        };
    let since = pid.and_then(|p| env.host.process_started(p));
    let text = if running {
        format!(
            "The Tadpole service is running, started by {note}{}{}.\n{agent_line}\n{}",
            pid.map(|p| format!(", process {p}")).unwrap_or_default(),
            since
                .as_ref()
                .map(|s| format!(", since {s}"))
                .unwrap_or_default(),
            explain(&paths)
        )
    } else {
        format!(
            "The Tadpole service is not running. Plain Git keeps working; coverage, inventory and the app are blind until it runs.\nStart it with `tadpole service start`.\n{agent_line}\n{}",
            explain(&paths)
        )
    };
    let mut out = Output::ok(
        json!({
            "running": running, "how": how, "pid": pid, "since": since,
            "agent_installed": agent, "agent_loaded": job.is_some(),
            "dir": paths.dir, "socket": paths.socket,
        }),
        text,
    );
    if !running {
        out.code = exit::NOT_RUNNING;
    }
    Ok(out)
}
