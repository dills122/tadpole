//! E18: a writable shared mapping held by another process, through the public
//! backend API, against plain Git (backlog v2 item E18).
//!
//! Re-share (item 1.10) stays OFF in the product. This file is a regression
//! test for the one thing its protocol exists to prevent: a store through a
//! `MAP_SHARED` mapping whose descriptor is closed lands on a file that was
//! deleted, so the write is lost. The writer is a separate process (this test
//! binary run again, see `mmap_child`), it stores its marker only **after** the
//! operation returned, and it exits before the file is read back. Every case
//! runs with and without `msync`.
//!
//! The expectation is the same in both arms: the marker is in the file at the
//! path and `git status` shows the file modified. Plain Git has no operation
//! that moves the file, so its arm is the control for the harness (the child,
//! `msync`, the exit) and for what "the same" means.
//!
//! Everything runs in disposable directories under the system temp directory.
//! Nothing is installed and nothing is left running.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use treepool_conformance::fixtures::{Fixture, FixtureKind, FixtureOptions, Scale, ScratchDir};
use treepool_core::backend::StorageBackend;
use treepool_core::clone::backend::{CloneBackend, CreateOptions, CreateOutcome, PathRepoResolver};
use treepool_core::clone::idle::Idle;
use treepool_core::clone::reshare::ReshareConfig;
use treepool_core::git::Git;
use treepool_core::types::{
    CommitId, CreateRequest, RepoId, ReshareOutcome, SkipReason, Target, ViewHandle,
};

const MARKER: &[u8] = b"<e18-marker>";
const OFFSET: usize = 1_000;

const CTL: &str = "TREEPOOL_E18_CTL";
const FILE: &str = "TREEPOOL_E18_FILE";
const MSYNC: &str = "TREEPOOL_E18_MSYNC";

fn wait_for(path: &Path) {
    let end = Instant::now() + Duration::from_secs(60);
    while !path.exists() {
        assert!(Instant::now() < end, "timed out waiting for {path:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The writer process. Talks through marker files in a control directory.
struct Writer {
    child: Child,
    ctl: PathBuf,
    _dir: ScratchDir,
}

impl Writer {
    fn start(file: &Path, msync: bool) -> Self {
        let dir = ScratchDir::new("e18-ctl").expect("scratch dir");
        let ctl = dir.path().to_path_buf();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--nocapture", "--test-threads=1", "mmap_child"])
            .env(CTL, &ctl)
            .env(FILE, file)
            .env(MSYNC, if msync { "1" } else { "0" })
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the writer");
        wait_for(&ctl.join("up"));
        Self {
            child,
            ctl,
            _dir: dir,
        }
    }

    fn step(&self, cmd: &str, done: &str) {
        fs::write(self.ctl.join(cmd), b"").unwrap();
        wait_for(&self.ctl.join(done));
    }

    /// Maps the file writable and closes the descriptor.
    fn map(&self) {
        self.step("map", "mapped");
    }

    /// Stores the marker through the mapping.
    fn store(&self) {
        self.step("store", "stored");
    }

    /// Lets the writer exit and waits for it.
    fn exit(mut self) {
        fs::write(self.ctl.join("exit"), b"").unwrap();
        assert!(self.child.wait().unwrap().success(), "the writer failed");
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The writer half. An ordinary run skips it (ignored); it does nothing unless
/// its control directory is in the environment.
#[test]
#[ignore = "child process of the E18 mapping tests"]
fn mmap_child() {
    use std::io::Write as _;
    use std::os::fd::AsRawFd;
    let Some(ctl) = std::env::var_os(CTL).map(PathBuf::from) else {
        return;
    };
    let file = PathBuf::from(std::env::var_os(FILE).unwrap());
    let msync = std::env::var(MSYNC).as_deref() == Ok("1");
    let touch = |n: &str| fs::write(ctl.join(n), b"").unwrap();
    let wait = |a: &str, b: &str| {
        let end = Instant::now() + Duration::from_secs(120);
        while !ctl.join(a).exists() && !ctl.join(b).exists() {
            assert!(Instant::now() < end, "the parent went away");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    touch("up");
    wait("map", "exit");
    if !ctl.join("map").exists() {
        return;
    }
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    let len = f.metadata().unwrap().len() as usize;
    // SAFETY: shared writable mapping of `len` bytes of a file this process opened.
    let map = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            f.as_raw_fd(),
            0,
        )
    };
    assert_ne!(map, libc::MAP_FAILED, "mmap failed");
    drop(f); // the descriptor is gone; the mapping stays
    touch("mapped");
    wait("store", "exit");
    if ctl.join("store").exists() {
        // SAFETY: `OFFSET + MARKER.len()` is inside the `len` byte mapping.
        unsafe {
            std::ptr::copy_nonoverlapping(
                MARKER.as_ptr(),
                map.cast::<u8>().add(OFFSET),
                MARKER.len(),
            );
            if msync {
                assert_eq!(libc::msync(map, len, libc::MS_SYNC), 0);
            }
        }
        touch("stored");
    }
    wait("exit", "exit");
    std::io::stdout().flush().ok();
    if msync {
        // SAFETY: the region mapped above, once.
        unsafe { libc::munmap(map, len) };
    }
}

// ---------------------------------------------------------------------------

struct World {
    _scratch: ScratchDir,
    fx: Fixture,
    home: PathBuf,
    git: Git,
}

fn git_in(dir: &Path, home: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn world(label: &str) -> World {
    let scratch = ScratchDir::new(label).expect("scratch dir");
    let fx = Fixture::try_build(
        FixtureKind::LargeAssets,
        &scratch.path().join("fx"),
        FixtureOptions {
            scale: Scale::Tiny,
            ..FixtureOptions::default()
        },
    )
    .expect("fixture");
    let home = scratch.path().join("fx/home");
    let git = Git::new().scrubbed(&home);
    World {
        _scratch: scratch,
        fx,
        home,
        git,
    }
}

/// Real idle gate off (it answers `Unknown` on a Mac with undescribable
/// system agents, see docs/gates/evidence/e18.md), the real process scan on.
fn backend(w: &World) -> CloneBackend {
    CloneBackend::new(Arc::new(PathRepoResolver::with_git(w.git.clone())))
        .with_git(w.git.clone())
        .with_idle_check(Arc::new(|_, _| Idle::Yes))
        .with_reshare_config(ReshareConfig {
            settle: Duration::ZERO,
            grace: Duration::from_millis(40),
            ignore_unreadable: true,
        })
}

fn clone_view(w: &World, b: &CloneBackend) -> ViewHandle {
    let req = CreateRequest {
        repo: RepoId::new(w.fx.root.to_string_lossy()),
        worktree_path: w._scratch.path().join("clone-wt"),
        target: Target::NewBranch {
            name: "e18-clone".into(),
            at: CommitId::new(w.fx.head.clone()),
        },
    };
    match b.create(&req, &CreateOptions::default()) {
        Ok(CreateOutcome::Created(v)) => v,
        other => panic!("the worktree was not cloned: {other:?}"),
    }
}

fn plain_view(w: &World) -> PathBuf {
    let path = w._scratch.path().join("plain-wt");
    git_in(
        &w.fx.root,
        &w.home,
        &[
            "worktree",
            "add",
            "--detach",
            path.to_str().unwrap(),
            &w.fx.head,
        ],
    );
    path
}

/// A tracked file big enough to hold the marker.
fn target_file(w: &World) -> PathBuf {
    for line in git_in(&w.fx.root, &w.home, &["ls-files"]).lines() {
        let p = PathBuf::from(line);
        if fs::metadata(w.fx.root.join(&p)).is_ok_and(|m| m.is_file() && m.len() > 4_096) {
            return p;
        }
    }
    panic!("no tracked file of more than 4 KiB in the fixture");
}

/// Breaks sharing the way a restore or rewrite does: same bytes, new file.
fn duplicate(path: &Path) {
    let bytes = fs::read(path).unwrap();
    let mode = fs::metadata(path).unwrap().permissions();
    fs::remove_file(path).unwrap();
    fs::write(path, &bytes).unwrap();
    fs::set_permissions(path, mode).unwrap();
}

fn with_marker(base: &[u8]) -> Vec<u8> {
    let mut want = base.to_vec();
    want[OFFSET..OFFSET + MARKER.len()].copy_from_slice(MARKER);
    want
}

/// `git status` for the one path, as plain Git prints it.
fn status(wt: &Path, home: &Path) -> String {
    git_in(wt, home, &["status", "--porcelain"])
        .trim()
        .to_string()
}

/// Makes Git's stat comparison unambiguous for a file whose bytes just changed
/// through a mapping.
///
/// A store through a `MAP_SHARED` mapping without `msync` leaves the size as it
/// was, and macOS updates the mtime and ctime lazily. A default Git build
/// compares them in whole seconds only. When the lazy update lands in the same
/// second as the index entry (written when the clone was created, a moment
/// earlier), `git status` finds the file stat-clean and never looks at its
/// content, so it prints nothing for a file whose bytes differ. [measured] 5 of
/// 20 runs under CPU load: file mtime equal to the index mtime, ctime in the
/// same second, `git status` and `git diff` empty, bytes at the path changed.
/// Plain Git does the same; it is not specific to the re-share.
///
/// The bytes were already asserted equal to the expected ones. This sets the
/// mtime to a fixed time far from the index entry's, so Git must compare the
/// content, and it changes no content.
fn make_stat_unambiguous(path: &Path) {
    let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(long_ago))
        .expect("set the mtime");
}

fn one_case(msync: bool) {
    let w = world("e18-mmap");
    let rel = target_file(&w);
    let base = fs::read(w.fx.root.join(&rel)).unwrap();
    let b = backend(&w);
    let view = clone_view(&w, &b);
    let in_clone = view.path.join(&rel);
    duplicate(&in_clone);
    let cand = b
        .reshare_candidates(&view)
        .unwrap()
        .into_iter()
        .find(|c| c.rel_path == rel)
        .expect("the rewritten file is a re-share candidate");

    // Clone arm: the writer maps first, the re-share runs, the writer stores
    // only after it returned, then exits.
    let writer = Writer::start(&in_clone, msync);
    writer.map();
    let out = b.reshare(&cand, &cand.observed).unwrap();
    writer.store();
    writer.exit();
    assert_eq!(
        out,
        ReshareOutcome::Skipped {
            reason: SkipReason::NotIdle
        },
        "msync {msync}: the mapping must stop the operation"
    );
    let clone_bytes = fs::read(&in_clone).unwrap();
    let clone_status = status(&view.path, &w.home);

    // Plain Git arm: no operation, same writer, same steps.
    let plain = plain_view(&w);
    let in_plain = plain.join(&rel);
    let writer = Writer::start(&in_plain, msync);
    writer.map();
    writer.store();
    writer.exit();
    let plain_bytes = fs::read(&in_plain).unwrap();
    let plain_status = status(&plain, &w.home);

    assert_eq!(plain_bytes, with_marker(&base), "msync {msync}: harness");
    assert_eq!(
        clone_bytes, plain_bytes,
        "msync {msync}: the store through the mapping is not in the file at the path"
    );
    assert!(
        clone_status.contains(&format!("M {}", rel.display())),
        "msync {msync}: {clone_status}"
    );
    assert_eq!(clone_status, plain_status, "msync {msync}: git status");
    // The file this one was cloned from is untouched.
    assert_eq!(fs::read(w.fx.root.join(&rel)).unwrap(), base);
}

#[test]
fn a_store_through_a_mapping_held_across_the_operation_matches_plain_git_with_msync() {
    one_case(true);
}

#[test]
fn a_store_through_a_mapping_held_across_the_operation_matches_plain_git_without_msync() {
    one_case(false);
}

/// Forward: nothing is mapped while the operation runs, so it completes and
/// shares the file; a writer that maps afterwards writes to the path, and the
/// base file is untouched.
fn forward_case(msync: bool) {
    let w = world("e18-forward");
    let rel = target_file(&w);
    let base = fs::read(w.fx.root.join(&rel)).unwrap();
    let b = backend(&w);
    let view = clone_view(&w, &b);
    let in_clone = view.path.join(&rel);
    duplicate(&in_clone);
    let cand = b
        .reshare_candidates(&view)
        .unwrap()
        .into_iter()
        .find(|c| c.rel_path == rel)
        .expect("candidate");
    let out = b.reshare(&cand, &cand.observed).unwrap();
    assert!(
        matches!(out, ReshareOutcome::Shared { .. }),
        "msync {msync}: {out:?}"
    );
    let writer = Writer::start(&in_clone, msync);
    writer.map();
    writer.store();
    writer.exit();
    assert_eq!(fs::read(&in_clone).unwrap(), with_marker(&base));
    assert_eq!(fs::read(w.fx.root.join(&rel)).unwrap(), base);
    make_stat_unambiguous(&in_clone);
    assert!(status(&view.path, &w.home).contains(&format!("M {}", rel.display())));
}

#[test]
fn a_mapping_made_after_a_completed_operation_writes_to_the_path_with_msync() {
    forward_case(true);
}

#[test]
fn a_mapping_made_after_a_completed_operation_writes_to_the_path_without_msync() {
    forward_case(false);
}
