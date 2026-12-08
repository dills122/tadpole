//! The runner's subject arm drives its Git steps through the shim binary and
//! must still equal plain Git at every step of the bundled scenarios.
//!
//! `PlainGit` creates the worktree itself, so only the arm's later Git steps go
//! through the shim; creation through the shim arrives with the clone backend.

use std::fs;

use treepool_conformance::runner::{run_trace_with, GitProgram, PlainGit, RunOptions, Trace};

fn subject_through_shim() -> (tempfile::TempDir, RunOptions) {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("shim.conf");
    fs::write(&config, "real_git = /usr/bin/git\n").unwrap();
    let options = RunOptions {
        subject_git: Some(
            GitProgram::new(env!("CARGO_BIN_EXE_git")).with_env("TREEPOOL_GIT_SHIM_CONFIG", config),
        ),
    };
    (dir, options)
}

#[test]
fn s1_through_the_shim_equals_plain_git() {
    let (_dir, options) = subject_through_shim();
    let report = run_trace_with(&PlainGit, &Trace::s01(), &options);
    assert!(report.passed(), "{report}");
    assert_eq!(report.steps.len(), report.total_steps);
}

#[test]
fn s2_through_the_shim_equals_plain_git() {
    let (_dir, options) = subject_through_shim();
    let report = run_trace_with(&PlainGit, &Trace::s02(), &options);
    assert!(report.passed(), "{report}");
    assert_eq!(report.steps.len(), report.total_steps);
}

#[test]
fn a_subject_that_cannot_run_fails_the_run_visibly() {
    // A subject program that does not exist: the runner must report it, not pass.
    let options = RunOptions {
        subject_git: Some(GitProgram::new("/nonexistent/treepool-subject-git")),
    };
    let report = run_trace_with(&PlainGit, &Trace::s01(), &options);
    assert!(!report.passed(), "{report}");
}

#[test]
fn a_shim_that_lost_its_config_still_equals_plain_git() {
    // Fail open: no usable pin, the next Git runs, and the run still passes.
    let dir = tempfile::tempdir().unwrap();
    let options = RunOptions {
        subject_git: Some(
            GitProgram::new(env!("CARGO_BIN_EXE_git"))
                .with_env("TREEPOOL_GIT_SHIM_CONFIG", dir.path().join("missing.conf")),
        ),
    };
    let report = run_trace_with(&PlainGit, &Trace::s01(), &options);
    assert!(report.passed(), "{report}");
}
