//! `tadpole app install-login` and `uninstall-login`: open `~/.tadpole/Tadpole.app` at every
//! login through a second launchd user agent. Opt-in and reversible; nothing here starts, quits
//! or changes the app, and nothing is loaded now: macOS loads the agent at the next login.

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use crate::commands::Output;
use crate::error::CliError;
use crate::launchd::{self, AgentEnv, APP_LABEL};
use crate::setup::manifest::Manifest;

/// Where `scripts/make-app-bundle.sh` puts the app by default (a source build).
pub fn bundle_path(home: &std::path::Path) -> PathBuf {
    home.join(".tadpole/Tadpole.app")
}

/// The app the login agent opens: the path `tadpole setup` recorded in `~/.tadpole/install.json`
/// (for example `/Applications/Tadpole.app`), else the source-build location. The second value
/// says which, for error text that names where it looked.
pub fn app_path(home: &std::path::Path) -> (PathBuf, &'static str) {
    let recorded = Manifest::load(&home.join(".tadpole/install.json"))
        .ok()
        .flatten()
        .and_then(|m| m.app_path)
        .filter(|p| !p.is_empty());
    match recorded {
        Some(p) => (
            PathBuf::from(p),
            "the path recorded by `tadpole setup` in ~/.tadpole/install.json",
        ),
        None => (bundle_path(home), "the default place for a source build"),
    }
}

/// Is our login agent file in place? A file check only: no launchctl, so doctor can ask
/// without touching launchd.
pub fn login_installed(home: &std::path::Path) -> bool {
    matches!(
        launchd::read_ours(
            &home
                .join("Library/LaunchAgents")
                .join(format!("{APP_LABEL}.plist"))
        ),
        Ok(Some(_))
    )
}

fn local(m: String) -> CliError {
    CliError::Local(m)
}

/// `app` is the app to open when `tadpole setup` knows it; without it the recorded path is used.
pub fn install_login(env: &AgentEnv, app: Option<&std::path::Path>) -> Result<Output, CliError> {
    env.guard()?;
    let home = env.home.clone().unwrap_or_default();
    let (bundle, origin) = match app {
        Some(p) => (p.to_path_buf(), "the path setup was given"),
        None => app_path(&home),
    };
    if !bundle.is_dir() {
        return Err(local(format!(
            "There is no Tadpole.app at {}, so there is nothing to open at login. Nothing was changed.\n\
             That is {origin}. If Tadpole.app is somewhere else (for example /Applications), run `tadpole setup --app <path to Tadpole.app>` first; \
             for a source build, run `scripts/make-app-bundle.sh` (it makes ~/.tadpole/Tadpole.app). Then run this again.",
            bundle.display()
        )));
    }
    let plist = env.plist_path(APP_LABEL).unwrap_or_default();
    let wanted = launchd::app_plist(&bundle);
    let existing = launchd::read_ours(&plist).map_err(local)?;
    let json_of =
        |state: &str| json!({ "state": state, "label": APP_LABEL, "plist": plist, "app": bundle });
    if existing.as_deref() == Some(wanted.as_str()) {
        return Ok(Output::ok(
            json_of("already_installed"),
            format!(
                "The Tadpole app already opens at login. Nothing changed.\n  agent file: {}\nUndo: `tadpole app uninstall-login`.",
                plist.display()
            ),
        ));
    }
    launchd::write_plist(&plist, &wanted)?;
    Ok(Output::ok(
        json_of("installed"),
        format!(
            "Set the Tadpole app to open at login.\n  agent file: {}\n  opens:      {}\n\
             It takes effect at your next login; the app is not started now (to open it now: `open {}`).\n\
             If you quit the app it stays quit until the next login. Undo: `tadpole app uninstall-login`.",
            plist.display(),
            bundle.display(),
            bundle.display()
        ),
    ))
}

pub fn uninstall_login(env: &AgentEnv) -> Result<Output, CliError> {
    env.guard()?;
    let plist = env.plist_path(APP_LABEL).unwrap_or_default();
    let json_of = |state: &str| json!({ "state": state, "label": APP_LABEL, "plist": plist });
    let ours = launchd::read_ours(&plist).map_err(local)?;
    let domain = env.domain();
    let loaded = env.host.print(&domain, APP_LABEL).is_some();
    if ours.is_none() && !loaded {
        return Ok(Output::ok(
            json_of("not_installed"),
            format!(
                "The Tadpole app is not set to open at login ({} does not exist). Nothing to do.",
                plist.display()
            ),
        ));
    }
    if loaded {
        env.host
            .bootout(&domain, APP_LABEL)
            .map_err(|e| local(format!("Could not unload the login agent: {e}")))?;
    }
    if ours.is_some() {
        fs::remove_file(&plist)
            .map_err(|e| local(format!("Cannot remove {}: {e}.", plist.display())))?;
    }
    Ok(Output::ok(
        json_of("uninstalled"),
        format!(
            "The Tadpole app no longer opens at login; deleted {}.\n\
             These stay: the app bundle ({}) and the app itself, which is not quit if it is running.",
            plist.display(),
            app_path(&env.home.clone().unwrap_or_default()).0.display()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launchd::testing::*;

    fn home_with_bundle() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(bundle_path(home.path())).unwrap();
        home
    }

    #[test]
    fn install_login_refuses_without_the_bundle_and_says_how_to_build_it() {
        let home = tempfile::tempdir().unwrap();
        let host = FakeHost::default();
        let err = install_login(&env_in(home.path(), &host), None)
            .unwrap_err()
            .human();
        assert!(err.contains("scripts/make-app-bundle.sh"), "{err}");
        assert!(!home.path().join("Library").exists(), "nothing written");
        assert!(host.calls().is_empty());
    }

    #[test]
    fn install_login_writes_only_its_plist_and_loads_nothing() {
        let home = home_with_bundle();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let out = install_login(&env, None).unwrap();
        assert_eq!(out.json["state"], "installed");
        let plist = home
            .path()
            .join(format!("Library/LaunchAgents/{APP_LABEL}.plist"));
        let text = fs::read_to_string(&plist).unwrap();
        assert!(text.contains("/usr/bin/open"));
        assert!(text.contains(&bundle_path(home.path()).display().to_string()));
        assert!(!text.contains("KeepAlive"));
        assert!(host.calls().is_empty(), "{:?}", host.calls());
        assert!(login_installed(home.path()));
        // Again: a no-op that says so.
        let again = install_login(&env, None).unwrap();
        assert_eq!(again.json["state"], "already_installed");
    }

    #[test]
    fn uninstall_login_removes_only_its_own_file_and_is_a_noop_when_absent() {
        let home = home_with_bundle();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        assert_eq!(
            uninstall_login(&env).unwrap().json["state"],
            "not_installed"
        );
        install_login(&env, None).unwrap();
        let out = uninstall_login(&env).unwrap();
        assert_eq!(out.json["state"], "uninstalled");
        assert!(!login_installed(home.path()));
        assert!(bundle_path(home.path()).is_dir(), "the bundle stays");
    }

    #[test]
    fn uninstall_login_leaves_a_file_it_did_not_write() {
        let home = home_with_bundle();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let plist = env.plist_path(APP_LABEL).unwrap();
        fs::create_dir_all(plist.parent().unwrap()).unwrap();
        fs::write(&plist, "<plist>someone else</plist>").unwrap();
        assert!(uninstall_login(&env).is_err());
        assert!(plist.exists());
    }

    #[test]
    fn a_loaded_login_agent_is_unloaded_on_uninstall() {
        let home = home_with_bundle();
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        install_login(&env, None).unwrap();
        host.load(APP_LABEL, None);
        uninstall_login(&env).unwrap();
        assert_eq!(host.calls(), vec![format!("bootout gui/501/{APP_LABEL}")]);
    }

    #[test]
    fn root_and_other_platforms_are_refused_before_anything_is_written() {
        let home = home_with_bundle();
        let host = FakeHost::default();
        let mut env = env_in(home.path(), &host);
        env.uid = Some(0);
        assert!(install_login(&env, None)
            .unwrap_err()
            .human()
            .contains("root"));
        env.uid = Some(501);
        env.is_macos = false;
        assert!(install_login(&env, None)
            .unwrap_err()
            .human()
            .contains("macOS"));
        assert!(!home.path().join("Library").exists());
    }

    /// Record `app` as setup would, in `~/.tadpole/install.json`.
    fn record_app(home: &std::path::Path, app: &std::path::Path) {
        let mut m = Manifest::new("1.0.0", std::time::SystemTime::UNIX_EPOCH);
        m.app_path = Some(app.display().to_string());
        m.save(&home.join(".tadpole/install.json")).unwrap();
    }

    #[test]
    fn the_login_agent_opens_the_recorded_app_and_needs_nothing_in_the_tadpole_folder() {
        // #341: the app was dragged to Applications; ~/.tadpole/Tadpole.app does not exist.
        let home = tempfile::tempdir().unwrap();
        let apps = home.path().join("Applications/Tadpole.app");
        fs::create_dir_all(&apps).unwrap();
        record_app(home.path(), &apps);
        assert!(!bundle_path(home.path()).exists());
        let host = FakeHost::default();
        let env = env_in(home.path(), &host);
        let out = install_login(&env, None).unwrap();
        assert_eq!(out.json["state"], "installed");
        let text = fs::read_to_string(env.plist_path(APP_LABEL).unwrap()).unwrap();
        assert!(text.contains(&apps.display().to_string()), "{text}");
        assert!(!text.contains(".tadpole/Tadpole.app"), "{text}");
        assert!(
            out.text.contains(&apps.display().to_string()),
            "{}",
            out.text
        );
        // An explicit path (what `tadpole setup` passes) wins over the record.
        let other = home.path().join("Other/Tadpole.app");
        fs::create_dir_all(&other).unwrap();
        install_login(&env, Some(&other)).unwrap();
        let text = fs::read_to_string(env.plist_path(APP_LABEL).unwrap()).unwrap();
        assert!(text.contains(&other.display().to_string()), "{text}");
    }

    #[test]
    fn the_old_location_still_works_without_a_record() {
        let home = home_with_bundle();
        assert_eq!(
            app_path(home.path()).0,
            bundle_path(home.path()),
            "no manifest: the source-build place"
        );
        // A manifest that records no app does not change that.
        Manifest::new("1.0.0", std::time::SystemTime::UNIX_EPOCH)
            .save(&home.path().join(".tadpole/install.json"))
            .unwrap();
        assert_eq!(app_path(home.path()).0, bundle_path(home.path()));
        let host = FakeHost::default();
        assert!(install_login(&env_in(home.path(), &host), None).is_ok());
    }

    #[test]
    fn the_error_names_the_path_it_looked_at_and_where_that_came_from() {
        let home = tempfile::tempdir().unwrap();
        let gone = home.path().join("Applications/Tadpole.app");
        record_app(home.path(), &gone);
        let host = FakeHost::default();
        let err = install_login(&env_in(home.path(), &host), None)
            .unwrap_err()
            .human();
        assert!(err.contains(&gone.display().to_string()), "{err}");
        assert!(err.contains("recorded by `tadpole setup`"), "{err}");
        assert!(err.contains("--app"), "{err}");
        assert!(!home.path().join("Library").exists(), "nothing written");
        // With no record the error says it looked at the default place.
        let bare = tempfile::tempdir().unwrap();
        let err = install_login(&env_in(bare.path(), &host), None)
            .unwrap_err()
            .human();
        assert!(
            err.contains(".tadpole/Tadpole.app") && err.contains("source build"),
            "{err}"
        );
    }
}
