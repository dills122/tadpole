use super::records::Origin;
use super::*;
use crate::setup::path_line::Shell;
use std::time::UNIX_EPOCH;

fn legacy() -> Value {
    let mut doc = Manifest::new("old", UNIX_EPOCH).to_json();
    let line = Shell::Bash.line();
    doc["path_line"] = json!({"file":"/h/.profile","line":line});
    doc["launchers"] = json!({
        "cursor":{"mechanism":"path_line","file":"/h/.profile","line":line,
                  "set_up_at":"then","relaunch_required":true},
        "other":{"mechanism":"future","extra":[1,2,3]}
    });
    doc
}

#[test]
fn migration_is_lazy_and_a_literal_match_never_grants_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("install.json");
    let doc = legacy();
    let before = doc.to_string();
    fs::write(&path, &before).unwrap();
    let m = Manifest::load(&path).unwrap().unwrap();
    let records = m.shell_records();
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    assert_eq!(m.to_json()["schema"], 1);
    let record = &records.lines["/h/.profile"];
    assert_eq!(record.origin, Origin::Legacy);
    assert!(record.setup);
    assert!(!record.created);
    assert_eq!(records.dependants("/h/.profile"), ["cursor"]);
    let launcher = &records.launchers["cursor"];
    assert_eq!(launcher.set_up_at, "then");
    assert!(launcher.relaunch_required);
    assert_eq!(m.to_json()["launchers"]["other"], doc["launchers"]["other"]);
}

#[test]
fn orphan_references_are_preserved_but_never_create_a_line() {
    for missing in [false, true] {
        let mut doc = legacy();
        if missing {
            doc["path_line"] = Value::Null;
        } else {
            doc["launchers"]["cursor"]["line"] = json!("different");
        }
        let records = Manifest::from_json(&doc.to_string())
            .unwrap()
            .shell_records();
        assert_eq!(records.lines.len(), usize::from(!missing));
        assert!(records.dependants("/h/.profile").is_empty());
        assert!(records.launchers["cursor"].unresolved.is_some());
    }
}

#[test]
fn multiple_dependencies_and_foreign_entries_survive_unrelated_saves() {
    let mut doc = legacy();
    doc["path_line"]["created"] = json!(true);
    doc["path_line"]["by_launchers"] = json!(true);
    let mut m = Manifest::from_json(&doc.to_string()).unwrap();
    let mut records = m.shell_records();
    assert!(!records.lines["/h/.profile"].setup);
    assert!(records.lines["/h/.profile"].created);
    let mut second = records.lines["/h/.profile"].clone();
    second.shell = Some(Shell::Zsh);
    records.lines.insert("/h/.zprofile".into(), second);
    records
        .launchers
        .get_mut("cursor")
        .unwrap()
        .files
        .insert("/h/.zprofile".into());
    m.path_line = None;
    m.launchers.clear();
    m.records = Some(records);
    let mut v2 = m.to_json();
    assert_eq!(v2["schema"], 2);
    assert_eq!(v2["launchers"]["other"], doc["launchers"]["other"]);
    let mut restored = Manifest::from_json(&v2.to_string()).unwrap();
    restored.version = "new".into();
    v2["version"] = json!("new");
    assert_eq!(restored.to_json(), v2);
    assert_eq!(
        restored.records.as_ref().unwrap().launchers["cursor"]
            .files
            .len(),
        2
    );
    for (pointer, bad) in [
        ("/shell_records/lines/~1h~1.profile/origin", json!("maybe")),
        ("/shell_records/lines/~1h~1.profile/setup", json!("no")),
        (
            "/shell_records/launchers/cursor/files",
            json!(["/h/.absent"]),
        ),
        ("/path_line", doc["path_line"].clone()),
        ("/schema", json!(1)),
    ] {
        let mut corrupted = v2.clone();
        *corrupted.pointer_mut(pointer).unwrap() = bad;
        assert!(
            Manifest::from_json(&corrupted.to_string()).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn a_written_line_requires_target_identity_and_the_reversible_delta() {
    let mut doc = legacy();
    doc["schema"] = json!(2);
    doc["path_line"] = Value::Null;
    doc["launchers"] = json!({});
    doc["shell_records"] = json!({
        "lines": {"/h/.zprofile": {
            "shell": "zsh", "line": Shell::Zsh.line(), "origin": "tadpole",
            "created": false, "setup": true,
            "placement": {
                "device": 5, "inode": 42, "target": "/h/dotfiles/login",
                "before": "ab".repeat(32), "after": "cd".repeat(32), "separator": true
            }
        }},
        "launchers": {}, "pending": {"opaque": [1,2,3]}
    });
    let m = Manifest::from_json(&doc.to_string()).unwrap();
    assert_eq!(m.to_json(), doc);
    for key in ["inode", "device", "target", "before", "after", "separator"] {
        let mut bad = doc.clone();
        bad["shell_records"]["lines"]["/h/.zprofile"]["placement"][key] = Value::Null;
        assert!(Manifest::from_json(&bad.to_string()).is_err(), "{key}");
    }
}

#[test]
fn linked_helper_compatibility_tracks_the_source_setup_would_copy() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("binary");
    let link = dir.path().join("tadpole");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert!(!reads_shell_records(&link));
    fs::write(&source, "Tadpole:install.json:shell-records:v2").unwrap();
    assert!(reads_shell_records(&link));
    let destination = dir.path().join("installed");
    fs::write(&destination, "keep").unwrap();
    fs::write(&source, "old").unwrap();
    assert!(!reads_shell_records(&link));
    assert!(crate::setup::steps_files::copy_program(&link, &destination, 0o755, true).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"keep");
}
