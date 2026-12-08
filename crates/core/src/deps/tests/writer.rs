//! C5d, writer safety: a writer in the new worktree is never overwritten or deleted, a
//! writer in the seed's clone never reaches the seed, and the seed is never a write target.

use std::fs;
use std::os::unix::fs::MetadataExt;

use super::seed::{
    code_of, engine, is_materialized, put, snap, workspace_install, workspace_project, Fx, Hooked,
    TRunner,
};
use crate::deps::hash;
use crate::deps::seed::Outcome;
use crate::deps::verify::{verify_seed, ContentMode};

#[test]
fn c5_early_node_modules_is_never_replaced() {
    // The user, an IDE or a watcher got there before the run started.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let new = fx.wt("wt1");
    put(&new, "node_modules/mine.txt", "mine\n");
    put(&new, "node_modules/a/own.js", "own\n");
    let before = snap(&new);
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    assert_eq!(code_of(&o), "target_exists", "{o:?}");
    assert_eq!(
        snap(&new),
        before,
        "not one byte of the writer's directory changed"
    );
    assert!(fx.stage_entries().is_empty());
}

#[test]
fn a_node_modules_that_is_a_symlink_or_a_file_is_never_written_through() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let outside = fx.dir.path().canonicalize().unwrap().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let new = fx.wt("wt1");
    std::os::unix::fs::symlink(&outside, new.join("node_modules")).unwrap();
    assert_eq!(
        code_of(&engine(&fx, &runner).run(&new, Some(&fx.source))),
        "target_exists"
    );
    assert!(fs::read_dir(&outside).unwrap().next().is_none());

    let new2 = fx.wt("wt2");
    put(&new2, "node_modules", "a file\n");
    assert_eq!(
        code_of(&engine(&fx, &runner).run(&new2, None)),
        "target_exists"
    );
    assert_eq!(
        fs::read_to_string(new2.join("node_modules")).unwrap(),
        "a file\n"
    );
}

#[test]
fn a_member_directory_that_is_a_symlink_is_never_published_through() {
    let fx = Fx::new(false);
    fs::remove_dir_all(&fx.source).unwrap();
    workspace_project(&fx.source);
    workspace_install(&fx.source);
    let new = fx.dir.path().canonicalize().unwrap().join("wt1");
    workspace_project(&new);
    // `packages/a` in the new worktree is a symlink out of it.
    let outside = fx.dir.path().canonicalize().unwrap().join("outside");
    fs::create_dir_all(&outside).unwrap();
    put(
        &outside,
        "package.json",
        r#"{"name":"m","version":"1.0.0"}"#,
    );
    fs::remove_dir_all(new.join("packages/a")).unwrap();
    std::os::unix::fs::symlink(&outside, new.join("packages/a")).unwrap();
    let runner = TRunner::npm();
    let o = engine(&fx, &runner).run(&new, Some(&fx.source));
    // T1a's workspace shape refuses a symlinked member before anything else happens.
    assert_eq!(code_of(&o), "workspace_unmappable", "{o:?}");
    assert!(
        !outside.join("node_modules").exists(),
        "nothing landed outside the worktree"
    );
    assert!(!new.join("node_modules").exists());
}

#[test]
fn a_writer_that_wins_the_first_rename_is_left_alone() {
    // `node_modules` appears between our last look and our rename: RENAME_EXCL fails.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let new = fx.wt("wt1");
    let target = new.clone();
    let hooked = Hooked {
        before_publish: Some((
            0,
            Box::new(move || {
                put(&target, "node_modules/early.txt", "the user's install\n");
            }),
        )),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    let o = e.run(&new, Some(&fx.source));
    assert_eq!(code_of(&o), "target_exists", "{o:?}");
    let want = {
        let mut m = std::collections::BTreeMap::new();
        m.insert("node_modules".to_string(), "d 755".to_string());
        m
    };
    let _ = want;
    assert_eq!(
        fs::read_to_string(new.join("node_modules/early.txt")).unwrap(),
        "the user's install\n"
    );
    assert!(
        !new.join("node_modules/a").exists(),
        "ours was discarded, not merged"
    );
    assert!(fx.stage_entries().is_empty());
}

#[test]
fn a_writer_that_wins_a_later_rename_leaves_a_valid_published_directory() {
    let fx = Fx::new(false);
    fs::remove_dir_all(&fx.source).unwrap();
    workspace_project(&fx.source);
    workspace_install(&fx.source);
    let new = fx.dir.path().canonicalize().unwrap().join("wt1");
    workspace_project(&new);
    let runner = TRunner::npm();
    let w = new.clone();
    // Targets publish in sorted order: `node_modules` first, then `packages/a/node_modules`.
    let hooked = Hooked {
        before_publish: Some((
            1,
            Box::new(move || {
                put(&w, "packages/a/node_modules/user.txt", "mine\n");
            }),
        )),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    let o = e.run(&new, Some(&fx.source));
    assert!(
        matches!(
            o,
            Outcome::PublishedPartial {
                published: 1,
                of: 2,
                ..
            }
        ),
        "{o:?}"
    );
    // What was published is a complete tree; what the writer made is exactly theirs.
    let t = ["node_modules".to_string()];
    assert_eq!(
        hash::shape(&new, &t, false).unwrap().hash,
        hash::shape(&fx.source, &t, true).unwrap().hash
    );
    assert_eq!(
        fs::read_to_string(new.join("packages/a/node_modules/user.txt")).unwrap(),
        "mine\n"
    );
    assert!(!new.join("packages/a/node_modules/dep").exists());
    assert!(
        fx.stage_entries().is_empty(),
        "the unpublished stage is discarded"
    );
    let events = crate::deps::events::read_all(&fx.store().events_file());
    assert_eq!(events.last().unwrap()["outcome"], "published_partial");
}

#[test]
fn c5_install_after_publication_reconciles_and_never_reaches_the_seed() {
    // A package manager that runs after publication sees a normal complete tree and may
    // rewrite any of it. The files are copy-on-write clones: the seed does not change.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let e = engine(&fx, &runner);
    let new = fx.wt("wt1");
    assert!(is_materialized(&e.run(&new, Some(&fx.source))));
    let key = fx.seed_dirs()[0].clone();
    let seed_before = snap(&fx.store().seed_dir(&key));

    let nm = new.join("node_modules");
    fs::write(nm.join("a/index.js"), "module.exports = 'rewritten';\n").unwrap();
    fs::remove_dir_all(nm.join("@s")).unwrap();
    put(&new, "node_modules/new-pkg/package.json", "{}");
    fs::remove_file(nm.join(".package-lock.json")).unwrap();

    assert_eq!(
        snap(&fx.store().seed_dir(&key)),
        seed_before,
        "the seed is not a write target"
    );
    let key_struct = key_of(&fx, &runner);
    verify_seed(&fx.store(), &key_struct, ContentMode::Always).expect("the seed still verifies");
    // And the next worktree still gets the original tree.
    let wt2 = fx.wt("wt2");
    assert!(is_materialized(&e.run(&wt2, None)));
    assert_eq!(
        fs::read_to_string(wt2.join("node_modules/a/index.js")).unwrap(),
        "module.exports = 1;\n"
    );
}

fn key_of(fx: &Fx, runner: &TRunner) -> crate::deps::key::DepsKey {
    let scratch = tempfile::TempDir::new().unwrap();
    crate::deps::key::compute_key(
        &fx.source,
        runner,
        &crate::deps::pm::CleanEnv::new("/usr/bin", scratch.path()),
        Default::default(),
    )
    .unwrap()
}

#[test]
fn the_seed_directories_are_read_only_and_owned_by_the_user() {
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    engine(&fx, &runner).run(&fx.wt("wt1"), Some(&fx.source));
    let seed = fx.store().seed_dir(&fx.seed_dirs()[0]);
    for d in [seed.clone(), seed.join("tree")] {
        let m = fs::metadata(&d).unwrap();
        assert_eq!(m.mode() & 0o777, 0o500);
        assert_eq!(m.uid(), unsafe { libc::geteuid() });
    }
    // Creating a name beside the tree is refused by the mode (a guard against accidents).
    if unsafe { libc::geteuid() } != 0 {
        assert!(fs::write(seed.join("tree/intruder"), "x").is_err());
    }
}

#[test]
fn a_cancel_after_publication_rolls_back_instead_of_leaving_unchecked_directories() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // The flag trips while the directory is being published, before the check runs.
    let fx = Fx::new(false);
    let runner = TRunner::npm();
    let new = fx.wt("wt1");
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let hooked = Hooked {
        before_publish: Some((0, Box::new(move || flag.store(true, Ordering::SeqCst)))),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    e.cancel = Some(&cancel);
    let before = snap(&new);
    let o = e.run(&new, Some(&fx.source));
    match &o {
        Outcome::RolledBack { reason, report } => {
            assert_eq!(reason.code(), "cancelled");
            assert_eq!((report.removed, report.left_in_place), (1, 0));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        snap(&new),
        before,
        "the worktree is as plain creation left it"
    );
    assert!(fx.stage_entries().is_empty());
}

#[test]
fn a_cancel_between_two_publications_keeps_the_complete_first_directory() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let fx = Fx::new(false);
    fs::remove_dir_all(&fx.source).unwrap();
    workspace_project(&fx.source);
    workspace_install(&fx.source);
    let new = fx.dir.path().canonicalize().unwrap().join("wt1");
    workspace_project(&new);
    let runner = TRunner::npm();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let hooked = Hooked {
        before_publish: Some((0, Box::new(move || flag.store(true, Ordering::SeqCst)))),
        ..Hooked::default()
    };
    let mut e = engine(&fx, &runner);
    e.ops = &hooked;
    e.cancel = Some(&cancel);
    let o = e.run(&new, Some(&fx.source));
    assert!(
        matches!(
            o,
            Outcome::PublishedPartial {
                published: 1,
                of: 2,
                ..
            }
        ),
        "{o:?}"
    );
    let t = ["node_modules".to_string()];
    assert_eq!(
        hash::shape(&new, &t, false).unwrap().hash,
        hash::shape(&fx.source, &t, true).unwrap().hash
    );
    assert!(!new.join("packages/a/node_modules").exists());
}

#[test]
fn a_failed_check_is_still_rolled_back_when_the_cancel_came_during_it() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let fx = Fx::new(false);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let mut runner = TRunner::npm();
    runner.check = Box::new(move |cwd| {
        if cwd.ends_with("src") {
            return crate::deps::pm::PmOutput::ok("x@1\n");
        }
        flag.store(true, Ordering::SeqCst);
        crate::deps::pm::PmOutput {
            status: Some(1),
            stdout: "invalid: x\n".into(),
            stderr: String::new(),
            timed_out: false,
        }
    });
    let new = fx.wt("wt1");
    let before = snap(&new);
    let mut e = engine(&fx, &runner);
    e.cancel = Some(&cancel);
    let o = e.run(&new, Some(&fx.source));
    assert_eq!(code_of(&o), "pm_check_failed", "{o:?}");
    assert_eq!(snap(&new), before);
}
