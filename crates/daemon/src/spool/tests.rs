use std::io::Write;

use super::*;
use crate::coverage::{reason_wire_name, Launcher};

fn common() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(spool_dir(d.path())).unwrap();
    d
}

fn append(common: &Path, name: &str, text: &str) {
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(spool_dir(common).join(name))
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn line(id: &str, kind: &str, extra: &str) -> String {
    format!(
        r#"{{"v":1,"id":"{id}","at":100,"kind":"{kind}","repo":"/r/.git","launcher":{{"label":null,"shim_dir":null,"parent_pid":1,"parent_exe":"claude"}}{extra}}}"#
    )
}

fn created(id: &str) -> String {
    line(
        id,
        "created",
        r#","path":"/w","target":"detached","form":"implicit_head""#,
    )
}

fn delegated(id: &str) -> String {
    line(id, "delegated", r#","reason":"force_flag""#)
}

#[test]
fn reason_names_round_trip_for_every_core_reason() {
    use DelegateReason as R;
    let all = [
        R::ForceFlag,
        R::ResetBranchFlag,
        R::OrphanFlag,
        R::NoCheckoutFlag,
        R::SparseCheckout,
        R::PartialClone,
        R::Submodules,
        R::TransformingAttributes,
        R::TransformingConfig,
        R::PostCheckoutHook,
        R::HooksUnresolved,
        R::StaleFacts,
        R::FactsUnavailable,
        R::StartPointMoved,
        R::NoSource,
        R::VolumeUnsupported,
        R::VolumeUnknown,
    ];
    for r in all {
        assert_eq!(reason_from_wire(reason_wire_name(r)), Some(r));
    }
    assert_eq!(reason_from_wire("nope"), None);
}

#[test]
fn parses_the_four_kinds_and_the_shims_own_example_lines() {
    let e = parse_line(&created("a")).unwrap();
    assert_eq!((e.at, e.kind), (100, Kind::Created));
    assert_eq!(e.launcher.parent_exe.as_deref(), Some("claude"));
    assert_eq!(
        parse_line(&delegated("b")).unwrap().kind,
        Kind::Delegated(DelegateReason::ForceFlag)
    );
    assert_eq!(
        parse_line(&line("c", "declined", r#","why":"refused_path_exists""#))
            .unwrap()
            .kind,
        Kind::Declined
    );
    assert_eq!(
        parse_line(&line("d", "failed", r#","path":"/w","no_space":false"#))
            .unwrap()
            .kind,
        Kind::Failed
    );
    // From shim-spool.md "Example lines".
    let doc = r#"{"v":1,"id":"1765065700456-4390","at":1765065700,"kind":"delegated","repo":"/work/r/.git","launcher":{"label":"orchestrator","shim_dir":null,"parent_pid":812,"parent_exe":"ao"},"reason":"reset_branch_flag"}"#;
    let e = parse_line(doc).unwrap();
    assert_eq!(e.kind, Kind::Delegated(DelegateReason::ResetBranchFlag));
    assert_eq!(name_launcher(&e.launcher), Some(Launcher::Orchestrator));
}

#[test]
fn bad_lines_are_not_events() {
    for l in [
        "",
        "not json",
        "[]",
        r#"{"v":2,"id":"x","at":1,"kind":"created"}"#,
        r#"{"id":"x","at":1,"kind":"created"}"#,
        r#"{"v":1,"at":1,"kind":"created"}"#,
        r#"{"v":1,"id":"x","kind":"created"}"#,
        r#"{"v":1,"id":"x","at":1,"kind":"explode"}"#,
        r#"{"v":1,"id":"x","at":1,"kind":"delegated"}"#,
        r#"{"v":1,"id":"x","at":1,"kind":"delegated","reason":"made_up"}"#,
        r#"{"v":1,"id":7,"at":1,"kind":"created"}"#,
    ] {
        assert_eq!(parse_line(l), None, "{l}");
    }
}

#[test]
fn launcher_facts_are_mapped_first_match_wins() {
    let f = |label: Option<&str>, dir: Option<&str>, exe: Option<&str>| LauncherFacts {
        label: label.map(str::to_owned),
        shim_dir: dir.map(str::to_owned),
        parent_exe: exe.map(str::to_owned),
    };
    // The label beats the directory, which beats the parent process.
    assert_eq!(
        name_launcher(&f(
            Some("codex_desktop"),
            Some("/s/claude_cli"),
            Some("zsh")
        )),
        Some(Launcher::CodexDesktop)
    );
    assert_eq!(
        name_launcher(&f(None, Some("/s/claude_cli"), Some("zsh"))),
        Some(Launcher::ClaudeCli)
    );
    assert_eq!(
        name_launcher(&f(None, None, Some("claude"))),
        Some(Launcher::ClaudeCli)
    );
    assert_eq!(
        name_launcher(&f(None, None, Some("ao"))),
        Some(Launcher::Orchestrator)
    );
    assert_eq!(
        name_launcher(&f(None, None, Some("fish"))),
        Some(Launcher::PlainTerminal)
    );
    // Unknown facts name nothing; node cannot be told from Codex desktop.
    assert_eq!(
        name_launcher(&f(Some("mystery"), Some("/s/other"), Some("node"))),
        None
    );
    assert_eq!(name_launcher(&f(None, None, None)), None);
}

#[test]
fn missing_spool_is_empty_not_an_error() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(SpoolReader::new().poll(d.path()), Poll::default());
}

#[test]
fn reads_only_new_complete_lines_and_keeps_its_place() {
    let d = common();
    let mut r = SpoolReader::new();
    append(d.path(), CURRENT, &format!("{}\n", created("a")));
    assert_eq!(r.poll(d.path()).events.len(), 1);
    assert_eq!(r.poll(d.path()).events.len(), 0, "nothing new");
    // A half-written line waits for its newline.
    let b = delegated("b");
    append(d.path(), CURRENT, &b[..20]);
    assert_eq!(r.poll(d.path()), Poll::default());
    append(d.path(), CURRENT, &format!("{}\n", &b[20..]));
    let p = r.poll(d.path());
    assert_eq!(p.events.len(), 1);
    assert_eq!(p.events[0].kind, Kind::Delegated(DelegateReason::ForceFlag));
    assert_eq!(p.skipped, 0);
}

#[test]
fn skips_junk_and_counts_it() {
    let d = common();
    append(
        d.path(),
        CURRENT,
        &format!("garbage\n{}\n{{\"v\":9}}\n", created("a")),
    );
    let p = SpoolReader::new().poll(d.path());
    assert_eq!((p.events.len(), p.skipped), (1, 2));
}

#[test]
fn a_replayed_line_is_counted_once() {
    let d = common();
    let mut r = SpoolReader::new();
    append(d.path(), CURRENT, &format!("{}\n", created("same")));
    assert_eq!(r.poll(d.path()).events.len(), 1);
    // The file is replaced by one holding the same event again (and a new one).
    std::fs::remove_file(spool_dir(d.path()).join(CURRENT)).unwrap();
    append(
        d.path(),
        CURRENT,
        &format!("{}\n{}\n", created("same"), delegated("new")),
    );
    let p = r.poll(d.path());
    assert_eq!(p.events.len(), 1);
    assert_eq!(p.events[0].id, "new");
}

#[test]
fn a_rotation_reads_the_rest_of_the_old_file_then_the_new_one() {
    let d = common();
    let dir = spool_dir(d.path());
    let mut r = SpoolReader::new();
    append(d.path(), CURRENT, &format!("{}\n", created("1")));
    assert_eq!(r.poll(d.path()).events.len(), 1);
    // One more lands, then the shim rotates and a new file starts.
    append(d.path(), CURRENT, &format!("{}\n", created("2")));
    std::fs::rename(dir.join(CURRENT), dir.join(OLD)).unwrap();
    append(d.path(), CURRENT, &format!("{}\n", created("3")));
    let ids: Vec<_> = r.poll(d.path()).events.into_iter().map(|e| e.id).collect();
    assert_eq!(
        ids,
        ["2", "3"],
        "the unread tail of the old file, then the new file"
    );
    assert_eq!(r.poll(d.path()).events.len(), 0);
}

#[test]
fn a_first_poll_reads_the_old_file_then_the_current_one() {
    let d = common();
    append(d.path(), OLD, &format!("{}\n", created("old")));
    append(d.path(), CURRENT, &format!("{}\n", created("new")));
    let ids: Vec<_> = SpoolReader::new()
        .poll(d.path())
        .events
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["old", "new"]);
}

#[test]
fn a_truncated_file_is_read_again_from_the_start() {
    let d = common();
    let mut r = SpoolReader::new();
    append(
        d.path(),
        CURRENT,
        &format!("{}\n{}\n", created("1"), created("2")),
    );
    assert_eq!(r.poll(d.path()).events.len(), 2);
    // Same inode, shorter: the shim never does this, but the reader must cope.
    let f = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(spool_dir(d.path()).join(CURRENT))
        .unwrap();
    drop(f);
    append(d.path(), CURRENT, &format!("{}\n", created("3")));
    let ids: Vec<_> = r.poll(d.path()).events.into_iter().map(|e| e.id).collect();
    assert_eq!(ids, ["3"]);
}

#[test]
fn other_names_symlinks_and_directories_are_ignored() {
    let d = common();
    let dir = spool_dir(d.path());
    std::fs::write(dir.join("other.jsonl"), format!("{}\n", created("a"))).unwrap();
    std::fs::create_dir(dir.join(CURRENT)).unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("x"), format!("{}\n", created("b"))).unwrap();
    std::os::unix::fs::symlink(outside.path().join("x"), dir.join(OLD)).unwrap();
    assert_eq!(SpoolReader::new().poll(d.path()), Poll::default());
}

#[test]
fn a_symlinked_spool_directory_is_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join(CURRENT), format!("{}\n", created("a"))).unwrap();
    std::fs::create_dir_all(d.path().join("treepool")).unwrap();
    std::os::unix::fs::symlink(outside.path(), spool_dir(d.path())).unwrap();
    assert_eq!(SpoolReader::new().poll(d.path()), Poll::default());
}

#[test]
fn a_huge_file_is_read_from_its_tail_and_whole_lines_only() {
    let d = common();
    let mut filler = String::new();
    let mut i = 0;
    while (filler.len() as u64) < MAX_READ + 5000 {
        filler.push_str(&created(&format!("f{i}")));
        filler.push('\n');
        i += 1;
    }
    append(d.path(), CURRENT, &filler);
    append(
        d.path(),
        CURRENT,
        &format!(
            "{}\n{}\n{}\n",
            delegated("t1"),
            delegated("t2"),
            delegated("t3")
        ),
    );
    let p = SpoolReader::new().poll(d.path());
    assert_eq!(p.skipped, 0, "the cut line is dropped, not counted as junk");
    let tail = p
        .events
        .iter()
        .filter(|e| matches!(e.kind, Kind::Delegated(_)))
        .count();
    assert_eq!(tail, 3, "the newest events survive the cap");
    assert!(p.events.len() < i + 3, "the head was not read");
}

#[test]
fn an_over_long_line_is_skipped() {
    let d = common();
    let long = format!(r#"{{"v":1,"pad":"{}"}}"#, "x".repeat(MAX_LINE));
    append(d.path(), CURRENT, &format!("{long}\n{}\n", created("a")));
    let p = SpoolReader::new().poll(d.path());
    assert_eq!((p.events.len(), p.skipped), (1, 1));
}
