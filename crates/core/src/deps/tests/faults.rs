//! C5b, the fault table as tests: half-installed seed, running install, stale stage, full
//! disk, partial seeds, a killed run at every step with recovery, a changed key, rollback.
//! (A flipped bit with the content hash on and off, another volume and a non-APFS volume are
//! in `seed.rs`; a writer creating `node_modules` early is in `writer.rs`.)

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::seed::{
    code_of, engine, is_materialized, put, snap, unprotect, Fx, Hooked, KillAt, TRunner,
};
use crate::clone::idle::Idle;
use crate::deps::hash;
use crate::deps::pm::PmOutput;
use crate::deps::seed::{Outcome, SystemIdle};
use crate::deps::stage::{self, Store};
use crate::deps::verify::{read_marker, rollback, Published};

const NODE: &[&str] = &["node_modules"];

fn targets() -> Vec<String> {
    NODE.iter().map(|s| s.to_string()).collect()
}

// ---------------------------------------------------------------------------
// the key: a seed is never used when anything it was keyed on changed
// ---------------------------------------------------------------------------

#[test]
fn a_changed_lockfile_node_pm_or_config_means_no_seed() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    assert!(is_materialized(
        &engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source))
    ));

    // lockfile changed by one byte
    let wt = fx.wt("lock");
    put(
        &wt,
        "package-lock.json",
        r#"{"name":"x","lockfileVersion":3,"packages":{"":{"name":"y"}}}"#,
    );
    assert_eq!(code_of(&engine(&fx, &runner).run(&wt, None)), "no_seed");
    // node version differs
    let mut other_node = TRunner::npm();
    other_node.node = "v20.0.0\n".into();
    assert_eq!(
        code_of(&engine(&fx, &other_node).run(&fx.wt("node"), None)),
        "no_seed"
    );
    // package-manager version differs
    let mut other_pm = TRunner::npm();
    other_pm.pm_version = "10.8.0\n".into();
    assert_eq!(
        code_of(&engine(&fx, &other_pm).run(&fx.wt("pm"), None)),
        "no_seed"
    );
    // a configuration file appears
    let cfg = fx.wt("cfg");
    put(&cfg, ".npmrc", "registry=https://example.invalid/\n");
    assert_eq!(code_of(&engine(&fx, &runner).run(&cfg, None)), "no_seed");
    for w in ["lock", "node", "pm", "cfg"] {
        let p = fx.dir.path().canonicalize().unwrap().join(w);
        assert!(!p.join("node_modules").exists(), "{w}");
    }
}

#[test]
fn a_removed_seed_folder_is_no_seed_and_is_made_again_from_a_source() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    let seed = fx.store().seed_dir(&fx.seed_dirs()[0]);
    unprotect(&seed);
    fs::remove_dir_all(&seed).unwrap();
    assert_eq!(code_of(&e.run(&fx.wt("wt2"), None)), "no_seed");
    assert!(is_materialized(&e.run(&fx.wt("wt3"), Some(&fx.source))));
}

// ---------------------------------------------------------------------------
// a half-installed or running install in the source
// ---------------------------------------------------------------------------

#[test]
fn a_process_working_inside_the_source_is_a_running_install() {
    // The real idle detector, a real process whose working directory is inside the tree.
    let fx = Fx::new(false);
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .current_dir(fx.source.join("node_modules/a"))
        .spawn()
        .unwrap();
    let runner = TRunner::npm();
    let mut e = engine(&fx, &runner);
    e.idle = &SystemIdle;
    let new = fx.wt("wt1");
    let before = snap(&new);
    let o = e.run(&new, Some(&fx.source));
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(code_of(&o), "source_busy", "{o:?}");
    assert_eq!(snap(&new), before);
    assert!(fx
        .seed_dirs()
        .iter()
        .all(|d| !fx.store().seed_dir(d).join("marker.json").exists()));
}

#[test]
fn a_recently_written_file_is_a_writer_still_active() {
    // The fixture was written a moment ago: inside the 5 second settle period.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let mut e = engine(&fx, &runner);
    e.idle = &SystemIdle;
    e.settle = Duration::from_secs(5);
    let o = e.run(&fx.wt("wt1"), Some(&fx.source));
    assert_eq!(code_of(&o), "source_busy", "{o:?}");
}

#[test]
fn a_source_changed_between_the_first_look_and_the_clone_is_discarded() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let src = fx.source.clone();
    let hooked = Hooked {
        before_first_clone: Some(Box::new(move || {
            // an install that is still going: a file grows after the shape was taken
            put(
                &src.join("node_modules"),
                "a/index.js",
                "module.exports = 12345;\n",
            );
        })),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    let o = e.run(&fx.wt("wt1"), Some(&fx.source));
    assert_eq!(code_of(&o), "source_changed_during_capture", "{o:?}");
    assert!(fx.seed_dirs().is_empty(), "no partial seed is left");
    assert!(fx.stage_entries().is_empty());
}

#[test]
fn a_check_that_modifies_the_source_discards_the_seed() {
    // The spike saw npm's read-only commands create a hidden lockfile once. Detected by
    // the before and after shape, never accepted.
    let fx = Fx::new(false);
    let mut runner = TRunner::npm();
    runner.check = Box::new(|cwd| {
        let _ = fs::write(
            cwd.join("node_modules/.package-lock.json"),
            "{\"rewritten\":true}\n",
        );
        PmOutput::ok("x@1\n")
    });
    let o = engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
    assert_eq!(code_of(&o), "pm_check_modified_tree", "{o:?}");
    assert!(fx.seed_dirs().is_empty());
}

// ---------------------------------------------------------------------------
// full disk
// ---------------------------------------------------------------------------

#[test]
fn a_full_disk_during_capture_leaves_no_seed_and_no_stage() {
    for errno in [libc::ENOSPC, libc::EDQUOT] {
        let fx = Fx::new(false);
        let runner = TRunner::npm();
        let hooked = Hooked {
            clone_fail: Some((0, errno)),
            ..Hooked::default()
        };
        let mut e = engine(&fx, &runner);
        e.ops = &hooked;
        let new = fx.wt("wt1");
        let (src, wt) = (snap(&fx.source), snap(&new));
        let o = e.run(&new, Some(&fx.source));
        assert_eq!(code_of(&o), "disk_full", "{o:?}");
        assert_eq!((snap(&fx.source), snap(&new)), (src, wt));
        assert!(fx.seed_dirs().is_empty());
        assert!(fx.stage_entries().is_empty());
    }
}

#[test]
fn a_full_disk_while_cloning_into_a_worktree_leaves_the_worktree_as_it_was() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    // Clone 0 is the capture's; clone 1 is the materialize's.
    let hooked = Hooked {
        clone_fail: Some((1, libc::ENOSPC)),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    let new = fx.wt("wt1");
    let before = snap(&new);
    let o = e.run(&new, Some(&fx.source));
    assert_eq!(code_of(&o), "disk_full", "{o:?}");
    assert_eq!(snap(&new), before);
    assert!(fx.stage_entries().is_empty(), "the stage is removed");
    assert_eq!(fx.seed_dirs().len(), 1, "the seed itself is fine and stays");
    // Space comes back: the next creation uses it.
    let e2 = engine(&fx, &runner);
    assert!(is_materialized(&e2.run(&new, None)));
}

// ---------------------------------------------------------------------------
// stale stage, partial seeds, sweeping
// ---------------------------------------------------------------------------

fn dead_pid() -> u32 {
    let mut c = std::process::Command::new("true").spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    pid
}

#[test]
fn sweep_removes_stale_stages_and_keeps_young_or_live_ones() {
    let fx = Fx::new(false);
    let store = fx.store();
    store.ensure().unwrap();
    let dead = dead_pid();
    let mk = |name: String| {
        put(&store.stage().join(&name), "t0/node_modules/x", "x\n");
        // a read-only directory inside, as a package may ship
        fs::set_permissions(
            store.stage().join(&name).join("t0"),
            fs::Permissions::from_mode(0o500),
        )
        .unwrap();
        name
    };
    let stale = mk(format!("{dead}-1-0"));
    let live = mk(format!("{}-1-1", std::process::id()));
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);

    let now = SystemTime::now();
    // Dead owner but young: kept.
    let r = e
        .sweep_with(stage::STALE_STAGE_AGE, &|p| p == std::process::id(), now)
        .unwrap();
    assert_eq!(r.stages, 0);
    // Two hours on: the dead owner's goes, the live owner's stays.
    let later = now + Duration::from_secs(2 * 3600);
    let r = e
        .sweep_with(stage::STALE_STAGE_AGE, &|p| p == std::process::id(), later)
        .unwrap();
    assert_eq!(r.stages, 1);
    assert!(!store.stage().join(&stale).exists());
    assert!(store.stage().join(&live).exists());
    let _ = fs::set_permissions(
        store.stage().join(&live).join("t0"),
        fs::Permissions::from_mode(0o700),
    );
}

#[test]
fn sweep_removes_partial_and_unmarked_seeds_and_keeps_a_valid_one() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    let valid = fx.seed_dirs()[0].clone();
    let seeds = fx.store().seeds();
    put(&seeds, "aaa.partial/tree/node_modules/x", "half\n");
    put(&seeds, "bbb/tree/node_modules/x", "no marker\n");
    put(&seeds, "ccc/marker.json", "{ not json");
    put(&seeds, "zzz.used", "");
    let r = e
        .sweep_with(Duration::ZERO, &|_| false, SystemTime::now())
        .unwrap();
    assert_eq!((r.partials, r.unmarked), (1, 2));
    assert_eq!(fx.seed_dirs(), vec![valid.clone()]);
    assert!(
        !seeds.join("zzz.used").exists(),
        "a `.used` file of a vanished seed goes"
    );
    assert!(seeds.join(format!("{valid}.used")).exists());
}

// ---------------------------------------------------------------------------
// kill at every step
// ---------------------------------------------------------------------------

/// What must hold after a run was killed at any point: the source is untouched; every seed
/// directory is either a complete valid seed or has no marker; a `node_modules` in the new
/// worktree is complete (equal to the source's tree).
fn assert_world_is_safe(
    fx: &Fx,
    new: &Path,
    source_before: &std::collections::BTreeMap<String, String>,
    at: usize,
) {
    assert_eq!(
        &snap(&fx.source),
        source_before,
        "step {at}: the source changed"
    );
    let runner = TRunner::npm();
    let _ = &runner;
    for d in fx.seed_dirs() {
        let dir = fx.store().seeds().join(&d);
        if dir.join("marker.json").exists() {
            // A marker means a complete seed: every check passes.
            let m = read_marker(&dir).unwrap().unwrap();
            let tree = dir.join("tree");
            let s = hash::shapes(&tree, &m.targets, false).unwrap();
            assert_eq!(
                s.combined, m.shape_hash,
                "step {at}: a marked seed is complete"
            );
            assert_eq!(
                hash::content(&tree, &m.targets, false).unwrap(),
                m.content_hash,
                "step {at}"
            );
        }
    }
    if new.join("node_modules").exists() {
        let got = hash::shape(new, &targets(), false).unwrap().hash;
        let want = hash::shape(&fx.source, &targets(), true).unwrap().hash;
        assert_eq!(
            got, want,
            "step {at}: a published directory is never half a tree"
        );
    }
}

#[test]
fn kill_at_every_step_of_capture_and_materialize_then_recover() {
    let mut total = None;
    for n in 0..60 {
        let fx = Fx::new(false);
        let runner = TRunner::npm();
        let new = fx.wt("wt1");
        let source_before = snap(&fx.source);
        let kill = KillAt::new(n);
        let mut e = engine(&fx, &runner);
        e.points = &kill;
        let o = e.run(&new, Some(&fx.source));
        if o != Outcome::Killed {
            assert!(is_materialized(&o), "n={n}: {o:?}");
            total = Some((n, kill.names.borrow().clone()));
            break;
        }
        assert_world_is_safe(&fx, &new, &source_before, n);

        // Recovery: a sweep, then an ordinary run, gives the worktree its tree (or finds the
        // directories a killed publication already put there, which are complete).
        let e2 = engine(&fx, &runner);
        e2.sweep_with(Duration::ZERO, &|_| false, SystemTime::now())
            .unwrap();
        let o = e2.run(&new, Some(&fx.source));
        let ok = is_materialized(&o) || code_of(&o) == "target_exists";
        assert!(ok, "n={n}: recovery gave {o:?}");
        assert!(new.join("node_modules").is_dir(), "n={n}");
        assert_world_is_safe(&fx, &new, &source_before, n);
        e2.sweep_with(Duration::ZERO, &|_| false, SystemTime::now())
            .unwrap();
        assert!(
            fx.stage_entries().is_empty(),
            "n={n}: stage left after recovery"
        );
        assert!(
            fx.seed_dirs().iter().all(|d| !d.ends_with(".partial")),
            "n={n}: a partial seed survived the sweep"
        );
    }
    let (steps, names) = total.expect("a run without a kill must finish within 60 steps");
    for must in [
        "capture:clone",
        "capture:check",
        "capture:rename-partial",
        "capture:marker-rename",
        "materialize:clone",
        "materialize:publish",
        "materialize:check",
    ] {
        assert!(
            names.contains(&must),
            "the kill harness never reached {must}: {names:?}"
        );
    }
    assert!(steps >= 20, "only {steps} kill points");
}

#[test]
fn kill_at_every_step_of_a_workspace_publication_leaves_only_complete_directories() {
    use super::seed::{workspace_install, workspace_project};
    let mut finished = false;
    for n in 0..80 {
        let fx = Fx::new(false);
        fs::remove_dir_all(&fx.source).unwrap();
        workspace_project(&fx.source);
        workspace_install(&fx.source);
        let new = fx.dir.path().canonicalize().unwrap().join("wt1");
        workspace_project(&new);
        let runner = TRunner::npm();
        let kill = KillAt::new(n);
        let mut e = engine(&fx, &runner);
        e.points = &kill;
        let o = e.run(&new, Some(&fx.source));
        if o != Outcome::Killed {
            assert!(matches!(o, Outcome::Materialized { dirs: 2, .. }), "{o:?}");
            finished = true;
            break;
        }
        for t in ["node_modules", "packages/a/node_modules"] {
            if new.join(t).exists() {
                let got = hash::shape(&new, &[t.to_string()], false).unwrap().hash;
                let want = hash::shape(&fx.source, &[t.to_string()], true)
                    .unwrap()
                    .hash;
                assert_eq!(got, want, "n={n}: {t} is complete or absent, never half");
            }
        }
    }
    assert!(finished);
}

#[test]
fn a_killed_capture_after_the_rename_is_a_directory_that_is_not_a_seed() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    // Find the kill point that is the marker rename and kill there.
    let probe = KillAt::new(usize::MAX);
    let mut e = engine(&fx, &runner);
    e.points = &probe;
    let _ = e.run(&fx.wt("probe"), Some(&fx.source));
    let n = probe
        .names
        .borrow()
        .iter()
        .position(|n| *n == "capture:marker-rename")
        .unwrap();
    let fx = Fx::new(false);
    let kill = KillAt::new(n);
    let mut e = engine(&fx, &runner);
    e.points = &kill;
    assert_eq!(e.run(&fx.wt("wt1"), Some(&fx.source)), Outcome::Killed);
    let dir = fx.store().seed_dir(&fx.seed_dirs()[0]);
    assert!(!dir.join("marker.json").exists());
    assert!(dir.join("marker.json.tmp").exists());
    // Not a seed: a new worktree gets nothing from it, with or without a source to replace it.
    let wt2 = fx.wt("wt2");
    let e2 = engine(&fx, &runner);
    assert_eq!(code_of(&e2.run(&wt2, None)), "seed_incomplete");
    assert!(!wt2.join("node_modules").exists());
}

// ---------------------------------------------------------------------------
// the lock
// ---------------------------------------------------------------------------

#[test]
fn capture_and_eviction_wait_for_a_clone_in_progress_and_the_reverse() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    let store = Store::new(&fx.common);
    store.ensure().unwrap();
    // A materialize holds the shared lock while it clones: a capture must not run.
    {
        let _shared = store.lock(true).unwrap();
        let _another_reader = store.lock(true).expect("readers share");
        let new = fx.wt("wt1");
        let before = snap(&new);
        assert_eq!(code_of(&e.run(&new, Some(&fx.source))), "lock_busy");
        assert_eq!(snap(&new), before);
        assert!(e.evict(&Default::default(), SystemTime::now()).is_err());
    }
    assert!(is_materialized(&e.run(&fx.wt("wt2"), Some(&fx.source))));
    // A capture or an eviction holds the exclusive lock: a materialize must not clone.
    {
        let _x = store.lock(false).unwrap();
        let wt3 = fx.wt("wt3");
        let before = snap(&wt3);
        assert_eq!(code_of(&e.run(&wt3, None)), "lock_busy");
        assert_eq!(snap(&wt3), before);
    }
}

// ---------------------------------------------------------------------------
// rollback
// ---------------------------------------------------------------------------

#[test]
fn rollback_removes_what_nothing_touched_and_keeps_what_a_writer_touched() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    assert!(is_materialized(&e.run(&fx.wt("wt1"), Some(&fx.source))));
    let published = |new: &Path| Published {
        base: new.to_path_buf(),
        rel: "node_modules".into(),
        id: stage::identity(&new.join("node_modules")).unwrap(),
        fingerprint: hash::fingerprint(new, "node_modules").unwrap(),
    };

    // untouched: removed, and the stage is cleaned up by the op
    let a = fx.wt("a");
    assert!(is_materialized(&e.run(&a, None)));
    let op = fx.store().new_op().unwrap();
    let r = rollback(&op, &[published(&a)]);
    assert_eq!((r.removed, r.left_in_place), (1, 0));
    assert!(!a.join("node_modules").exists());
    op.remove();

    // a writer added a file after publication: left in place with the file intact
    let b = fx.wt("b");
    assert!(is_materialized(&e.run(&b, None)));
    let p = published(&b);
    put(&b, "node_modules/user-added.txt", "keep me\n");
    let op = fx.store().new_op().unwrap();
    let r = rollback(&op, &[p]);
    assert_eq!((r.removed, r.left_in_place), (0, 1));
    assert_eq!(
        fs::read_to_string(b.join("node_modules/user-added.txt")).unwrap(),
        "keep me\n"
    );

    // a writer changed a file without changing any size: still left in place
    let c = fx.wt("c");
    assert!(is_materialized(&e.run(&c, None)));
    let p = published(&c);
    fs::remove_file(c.join("node_modules/a/index.js")).unwrap();
    put(&c, "node_modules/a/index.js", "module.exports = 9;\n");
    let r = rollback(&op, &[p]);
    assert_eq!(
        (r.removed, r.left_in_place),
        (0, 1),
        "a replaced file changes the identity"
    );
    op.remove();
}

#[test]
fn a_check_that_modifies_the_clone_leaves_it_in_place() {
    let fx = Fx::new(false);
    let mut runner = TRunner::npm();
    runner.check = Box::new(|cwd| {
        if cwd.ends_with("src") {
            return PmOutput::ok("x@1\n");
        }
        let _ = fs::write(
            cwd.join("node_modules/.package-lock.json"),
            "{\"rewritten\":true}\n",
        );
        PmOutput {
            status: Some(1),
            stdout: "invalid: x\n".into(),
            stderr: String::new(),
            timed_out: false,
        }
    });
    let new = fx.wt("wt1");
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    match &o {
        Outcome::RolledBack { reason, report } => {
            assert_eq!(reason.code(), "pm_check_modified_tree");
            assert_eq!((report.removed, report.left_in_place), (0, 1));
        }
        other => panic!("{other:?}"),
    }
    assert!(
        new.join("node_modules").is_dir(),
        "a modified tree is never deleted"
    );
    let events = crate::deps::events::read_all(&fx.store().events_file());
    let last = events.last().unwrap();
    assert_eq!(last["outcome"], "rolled_back");
    assert_eq!(last["note"], "left_in_place=1");
}

#[test]
fn an_unreadable_idle_answer_is_not_idle() {
    // `Unknown` is never `Yes` (the detector's own rule, relied on here).
    assert_ne!(
        Idle::Unknown(crate::clone::idle::UnknownReason::Other),
        Idle::Yes
    );
}
