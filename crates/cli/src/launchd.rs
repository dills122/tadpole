//! launchd user agents for Tadpole: the one that keeps the service running after a restart
//! (`tadpole service install`) and the one that opens the tray app at login
//! (`tadpole app install-login`).
//!
//! Both are opt-in and fully reversible. Everything that touches the machine goes through
//! two seams so tests never reach the real LaunchAgents folder or the real launchd domain:
//! [`AgentEnv`] carries the home directory, user id, platform and the [`Host`] that runs
//! `launchctl`, and tests give it a temporary home and a fake host. Only `main.rs` builds
//! the real one.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::CliError;

pub const SERVICE_LABEL: &str = "io.github.dills122.tadpole.service";
pub const APP_LABEL: &str = "io.github.dills122.tadpole.app";

/// A line inside every plist this program writes. `uninstall` removes only a file that
/// carries it, so a plist someone else put at the same path is never deleted.
pub const OWNER_MARK: &str = "Written by `tadpole` (Tadpole). Remove with `tadpole";

/// The line plists written before the rename carry. Still ours to read, rewrite and remove:
/// `service install` rewrites such a plist and `uninstall` removes it (R1 change request 7.2).
const LEGACY_OWNER_MARK: &str = "Written by `treepool` (Tadpole). Remove with `treepool"; // legacy-name: plists written before the rename

/// What `launchctl print` says about a loaded job.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadedJob {
    pub pid: Option<u32>,
}

/// The machine, as far as launchd is concerned. The real one runs `/bin/launchctl`; tests
/// use a fake that records calls.
pub trait Host {
    fn bootstrap(&self, domain: &str, plist: &Path) -> Result<(), String>;
    fn bootout(&self, domain: &str, label: &str) -> Result<(), String>;
    fn kickstart(&self, domain: &str, label: &str) -> Result<(), String>;
    /// `None` when the job is not loaded in that domain.
    fn print(&self, domain: &str, label: &str) -> Option<LoadedJob>;
    /// When process `pid` started, as `ps` prints it.
    fn process_started(&self, pid: u32) -> Option<String>;
}

pub struct RealHost;

fn launchctl(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("/bin/launchctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run launchctl: {e}"))
}

fn launchctl_ok(args: &[&str]) -> Result<(), String> {
    let out = launchctl(args)?;
    if out.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    Err(format!(
        "launchctl {} failed ({}): {}",
        args.first().copied().unwrap_or(""),
        out.status,
        text.trim()
    ))
}

impl Host for RealHost {
    fn bootstrap(&self, domain: &str, plist: &Path) -> Result<(), String> {
        launchctl_ok(&["bootstrap", domain, &plist.display().to_string()])
    }
    fn bootout(&self, domain: &str, label: &str) -> Result<(), String> {
        launchctl_ok(&["bootout", &format!("{domain}/{label}")])
    }
    fn kickstart(&self, domain: &str, label: &str) -> Result<(), String> {
        launchctl_ok(&["kickstart", &format!("{domain}/{label}")])
    }
    fn print(&self, domain: &str, label: &str) -> Option<LoadedJob> {
        let out = launchctl(&["print", &format!("{domain}/{label}")]).ok()?;
        out.status
            .success()
            .then(|| parse_print(&String::from_utf8_lossy(&out.stdout)))
    }
    fn process_started(&self, pid: u32) -> Option<String> {
        let out = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !text.is_empty()).then_some(text)
    }
}

/// The job's own `pid = N` line (the first one; later ones belong to sub-sections).
pub fn parse_print(text: &str) -> LoadedJob {
    let pid = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pid = "))
        .find_map(|n| n.trim().parse().ok());
    LoadedJob { pid }
}

/// Everything the launchd commands need from the machine.
pub struct AgentEnv<'a> {
    pub home: Option<PathBuf>,
    pub uid: Option<u32>,
    pub is_macos: bool,
    pub host: &'a dyn Host,
    /// How long `install` waits for the service to answer before it says it has not yet.
    pub ready_wait: Duration,
}

impl<'a> AgentEnv<'a> {
    /// This account, this machine. Only `main.rs` calls it.
    pub fn real(host: &'a RealHost) -> AgentEnv<'a> {
        let uid = Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok());
        AgentEnv {
            home: std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from),
            uid,
            is_macos: cfg!(target_os = "macos"),
            host,
            ready_wait: Duration::from_secs(10),
        }
    }

    pub fn agents_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|h| h.join("Library/LaunchAgents"))
    }

    pub fn logs_dir(&self) -> Option<PathBuf> {
        self.home.as_ref().map(|h| h.join("Library/Logs/Tadpole"))
    }

    pub fn plist_path(&self, label: &str) -> Option<PathBuf> {
        self.agents_dir().map(|d| d.join(format!("{label}.plist")))
    }

    pub fn domain(&self) -> String {
        format!("gui/{}", self.uid.unwrap_or(0))
    }

    /// The refusals every launchd command shares: macOS only, never as root.
    pub fn guard(&self) -> Result<(), CliError> {
        if !self.is_macos {
            return Err(CliError::Local(
                "This needs macOS: it sets up a launchd agent, and launchd only exists there. Nothing was changed."
                    .into(),
            ));
        }
        match self.uid {
            Some(0) => Err(CliError::Local(
                "Do not run this as root (or with sudo). The agent belongs to your own login, in your own \
                 ~/Library/LaunchAgents. Run it as yourself. Nothing was changed."
                    .into(),
            )),
            None => Err(CliError::Local(
                "Cannot tell which user this is (`id -u` failed), so nothing was changed.".into(),
            )),
            Some(_) if self.home.is_none() => Err(CliError::Local(
                "HOME is not set, so there is no ~/Library/LaunchAgents to use. Nothing was changed."
                    .into(),
            )),
            Some(_) => Ok(()),
        }
    }
}

// ---- plist text -----------------------------------------------------------------------

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn strings(items: &[String]) -> String {
    items
        .iter()
        .map(|s| format!("\t\t<string>{}</string>\n", xml(s)))
        .collect()
}

const PLIST_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n";

/// The service agent: the same command line `tadpole service start` runs (pinned binary,
/// socket and registry), started at login, restarted only if it fails. No secrets and a
/// minimal PATH.
pub fn service_plist(daemon: &Path, socket: &Path, db: &Path, log: &Path) -> String {
    let argv = [
        daemon.display().to_string(),
        "--socket".to_string(),
        socket.display().to_string(),
        "--db".to_string(),
        db.display().to_string(),
    ];
    format!(
        "{PLIST_HEAD}<!-- {mark} service uninstall`. -->\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>Label</key>\n\t<string>{label}</string>\n\
\t<key>ProgramArguments</key>\n\t<array>\n{argv}\t</array>\n\
\t<key>RunAtLoad</key>\n\t<true/>\n\
\t<key>KeepAlive</key>\n\t<dict>\n\t\t<key>SuccessfulExit</key>\n\t\t<false/>\n\t</dict>\n\
\t<key>ThrottleInterval</key>\n\t<integer>10</integer>\n\
\t<key>StandardOutPath</key>\n\t<string>{log}</string>\n\
\t<key>StandardErrorPath</key>\n\t<string>{log}</string>\n\
\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>PATH</key>\n\t\t<string>/usr/bin:/bin:/usr/sbin:/sbin</string>\n\t</dict>\n\
</dict>\n</plist>\n",
        mark = OWNER_MARK,
        label = SERVICE_LABEL,
        argv = strings(&argv),
        log = xml(&log.display().to_string()),
    )
}

/// The login item: `open -a <bundle>` once per login. No KeepAlive, so quitting the app
/// stays quit.
pub fn app_plist(bundle: &Path) -> String {
    let argv = [
        "/usr/bin/open".to_string(),
        "-a".to_string(),
        bundle.display().to_string(),
    ];
    format!(
        "{PLIST_HEAD}<!-- {mark} app uninstall-login`. -->\n\
<plist version=\"1.0\">\n<dict>\n\
\t<key>Label</key>\n\t<string>{label}</string>\n\
\t<key>ProgramArguments</key>\n\t<array>\n{argv}\t</array>\n\
\t<key>RunAtLoad</key>\n\t<true/>\n\
</dict>\n</plist>\n",
        mark = OWNER_MARK,
        label = APP_LABEL,
        argv = strings(&argv),
    )
}

/// The strings of the `ProgramArguments` array, unescaped. Reads only the plists this
/// program writes (one `<string>` per line); anything else gives an empty list.
pub fn program_arguments(plist: &str) -> Vec<String> {
    let Some(start) = plist.find("<key>ProgramArguments</key>") else {
        return Vec::new();
    };
    let rest = &plist[start..];
    let Some(end) = rest.find("</array>") else {
        return Vec::new();
    };
    rest[..end]
        .split("<string>")
        .skip(1)
        .filter_map(|chunk| chunk.split("</string>").next())
        .map(|raw| {
            raw.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        })
        .collect()
}

/// Was this plist written before the rename (it carries the old owner line)?
pub fn is_legacy(plist: &str) -> bool {
    plist.contains(LEGACY_OWNER_MARK) && !plist.contains(OWNER_MARK)
}

// ---- files ----------------------------------------------------------------------------

/// Is there a plist of ours at `path`? `Ok(None)` if no file; `Err` text if a file we did
/// not write is there.
pub fn read_ours(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) if text.contains(OWNER_MARK) || text.contains(LEGACY_OWNER_MARK) => Ok(Some(text)),
        Ok(_) => Err(format!(
            "{} exists but Tadpole did not write it, so it was left alone.",
            path.display()
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// Write the plist next to its final name, then rename it in: launchd never sees half a file.
/// Mode 0644: launchd refuses a plist writable by group or others.
pub fn write_plist(path: &Path, text: &str) -> Result<(), CliError> {
    let dir = path
        .parent()
        .ok_or_else(|| CliError::Local(format!("{} has no folder.", path.display())))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(dir)
        .map_err(|e| CliError::Local(format!("Cannot create {}: {e}.", dir.display())))?;
    let tmp = dir.join(format!(
        ".{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("agent")
    ));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        CliError::Local(format!("Cannot write {}: {e}.", path.display()))
    })
}

#[cfg(test)]
pub mod testing {
    //! A fake launchd for tests: records every call, never touches the machine.
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct FakeHost {
        pub calls: RefCell<Vec<String>>,
        /// Every `print` query, as `domain/label`.
        pub prints: RefCell<Vec<String>>,
        /// label -> pid (None = loaded but not running)
        pub loaded: RefCell<HashMap<String, Option<u32>>>,
        pub fail_bootstrap: RefCell<Option<String>>,
    }

    impl FakeHost {
        pub fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
        pub fn prints(&self) -> Vec<String> {
            self.prints.borrow().clone()
        }
        pub fn load(&self, label: &str, pid: Option<u32>) {
            self.loaded.borrow_mut().insert(label.into(), pid);
        }
    }

    impl Host for FakeHost {
        fn bootstrap(&self, domain: &str, plist: &Path) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("bootstrap {domain} {}", plist.display()));
            if let Some(e) = self.fail_bootstrap.borrow().clone() {
                return Err(e);
            }
            let label = plist.file_stem().unwrap().to_string_lossy().to_string();
            self.loaded.borrow_mut().insert(label, Some(4242));
            Ok(())
        }
        fn bootout(&self, domain: &str, label: &str) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("bootout {domain}/{label}"));
            self.loaded.borrow_mut().remove(label);
            Ok(())
        }
        fn kickstart(&self, domain: &str, label: &str) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("kickstart {domain}/{label}"));
            self.loaded.borrow_mut().insert(label.into(), Some(4343));
            Ok(())
        }
        fn print(&self, domain: &str, label: &str) -> Option<LoadedJob> {
            self.prints.borrow_mut().push(format!("{domain}/{label}"));
            self.loaded
                .borrow()
                .get(label)
                .map(|pid| LoadedJob { pid: *pid })
        }
        fn process_started(&self, pid: u32) -> Option<String> {
            Some(format!("started-for-{pid}"))
        }
    }

    /// An environment in a fresh temporary home, as an ordinary user on macOS.
    pub fn env_in<'a>(home: &Path, host: &'a FakeHost) -> AgentEnv<'a> {
        AgentEnv {
            home: Some(home.to_path_buf()),
            uid: Some(501),
            is_macos: true,
            host,
            ready_wait: Duration::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn service_plist_runs_the_same_command_line_as_service_start() {
        let text = service_plist(
            Path::new("/Users/a/.tadpole/bin/tadpoled"),
            Path::new("/Users/a/Library/Application Support/Tadpole/tadpole.sock"),
            Path::new("/Users/a/Library/Application Support/Tadpole/registry.db"),
            Path::new("/Users/a/Library/Logs/Tadpole/service.log"),
        );
        let order = [
            "<string>/Users/a/.tadpole/bin/tadpoled</string>",
            "<string>--socket</string>",
            "<string>/Users/a/Library/Application Support/Tadpole/tadpole.sock</string>",
            "<string>--db</string>",
            "<string>/Users/a/Library/Application Support/Tadpole/registry.db</string>",
        ];
        let mut from = 0;
        for want in order {
            let at = text[from..]
                .find(want)
                .unwrap_or_else(|| panic!("{want} missing or out of order in\n{text}"));
            from += at + want.len();
        }
        assert!(text.contains(&format!("<string>{SERVICE_LABEL}</string>")));
        // Starts at login; restarts only after a failure, not after a clean exit.
        assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(text.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert!(text.contains("<key>ThrottleInterval</key>"));
        assert!(text.matches("Library/Logs/Tadpole/service.log").count() == 2);
        // A minimal PATH and nothing that looks like a secret.
        assert!(text.contains("/usr/bin:/bin:/usr/sbin:/sbin"));
        for word in ["TOKEN", "SECRET", "PASSWORD", "KEY>API"] {
            assert!(!text.to_uppercase().contains(word), "{word}");
        }
        assert!(text.contains(OWNER_MARK));
    }

    #[test]
    fn plist_text_is_escaped() {
        let text = service_plist(
            Path::new("/t/a&b/<d>"),
            Path::new("/s"),
            Path::new("/d"),
            Path::new("/l"),
        );
        assert!(text.contains("/t/a&amp;b/&lt;d&gt;"), "{text}");
    }

    #[test]
    fn app_plist_opens_the_bundle_once_per_login_and_never_restarts_it() {
        let text = app_plist(Path::new("/Users/a/.tadpole/Tadpole.app"));
        assert!(text.contains(&format!("<string>{APP_LABEL}</string>")));
        let order = [
            "<string>/usr/bin/open</string>",
            "<string>-a</string>",
            "<string>/Users/a/.tadpole/Tadpole.app</string>",
        ];
        let mut from = 0;
        for want in order {
            from += text[from..].find(want).expect(want) + want.len();
        }
        assert!(text.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(!text.contains("KeepAlive"));
        assert!(text.contains(OWNER_MARK));
    }

    #[test]
    fn parse_print_takes_the_jobs_own_pid() {
        let sample = "gui/501/x = {\n\tactive count = 1\n\tstate = running\n\tpid = 777\n\tother = {\n\t\tpid = 9\n\t}\n}";
        assert_eq!(parse_print(sample).pid, Some(777));
        assert_eq!(parse_print("state = waiting\n").pid, None);
    }

    #[test]
    fn guard_refuses_root_other_platforms_and_a_missing_home() {
        let host = FakeHost::default();
        let home = tempfile::tempdir().unwrap();
        let mut env = env_in(home.path(), &host);
        assert!(env.guard().is_ok());
        env.uid = Some(0);
        let msg = env.guard().unwrap_err().human();
        assert!(msg.contains("root"), "{msg}");
        env.uid = Some(501);
        env.is_macos = false;
        let msg = env.guard().unwrap_err().human();
        assert!(msg.contains("macOS"), "{msg}");
        env.is_macos = true;
        env.home = None;
        assert!(env.guard().is_err());
        assert!(host.calls().is_empty());
    }

    #[test]
    fn read_ours_ignores_a_plist_someone_else_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.plist");
        assert_eq!(read_ours(&p), Ok(None));
        fs::write(&p, "<plist>not ours</plist>").unwrap();
        assert!(read_ours(&p).unwrap_err().contains("did not write"));
        fs::write(&p, app_plist(Path::new("/a"))).unwrap();
        assert!(read_ours(&p).unwrap().is_some());
    }

    #[test]
    fn write_plist_is_atomic_and_not_group_writable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("Library/LaunchAgents/x.plist");
        write_plist(&p, "one").unwrap();
        write_plist(&p, "two").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let leftovers: Vec<_> = fs::read_dir(p.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    }

    /// The ONE test that talks to real launchd. Ignored by default. It uses a unique
    /// throwaway label, a plist in a temporary folder (never ~/Library/LaunchAgents) that
    /// runs /usr/bin/true, and removes the job in a drop guard even if an assertion fails.
    /// Run: `cargo test -p tadpole-cli -- --ignored real_launchd_round_trip`.
    #[test]
    #[ignore = "talks to the real launchd of the account running the test"]
    fn real_launchd_round_trip() {
        struct Cleanup {
            domain: String,
            label: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = RealHost.bootout(&self.domain, &self.label);
            }
        }
        let uid: u32 =
            String::from_utf8_lossy(&Command::new("id").arg("-u").output().unwrap().stdout)
                .trim()
                .parse()
                .unwrap();
        let domain = format!("gui/{uid}");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let label = format!(
            "io.github.dills122.tadpole.test-{}-{nanos}",
            std::process::id()
        );
        let _guard = Cleanup {
            domain: domain.clone(),
            label: label.clone(),
        };
        let dir = tempfile::tempdir().unwrap();
        let plist = dir.path().join(format!("{label}.plist"));
        let text = format!(
            "{PLIST_HEAD}<plist version=\"1.0\"><dict>\
             <key>Label</key><string>{label}</string>\
             <key>ProgramArguments</key><array><string>/usr/bin/true</string></array>\
             <key>RunAtLoad</key><true/></dict></plist>\n"
        );
        write_plist(&plist, &text).unwrap();
        assert!(RealHost.print(&domain, &label).is_none());
        RealHost.bootstrap(&domain, &plist).unwrap();
        assert!(RealHost.print(&domain, &label).is_some());
        RealHost.bootout(&domain, &label).unwrap();
        assert!(RealHost.print(&domain, &label).is_none());
    }
}
