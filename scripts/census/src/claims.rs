//! Tests of the unverified claims behind E0: do Git LFS and husky force a
//! whole-request Delegate? Each claim builds a synthetic repository (no
//! git-lfs installed or needed), asks the real eligibility engine, then lets
//! plain Git run `git worktree add` to see what Git itself does with the hooks.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use treepool_core::types::CommitId;

use crate::fixtures::{Fixture, Husky, LfsShape};
use crate::repo::{decide_at, decision_key};

struct Expect {
    engine: &'static str,
    /// What plain `git worktree add` does with the post-checkout hook, if the
    /// claim has an expectation about it.
    hook_ran: Option<bool>,
}

struct Probe {
    engine: String,
    transforming_paths: usize,
    tracked_files: usize,
    hook_ran: bool,
    plain_exit: Option<i32>,
    no_checkout_hook_ran: bool,
    no_checkout_exit: Option<i32>,
    /// `git worktree add` run from a subdirectory of the main worktree.
    hook_ran_from_subdir: bool,
    /// `git worktree add` run from a linked worktree (None: none could be made).
    hook_ran_from_linked: Option<bool>,
}

fn probe(fx: &Fixture) -> Probe {
    let head = CommitId::new(fx.g(&["rev-parse", "HEAD"]));
    let git = treepool_core::git::Git::new().scrubbed(fx.home());
    let (facts, d) = decide_at(&git, fx.repo(), &head).expect("engine");
    let marker = fx.marker();

    let _ = fs::remove_file(&marker);
    let wt = fx.root().join("plain-wt");
    let plain_exit = fx.git_status(
        fx.repo(),
        &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()],
    );
    let hook_ran = marker.exists();

    let _ = fs::remove_file(&marker);
    let wt2 = fx.root().join("nocheckout-wt");
    let no_checkout_exit = fx.git_status(
        fx.repo(),
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            "--no-checkout",
            &wt2.to_string_lossy(),
        ],
    );
    let no_checkout_hook_ran = marker.exists();

    // Where Git looks for a relative core.hooksPath: run the same command from a
    // subdirectory of the main worktree, then from the linked worktree made above.
    let sub = fx.repo().join("zz-empty-subdir");
    let _ = fs::create_dir_all(&sub);
    let _ = fs::remove_file(&marker);
    let wt3 = fx.root().join("from-subdir-wt");
    fx.git_status(
        &sub,
        &["worktree", "add", "-q", "--detach", &wt3.to_string_lossy()],
    );
    let hook_ran_from_subdir = marker.exists();

    let hook_ran_from_linked = if plain_exit == Some(0) {
        let _ = fs::remove_file(&marker);
        let wt4 = fx.root().join("from-linked-wt");
        fx.git_status(
            &wt,
            &["worktree", "add", "-q", "--detach", &wt4.to_string_lossy()],
        );
        Some(marker.exists())
    } else {
        None
    };

    Probe {
        engine: decision_key(&d),
        transforming_paths: facts.transforming_paths.len(),
        tracked_files: facts.files.len(),
        hook_ran,
        plain_exit,
        no_checkout_hook_ran,
        no_checkout_exit,
        hook_ran_from_subdir,
        hook_ran_from_linked,
    }
}

fn record(name: &str, what: &str, p: &Probe, e: &Expect) -> Value {
    let matches = p.engine == e.engine && e.hook_ran.is_none_or(|h| h == p.hook_ran);
    json!({
        "name": name,
        "description": what,
        "engine": p.engine,
        "expected_engine": e.engine,
        "expected_plain_git_hook_ran": e.hook_ran,
        "plain_git_hook_ran": p.hook_ran,
        "plain_git_exit": p.plain_exit,
        "no_checkout_hook_ran": p.no_checkout_hook_ran,
        "no_checkout_exit": p.no_checkout_exit,
        "plain_git_hook_ran_from_subdir": p.hook_ran_from_subdir,
        "plain_git_hook_ran_from_linked_worktree": p.hook_ran_from_linked,
        // The engine says Eligible but plain Git ran a post-checkout hook:
        // the clone flow (registration with --no-checkout) would skip it.
        "engine_misses_hook": p.engine == "Eligible" && p.hook_ran,
        "regular_files_in_clone_set": p.tracked_files,
        "transforming_paths": p.transforming_paths,
        "matches_expectation": matches,
    })
}

/// Runs every claim. Fixtures live under `base` and are removed when done.
pub fn run_all(base: &Path) -> Vec<Value> {
    let b = Some(base);
    let mut out = Vec::new();

    let fx = Fixture::plain_in(b, "control", 10, 1000);
    out.push(record(
        "plain-control",
        "Ordinary repository, no hooks, no attributes",
        &probe(&fx),
        &Expect {
            engine: "Eligible",
            hook_ran: Some(false),
        },
    ));

    let fx = Fixture::lfs_in(b, LfsShape::Full, 9, 1);
    out.push(record(
        "lfs-full",
        "Git LFS as `git lfs install` leaves it: *.bin filter attribute, filter config, post-checkout hook, pointer files (git-lfs not installed)",
        &probe(&fx),
        &Expect {
            engine: "Delegate:TransformingAttributes",
            hook_ran: None,
        },
    ));

    let fx = Fixture::lfs_in(b, LfsShape::FilterOnly, 9, 1);
    out.push(record(
        "lfs-filter-only",
        "LFS filter attribute and pointer files, no hook and no filter config",
        &probe(&fx),
        &Expect {
            engine: "Delegate:TransformingAttributes",
            hook_ran: Some(false),
        },
    ));

    let fx = Fixture::lfs_in(b, LfsShape::HookOnly, 10, 0);
    out.push(record(
        "lfs-hook-only",
        "LFS post-checkout hook installed, no LFS files in the tree",
        &probe(&fx),
        &Expect {
            engine: "Delegate:PostCheckoutHook",
            hook_ran: Some(true),
        },
    ));

    let fx = Fixture::lfs_in(b, LfsShape::Full, 99, 1);
    out.push(record(
        "lfs-one-file-of-many",
        "One LFS pointer among 100 files, full LFS setup: does the whole request still delegate?",
        &probe(&fx),
        &Expect {
            engine: "Delegate:TransformingAttributes",
            hook_ran: None,
        },
    ));

    let fx = Fixture::husky_in(b, Husky::V8);
    out.push(record(
        "husky-v8",
        "core.hooksPath=.husky with a tracked executable post-checkout",
        &probe(&fx),
        &Expect {
            engine: "Delegate:PostCheckoutHook",
            hook_ran: Some(true),
        },
    ));

    // Measured, not assumed: Git resolves a relative core.hooksPath from the top
    // of the worktree it is invoked in, so an agent working in the main checkout
    // still finds `.husky/_`. The first E0 run found the engine answering
    // Eligible here (a gap, superseded); since E26 it reads the invoking
    // worktree on disk and delegates.
    let fx = Fixture::husky_in(b, Husky::V9);
    out.push(record(
        "husky-v9",
        "core.hooksPath=.husky/_ (generated, ignored); user hooks tracked in .husky/",
        &probe(&fx),
        &Expect {
            engine: "Delegate:PostCheckoutHook",
            hook_ran: Some(true),
        },
    ));

    let fx = Fixture::smudge_in(b);
    let mut rec = record(
        "smudge-filter-changes-bytes",
        "A smudge filter on *.dat: does plain Git write bytes that differ from the blob?",
        &probe(&fx),
        &Expect {
            engine: "Delegate:TransformingAttributes",
            hook_ran: None,
        },
    );
    // `probe` already created `plain-wt` with plain Git: compare to the blob.
    let written = fs::read(fx.root().join("plain-wt/data.dat")).unwrap_or_default();
    let differs = written != b"hello world\n";
    rec["plain_git_bytes_differ_from_blob"] = json!(differs);
    rec["matches_expectation"] = json!(rec["matches_expectation"] == true && differs);
    out.push(rec);

    let fx = Fixture::plain_in(b, "gitlink", 5, 500);
    fx.add_gitlink("vendor/lib");
    out.push(record(
        "submodule-gitlink",
        "A gitlink entry in the tree",
        &probe(&fx),
        &Expect {
            engine: "Delegate:Submodules",
            hook_ran: Some(false),
        },
    ));

    out
}
