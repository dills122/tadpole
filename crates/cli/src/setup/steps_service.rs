//! Steps 6 to 9: `service-login` (the launchd agent that starts the service at login),
//! `service` (start it now), `app` (remember where Tadpole.app is) and `app-login` (open the
//! app at login). The agent always records `~/.tadpole/bin/tadpoled`, never a path inside the
//! app bundle or a `target` folder. The two agents are opt-in: their own flag or a "yes".

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::manifest::AgentEntry;
use super::{Check, Consent, Ctx, Problem, Services, Step};
use crate::launchd::{self, AgentEnv, APP_LABEL, SERVICE_LABEL};
use crate::{app_login, service};

fn problem(what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem {
        what: what.into(),
        fix: fix.into(),
    }
}

fn daemon_path(ctx: &Ctx<'_>) -> Option<PathBuf> {
    ctx.install_dir().map(|d| d.join("bin/tadpoled"))
}

fn plist_of(ctx: &Ctx<'_>, label: &str) -> Option<PathBuf> {
    ctx.home.as_ref().map(|h| {
        h.join("Library/LaunchAgents")
            .join(format!("{label}.plist"))
    })
}

fn record_agent(ctx: &mut Ctx<'_>, label: &str) {
    if let Some(plist) = plist_of(ctx, label) {
        ctx.manifest.agents.retain(|a| a.label != label);
        ctx.manifest.agents.push(AgentEntry {
            label: label.to_string(),
            plist: plist.display().to_string(),
        });
    }
}

fn forget_agent(ctx: &mut Ctx<'_>, label: &str) {
    ctx.manifest.agents.retain(|a| a.label != label);
}

// ---- the real thing -------------------------------------------------------------------------

/// The real service and launchd, through the existing `service` and `app` commands.
pub struct RealServices<'a> {
    pub env: &'a AgentEnv<'a>,
}

impl RealServices<'_> {
    fn wait_for_stop(&self, stopped_pid: Option<u32>) -> Result<(), String> {
        let socket = self
            .socket()
            .ok_or("HOME is not set; cannot check the stopped service.")?;
        let start = std::time::Instant::now();
        super::stopped::wait(
            || self.stop_check(&socket, stopped_pid, start),
            || start.elapsed(),
            std::thread::sleep,
        )
    }
    /// One stop-barrier poll: launchd first (the pid-less caller cannot see a job whose
    /// process is alive but has not bound its socket yet, #655), then the socket itself.
    fn stop_check(
        &self,
        socket: &Path,
        stopped_pid: Option<u32>,
        start: std::time::Instant,
    ) -> Result<(), String> {
        if let Some(pid) = self.loaded_job(socket).and_then(|job| job.pid) {
            return Err(format!(
                "The service agent is loaded and its process {pid} is still running."
            ));
        }
        super::stopped::probe(socket, stopped_pid, |socket| {
            super::stopped::holders(socket, start + super::stopped::LIMIT)
        })
    }
    /// The service job launchd has loaded for this HOME and socket, if any. A job that is
    /// loaded without a process is stopped (launchd is not running it); a job of another home
    /// or another socket is never asked about.
    fn loaded_job(&self, socket: &Path) -> Option<launchd::LoadedJob> {
        self.env.guard().ok()?;
        let plist = self.env.plist_path(SERVICE_LABEL)?;
        let text = launchd::read_ours(&plist).ok().flatten()?;
        if !text.contains(&format!("<string>{}</string>", socket.display())) {
            return None;
        }
        self.env.host.print(&self.env.domain(), SERVICE_LABEL)
    }
    fn socket(&self) -> Option<PathBuf> {
        self.env
            .home
            .as_ref()
            .map(|h| h.join("Library/Application Support/Tadpole/tadpole.sock"))
    }
}

fn text<T>(r: Result<T, crate::error::CliError>) -> Result<(), String> {
    r.map(|_| ()).map_err(|e| e.human())
}

impl Services for RealServices<'_> {
    fn answers(&self) -> bool {
        self.socket()
            .is_some_and(|s| UnixStream::connect(s).is_ok())
    }
    fn manual_running(&self) -> bool {
        service::status(self.env, None)
            .map(|o| o.json["running"] == Value::Bool(true) && o.json["how"] == "manual")
            .unwrap_or(false)
    }
    fn stop_manual(&self) -> Result<(), String> {
        text(service::stop(self.env, None))
    }
    fn agent_runs(&self, daemon: &Path) -> bool {
        let Some(plist) = self.env.plist_path(SERVICE_LABEL) else {
            return false;
        };
        match launchd::read_ours(&plist) {
            Ok(Some(t)) => {
                launchd::program_arguments(&t)
                    .first()
                    .map(PathBuf::from)
                    .as_deref()
                    == Some(daemon)
                    && self
                        .env
                        .host
                        .print(&self.env.domain(), SERVICE_LABEL)
                        .is_some()
            }
            _ => false,
        }
    }
    fn install_agent(&self, daemon: &Path) -> Result<(), String> {
        text(service::install(
            self.env,
            None,
            Some(&daemon.display().to_string()),
        ))
    }
    fn start_plain(&self, daemon: &Path) -> Result<(), String> {
        text(service::start(
            self.env,
            None,
            Some(&daemon.display().to_string()),
        ))
    }
    fn app_login_installed(&self, app: &Path) -> bool {
        let Some(plist) = self.env.plist_path(APP_LABEL) else {
            return false;
        };
        matches!(launchd::read_ours(&plist), Ok(Some(t)) if t == launchd::app_plist(app))
    }
    fn install_app_login(&self, app: &Path) -> Result<(), String> {
        text(app_login::install_login(self.env, Some(app)))
    }
    fn uninstall_agent(&self) -> Result<(), String> {
        text(service::uninstall(self.env, None))
    }
    fn stop_service(&self) -> Result<(), String> {
        // launchctl bootout can return before the process exits. Remember its pid while
        // launchd still knows it, even if shutdown closes the listener before the registry.
        // status consults launchd only for a plist belonging to this HOME and socket.
        let pid = service::status(self.env, None)
            .ok()
            .and_then(|out| out.json["pid"].as_u64())
            .and_then(|pid| u32::try_from(pid).ok());
        text(service::stop_for_upgrade(self.env))?;
        self.wait_for_stop(pid)
    }
    fn wait_stopped(&self) -> Result<(), String> {
        self.wait_for_stop(None)
    }
    fn uninstall_app_login(&self) -> Result<(), String> {
        text(app_login::uninstall_login(self.env))
    }
    fn quit_app(&self, app: &Path) -> Result<(), String> {
        let Some(home) = self.env.home.as_deref() else {
            return Ok(());
        };
        // Only a running app is asked to quit: telling a closed app to quit could open it.
        if !crate::restart::app_running(home, app) {
            return Ok(());
        }
        let out = quit_app_command(app)
            .output()
            .map_err(|e| format!("cannot ask the app to quit: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

/// `osascript` asking the app at `app` to quit. The path goes in as an argument
/// (`on run argv`), never into the script text, so a `"` or `\` in it cannot
/// break the script or add AppleScript of its own (audit C F14).
fn quit_app_command(app: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new("/usr/bin/osascript");
    cmd.args([
        "-e",
        "on run argv",
        "-e",
        "tell application (item 1 of argv) to quit",
        "-e",
        "end run",
    ])
    .arg(app);
    cmd
}

// ---- service-login --------------------------------------------------------------------------

pub struct ServiceLogin;

impl Step for ServiceLogin {
    fn id(&self) -> &'static str {
        "service-login"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if ctx.flags.no_service {
            return Check::Skip("left out by --no-service".into());
        }
        let Some(daemon) = daemon_path(ctx) else {
            return Check::Refuse(problem(
                "HOME is not set.",
                "Run setup from a normal terminal.",
            ));
        };
        let recorded = ctx.manifest.agents.iter().any(|a| a.label == SERVICE_LABEL);
        if recorded && super::upgrade::upgrade_pending(ctx) {
            // The upgrade stops the service and with it the agent: load it again afterwards.
            return Check::Todo(format!(
                "load the service agent again after the upgrade, running {}",
                ctx.tilde(&daemon)
            ));
        }
        if ctx.services.agent_runs(&daemon) {
            return Check::Done(format!(
                "the service agent is loaded and runs {}",
                ctx.tilde(&daemon)
            ));
        }
        Check::Todo(format!(
            "make the service start at every login (a launchd agent that runs {}){}",
            ctx.tilde(&daemon),
            if ctx.services.manual_running() {
                "; the plain background service that is running now is stopped first"
            } else {
                ""
            }
        ))
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        // The user chose this agent on an earlier run (it is in the record): reloading it after
        // an upgrade is not a new choice.
        if ctx.manifest.agents.iter().any(|a| a.label == SERVICE_LABEL) {
            return Consent::Default;
        }
        let daemon = daemon_path(ctx).map(|d| ctx.tilde(&d)).unwrap_or_default();
        Consent::Own {
            granted: ctx.flags.login_service,
            question: format!(
                "Start the Tadpole service by itself at every login? (A launchd agent in ~/Library/LaunchAgents that runs {daemon}; `tadpole uninstall` removes it.) [y/N] "
            ),
            skipped_note: "not set up. To have the service start at every login, run `tadpole setup --login-service`.".into(),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let daemon = daemon_path(ctx).expect("checked");
        if !daemon.is_file() {
            return Err(problem(
                format!(
                    "{} is not there yet, so there is nothing for the agent to run.",
                    ctx.tilde(&daemon)
                ),
                "Run setup again so the programs are copied first.",
            ));
        }
        if ctx.services.manual_running() {
            ctx.services.stop_manual().map_err(|e| {
                problem(
                    format!("Could not stop the running service first: {e}"),
                    "Run `tadpole service stop`, then setup again.",
                )
            })?;
        }
        ctx.services
            .install_agent(&daemon)
            .map_err(|e| problem(e, "Fix what it says, then run setup again."))?;
        record_agent(ctx, SERVICE_LABEL);
        Ok(format!(
            "installed the service agent, running {}",
            ctx.tilde(&daemon)
        ))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        let daemon = daemon_path(ctx).expect("checked");
        if ctx.services.agent_runs(&daemon) {
            Ok(())
        } else {
            Err(problem(
                "The service agent is not loaded after installing it.",
                "Run `tadpole service status`, then `tadpole service install`.",
            ))
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        ctx.services
            .uninstall_agent()
            .map_err(|e| problem(e, "Run `tadpole service uninstall`."))?;
        forget_agent(ctx, SERVICE_LABEL);
        Ok("removed the service agent".into())
    }
}

// ---- service --------------------------------------------------------------------------------

pub struct ServiceNow;

impl Step for ServiceNow {
    fn id(&self) -> &'static str {
        "service"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        if ctx.flags.no_service {
            return Check::Skip("left out by --no-service".into());
        }
        if super::upgrade::upgrade_pending(ctx) {
            // The upgrade stops the service first; this starts the new one.
            Check::Todo("start the service again with the new version".into())
        } else if ctx.services.answers() {
            Check::Done("the service answers".into())
        } else {
            Check::Todo(
                "start the service now (a background process; it stops when you stop it or restart the Mac, unless you chose the login agent)"
                    .into(),
            )
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        // The login agent, when chosen, has already started it.
        if ctx.services.answers() {
            return Ok("the service was already running".into());
        }
        let daemon = daemon_path(ctx).expect("checked");
        ctx.services
            .start_plain(&daemon)
            .map_err(|e| problem(e, "Fix what it says, then run setup again."))?;
        Ok("started the service".into())
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        if ctx.services.answers() {
            Ok(())
        } else {
            Err(problem(
                "The service does not answer after starting it.",
                "Run `tadpole doctor`, or look at the log in ~/Library/Application Support/Tadpole/tadpoled.log.",
            ))
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        ctx.services
            .stop_service()
            .map_err(|e| problem(e, "Run `tadpole service stop`."))?;
        Ok("stopped the service".into())
    }
}

// ---- app ------------------------------------------------------------------------------------

/// Where `Tadpole.app` is: `--app`, else the app this program runs from (`X.app/Contents/Helpers`),
/// else the source-build place. `Ok(None)` when there is none (fine for a source build).
fn resolve_app(ctx: &Ctx<'_>) -> Result<Option<PathBuf>, Problem> {
    if let Some(given) = &ctx.flags.app {
        let p = PathBuf::from(given);
        if p.is_absolute() && p.is_dir() {
            return Ok(Some(p));
        }
        return Err(problem(
            format!("`--app {given}` is not a folder, or not a full path."),
            "Give the full path of Tadpole.app, for example /Applications/Tadpole.app.",
        ));
    }
    let from = ctx
        .flags
        .from
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| ctx.exe_dir.clone());
    if let Some(from) = from {
        if let Some(app) = from
            .ancestors()
            .find(|a| a.extension().is_some_and(|e| e == "app") && a.is_dir())
        {
            return Ok(Some(app.to_path_buf()));
        }
    }
    Ok(ctx
        .home
        .as_deref()
        .map(app_login::bundle_path)
        .filter(|p| p.is_dir()))
}

pub struct AppPath;

impl Step for AppPath {
    fn id(&self) -> &'static str {
        "app"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        match resolve_app(ctx) {
            Err(p) => Check::Refuse(p),
            Ok(None) => Check::Skip(
                "no Tadpole.app found (fine for a source build; use `--app <path>` if you have one)".into(),
            ),
            Ok(Some(app)) if ctx.manifest.app_path.as_deref() == Some(&*app.display().to_string()) => {
                Check::Done(format!("the app is recorded at {}", app.display()))
            }
            Ok(Some(app)) => Check::Todo(format!(
                "remember where Tadpole.app is ({}), so the login item opens it there",
                app.display()
            )),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let app = resolve_app(ctx)?.expect("checked");
        ctx.manifest.app_path = Some(app.display().to_string());
        Ok(format!("recorded the app at {}", app.display()))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        match &ctx.manifest.app_path {
            Some(p) if Path::new(p).is_dir() => Ok(()),
            _ => Err(problem(
                "The app is not where it was recorded.",
                "Run setup again.",
            )),
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        ctx.manifest.app_path = None;
        Ok("forgot the app's place (the app itself stays)".into())
    }
}

// ---- app-login ------------------------------------------------------------------------------

pub struct AppLogin;

impl Step for AppLogin {
    fn id(&self) -> &'static str {
        "app-login"
    }
    fn check(&self, ctx: &Ctx<'_>) -> Check {
        match resolve_app(ctx) {
            Err(p) => Check::Refuse(p),
            Ok(None) => Check::Skip("no Tadpole.app to open".into()),
            Ok(Some(app)) if ctx.services.app_login_installed(&app) => {
                Check::Done(format!("the app opens at login from {}", app.display()))
            }
            Ok(Some(app)) => Check::Todo(format!(
                "open Tadpole at every login from {} (takes effect at your next login; the app is not started now)",
                app.display()
            )),
        }
    }
    fn consent(&self, ctx: &Ctx<'_>) -> Consent {
        let app = resolve_app(ctx)
            .ok()
            .flatten()
            .map(|a| a.display().to_string())
            .unwrap_or_default();
        Consent::Own {
            granted: ctx.flags.login_app,
            question: format!(
                "Open the Tadpole app at every login? (A launchd agent in ~/Library/LaunchAgents that opens {app}; `tadpole uninstall` removes it.) [y/N] "
            ),
            skipped_note: "not set up. To open the app at every login, run `tadpole setup --login-app`.".into(),
        }
    }
    fn apply(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        let app = resolve_app(ctx)?.expect("checked");
        ctx.services
            .install_app_login(&app)
            .map_err(|e| problem(e, "Fix what it says, then run setup again."))?;
        record_agent(ctx, APP_LABEL);
        Ok(format!("the app will open at login from {}", app.display()))
    }
    fn verify(&self, ctx: &Ctx<'_>) -> Result<(), Problem> {
        match resolve_app(ctx)? {
            Some(app) if ctx.services.app_login_installed(&app) => Ok(()),
            _ => Err(problem(
                "The login agent is not in place after installing it.",
                "Run `tadpole app install-login`.",
            )),
        }
    }
    fn undo(&self, ctx: &mut Ctx<'_>) -> Result<String, Problem> {
        ctx.services
            .uninstall_app_login()
            .map_err(|e| problem(e, "Run `tadpole app uninstall-login`."))?;
        forget_agent(ctx, APP_LABEL);
        Ok("removed the app login agent".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launchd::{self, testing::*, SERVICE_LABEL};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    /// A temporary home with a service plist that records `socket`.
    fn home_with_service_plist(home: &Path, env: &AgentEnv<'_>) -> PathBuf {
        let dir = home.join("Library/Application Support/Tadpole");
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("tadpole.sock");
        let plist = env.plist_path(SERVICE_LABEL).unwrap();
        std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
        std::fs::write(
            &plist,
            launchd::service_plist(
                &home.join("bin/tadpoled"),
                &socket,
                &dir.join("registry.db"),
                &dir.join("log"),
            ),
        )
        .unwrap();
        socket
    }

    #[test]
    fn a_loaded_agent_keeps_the_stop_barrier_closed_before_it_binds() {
        // wait_stopped had no pid: launchd knows the job and its process is alive, but the
        // process has not bound its socket yet. Asking launchd keeps the barrier closed (#655).
        let home = tempfile::tempdir().unwrap();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let socket = home_with_service_plist(home.path(), &env);
        host.load(SERVICE_LABEL, Some(4242));
        let services = RealServices { env: &env };
        let time = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let err = super::super::stopped::wait(
            || {
                polls.set(polls.get() + 1);
                services.stop_check(&socket, None, Instant::now())
            },
            || time.get(),
            |d| time.set(time.get() + d),
        )
        .unwrap_err();
        assert!(err.contains("process 4242"), "{err}");
        assert!(err.contains("agent"), "{err}");
        assert_eq!(polls.get(), 101, "it kept asking until the bound");
    }

    #[test]
    fn a_loaded_agent_with_no_process_is_stopped() {
        let home = tempfile::tempdir().unwrap();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let socket = home_with_service_plist(home.path(), &env);
        host.load(SERVICE_LABEL, None);
        let services = RealServices { env: &env };
        services.stop_check(&socket, None, Instant::now()).unwrap();
    }

    #[test]
    fn a_loaded_job_for_another_home_is_never_queried() {
        // No plist of ours: a job with the same label belongs to someone else. The barrier
        // must not ask launchd about it, and a missing socket is stopped.
        let home = tempfile::tempdir().unwrap();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        host.load(SERVICE_LABEL, Some(4242));
        let services = RealServices { env: &env };
        services
            .stop_check(&services.socket().unwrap(), None, Instant::now())
            .unwrap();
        assert!(host.prints().is_empty(), "{:?}", host.prints());
    }

    #[test]
    fn the_app_path_reaches_osascript_as_an_argument_never_as_script_text() {
        let app = Path::new("/Apps/My \"Odd\" \\ App.app\" to quit\ndo shell script \"x");
        let cmd = quit_app_command(app);
        assert_eq!(cmd.get_program(), "/usr/bin/osascript");
        let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
        let script = [
            "-e",
            "on run argv",
            "-e",
            "tell application (item 1 of argv) to quit",
            "-e",
            "end run",
        ];
        assert_eq!(args.len(), script.len() + 1);
        for (got, want) in args.iter().zip(script) {
            assert_eq!(*got, want);
        }
        assert_eq!(
            args[script.len()],
            app.as_os_str(),
            "the path, verbatim, last"
        );
    }
}
