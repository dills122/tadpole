//! `clone_batch` against the serial loop it replaces. Every test runs in a
//! disposable directory or an isolated `hdiutil` image.

use super::*;
use crate::clone::primitive::{clone_file_walked, CloneError, DirWalk, Oid};
use sha1::Sha1;
use sha2::Digest;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use tadpole_conformance::physical::IsolatedVolume;
use tempfile::TempDir;

const OPTS: CloneOpts = CloneOpts { dir_mode: 0o777 };

fn blob(bytes: &[u8]) -> BlobExpect {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", bytes.len()).as_bytes());
    h.update(bytes);
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    BlobExpect {
        oid: Oid::from_hex(&hex).unwrap(),
        size: bytes.len() as u64,
        executable: false,
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
}

fn set_xattr(path: &Path) {
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: valid NUL-terminated strings and a valid value buffer.
    let rc = unsafe {
        libc::setxattr(
            c.as_ptr(),
            c"com.example.probe".as_ptr(),
            b"x".as_ptr().cast(),
            1,
            0,
            0,
        )
    };
    assert_eq!(rc, 0, "setxattr: {}", std::io::Error::last_os_error());
}

/// Every non-directory entry under `root`, relative, with its bytes.
fn contents(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_path_buf();
            let t = e.file_type().unwrap();
            if t.is_dir() {
                out.push((rel, b"<dir>".to_vec()));
                walk(&p, base, out);
            } else if t.is_symlink() {
                out.push((rel, b"<symlink>".to_vec()));
            } else {
                out.push((rel, fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Source trees `s0..`, and staging directories made on demand.
struct Fx {
    root: PathBuf,
    sources: usize,
    stages: AtomicUsize,
    _tmp: Option<TempDir>,
    _img: Option<IsolatedVolume>,
}

impl Fx {
    fn new(sources: usize) -> Fx {
        let tmp = tempfile::Builder::new()
            .prefix("tp-batch-")
            .tempdir()
            .unwrap();
        Fx::at(tmp.path().to_path_buf(), sources, Some(tmp), None)
    }

    /// On a default (case-insensitive) APFS image.
    fn case_insensitive(sources: usize) -> Fx {
        let img = IsolatedVolume::create(32).expect("hdiutil: isolated APFS image");
        Fx::at(img.mount_path().to_path_buf(), sources, None, Some(img))
    }

    fn at(root: PathBuf, sources: usize, tmp: Option<TempDir>, img: Option<IsolatedVolume>) -> Fx {
        for i in 0..sources {
            fs::create_dir(root.join(format!("s{i}"))).unwrap();
        }
        Fx {
            root,
            sources,
            stages: AtomicUsize::new(0),
            _tmp: tmp,
            _img: img,
        }
    }

    fn src(&self, i: usize) -> PathBuf {
        self.root.join(format!("s{i}"))
    }

    fn sources(&self) -> Vec<Dir> {
        (0..self.sources)
            .map(|i| Dir::open(&self.src(i)).unwrap())
            .collect()
    }

    fn stage(&self) -> (PathBuf, Dir) {
        let p = self.root.join(format!(
            "stage{}",
            self.stages.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
        let d = Dir::open(&p).unwrap();
        (p, d)
    }
}

type Files = Vec<(PathBuf, BlobExpect)>;

fn refs(files: &Files) -> Vec<(&Path, BlobExpect)> {
    files.iter().map(|(p, e)| (p.as_path(), *e)).collect()
}

/// What the backend does with a stage run.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    cloned: Vec<PathBuf>,
    collided: Vec<PathBuf>,
    created: Vec<PathBuf>,
    refused: bool,
    staged: Vec<(PathBuf, Vec<u8>)>,
}

/// The loop of `CloneBackend::stage` as of ee9000fd: the behavior to keep.
fn serial(fx: &Fx, files: &Files) -> Outcome {
    let (path, dst) = fx.stage();
    let sources = fx.sources();
    let mut walks: Vec<DirWalk> = sources.iter().map(|_| DirWalk::new()).collect();
    let mut dst_walk = DirWalk::new();
    let (mut cloned, mut collided, mut refused) = (Vec::new(), Vec::new(), false);
    'files: for (rel, expect) in files {
        for (src, walk) in sources.iter().zip(&mut walks) {
            match clone_file_walked(walk, src, rel, &mut dst_walk, &dst, expect, &OPTS) {
                Ok(_) => {
                    cloned.push(rel.clone());
                    continue 'files;
                }
                Err(
                    CloneError::SourceMissing
                    | CloneError::SymlinkRefused
                    | CloneError::NotRegularFile
                    | CloneError::ContentMismatch
                    | CloneError::ModeMismatch
                    | CloneError::CrossVolume,
                ) => {}
                Err(CloneError::NoSpace) => panic!("no space"),
                Err(CloneError::Collision(_)) => {
                    collided.push(rel.clone());
                    continue 'files;
                }
                Err(_) => {
                    refused = true;
                    continue 'files;
                }
            }
        }
    }
    Outcome {
        cloned,
        collided,
        created: dst_walk.created().to_vec(),
        refused,
        staged: contents(&path),
    }
}

fn batch(fx: &Fx, files: &Files, threads: usize) -> Outcome {
    batch_hooked(fx, files, threads, &mut |_, _, _| {}).0
}

/// The hook also gets the staging directory.
fn batch_hooked(
    fx: &Fx,
    files: &Files,
    threads: usize,
    hook: &mut dyn FnMut(Stage, &Path, &Path),
) -> (Outcome, PathBuf) {
    let (path, dst) = fx.stage();
    let mut collided = Vec::new();
    let out = clone_batch_hooked::<()>(
        &fx.sources(),
        &dst,
        &refs(files),
        &OPTS,
        threads,
        &mut || Ok(()),
        &mut |p| collided.push(p.to_path_buf()),
        &mut |s, rel| hook(s, rel, &path),
        &std::thread::Builder::new,
    )
    .unwrap();
    let staged = contents(&path);
    (
        Outcome {
            cloned: out.cloned,
            collided,
            created: out.created,
            refused: out.refused,
            staged,
        },
        path,
    )
}

/// `n` files over several directories, present and correct in source 0.
fn many(fx: &Fx, n: usize) -> Files {
    (0..n)
        .map(|i| {
            let rel = PathBuf::from(format!("d{}/e{}/f{i:04}", i / 50, i / 10 % 5));
            let bytes = format!("content {i:08}\n").into_bytes();
            write(&fx.src(0).join(&rel), &bytes);
            (rel, blob(&bytes))
        })
        .collect()
}

#[test]
fn many_files_give_the_serial_result() {
    let fx = Fx::new(1);
    let files = many(&fx, 400);
    let want = serial(&fx, &files);
    assert_eq!(want.cloned.len(), 400);
    for threads in [1, 4] {
        assert_eq!(batch(&fx, &files, threads), want, "threads={threads}");
    }
}

#[test]
fn files_that_fail_verification_are_neither_reported_nor_left_in_staging() {
    let fx = Fx::new(1);
    let files = many(&fx, 200);
    let rel = |i: usize| files[i].0.clone();
    let (dirty_src, dirty_staged, xattr_src, xattr_staged) = (rel(3), rel(57), rel(91), rel(130));
    let mut hook = |stage: Stage, at: &Path, staging: &Path| match stage {
        // Same size, other bytes, between the source checks and the clone.
        Stage::AfterSrcFileOpen if at == dirty_src => {
            write(&fx.src(0).join(at), b"CONTENT 00000003\n");
        }
        Stage::AfterSrcFileOpen if at == xattr_src => set_xattr(&fx.src(0).join(at)),
        Stage::AfterClone if at == dirty_staged => {
            fs::write(staging.join(at), b"CONTENT 00000057\n").unwrap();
        }
        Stage::AfterClone if at == xattr_staged => set_xattr(&staging.join(at)),
        _ => {}
    };
    let (got, staging) = batch_hooked(&fx, &files, 4, &mut hook);
    let bad = [
        dirty_src.clone(),
        dirty_staged.clone(),
        xattr_src.clone(),
        xattr_staged.clone(),
    ];
    let want: Vec<PathBuf> = files
        .iter()
        .map(|(p, _)| p.clone())
        .filter(|p| !bad.contains(p))
        .collect();
    assert_eq!(got.cloned, want);
    assert!(!got.refused);
    for p in bad {
        assert!(
            !staging.join(&p).exists(),
            "{} left in staging",
            p.display()
        );
    }
}

#[test]
fn a_source_swapped_for_a_symlink_is_not_cloned() {
    let fx = Fx::new(1);
    let files = many(&fx, 60);
    let swapped = files[20].0.clone();
    let outside = fx.root.join("outside");
    write(&outside, b"content 00000020\n");
    let (got, staging) = batch_hooked(&fx, &files, 4, &mut |stage, at, _| {
        if stage == Stage::AfterSrcDirOpen && at == swapped {
            let p = fx.src(0).join(at);
            fs::remove_file(&p).unwrap();
            symlink(&outside, &p).unwrap();
        }
    });
    assert_eq!(got.cloned.len(), 59);
    assert!(!got.cloned.contains(&swapped));
    assert!(fs::symlink_metadata(staging.join(&swapped)).is_err());
}

/// The swapped entry stays in staging (it is not ours to remove), so nothing
/// at all may be published.
#[test]
fn a_staged_file_swapped_for_a_symlink_refuses_the_whole_batch() {
    let fx = Fx::new(1);
    let files = many(&fx, 60);
    let swapped = files[20].0.clone();
    let outside = fx.root.join("outside");
    write(&outside, b"content 00000020\n");
    let (got, _) = batch_hooked(&fx, &files, 4, &mut |stage, at, staging| {
        if stage == Stage::AfterClone && at == swapped {
            fs::remove_file(staging.join(at)).unwrap();
            symlink(&outside, staging.join(at)).unwrap();
        }
    });
    assert!(got.refused);
    assert!(!got.cloned.contains(&swapped));
    assert_eq!(fs::read(&outside).unwrap(), b"content 00000020\n");
}

#[test]
fn a_file_that_fails_verification_is_taken_from_the_next_source() {
    let fx = Fx::new(2);
    let files = many(&fx, 120);
    for i in [0, 7, 64, 119] {
        let rel = &files[i].0;
        write(
            &fx.src(1).join(rel),
            &fs::read(fx.src(0).join(rel)).unwrap(),
        );
        // Same size, other bytes: only verification of the clone can tell.
        let mut wrong = fs::read(fx.src(0).join(rel)).unwrap();
        wrong[0] = b'C';
        write(&fx.src(0).join(rel), &wrong);
    }
    let want = serial(&fx, &files);
    assert_eq!(want.cloned.len(), 120);
    assert_eq!(batch(&fx, &files, 4), want);
}

/// Every file of the first source fails verification (an extended attribute on
/// each), so the queue fills with retries.
#[test]
fn a_whole_source_that_fails_verification_falls_back() {
    let fx = Fx::new(2);
    let files = many(&fx, 500);
    for (rel, _) in &files {
        write(
            &fx.src(1).join(rel),
            &fs::read(fx.src(0).join(rel)).unwrap(),
        );
        set_xattr(&fx.src(0).join(rel));
    }
    let got = batch(&fx, &files, 4);
    assert_eq!(got.cloned.len(), 500);
    assert!(!got.refused);
}

/// A retry goes into the staging directory already held for that file, as the
/// serial loop's next source does: no second walk by name (which would list the
/// parent again for every retry among many sibling directories).
#[test]
fn a_retry_writes_into_the_directory_held_for_the_first_attempt() {
    let fx = Fx::new(2);
    let files: Files = ["a/f", "b/f"]
        .into_iter()
        .map(|rel| {
            for i in 0..2 {
                write(&fx.src(i).join(rel), b"data\n");
            }
            set_xattr(&fx.src(0).join(rel));
            (PathBuf::from(rel), blob(b"data\n"))
        })
        .collect();
    // Move `a` once the walk has left it, before `a/f` is retried.
    let mut moved = false;
    let (got, staging) = batch_hooked(&fx, &files, 2, &mut |stage, at, staging| {
        if stage == Stage::AfterClone && at == Path::new("b/f") && !moved {
            moved = true;
            fs::rename(staging.join("a"), staging.join("a-moved")).unwrap();
        }
    });
    assert_eq!(got.cloned, [PathBuf::from("a/f"), PathBuf::from("b/f")]);
    assert!(!staging.join("a").exists(), "`a` was walked again");
    assert_eq!(fs::read(staging.join("a-moved/f")).unwrap(), b"data\n");
}

/// Case-colliding names. Which spelling is kept must not depend on whether the
/// first one has been verified yet.
#[test]
fn collisions_keep_the_serial_order() {
    let fx = Fx::case_insensitive(2);
    let entry = |rel: &str, bytes: &[u8]| (PathBuf::from(rel), blob(bytes));
    // `Foo` verifies: `foo` collides with it.
    write(&fx.src(0).join("a/Foo"), b"one\n");
    // `Bar` is wrong everywhere: serially it is gone before `bar` is cloned.
    write(&fx.src(0).join("b/Bar"), b"BAD\n");
    // `Baz` is wrong in source 0 and right in source 1: it keeps the name.
    write(&fx.src(0).join("c/Baz"), b"BAD\n");
    write(&fx.src(1).join("c/Baz"), b"two\n");
    // A file that fails, then a directory of another spelling of its name. The
    // bad file comes from source 1, so source 0 can hold the directory.
    write(&fx.src(1).join("e/x"), b"BAD\n");
    write(&fx.src(0).join("e/X/y"), b"why\n");
    let mut files = vec![
        entry("a/Foo", b"one\n"),
        entry("a/foo", b"one\n"),
        entry("b/Bar", b"bar\n"),
        entry("b/bar", b"BAD\n"),
        entry("c/Baz", b"two\n"),
        entry("c/baz", b"two\n"),
        entry("e/x", b"xxx\n"),
        entry("e/X/y", b"why\n"),
    ];
    files.extend([entry("Dir/a", b"a\n"), entry("dir/b", b"b\n")]);
    write(&fx.src(0).join("Dir/a"), b"a\n");
    write(&fx.src(0).join("Dir/b"), b"b\n");
    let want = serial(&fx, &files);
    assert_eq!(
        want.collided,
        [
            PathBuf::from("a/foo"),
            PathBuf::from("c/baz"),
            PathBuf::from("dir/b")
        ],
        "fixture: {want:?}"
    );
    assert!(
        want.cloned.contains(&PathBuf::from("e/X/y")),
        "fixture: {want:?}"
    );
    for threads in [1, 4] {
        assert_eq!(batch(&fx, &files, threads), want, "threads={threads}");
    }
}

/// An ACL that appears on a staging directory between a file's clone and its
/// check. Git would give that file the ACL, so it is left for Git, as the serial
/// loop leaves it. Later clones inherit the ACL and pass.
#[test]
fn a_directory_acl_added_mid_batch_is_seen_by_the_next_check() {
    let fx = Fx::new(1);
    let files: Files = (0..40)
        .map(|i| {
            let rel = PathBuf::from(format!("d/f{i:02}"));
            write(&fx.src(0).join(&rel), b"data\n");
            (rel, blob(b"data\n"))
        })
        .collect();
    let changed = files[9].0.clone();
    let (got, staging) = batch_hooked(&fx, &files, 2, &mut |stage, at, staging| {
        if stage == Stage::AfterClone && at == changed {
            let ok = Command::new("/bin/chmod")
                .args(["+a", "group:everyone allow read,file_inherit"])
                .arg(staging.join("d"))
                .status()
                .unwrap()
                .success();
            assert!(ok, "chmod +a");
        }
    });
    let want: Vec<PathBuf> = files
        .iter()
        .map(|(p, _)| p.clone())
        .filter(|p| *p != changed)
        .collect();
    assert_eq!(got.cloned, want);
    assert!(!staging.join(&changed).exists());
    // A later file has what a file Git creates there now has.
    fs::File::create_new(staging.join("d/git-made")).unwrap();
    let acl = |name: &str| {
        let out = Command::new("/bin/ls")
            .arg("-le")
            .arg(staging.join("d").join(name))
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(acl("git-made").contains("inherited"));
    assert_eq!(acl("f10"), acl("git-made"));
}

#[test]
fn stopping_returns_no_result_and_leaves_the_worktree_side_alone() {
    let fx = Fx::new(1);
    let files = many(&fx, 400);
    let (path, dst) = fx.stage();
    let mut calls = 0;
    let out = clone_batch(
        &fx.sources(),
        &dst,
        &refs(&files),
        &OPTS,
        4,
        &mut || {
            calls += 1;
            if calls > 2 {
                Err("stop")
            } else {
                Ok(())
            }
        },
        &mut |_| {},
    );
    assert_eq!(out, Err(BatchError::Stopped("stop")));
    // Checked every 64 files: nothing past the third check was cloned.
    let staged = contents(&path)
        .into_iter()
        .filter(|(_, b)| b != b"<dir>")
        .count();
    assert_eq!(staged, 128);
}

/// A staged file of this name panics the thread that is about to verify it.
pub(super) const KILLS_ITS_VERIFIER: &str = "kills-its-verifier";

/// The only verification thread dies with more files to come. The batch must
/// unwind, as the serial loop would, and not wait for an answer nobody will send.
#[test]
#[should_panic(expected = "a scoped thread panicked")]
fn a_dead_verification_thread_does_not_hang_the_batch() {
    let fx = Fx::new(1);
    write(&fx.src(0).join(KILLS_ITS_VERIFIER), b"data\n");
    let mut files = vec![(PathBuf::from(KILLS_ITS_VERIFIER), blob(b"data\n"))];
    files.extend(many(&fx, 40));
    batch(&fx, &files, 1);
}

/// No thread can be started: nothing is cloned and the caller publishes nothing.
#[test]
fn a_batch_with_no_verification_thread_is_refused() {
    let fx = Fx::new(1);
    let files = many(&fx, 3);
    let (path, dst) = fx.stage();
    let out = clone_batch_hooked::<()>(
        &fx.sources(),
        &dst,
        &refs(&files),
        &OPTS,
        2,
        &mut || Ok(()),
        &mut |_| {},
        &mut |_, _| {},
        // More stack than any address space holds.
        &|| std::thread::Builder::new().stack_size(1 << 50),
    );
    assert_eq!(
        out,
        Ok(Batch {
            refused: true,
            ..Batch::default()
        })
    );
    assert!(contents(&path).is_empty());
}

#[test]
fn staged_files_are_not_hard_links_of_the_source() {
    let fx = Fx::new(1);
    let files = many(&fx, 3);
    let (_, staging) = batch_hooked(&fx, &files, 4, &mut |_, _, _| {});
    for (rel, _) in &files {
        assert_ne!(
            fs::metadata(staging.join(rel)).unwrap().ino(),
            fs::metadata(fx.src(0).join(rel)).unwrap().ino()
        );
    }
}
