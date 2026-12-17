//! R1 (rename to Tadpole), change request section 3 rule 5 and test 1 of section 3a: what
//! recovery does with an operation an OLD build left behind, after the daemon has moved the
//! repository's state directory to its new name (that move is `rename(2)` of one directory
//! and nothing else; the daemon's own tests cover it).
//!
//! The fixture is a real creation killed with SIGKILL mid-way (the same harness the other
//! recovery tests use). It is then rewritten to what the build before the rename wrote:
//! `.treepool-stage-<op>` next to the worktree, `index.treepool-<op>` in the admin directory,
//! and the staging path inside the operation record. A twin repository is killed at the same
//! point and left as this build wrote it. Recovery must treat both the same way.

use super::*;
use crate::clone::backend::tests::snapshot;

const OLD_STAGE: &str = ".treepool-stage-";
const NEW_STAGE: &str = ".tadpole-stage-";
const OLD_INDEX: &str = "index.treepool-";
const NEW_INDEX: &str = "index.tadpole-";
const OLD_STATE_DIR: &str = "treepool";

fn names_starting(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn admin_dirs(ctx: &Fx) -> Vec<PathBuf> {
    fs::read_dir(ctx.common_dir().join("worktrees"))
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// Rewrite what a build of this version wrote into what the build before the rename wrote,
/// then do what the daemon's migration does: one rename of the state directory.
fn as_the_old_build_left_it_after_the_daemon_moved_the_state(ctx: &Fx) {
    let state = state_dir(&ctx.common_dir());
    // The staging path inside every operation record.
    for e in fs::read_dir(state.join("ops")).unwrap().flatten() {
        let text = fs::read(e.path()).unwrap();
        let text = String::from_utf8_lossy(&text).replace(NEW_STAGE, OLD_STAGE);
        fs::write(e.path(), text).unwrap();
    }
    for p in names_starting(&ctx.root.join("wts"), NEW_STAGE) {
        let name = p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(NEW_STAGE, OLD_STAGE);
        fs::rename(&p, p.with_file_name(name)).unwrap();
    }
    for admin in admin_dirs(ctx) {
        for p in names_starting(&admin, NEW_INDEX) {
            let name = p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace(NEW_INDEX, OLD_INDEX);
            fs::rename(&p, p.with_file_name(name)).unwrap();
        }
    }
    // The daemon's migration, as far as recovery can see it: the directory has its new name,
    // and its contents are exactly what the old build wrote.
    let old = ctx.common_dir().join(OLD_STATE_DIR);
    if old != state {
        fs::rename(&old, &state).ok();
        // This build wrote `state` itself; there is nothing to move back.
    }
}

fn handled_actions(r: &Recovered) -> Vec<String> {
    r.handled
        .iter()
        .map(|h| format!("{:?}", h.action))
        .collect()
}

fn leftovers(ctx: &Fx) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for prefix in [OLD_STAGE, NEW_STAGE] {
        v.extend(names_starting(&ctx.root.join("wts"), prefix));
    }
    for admin in admin_dirs(ctx) {
        for prefix in [OLD_INDEX, NEW_INDEX] {
            v.extend(names_starting(&admin, prefix));
        }
    }
    v
}

#[test]
fn a_new_operation_writes_the_new_temporary_names_and_the_new_state_directory_only() {
    let fx = Fx::new("r1-new-names");
    let ctx = Fx::reopen(&fx.root);
    kill_create(&ctx, "killed", "stage", "between", Publication::InPlace);
    assert!(
        ctx.common_dir().join("tadpole/journal.log").is_file(),
        "journal under the new state directory"
    );
    assert!(
        !ctx.common_dir().join(OLD_STATE_DIR).exists(),
        "no old-name directory"
    );
    assert!(
        !names_starting(&ctx.root.join("wts"), NEW_STAGE).is_empty(),
        "staging directory carries the new name"
    );
    assert!(names_starting(&ctx.root.join("wts"), OLD_STAGE).is_empty());
}

#[test]
fn an_operation_an_old_build_left_is_settled_like_the_same_operation_of_this_build() {
    for (step, when) in [
        ("stage", "between"),
        ("publish", "between"),
        ("fill", "between"),
    ] {
        let (old_fx, new_fx) = (Fx::new("r1-old"), Fx::new("r1-new"));
        let (old, new) = (Fx::reopen(&old_fx.root), Fx::reopen(&new_fx.root));
        kill_create(&old, "killed", step, when, Publication::InPlace);
        kill_create(&new, "killed", step, when, Publication::InPlace);
        as_the_old_build_left_it_after_the_daemon_moved_the_state(&old);

        let (old_b, new_b) = (
            old.backend_with(Publication::InPlace),
            new.backend_with(Publication::InPlace),
        );
        let a = old_b.recover_repo(&old.repo_id()).unwrap();
        let b = new_b.recover_repo(&new.repo_id()).unwrap();
        assert_eq!(
            handled_actions(&a),
            handled_actions(&b),
            "{step}/{when}: same action for the old-format operation"
        );
        assert_eq!(
            a.report.completed.len(),
            b.report.completed.len(),
            "{step}/{when}"
        );
        assert_eq!(
            a.report.needs_attention.len(),
            b.report.needs_attention.len(),
            "{step}/{when}"
        );
        assert_eq!(
            old.records(),
            new.records(),
            "{step}/{when}: records settled alike"
        );
        assert_eq!(
            leftovers(&old),
            Vec::<PathBuf>::new(),
            "{step}/{when}: both name families cleaned"
        );
        assert_eq!(leftovers(&new), Vec::<PathBuf>::new(), "{step}/{when}");
        assert_eq!(
            snapshot(&old.wt("killed")),
            snapshot(&new.wt("killed")),
            "{step}/{when}: same worktree afterwards"
        );
    }
}

// ---------------------------------------------------------------------------
// The per-worktree marker in Git's admin directory (CR 7.1)
// ---------------------------------------------------------------------------

const NEW_MANAGED: &str = "tadpole-managed";
const OLD_MANAGED: &str = "treepool-managed";

fn only_admin_dir(ctx: &Fx) -> PathBuf {
    let dirs = admin_dirs(ctx);
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    dirs.into_iter().next().unwrap()
}

#[test]
fn a_new_worktree_is_marked_with_the_new_name_and_an_old_mark_still_counts_as_managed() {
    let fx = Fx::new("r1-managed");
    let ctx = Fx::reopen(&fx.root);
    let b = ctx.backend_with(Publication::InPlace);
    let view = created(
        b.create(&ctx.detached("w1"), &CreateOptions::default())
            .unwrap(),
    );
    let admin = only_admin_dir(&ctx);
    assert!(
        admin.join(NEW_MANAGED).is_file(),
        "new worktrees get the new mark"
    );
    assert!(!admin.join(OLD_MANAGED).exists());
    assert_eq!(b.inspect(&view).unwrap().coverage, Coverage::Managed);

    // A worktree an old build made carries the old mark and nothing else: still ours.
    fs::rename(admin.join(NEW_MANAGED), admin.join(OLD_MANAGED)).unwrap();
    assert_eq!(b.inspect(&view).unwrap().coverage, Coverage::Managed);

    // Release deletes whichever exists, and never rewrites the file it did not delete.
    b.release(&view).unwrap();
    assert!(!admin.join(OLD_MANAGED).exists() && !admin.join(NEW_MANAGED).exists());
}

#[test]
fn release_removes_the_new_mark_too() {
    let fx = Fx::new("r1-managed-new");
    let ctx = Fx::reopen(&fx.root);
    let b = ctx.backend_with(Publication::InPlace);
    let view = created(
        b.create(&ctx.detached("w1"), &CreateOptions::default())
            .unwrap(),
    );
    let admin = only_admin_dir(&ctx);
    b.release(&view).unwrap();
    assert!(!admin.join(OLD_MANAGED).exists() && !admin.join(NEW_MANAGED).exists());
}
