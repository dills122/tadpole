//! E0 census tests. Every fixture is a disposable repository built under a
//! temp directory with Git's global and system config switched off.

use std::fs;
use std::path::Path;

use serde_json::Value;
use treepool_census::claims;
use treepool_census::dup;
use treepool_census::fixtures::{Fixture, LfsShape};
use treepool_census::repo::{self, Options, RepoInput};

fn input<'a>(path: &'a Path) -> RepoInput<'a> {
    RepoInput {
        id: "R0",
        class: "synthetic, plain",
        path,
    }
}

fn opts(fx: &Fixture) -> Options {
    Options {
        samples: 4,
        scrub_home: Some(fx.home().to_path_buf()),
    }
}

fn report(fx: &Fixture) -> Value {
    repo::census(&input(fx.repo()), &opts(fx)).expect("census")
}

fn assert_no_path_leak(v: &Value, fx: &Fixture) {
    let text = v.to_string();
    let root = fx.root().to_string_lossy().to_string();
    assert!(!text.contains(&root), "report leaks the temp path: {text}");
    assert!(!text.contains("/private"), "report leaks a path: {text}");
    assert!(!text.contains("/Users"), "report leaks a path: {text}");
}

#[test]
fn plain_repo_counts_and_is_eligible() {
    let fx = Fixture::plain("plain", 6, 1000);
    // Ignored output: 3 files of 500 bytes.
    fx.write(".gitignore", "out/\n");
    fx.commit_all("ignore out");
    for i in 0..3 {
        fx.write(&format!("out/f{i}"), &"x".repeat(500));
    }
    let r = report(&fx);
    // 6 data files + .gitignore
    assert_eq!(r["tracked_files"], 7);
    let t = r["tracked_bytes_t"].as_u64().unwrap();
    // 6 files of 1000 bytes plus ".gitignore" ("out/\n", 5 bytes).
    assert_eq!(t, 6 * 1000 + 5);
    assert_eq!(r["ignored_files"], 3);
    assert_eq!(r["ignored_bytes_g"], 1500);
    assert_eq!(r["worktrees_extra"], 0);
    assert_eq!(r["head_decision"], "Eligible");
    assert_eq!(r["delegate_rate"], 0.0);
    assert_no_path_leak(&r, &fx);
}

#[test]
fn extra_worktrees_are_counted() {
    let fx = Fixture::plain("wt", 3, 100);
    fx.add_worktree("one");
    fx.add_worktree("two");
    let r = report(&fx);
    assert_eq!(r["worktrees_extra"], 2);
}

#[test]
fn submodule_delegates_whole_request() {
    let fx = Fixture::plain("sub", 3, 100);
    fx.add_gitlink("vendor/lib");
    let r = report(&fx);
    assert_eq!(r["submodules"], 1);
    assert_eq!(r["head_decision"], "Delegate:Submodules");
    // Two commits in the fixture: the base commit has no gitlink yet.
    assert_eq!(r["decisions"]["Eligible"], 1);
    assert_eq!(r["decisions"]["Delegate:Submodules"], 1);
    assert_eq!(r["delegate_rate"], 0.5);
}

#[test]
fn rate_follows_history_not_only_head() {
    // Eligible commits first, then a submodule appears: 4 samples over 3
    // commits give 2 Eligible and 1 Delegate in the sampled set.
    let fx = Fixture::plain("hist", 3, 100);
    fx.write("later.txt", "later\n");
    fx.commit_all("second");
    fx.add_gitlink("vendor/lib");
    let r = report(&fx);
    assert_eq!(r["decisions"]["Eligible"], 2);
    assert_eq!(r["decisions"]["Delegate:Submodules"], 1);
    let rate = r["delegate_rate"].as_f64().unwrap();
    assert!((rate - 1.0 / 3.0).abs() < 1e-9, "rate {rate}");
}

#[test]
fn lfs_filter_alone_delegates_and_reports_share() {
    let fx = Fixture::lfs(LfsShape::FilterOnly);
    let r = report(&fx);
    assert_eq!(r["head_decision"], "Delegate:TransformingAttributes");
    assert_eq!(r["transforming_paths_head"], 1);
    assert!(r["transforming_share_of_t"].as_f64().unwrap() < 0.5);
    assert_no_path_leak(&r, &fx);
}

#[test]
fn lfs_hook_alone_delegates_on_post_checkout() {
    let fx = Fixture::lfs(LfsShape::HookOnly);
    let r = report(&fx);
    assert_eq!(r["head_decision"], "Delegate:PostCheckoutHook");
}

#[test]
fn claims_cover_lfs_and_husky() {
    let fx = Fixture::empty("claims");
    let results = claims::run_all(fx.root());
    let by_name = |n: &str| -> &Value {
        results
            .iter()
            .find(|c| c["name"] == n)
            .unwrap_or_else(|| panic!("claim {n} missing"))
    };
    // LFS: filter attribute, or the post-checkout hook, each force Delegate.
    assert_eq!(
        by_name("lfs-full")["engine"],
        "Delegate:TransformingAttributes"
    );
    assert_eq!(
        by_name("lfs-hook-only")["engine"],
        "Delegate:PostCheckoutHook"
    );
    // One LFS file in many still delegates the whole request.
    assert_eq!(
        by_name("lfs-one-file-of-many")["engine"],
        "Delegate:TransformingAttributes"
    );
    // Husky v8 layout: hooksPath .husky with a tracked executable post-checkout.
    assert_eq!(by_name("husky-v8")["engine"], "Delegate:PostCheckoutHook");
    assert_eq!(by_name("husky-v8")["plain_git_hook_ran"], true);
    // Husky v9 layout: hooksPath .husky/_ is generated and untracked. Plain Git
    // runs the hook when `worktree add` is run from a worktree that holds
    // `.husky/_` (relative hooksPath resolves from the invoking worktree's top,
    // not the new one), and since E26 the engine reads that directory on disk
    // and delegates. The first E0 run pinned the old answer (Eligible, a gap).
    assert_eq!(by_name("husky-v9")["engine"], "Delegate:PostCheckoutHook");
    assert_eq!(by_name("husky-v9")["plain_git_hook_ran"], true);
    assert_eq!(by_name("husky-v9")["engine_misses_hook"], false);
    assert_eq!(by_name("husky-v9")["plain_git_hook_ran_from_subdir"], true);
    assert_eq!(
        by_name("husky-v9")["plain_git_hook_ran_from_linked_worktree"],
        false
    );
    // The hook is skipped by --no-checkout registration (engine's premise).
    assert_eq!(by_name("husky-v8")["no_checkout_hook_ran"], false);
    for c in &results {
        assert_eq!(c["matches_expectation"], true, "claim failed: {c}");
        assert_no_path_leak(c, &fx);
    }
}

#[test]
fn dup_counts_identical_copies_across_worktrees() {
    let fx = Fixture::plain("dup", 4, 2000);
    fx.add_worktree("one");
    fx.add_worktree("two");
    let d = dup::measure(&input(fx.repo()), &opts(&fx)).expect("dup");
    assert_eq!(d["worktrees_measured"], 3);
    // 4 data files of 2000 bytes: each distinct content here, so the only
    // duplication is the two extra copies of every file.
    assert_eq!(d["tracked"]["files"], 12);
    assert_eq!(d["tracked"]["bytes"], 3 * 4 * 2000);
    assert_eq!(d["tracked"]["unique_bytes"], 4 * 2000);
    assert_eq!(d["tracked"]["dup_bytes"], 2 * 4 * 2000);
    assert_eq!(d["same_path_vs_main"]["differing_bytes"], 0);
    assert_no_path_leak(&d, &fx);
}

#[test]
fn dup_sees_drift() {
    let fx = Fixture::plain("drift", 4, 2000);
    let wt = fx.add_worktree("one");
    // Drift: one file differs in the linked worktree.
    fs::write(wt.join("f0.txt"), "y".repeat(2000)).unwrap();
    let d = dup::measure(&input(fx.repo()), &opts(&fx)).expect("dup");
    assert_eq!(d["same_path_vs_main"]["differing_bytes"], 2000);
    assert_eq!(d["same_path_vs_main"]["identical_bytes"], 3 * 2000);
    // f0 changed content, so duplicated bytes are the 3 identical copies.
    assert_eq!(d["tracked"]["dup_bytes"], 3 * 2000);
}

#[test]
fn output_of_main_is_valid_json_lines_without_paths() {
    // The CLI is exercised end to end on a fixture: one JSON object per line.
    let fx = Fixture::plain("cli", 3, 100);
    let exe = env!("CARGO_BIN_EXE_census");
    let out = std::process::Command::new(exe)
        .args([
            "repo",
            "--id",
            "R0",
            "--class",
            "synthetic, plain",
            "--samples",
            "3",
        ])
        .arg(fx.repo())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    let v: Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["id"], "R0");
    assert!(!text.contains(&fx.root().to_string_lossy().to_string()));
}

#[test]
fn dup_counts_hardlinks_once() {
    let fx = Fixture::plain("links", 3, 2000);
    let wt = fx.add_worktree("one");
    // The linked worktree's f1.txt becomes a second name for the main one.
    fs::remove_file(wt.join("f1.txt")).unwrap();
    fs::hard_link(fx.repo().join("f1.txt"), wt.join("f1.txt")).unwrap();
    let d = dup::measure(&input(fx.repo()), &opts(&fx)).expect("dup");
    assert_eq!(d["hardlink_extra_names"], 1);
    assert_eq!(d["hardlink_extra_bytes"], 2000);
    // 3 files in main + 2 distinct inodes in the linked worktree.
    assert_eq!(d["tracked"]["files"], 5);
    assert_eq!(d["tracked"]["dup_bytes"], 2 * 2000);
}

#[test]
fn census_runs_on_a_disposable_clone() {
    // The real runs measure `git clone` copies of the originals; same code path.
    let fx = Fixture::plain("origin", 5, 400);
    fx.add_gitlink("vendor/lib");
    let copy = fx.root().join("copy");
    fx.git_in(
        fx.root(),
        &[
            "clone",
            "-q",
            "--no-hardlinks",
            &fx.repo().to_string_lossy(),
            &copy.to_string_lossy(),
        ],
    );
    let r = repo::census(&input(&copy), &opts(&fx)).expect("census on clone");
    assert_eq!(r["tracked_files"], 6);
    assert_eq!(r["head_decision"], "Delegate:Submodules");
    assert_eq!(r["worktrees_extra"], 0);
    assert_no_path_leak(&r, &fx);
}

#[test]
fn relative_hooks_path_reports_what_the_invoking_worktree_holds() {
    use treepool_census::fixtures::Husky;
    // v9: `.husky/_/post-checkout` exists in the main worktree only. Since E26
    // the engine reads it there and delegates; the report shows the on-disk fact.
    let fx = Fixture::husky(Husky::V9);
    let r = report(&fx);
    assert_eq!(r["hooks_path"], "relative");
    assert_eq!(r["head_decision"], "Delegate:PostCheckoutHook");
    assert_eq!(
        r["relative_hooks_dir_in_invoking_worktree"]["post_checkout"],
        true
    );
    assert_eq!(
        r["relative_hooks_dir_in_invoking_worktree"]["executables"],
        1
    );
    // No relative hooksPath: field is null.
    let plain = Fixture::plain("nohooks", 2, 10);
    assert!(report(&plain)["relative_hooks_dir_in_invoking_worktree"].is_null());
}
