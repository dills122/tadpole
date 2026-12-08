//! Parity suite on the clone arm (backlog item 1.7).
//!
//! The clone backend (item 1.5, built with `PathRepoResolver`) must equal plain
//! Git at every step of S1, S2 and the 15 cases of `docs/spikes/parity.py`:
//! bytes, modes, names, index, status, diffs, exit codes. It must also really
//! share storage at creation, measured with the extent oracle (`physical`) and,
//! on an isolated `hdiutil` volume, as a free-space delta.
//!
//! Everything runs in disposable directories or an isolated APFS image.
//! Set `TREEPOOL_REQUIRE_ISOLATED_VOLUME=1` to make a missing image a failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use treepool_conformance::clone_arm::{CloneArm, Decided};
use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use treepool_conformance::parity::{run_parity, ParityCase};
use treepool_conformance::physical::{
    cohort, volume_block_size, IsolatedVolume, REQUIRE_VOLUME_ENV,
};
use treepool_conformance::runner::{run_trace, PlainGit, Side, StepOutcome, Trace};
use treepool_core::backend::backend_contract::{self, ContractFixture, ContractOptions};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, PathRepoResolver};
use treepool_core::git::Git;
use treepool_core::types::{CommitId, CreateRequest, RepoId, ReshareOutcome, Target};

// ---------------------------------------------------------------------------
// S1 and S2, the scenario runner on the clone arm
// ---------------------------------------------------------------------------

fn assert_cloned_and_equal(trace: &Trace) {
    let arm = CloneArm::new();
    let report = run_trace(&arm, trace);
    assert!(report.passed(), "{report}");
    assert_eq!(
        arm.decisions(),
        vec![Decided::Created],
        "the clone arm must have cloned, not delegated"
    );
}

#[test]
fn s1_manual_flow_equals_plain_git_on_the_clone_arm() {
    assert_cloned_and_equal(&Trace::s01());
}

#[test]
fn s2_restore_and_rewrite_equals_plain_git_on_the_clone_arm() {
    assert_cloned_and_equal(&Trace::s02());
}

// ---------------------------------------------------------------------------
// Fixtures that must delegate
// ---------------------------------------------------------------------------

fn assert_delegated_and_equal(text: &str, cause: &str) {
    let arm = CloneArm::new();
    let report = run_trace(&arm, &Trace::from_toml_str(text).expect("trace parses"));
    assert!(report.passed(), "{report}");
    let decisions = arm.decisions();
    assert!(
        matches!(decisions.as_slice(), [Decided::Delegated(c)] if c.contains(cause)),
        "expected a delegation for {cause:?}, got {decisions:?}"
    );
}

#[test]
fn transforming_fixture_delegates_and_still_equals_plain_git() {
    assert_delegated_and_equal(
        include_str!("../traces/parity/transforming.toml"),
        "transformed by attributes",
    );
}

#[test]
fn submodule_fixture_delegates_and_still_equals_plain_git() {
    assert_delegated_and_equal(include_str!("../traces/parity/submodule.toml"), "submodule");
}

// ---------------------------------------------------------------------------
// The 15 cases of docs/spikes/parity.py
// ---------------------------------------------------------------------------

const CASES: [&str; 15] = [
    "lifecycle",
    "dirty",
    "hidden",
    "other",
    "eol",
    "filter",
    "hook",
    "hookfail",
    "disabled",
    "no-checkout",
    "claude",
    "collision",
    "xattr",
    "parallel",
    "build",
];

fn case(id: &str) -> ParityCase {
    ParityCase::bundled()
        .into_iter()
        .chain(ParityCase::bundled_extra())
        .find(|c| c.case == id)
        .unwrap_or_else(|| panic!("no bundled case {id}"))
}

#[test]
fn bundled_cases_are_the_fifteen_of_the_spike_in_order() {
    let ids: Vec<String> = ParityCase::bundled().into_iter().map(|c| c.case).collect();
    assert_eq!(ids, CASES);
    // The spike script names the same cases; keep the two lists from drifting.
    let script = include_str!("../../../docs/spikes/parity.py");
    let quoted: Vec<String> = CASES.iter().map(|c| format!("'{c}'")).collect();
    let list = format!("[{}]", quoted.join(","));
    assert!(
        script.contains(&list),
        "docs/spikes/parity.py lists other cases"
    );
}

/// How much of a new worktree's data the clone arm may add on top of the
/// source checkout. Fixed before any run and derived from the shape of the
/// case, not from a measurement: a clean source shares every byte, a source
/// with one edited tracked file cannot share that one file.
#[derive(Clone, Copy)]
enum Added {
    /// The source matches the commit: nothing is added.
    Nothing,
    /// One tracked file of the source differs: at most two blocks (the file is
    /// 2 KiB, so one block, plus a block of slack).
    OneFile,
    /// Not measured: delegated, refused or created in parallel.
    Unchecked,
}

fn check(id: &str, added: Added) {
    check_case(id, &case(id), added);
}

fn check_case(id: &str, parity_case: &ParityCase, added: Added) {
    let arm = CloneArm::new();
    let report = run_parity(&arm, parity_case);
    assert!(report.passed(), "{report}");
    let Some((oracle, clone)) = report.sharing else {
        assert!(
            matches!(added, Added::Unchecked),
            "no sharing measured:\n{report}"
        );
        return;
    };
    eprintln!(
        "sharing {id}: plain Git adds {} of {} bytes, clone arm adds {} ({} unmeasurable)",
        oracle.added_bytes, oracle.worktree_bytes, clone.added_bytes, clone.unmeasurable
    );
    assert_eq!(
        oracle.worktree_bytes, clone.worktree_bytes,
        "same tracked data"
    );
    match added {
        Added::Unchecked => return,
        Added::Nothing | Added::OneFile => {}
    }
    // The measure must be able to see a copy: plain Git adds all of it.
    assert!(
        oracle.added_bytes * 10 >= oracle.worktree_bytes * 9,
        "plain Git should add its whole worktree, added {oracle:?}"
    );
    let block = volume_block_size(&std::env::temp_dir()).expect("block size");
    match added {
        Added::Nothing => assert_eq!(clone.added_bytes, 0, "{clone:?}"),
        Added::OneFile => assert!(clone.added_bytes <= 2 * block, "{clone:?}"),
        Added::Unchecked => {}
    }
}

macro_rules! parity_case {
    ($test:ident, $id:literal, $added:expr) => {
        #[test]
        fn $test() {
            check($id, $added);
        }
    };
}

parity_case!(lifecycle, "lifecycle", Added::Nothing);
parity_case!(dirty, "dirty", Added::OneFile);
parity_case!(hidden, "hidden", Added::OneFile);
parity_case!(other, "other", Added::Nothing);
parity_case!(build, "build", Added::Nothing);
parity_case!(
    disabled_dir_clones_with_hooks_overridden,
    "disabled-dir",
    Added::Nothing
);
// Git's own bookkeeping (issue #164): the worktree's administrative files,
// `ORIG_HEAD` and the reflogs of `HEAD` and of the branch equal plain Git's for
// every form the shim takes over. The parity run compares them at every step.
parity_case!(
    bookkeeping_new_branch_without_start_point,
    "bookkeeping-new-branch",
    Added::Nothing
);
parity_case!(
    bookkeeping_bare_path,
    "bookkeeping-bare-path",
    Added::Nothing
);
parity_case!(
    bookkeeping_detached_without_start_point,
    "bookkeeping-detached",
    Added::Nothing
);
parity_case!(
    bookkeeping_remote_tracking_start_point,
    "bookkeeping-remote-ref",
    Added::Nothing
);
parity_case!(
    bookkeeping_typed_commit_id_and_siblings,
    "bookkeeping-sibling",
    Added::Nothing
);
// Delegated or refused: plain Git did the work, so there is nothing to share,
// and the result must still equal the oracle.
parity_case!(eol, "eol", Added::Unchecked);
parity_case!(filter, "filter", Added::Unchecked);
parity_case!(hook, "hook", Added::Unchecked);
parity_case!(hookfail, "hookfail", Added::Unchecked);
parity_case!(disabled, "disabled", Added::Unchecked);
parity_case!(no_checkout, "no-checkout", Added::Unchecked);
parity_case!(claude, "claude", Added::Unchecked);
parity_case!(collision, "collision", Added::Unchecked);
parity_case!(parallel, "parallel", Added::Unchecked);

// ---------------------------------------------------------------------------
// The driver itself
// ---------------------------------------------------------------------------

const HEAD: &str = "name='t'\ncase='t'\nscenario='S1'\nfixture='small_files'\nscale='tiny'\nexpect='created'\n[add]\nbranch='topic'\n";

#[test]
fn bad_cases_are_rejected() {
    let bad = [
        // A path that climbs out of its area.
        format!("{HEAD}[[step]]\nop='write'\npath='../escape'\ntext=''\n"),
        format!("{HEAD}[[step]]\nop='write'\npath='/abs'\ntext=''\n"),
        format!("{HEAD}[[step]]\nop='write'\npath='a'\ntext=''\nin='../up'\n"),
        format!("{HEAD}[[step]]\nop='hook'\nname='a/b'\nscript=''\n"),
        format!("{HEAD}[[step]]\nop='show'\nfile='a/b'\n"),
        format!("{HEAD}[[step]]\nop='explode'\n"),
        format!("{HEAD}[[step]]\nop='atomic_write'\npath='a'\ntext=''\nmode='rwx'\n"),
        format!("{HEAD}[[step]]\nop='add_worktree'\npath='../x'\n"),
        // Several creations need distinct paths.
        HEAD.replace("branch='topic'", "branch='b', count=3"),
        HEAD.replace("branch='topic'", "branch='b', count=0"),
        // -B without a branch, a reason without a delegation.
        HEAD.replace("branch='topic'", "flags=['reset_branch']"),
        HEAD.replace("expect='created'", "expect='created'\nreason='x'"),
        HEAD.replace("fixture='small_files'", "fixture='nope'"),
        // A bare path names its own branch and takes no flags.
        HEAD.replace("branch='topic'", "branch='topic', bare_path=true"),
        HEAD.replace(
            "branch='topic'",
            "branch='task with space', path='out/task with space', bare_path=true, implicit_head=true, flags=['force']",
        ),
        HEAD.replace("branch='topic'", "branch='topic', implicit_head=true, start_point='HEAD'"),
    ];
    for t in bad {
        assert!(ParityCase::from_toml_str(&t).is_err(), "accepted: {t}");
    }
}

#[test]
fn a_case_that_expects_the_wrong_decision_fails_and_says_so() {
    // Eligible fixture, so the clone arm clones; the case claims it delegates.
    let text = HEAD.replace("expect='created'", "expect='delegate'");
    let arm = CloneArm::new();
    let report = run_parity(&arm, &ParityCase::from_toml_str(&text).unwrap());
    assert!(!report.passed(), "{report}");
    let failure = report.first_failure().expect("a failing step");
    assert_eq!(failure.label, "add");
    assert!(
        matches!(&failure.outcome, StepOutcome::Error { side: Side::Subject, message } if message.contains("Delegate")),
        "{report}"
    );
}

#[test]
fn an_oracle_that_exits_unexpectedly_is_a_case_bug_not_a_pass() {
    // The target is occupied, so plain Git fails (128) where the case says 0.
    let text = format!("{HEAD}[[setup]]\nop='write'\npath='keep'\ntext='k'\nin='wt'\n")
        .replace("expect='created'", "expect='refused'");
    let arm = CloneArm::new();
    let report = run_parity(&arm, &ParityCase::from_toml_str(&text).unwrap());
    let failure = report.first_failure().expect("must not pass silently");
    assert!(
        matches!(
            &failure.outcome,
            StepOutcome::Error {
                side: Side::Oracle,
                ..
            }
        ),
        "{report}"
    );
}

#[test]
fn reports_never_carry_file_contents() {
    let needle = "needle-content-1f9a";
    let text = format!(
        "{HEAD}[[setup]]\nop='write'\npath='secret.txt'\ntext='{needle}'\n\
         [[step]]\nop='write'\npath='more.txt'\ntext='{needle}'\n\
         [[step]]\nop='git'\nargs=['status','--short']\n"
    );
    let arm = CloneArm::new();
    let report = run_parity(&arm, &ParityCase::from_toml_str(&text).unwrap());
    assert!(report.passed(), "{report}");
    let shown = format!("{report} {report:?}");
    assert!(!shown.contains(needle));
}

/// Extended attributes (E23). `fclonefileat` copies a source file's extended
/// attributes and plain Git's checkout does not, and no `clonefile` flag strips
/// them (`docs/gates/evidence/e23.md`). The primitive therefore leaves a file
/// whose metadata differs from Git's for Git to write. The case has one such
/// file, so the clone arm adds that one file: `Added::OneFile`, like `dirty`.
#[test]
fn xattr() {
    check("xattr", Added::OneFile);
}

// ---------------------------------------------------------------------------
// Metadata parity beyond xattrs (E23, review focus 9)
// ---------------------------------------------------------------------------

/// A parity case on the small-files fixture: `setup` runs on the source before
/// the worktree exists, then every step compares the clone arm with plain Git
/// (the oracle snapshot also compares every file's full mode).
fn metadata_case(setup: &str, steps: &str) -> ParityCase {
    let text = format!("{HEAD}{setup}{steps}");
    ParityCase::from_toml_str(&text).expect("case parses")
}

const STAT_AND_ACL_STEPS: &str = "\
[[step]]
op='run'
program='stat'
args=['-f', '%Lp %Sg', 'data/d01/f0001.txt']

[[step]]
op='run'
program='sh'
args=['-c', 'ls -le \"$0\" | sed 1d', 'data/d02/f0002.txt']

[[step]]
op='git'
args=['status', '--short']
";

/// A read-only file in the source (0444). Git writes 0644, so the clone arm
/// leaves that file to Git and the new worktree has Git's mode.
#[test]
fn read_only_peer_file_gets_the_mode_plain_git_writes() {
    let setup = "[[setup]]\nop='run'\nprogram='chmod'\nargs=['444', 'data/d01/f0001.txt']\n";
    let c = metadata_case(setup, STAT_AND_ACL_STEPS);
    check_case("read-only peer", &c, Added::OneFile);
}

/// An explicit ACL on a source file is not copied by `clonefile` (no
/// `CLONE_ACL`), so the file is cloned and has no ACL, as Git's has none.
#[test]
fn source_acl_does_not_reach_the_clone_and_the_file_is_still_shared() {
    let setup = "[[setup]]\nop='run'\nprogram='chmod'\n\
                 args=['+a', 'group:everyone deny write', 'data/d02/f0002.txt']\n";
    let c = metadata_case(setup, STAT_AND_ACL_STEPS);
    check_case("source acl", &c, Added::Nothing);
}

/// A source file in another group (one the caller belongs to). `clonefile`
/// with `CLONE_NOOWNERCOPY` gives the clone the destination's group, as Git's
/// file has, so the file is cloned and equal.
#[test]
fn source_group_difference_still_clones_with_the_destination_group() {
    use std::os::unix::fs::MetadataExt;
    let out = Command::new("id").arg("-G").output().expect("id -G");
    // The fixture's files take the group of the scratch directory; pick another
    // group the caller belongs to so the source file really differs.
    let scratch_gid = fs::metadata(std::env::temp_dir()).expect("temp dir").gid();
    let other = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|g| g.parse::<u32>().is_ok_and(|g| g != scratch_gid))
        .map(str::to_owned);
    let Some(other) = other else {
        eprintln!("skip: the caller has no group other than the scratch directory's");
        return;
    };
    let setup =
        format!("[[setup]]\nop='run'\nprogram='chgrp'\nargs=['{other}', 'data/d01/f0001.txt']\n");
    let c = metadata_case(&setup, STAT_AND_ACL_STEPS);
    check_case("source group", &c, Added::Nothing);
}

/// All of it at once on three different files: xattr, read-only, ACL.
#[test]
fn xattr_read_only_and_acl_together_leave_exactly_two_files_to_git() {
    let setup = "[[setup]]\nop='run'\nprogram='xattr'\n\
                 args=['-w', 'com.example.probe', 'synthetic', 'data/d00/f0000.txt']\n\
                 [[setup]]\nop='run'\nprogram='chmod'\nargs=['444', 'data/d01/f0001.txt']\n\
                 [[setup]]\nop='run'\nprogram='chmod'\n\
                 args=['+a', 'group:everyone deny write', 'data/d02/f0002.txt']\n";
    let c = metadata_case(setup, STAT_AND_ACL_STEPS);
    // Two files are written by Git: at most two blocks each (4 KiB blocks).
    let arm = CloneArm::new();
    let report = run_parity(&arm, &c);
    assert!(report.passed(), "{report}");
    let (_, clone) = report.sharing.expect("sharing measured");
    let block = volume_block_size(&std::env::temp_dir()).expect("block size");
    assert!(clone.added_bytes <= 4 * block, "{clone:?}");
    assert!(clone.added_bytes >= 2 * block, "{clone:?}");
}

// ---------------------------------------------------------------------------
// backend_contract on the real backend
// ---------------------------------------------------------------------------

#[test]
fn clone_backend_passes_backend_contract_with_real_backend_options() {
    let scratch = ScratchDir::new("parity-contract").expect("scratch");
    let root = scratch.path().canonicalize().expect("canonicalize");
    let fixture = Fixture::try_build(
        FixtureKind::SmallFiles,
        &root.join("fx"),
        FixtureOptions {
            scale: Scale::Tiny,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture");
    let git = Git::new().scrubbed(root.join("fx/home"));
    let backend =
        CloneBackend::new(Arc::new(PathRepoResolver::with_git(git.clone()))).with_git(git);
    backend_contract::run_all(
        &backend,
        &ContractFixture {
            volume: root.clone(),
            repo: RepoId::new(fixture.root.to_string_lossy()),
            commit: CommitId::new(fixture.head.clone()),
            worktrees: root.join("wts"),
        },
        &ContractOptions::real_backend(),
    );
}

// ---------------------------------------------------------------------------
// Real sharing on an isolated volume
// ---------------------------------------------------------------------------

fn volume_or_skip(test: &str, size_mib: u64) -> Option<IsolatedVolume> {
    match IsolatedVolume::create(size_mib) {
        Ok(v) => Some(v),
        Err(e) => {
            if std::env::var(REQUIRE_VOLUME_ENV).as_deref() == Ok("1") {
                panic!("{test}: isolated APFS image required by {REQUIRE_VOLUME_ENV}=1: {e}");
            }
            eprintln!("SKIPPED {test}: cannot create isolated APFS image ({e}).");
            None
        }
    }
}

const MIB: u64 = 1024 * 1024;

fn large_assets_on(vol: &IsolatedVolume) -> Fixture {
    Fixture::try_build(
        FixtureKind::LargeAssets,
        &vol.mount_path().join("fx"),
        FixtureOptions {
            scale: Scale::Standard,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture on the isolated volume")
}

fn new_branch(fx: &Fixture, to: PathBuf, branch: &str) -> CreateRequest {
    CreateRequest {
        repo: RepoId::new(fx.root.to_string_lossy()),
        worktree_path: to,
        target: Target::NewBranch {
            name: branch.into(),
            at: CommitId::new(fx.head.clone()),
        },
    }
}

/// Bytes of free space the volume gave up while `work` ran, and what `work`
/// returned. Negative when free space ROSE during the window: free space is a
/// volume-wide counter, so anything freed on the image inside the window (for
/// instance blocks released late by the file system) raises it. Unsigned
/// subtraction turned such a window into the panic `attempt to subtract with
/// overflow` (E21 and E23 reports, docs/gates/evidence/flakes.md).
fn free_cost<T>(vol: &IsolatedVolume, work: impl FnOnce() -> T) -> (T, i64) {
    let before = settled_free_bytes(vol);
    let out = work();
    let after = settled_free_bytes(vol);
    (out, before as i64 - after as i64)
}

/// Free bytes once two readings in a row agree (at most 20 reads, 100 ms
/// apart), so a reclaim still running from an earlier step is not counted
/// into the next window. The signed cost in `free_cost` is what makes a rise
/// harmless; this only makes one less likely.
fn settled_free_bytes(vol: &IsolatedVolume) -> u64 {
    let mut last = vol.free_bytes().unwrap();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let now = vol.free_bytes().unwrap();
        if now == last {
            break;
        }
        last = now;
    }
    last
}

#[test]
fn a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic() {
    let name = "a_rise_of_free_space_inside_a_window_is_a_negative_cost_not_a_panic";
    let Some(vol) = volume_or_skip(name, 128) else {
        return;
    };
    let big = vol.mount_path().join("big.bin");
    fs::write(&big, vec![0xC3u8; (32 * MIB) as usize]).unwrap();
    // The window frees 32 MiB: the unfavourable reading, forced.
    let ((), cost) = free_cost(&vol, || fs::remove_file(&big).unwrap());
    assert!(cost <= -(30 * MIB as i64), "freed 32 MiB, cost {cost}");
    // And a window that really writes 32 MiB reads as a positive cost.
    let ((), cost) = free_cost(&vol, || {
        fs::write(&big, vec![0x3Cu8; (32 * MIB) as usize]).unwrap();
    });
    assert!(cost >= 30 * MIB as i64, "wrote 32 MiB, cost {cost}");
}

/// Fixed before the run: the payload is 20 files of 8 MiB (160 MiB). A plain
/// worktree must cost at least 90% of it (the measure works) and a clone at
/// most 2 MiB, about 1% (it shares).
#[test]
fn creation_cost_on_an_isolated_volume_clone_arm_against_plain_git() {
    let name = "creation_cost_on_an_isolated_volume_clone_arm_against_plain_git";
    let Some(vol) = volume_or_skip(name, 1024) else {
        return;
    };
    let fx = large_assets_on(&vol);
    let payload = 20 * 8 * MIB;
    let arm = CloneArm::new();

    let (created, plain_cost) = free_cost(&vol, || {
        PlainGit.create_view(&new_branch(&fx, vol.mount_path().join("plain"), "plain"))
    });
    backend_contract::expect_created(created.expect("plain Git worktree"), "plain Git worktree");

    let clone_path = vol.mount_path().join("clone");
    let (created, clone_cost) = free_cost(&vol, || {
        arm.backend()
            .create_view(&new_branch(&fx, clone_path.clone(), "clone"))
    });
    let view = backend_contract::expect_created(created.expect("clone worktree"), "clone worktree");

    // The tracked data of the clone against the main checkout, by extents.
    let assets = |root: &Path| root.join("assets");
    let pair = cohort(&[assets(&fx.root), assets(&clone_path)]).expect("cohort");
    let main_only = cohort(&[assets(&fx.root)]).expect("cohort");
    let added = pair.distinct_bytes - main_only.distinct_bytes;
    eprintln!(
        "isolated volume: payload {payload} B; plain Git cost {plain_cost} B ({:.1}%), clone arm cost {clone_cost} B ({:.2}%); extent oracle: clone adds {added} B, shared {} B",
        100.0 * plain_cost as f64 / payload as f64,
        100.0 * clone_cost as f64 / payload as f64,
        pair.shared_bytes
    );
    assert!(
        plain_cost * 10 >= payload as i64 * 9,
        "plain cost {plain_cost}"
    );
    assert!(clone_cost < 2 * MIB as i64, "clone cost {clone_cost}");
    assert_eq!(
        added, 0,
        "every cloned byte is shared with the main checkout"
    );
    assert!(pair.shared_bytes >= payload);
    assert_eq!(view.path, clone_path);
}

/// S2 idle-disk return (docs/use-cases.md: "Disk returns toward baseline after
/// idle"). Needs re-share, item 1.10, which is not merged: `reshare` declines
/// with `SkipReason::Unsupported`. Until then this is ignored with that reason;
/// it must not pass without 1.10. Run it with
/// `cargo test -p treepool-conformance --test parity -- --ignored s2_disk`.
///
/// Target fixed before any run: after four 8 MiB files are rewritten and
/// restored (private copies, about 32 MiB), re-sharing every candidate brings
/// the volume's free space back within 2 MiB of the post-creation baseline.
#[test]
#[ignore = "needs re-share (item 1.10, not merged): CloneBackend::reshare declines with SkipReason::Unsupported, so disk cannot return toward baseline"]
fn s2_disk_returns_toward_baseline_after_idle_reshare() {
    let name = "s2_disk_returns_toward_baseline_after_idle_reshare";
    let Some(vol) = volume_or_skip(name, 1024) else {
        return;
    };
    let fx = large_assets_on(&vol);
    let arm = CloneArm::new();
    let wt = vol.mount_path().join("s2");
    let view = backend_contract::expect_created(
        arm.backend()
            .create_view(&new_branch(&fx, wt.clone(), "s2"))
            .expect("clone worktree"),
        "clone worktree",
    );
    let baseline = vol.free_bytes().unwrap();

    // S2: edit, save again by atomic rename (new bytes), restore from the index.
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&wt)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", vol.mount_path().join("fx/home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("spawn git");
        assert!(out.status.success(), "git {args:?} failed");
    };
    for i in 0..4u8 {
        let rel = format!("assets/a{i:02}.bin");
        let tmp = wt.join(format!("assets/.a{i:02}.save"));
        fs::write(&tmp, vec![0xA5 ^ i; 8 * MIB as usize]).unwrap();
        fs::rename(&tmp, wt.join(&rel)).unwrap();
        git(&["restore", &rel]);
    }
    let after_work = baseline - vol.free_bytes().unwrap();
    assert!(
        after_work >= 28 * MIB,
        "the rewrites must show up as private disk use, saw {after_work}"
    );

    // Idle: re-share every candidate.
    let mut shared = 0u64;
    for c in arm.reshare_candidates(&view).expect("candidates") {
        if let ReshareOutcome::Shared { bytes } = arm.reshare(&c, &c.observed).expect("reshare") {
            shared += bytes;
        }
    }
    let after_idle = baseline as i64 - vol.free_bytes().unwrap() as i64;
    eprintln!(
        "S2 idle: private use after work {after_work} B, re-shared {shared} B, delta from baseline after idle {after_idle} B"
    );
    assert!(
        after_idle <= (2 * MIB) as i64,
        "disk did not return toward baseline: {after_idle} B above it"
    );
}
