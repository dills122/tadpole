//! Parity of a relative `core.hooksPath` on the clone arm (backlog item E26).
//!
//! Plain Git resolves a relative `core.hooksPath` from the top of the worktree
//! it is invoked in, so a husky v9 style generated, ignored hooks directory
//! makes `git worktree add` run `post-checkout` even though the new worktree
//! has no such file. The clone flow skips that hook, so the engine must
//! delegate, and the result must equal plain Git. See
//! `docs/gates/evidence/e26.md`. Runs in disposable directories only.

use std::path::Path;

use treepool_conformance::clone_arm::CloneArm;
use treepool_conformance::parity::{run_parity, ParityCase};

fn trace() -> ParityCase {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/parity/hooks-path.toml");
    ParityCase::load(&path).expect("hooks-path.toml parses and validates")
}

#[test]
fn husky_v9_hooks_path_delegates_and_equals_plain_git() {
    let case = trace();
    let report = run_parity(&CloneArm::new(), &case);
    assert!(report.passed(), "{report}");
}

/// Control: the same layout with a hook that is present but not executable.
/// Git skips it, so there is nothing to preserve and the clone flow proceeds.
#[test]
fn hooks_dir_with_a_non_executable_hook_is_cloned_and_equals_plain_git() {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/parity/hooks-path.toml"),
    )
    .unwrap()
    .replace(
        "expect = \"delegate\"\nreason = \"post-checkout\"",
        "expect = \"created\"",
    )
    .replace("mode = \"755\"", "mode = \"644\"")
    .replace("case = \"hooks-path\"", "case = \"hooks-path-noexec\"");
    let case = ParityCase::from_toml_str(&text).expect("control parses");
    let report = run_parity(&CloneArm::new(), &case);
    assert!(report.passed(), "{report}");
}

/// The case must be able to fail: against an engine that still looked only at
/// tracked files, `expect = "delegate"` would not hold. Pin that the trace
/// really expects a delegation caused by the hook.
#[test]
fn the_trace_expects_a_post_checkout_delegation() {
    let c = trace();
    assert_eq!(c.reason.as_deref(), Some("post-checkout"));
    assert_eq!(c.case, "hooks-path");
}
