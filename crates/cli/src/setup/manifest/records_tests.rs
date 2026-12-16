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
    assert!(
        crate::setup::steps_files::copy_program(&link, &destination, 0o755, Need::Reader).is_err()
    );
    assert_eq!(fs::read(&destination).unwrap(), b"keep");
}

// ---- #871: the version-1 layout with a carrier entry ------------------------------------------

/// v2 records: the earlier bash line (Cursor relies on it alone) and a zsh line Tadpole wrote
/// that Cursor and Codex rely on.
fn mixed() -> Manifest {
    let mut m = Manifest::from_json(&legacy().to_string()).unwrap();
    m.foreign.clear();
    let mut records = m.shell_records();
    records.lines.insert(
        "/h/.zprofile".into(),
        records::Line {
            shell: Some(Shell::Zsh),
            line: Shell::Zsh.line().into(),
            created: true,
            setup: false,
            origin: Origin::Tadpole,
            placement: Some(records::Placement {
                target: "/h/.zprofile".into(),
                device: 1,
                inode: 2,
                separator: false,
                before: "ab".repeat(32),
                after: "cd".repeat(32),
            }),
        },
    );
    let mut codex = records.launchers["cursor"].clone();
    codex.files = ["/h/.zprofile".to_string()].into();
    records.launchers.insert("codex_desktop".into(), codex);
    m.path_line = None;
    m.launchers.clear();
    m.records = Some(records);
    m
}

#[test]
fn the_older_layout_round_trips_and_keeps_alpha3s_own_fields() {
    let v2 = mixed();
    let mut m = v2.clone();
    m.project_v1().unwrap();
    assert!(m.carried());
    assert_eq!(m.need(), Need::Keeper);
    let doc = m.to_json();
    assert_eq!(doc["schema"], 1);
    assert!(doc.get("shell_records").is_none());
    assert_eq!(doc["path_line"]["file"], "/h/.profile");
    assert_eq!(doc["launchers"]["cursor"], legacy()["launchers"]["cursor"]);
    let carried = &doc["launchers"][CARRIER_ID]["records"];
    assert_eq!(carried["lines"].as_object().unwrap().len(), 1);
    assert!(carried["launchers"]["codex_desktop"].is_object());
    let back = Manifest::from_json(&doc.to_string()).unwrap();
    assert_eq!(back, m);
    assert_eq!(back.shell_records(), v2.shell_records());
    let old = alpha3_codec::Manifest::from_json(&doc.to_string()).unwrap();
    assert_eq!(old.to_json(), doc);
    assert_eq!(old.foreign_launchers().collect::<Vec<_>>(), [CARRIER_ID]);
}

#[test]
fn a_damaged_or_overlapping_carrier_needs_review_and_a_stranger_stays_foreign() {
    let mut m = mixed();
    m.project_v1().unwrap();
    let doc = m.to_json();
    let carrier = format!(
        "/launchers/{}",
        CARRIER_ID.replace('~', "~0").replace('/', "~1")
    );
    let zline = Shell::Zsh.line();
    for (pointer, bad) in [
        // Claims the single line's file as well.
        (
            format!("{carrier}/records/lines/~1h~1.profile"),
            json!({"shell":"bash","line":Shell::Bash.line(),"created":false,"setup":true,"origin":"external","placement":null}),
        ),
        // A launcher in both places.
        (
            format!("{carrier}/records/launchers/cursor"),
            doc["launchers"][CARRIER_ID]["records"]["launchers"]["codex_desktop"].clone(),
        ),
        // A second earlier line has no single place in the older layout.
        (
            format!("{carrier}/records/lines/~1h~1.zprofile/origin"),
            json!("legacy"),
        ),
        (format!("{carrier}/records/extra"), json!(true)),
        (format!("{carrier}/note"), json!("added by hand")),
        (
            format!("{carrier}/records/lines/~1h~1.zprofile/line"),
            json!(format!("{zline} ")),
        ),
        ("/path_line/appended".to_string(), json!(true)),
    ] {
        let mut corrupted = doc.clone();
        match corrupted.pointer_mut(&pointer) {
            Some(v) => *v = bad,
            None => {
                let (parent, key) = pointer.rsplit_once('/').unwrap();
                corrupted.pointer_mut(parent).unwrap()[key.replace("~1", "/").replace("~0", "~")] =
                    bad;
            }
        }
        assert!(
            Manifest::from_json(&corrupted.to_string()).is_err(),
            "{pointer}"
        );
    }
    let mut empty = doc.clone();
    empty["launchers"][CARRIER_ID]["records"] = json!({"lines":{},"launchers":{},"pending":null});
    assert!(Manifest::from_json(&empty.to_string()).is_err());
    // Another id, or another mechanism, is an entry this version does not know.
    for (id, mechanism) in [("other", CARRIER_MECHANISM), (CARRIER_ID, "future")] {
        let mut stranger = legacy();
        stranger["launchers"]["other"] = Value::Null;
        stranger["launchers"]
            .as_object_mut()
            .unwrap()
            .remove("other");
        stranger["launchers"][id] = json!({"mechanism": mechanism, "records": {}});
        let m = Manifest::from_json(&stranger.to_string()).unwrap();
        assert!(!m.carried() && m.records.is_none());
        assert_eq!(m.foreign_launchers().collect::<Vec<_>>(), [id]);
    }
}

#[test]
fn the_older_layout_refuses_an_interrupted_change_and_a_second_earlier_line() {
    let mut pending = mixed();
    pending.records.as_mut().unwrap().pending = Some(json!({"kind":"shell-delta-1"}));
    let before = pending.clone();
    assert!(pending.project_v1().is_err());
    assert_eq!(pending, before);
    let mut two = mixed();
    two.records
        .as_mut()
        .unwrap()
        .lines
        .get_mut("/h/.zprofile")
        .unwrap()
        .origin = Origin::Legacy;
    assert!(two.project_v1().is_err());
    // Nothing beyond the single line: a plain version-1 record, as alpha.3 wrote it.
    let mut single = Manifest::from_json(&legacy().to_string()).unwrap();
    single.foreign.clear();
    let plain = single.to_json();
    single.records = Some(single.shell_records());
    single.path_line = None;
    single.launchers.clear();
    single.project_v1().unwrap();
    assert!(!single.carried() && single.records.is_none());
    assert_eq!(single.to_json(), plain);
}

#[test]
fn a_helper_may_replace_the_installed_one_only_if_it_keeps_the_record() {
    let keeper = b"x set up in a way this version does not know y".as_slice();
    let reader = b"Tadpole:install.json:shell-records:v2".as_slice();
    let alpha1 = b"older".as_slice();
    for (need, ok) in [
        (Need::Nothing, [true, true, true]),
        (Need::Reader, [false, true, false]),
        (Need::Keeper, [true, true, false]),
    ] {
        assert_eq!(
            [keeper, reader, alpha1].map(|b| need.accepts(b)),
            ok,
            "{need:?}"
        );
    }
    assert_eq!(Manifest::new("x", UNIX_EPOCH).need(), Need::Nothing);
    assert_eq!(mixed().need(), Need::Reader);
}
