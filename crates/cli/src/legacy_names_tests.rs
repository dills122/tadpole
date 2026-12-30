//! R1 (rename to Tadpole), tests 13 and 14 of the change request's section 3a and rule 8 of
//! section 3, as far as the CLI sees them. Old-format texts are written with the old names on
//! purpose: this file is on the grep test's allow-list.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::launchd::{self, OWNER_MARK};
use crate::service::Paths;

/// The line the build before the rename wrote into every plist.
const OLD_MARK: &str = "Written by `treepool` (Tadpole). Remove with `treepool";

/// No release ever wrote the old mark, so a login agent that carries only it is a stranger's
/// (S147): never read as ours, rewritten or removed.
#[test]
fn a_plist_with_only_the_old_owner_mark_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("io.github.dills122.tadpole.service.plist");
    for text in [
        format!("<!-- {OLD_MARK} service uninstall`. -->\n"),
        "<plist>someone else's</plist>".to_string(),
    ] {
        std::fs::write(&p, text).unwrap();
        assert!(launchd::read_ours(&p).is_err());
    }
    std::fs::write(&p, format!("<!-- {OWNER_MARK} service uninstall`. -->\n")).unwrap();
    assert!(launchd::read_ours(&p).unwrap().is_some());
}

#[test]
fn new_plists_carry_the_new_mark_the_new_daemon_and_the_new_paths_and_no_old_name() {
    let text = launchd::service_plist(
        Path::new("/Users/a/.tadpole/bin/tadpoled"),
        Path::new("/Users/a/Library/Application Support/Tadpole/tadpole.sock"),
        Path::new("/Users/a/Library/Application Support/Tadpole/registry.db"),
        Path::new("/Users/a/Library/Logs/Tadpole/service.log"),
    );
    assert!(OWNER_MARK.contains("`tadpole`"), "{OWNER_MARK}");
    assert!(text.contains(OWNER_MARK));
    assert!(!text.contains(OLD_MARK));
    assert!(!text.to_lowercase().contains("treepool"), "{text}");
    assert!(text.contains("tadpoled"));
}

#[test]
fn the_service_directory_socket_and_service_files_use_the_new_names() {
    let home = Some(PathBuf::from("/Users/u"));
    let dir = crate::service::resolve_dir_with(None, home.clone()).unwrap();
    assert_eq!(
        dir,
        PathBuf::from("/Users/u/Library/Application Support/Tadpole")
    );
    let p = Paths::new(dir);
    assert!(p.socket.ends_with("Tadpole/tadpole.sock"), "{:?}", p.socket);
    assert!(p.db.ends_with("Tadpole/registry.db"));
    assert!(p.log.ends_with("Tadpole/tadpoled.log"));
    assert!(p.pid.ends_with("Tadpole/tadpoled.pid"));
    assert_eq!(
        crate::default_socket(None, home).unwrap(),
        PathBuf::from("/Users/u/Library/Application Support/Tadpole/tadpole.sock")
    );
}

#[test]
fn only_the_new_socket_variable_is_read() {
    let home = Some(PathBuf::from("/Users/u"));
    assert_eq!(
        crate::default_socket(Some(OsString::from("/x/new.sock")), home.clone()).unwrap(),
        PathBuf::from("/x/new.sock")
    );
    // The old variable name is not consulted by `default_socket`; the caller passes the value
    // of `TADPOLE_SOCKET` only (CR 1.6: no silent fallback).
    let source = include_str!("main.rs");
    assert!(source.contains("TADPOLE_SOCKET"));
    assert!(
        !source
            .lines()
            .any(|l| l.contains("var_os(\"TREEPOOL_SOCKET\")")), // legacy-name: proves the old read is gone
        "main.rs must not read the old variable"
    );
}
