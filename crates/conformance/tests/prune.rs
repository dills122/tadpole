//! Git prune on an offline volume (backlog v2 item E13).
//!
//! Question: when a linked worktree's path is missing (an unmounted external
//! volume) while the repository's common directory stays mounted, does
//! `git worktree prune` or `git gc` remove the registration, after what
//! expiry, and does `git worktree lock` prevent it? Pruning protection is kept
//! apart from write exclusion.
//!
//! Every case runs real Git in a disposable directory under the system temp
//! dir, with a scrubbed environment (own `HOME`, no system or global config).
//! The tool is `/usr/bin/git` (Apple Git) when it exists. Most cases simulate
//! an unmounted volume by renaming the worktree directory away (the registered
//! path is then missing). One case uses an isolated `hdiutil` image that is
//! really detached and re-attached.
//!
//! Raw command transcripts: set `TREEPOOL_E13_OUT=<dir>` and each case writes
//! `<dir>/<case>.json` with every command, exit status, stdout and stderr (the
//! scratch directory is written as `$T`):
//!
//! ```text
//! TREEPOOL_E13_OUT=docs/gates/data/e13 \
//!   cargo test -p treepool-conformance --test prune -- --test-threads=1
//! ```
//!
//! Expiry margins: Git's `3.months.ago` is a calendar offset of about 89 to 92
//! days, so "old" is 100 days and "young" is 60 days. Both are far from the
//! edge.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use treepool_conformance::fixtures::ScratchDir;
use treepool_conformance::physical::REQUIRE_VOLUME_ENV;

const OUT_ENV: &str = "TREEPOOL_E13_OUT";
const DAY: Duration = Duration::from_secs(86_400);
const OLD_DAYS: u64 = 100;
const YOUNG_DAYS: u64 = 60;
const PRUNABLE_REASON: &str = "gitdir file points to non-existent location";

struct Out {
    rc: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn ok(&self) -> bool {
        self.rc == 0
    }
    fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

/// One entry of `git worktree list --porcelain`.
#[derive(Debug, Default, Clone)]
struct Entry {
    prunable: bool,
    /// `Some(reason)` when locked; the reason is empty when none was given.
    locked: Option<String>,
}

struct Lab {
    name: &'static str,
    _scratch: ScratchDir,
    root: PathBuf,
    main: PathBuf,
    log: Vec<Value>,
}

fn git_program() -> &'static str {
    if Path::new("/usr/bin/git").exists() {
        "/usr/bin/git"
    } else {
        "git"
    }
}

fn run_git(root: &Path, dir: &Path, args: &[&str]) -> (Out, Value) {
    let out = Command::new(git_program())
        .current_dir(dir)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.join("home"))
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output()
        .expect("run git");
    let result = Out {
        rc: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    };
    let scrub = |s: &str| {
        let mut s = s.to_string();
        let canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        for form in [canon.display().to_string(), root.display().to_string()] {
            s = s.replace(&form, "$T");
        }
        s
    };
    let record = json!({
        "cwd": scrub(&dir.display().to_string()),
        "cmd": format!("git {}", scrub(&args.join(" "))),
        "rc": result.rc,
        "stdout": scrub(&result.stdout),
        "stderr": scrub(&result.stderr),
    });
    (result, record)
}

impl Lab {
    /// A disposable repository `main` with one commit and a `home` directory.
    fn new(name: &'static str) -> Lab {
        let scratch = ScratchDir::new(&format!("prune-{name}")).expect("scratch");
        let root = scratch.path().canonicalize().expect("canonicalize");
        fs::create_dir(root.join("home")).expect("home");
        let main = root.join("main");
        fs::create_dir(&main).expect("main");
        let mut lab = Lab {
            name,
            _scratch: scratch,
            root,
            main,
            log: Vec::new(),
        };
        let version = lab.git_ok(&lab.root.clone(), &["--version"]);
        lab.log
            .push(json!({ "git_version": version.stdout.trim() }));
        let main = lab.main.clone();
        lab.git_ok(&main, &["init", "-q", "-b", "main"]);
        lab.git_ok(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        lab
    }

    fn git(&mut self, dir: &Path, args: &[&str]) -> Out {
        let (out, record) = run_git(&self.root, dir, args);
        self.log.push(record);
        out
    }

    fn git_ok(&mut self, dir: &Path, args: &[&str]) -> Out {
        let out = self.git(dir, args);
        assert!(out.ok(), "git {args:?} failed: {}", out.text());
        out
    }

    fn m(&mut self, args: &[&str]) -> Out {
        let main = self.main.clone();
        self.git(&main, args)
    }

    fn m_ok(&mut self, args: &[&str]) -> Out {
        let main = self.main.clone();
        self.git_ok(&main, args)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn offline_path(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.offline"))
    }

    /// `git worktree add -b <name> <root>/<name>`.
    fn add_worktree(&mut self, name: &str) -> PathBuf {
        let path = self.path(name);
        self.m_ok(&["worktree", "add", "-q", "-b", name, path.to_str().unwrap()]);
        path
    }

    fn add_detached(&mut self, name: &str) -> PathBuf {
        let path = self.path(name);
        self.m_ok(&["worktree", "add", "-q", "--detach", path.to_str().unwrap()]);
        path
    }

    /// Simulate an unmounted volume: the registered path disappears.
    fn take_offline(&self, name: &str) {
        fs::rename(self.path(name), self.offline_path(name)).expect("take offline");
    }

    fn bring_online(&self, name: &str) {
        fs::rename(self.offline_path(name), self.path(name)).expect("bring online");
    }

    fn admin(&self, id: &str) -> PathBuf {
        self.main.join(".git/worktrees").join(id)
    }

    /// Move a file's mtime back by `days`.
    fn backdate(&self, file: &Path, days: u64) {
        let when = SystemTime::now() - DAY * u32::try_from(days).unwrap();
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap_or_else(|e| panic!("open {}: {e}", file.display()))
            .set_modified(when)
            .expect("set mtime");
    }

    /// Age a worktree as Git's expiry sees it: the mtime of its `index` file.
    fn age_index(&self, id: &str, days: u64) {
        self.backdate(&self.admin(id).join("index"), days);
    }

    fn registered(&self) -> Vec<String> {
        let dir = self.main.join(".git/worktrees");
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut v: Vec<String> = rd
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// Parsed `git worktree list --porcelain [--expire X]`, keyed by directory
    /// name. The main worktree is keyed `main`.
    fn list(&mut self, expire: Option<&str>) -> BTreeMap<String, Entry> {
        let mut args = vec!["worktree", "list", "--porcelain"];
        if let Some(e) = expire {
            args.extend(["--expire", e]);
        }
        let out = self.m_ok(&args);
        parse_porcelain(&out.stdout)
    }

    fn branch_exists(&mut self, branch: &str) -> bool {
        let refname = format!("refs/heads/{branch}");
        self.m(&["rev-parse", "-q", "--verify", &refname]).ok()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Ok(dir) = std::env::var(OUT_ENV) {
            let dir = PathBuf::from(dir);
            if fs::create_dir_all(&dir).is_ok() {
                let body = serde_json::to_string_pretty(&json!({
                    "case": self.name,
                    "note": "scratch directory is written as $T; times are not recorded",
                    "commands": self.log,
                }))
                .unwrap_or_default();
                let _ = fs::write(dir.join(format!("{}.json", self.name)), body + "\n");
            }
        }
    }
}

fn parse_porcelain(text: &str) -> BTreeMap<String, Entry> {
    let mut map = BTreeMap::new();
    for stanza in text.split("\n\n").filter(|s| !s.trim().is_empty()) {
        let mut name = String::new();
        let mut entry = Entry::default();
        for line in stanza.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                name = Path::new(p)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
            } else if line == "prunable" || line.starts_with("prunable ") {
                entry.prunable = true;
            } else if line == "locked" {
                entry.locked = Some(String::new());
            } else if let Some(r) = line.strip_prefix("locked ") {
                entry.locked = Some(r.to_string());
            }
        }
        map.insert(name, entry);
    }
    map
}

fn prunable_names(list: &BTreeMap<String, Entry>) -> Vec<String> {
    list.iter()
        .filter(|(_, e)| e.prunable)
        .map(|(n, _)| n.clone())
        .collect()
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

// ---------------------------------------------------------------------------
// 1. What Git does with a missing path by default
// ---------------------------------------------------------------------------

#[test]
fn missing_worktree_is_prunable_at_once_by_plain_prune() {
    let mut lab = Lab::new("plain-prune");
    lab.add_worktree("wt1");
    lab.take_offline("wt1");

    // Annotated prunable immediately, no age needed.
    let list = lab.list(None);
    assert!(list["wt1"].prunable, "{list:?}");
    assert_eq!(list["wt1"].locked, None);
    let raw = lab.m_ok(&["worktree", "list", "--porcelain"]).stdout;
    assert!(
        raw.contains(&format!("prunable {PRUNABLE_REASON}")),
        "{raw}"
    );

    // A dry run names it and removes nothing.
    let dry = lab.m_ok(&["worktree", "prune", "-n", "-v"]);
    assert!(dry.text().contains("worktrees/wt1"), "{}", dry.text());
    assert_eq!(lab.registered(), names(&["wt1"]));

    // The real run removes the registration, and only that: the branch stays.
    lab.m_ok(&["worktree", "prune"]);
    assert!(lab.registered().is_empty());
    assert!(lab.branch_exists("wt1"));
}

#[test]
fn an_empty_or_foreign_directory_at_the_path_is_prunable_too() {
    // An unmounted volume often leaves its (empty) mount point directory.
    let mut lab = Lab::new("empty-mountpoint");
    lab.add_worktree("wt1");
    lab.add_worktree("wt2");
    lab.take_offline("wt1");
    lab.take_offline("wt2");
    fs::create_dir(lab.path("wt1")).unwrap();
    // A different volume mounted at the same place: a directory with files
    // but no `.git`.
    fs::create_dir(lab.path("wt2")).unwrap();
    fs::write(lab.path("wt2").join("other.txt"), "x").unwrap();

    let list = lab.list(None);
    assert!(list["wt1"].prunable && list["wt2"].prunable, "{list:?}");
    let dry = lab.m_ok(&["worktree", "prune", "-n", "-v"]);
    assert!(dry.text().contains("worktrees/wt1"), "{}", dry.text());
    assert!(dry.text().contains("worktrees/wt2"), "{}", dry.text());
    // Pruning removes only registrations. It does not touch the directory.
    lab.m_ok(&["worktree", "prune"]);
    assert!(lab.registered().is_empty());
    assert!(lab.path("wt2").join("other.txt").exists());
}

// ---------------------------------------------------------------------------
// 2. The expiry and what it is measured from
// ---------------------------------------------------------------------------

#[test]
fn expiry_follows_the_index_mtime_not_the_gitdir_file_and_not_the_offline_time() {
    let mut lab = Lab::new("expiry-basis");
    for id in ["old", "young", "fresh", "gitdir-old"] {
        lab.add_worktree(id);
    }
    lab.age_index("old", OLD_DAYS);
    lab.age_index("young", YOUNG_DAYS);
    // "fresh": index just written, nothing changed.
    // "gitdir-old": only the `gitdir` file is old, which is NOT what Git reads.
    lab.backdate(&lab.admin("gitdir-old").join("gitdir"), OLD_DAYS);
    for id in ["old", "young", "fresh", "gitdir-old"] {
        lab.take_offline(id);
    }

    // The expiry is only compared with the index file. All four went missing
    // just now, yet one is already prunable under a three-month expiry.
    let list = lab.list(Some("3.months.ago"));
    assert_eq!(prunable_names(&list), names(&["old"]), "{list:?}");

    let dry = lab.m_ok(&["worktree", "prune", "-n", "-v", "--expire", "3.months.ago"]);
    assert!(dry.text().contains("worktrees/old"), "{}", dry.text());
    for kept in ["young", "fresh", "gitdir-old"] {
        assert!(!dry.text().contains(&format!("worktrees/{kept}:")));
    }

    lab.m_ok(&["worktree", "prune", "--expire", "3.months.ago"]);
    assert_eq!(lab.registered(), names(&["fresh", "gitdir-old", "young"]));

    // Without an expiry, prune is immediate for everything that is missing.
    lab.m_ok(&["worktree", "prune"]);
    assert!(lab.registered().is_empty());
}

/// Which operations inside a worktree restart the expiry clock (the `index`
/// mtime)? Each operation runs on its own worktree whose index was aged 100
/// days and whose tracked file was aged 200 days first. Returns the operations that left it prunable under
/// `--expire 3.months.ago` (the clock did not restart).
type Op<'a> = (&'a str, &'a dyn Fn(&mut Lab, &Path));

fn still_old_after(lab: &mut Lab, ops: &[Op]) -> Vec<String> {
    for (id, op) in ops {
        let wt = lab.add_worktree(id);
        // A really idle worktree has files older than its index. Aging only the
        // index would make every file look newer than it ("racily clean") and
        // make `git status` rewrite the index for that reason alone. The file
        // is aged before it is staged so its cached stat data stays valid.
        fs::write(wt.join("tracked.txt"), "a").unwrap();
        lab.backdate(&wt.join("tracked.txt"), OLD_DAYS * 2);
        lab.git_ok(&wt, &["add", "tracked.txt"]);
        lab.git_ok(&wt, &["commit", "-q", "-m", "base"]);
        lab.age_index(id, OLD_DAYS);
        op(lab, &wt);
    }
    for (id, _) in ops {
        lab.take_offline(id);
    }
    let list = lab.list(Some("3.months.ago"));
    prunable_names(&list)
}

#[test]
fn which_operations_restart_the_expiry_clock() {
    let mut lab = Lab::new("expiry-reset");
    let ops: Vec<Op> = vec![
        ("op-add", &|lab, wt| {
            fs::write(wt.join("f.txt"), "a").unwrap();
            lab.git_ok(wt, &["add", "f.txt"]);
        }),
        ("op-commit", &|lab, wt| {
            lab.git_ok(wt, &["commit", "-q", "--allow-empty", "-m", "c"]);
        }),
        ("op-status-clean", &|lab, wt| {
            lab.git_ok(wt, &["status", "--porcelain"]);
        }),
        ("op-status-touched", &|lab, wt| {
            // Same content, new mtime: status has stat data to refresh.
            fs::write(wt.join("tracked.txt"), "a").unwrap();
            lab.git_ok(wt, &["status", "--porcelain"]);
        }),
        ("op-diff", &|lab, wt| {
            fs::write(wt.join("tracked.txt"), "b").unwrap();
            lab.git_ok(wt, &["diff", "--stat"]);
        }),
        ("op-read-only-status", &|lab, wt| {
            fs::write(wt.join("tracked.txt"), "a").unwrap();
            lab.git_ok(wt, &["--no-optional-locks", "status", "--porcelain"]);
        }),
    ];
    let old = still_old_after(&mut lab, &ops);
    lab.log.push(json!({ "still_prunable_after": old }));
    // Restart the clock: add, commit, and a status that has stat data to
    // refresh (it rewrites the index). Leave it running: a status on an
    // unchanged tree, a status with --no-optional-locks, and diff.
    assert_eq!(
        old,
        names(&["op-diff", "op-read-only-status", "op-status-clean"]),
        "operations that restart the clock changed"
    );
}

// ---------------------------------------------------------------------------
// 3. gc, explicit and automatic
// ---------------------------------------------------------------------------

#[test]
fn explicit_gc_prunes_with_the_default_three_month_expiry() {
    let mut lab = Lab::new("gc-default");
    for id in ["old", "young", "locked-old"] {
        lab.add_worktree(id);
    }
    lab.age_index("old", OLD_DAYS);
    lab.age_index("young", YOUNG_DAYS);
    lab.age_index("locked-old", OLD_DAYS);
    for id in ["old", "young", "locked-old"] {
        lab.take_offline(id);
    }
    let path = lab.path("locked-old");
    lab.m_ok(&[
        "worktree",
        "lock",
        "--reason",
        "removable volume",
        path.to_str().unwrap(),
    ]);

    // The default is not set in any config: the three-month value is built in.
    let cfg = lab.m(&["config", "--get", "gc.worktreePruneExpire"]);
    assert_eq!(
        cfg.rc,
        1,
        "default must come from Git itself: {}",
        cfg.text()
    );

    lab.m_ok(&["gc", "-q"]);
    assert_eq!(lab.registered(), names(&["locked-old", "young"]));
}

#[test]
fn gc_worktree_prune_expire_never_keeps_old_missing_worktrees() {
    let mut lab = Lab::new("gc-never");
    lab.add_worktree("old");
    lab.age_index("old", OLD_DAYS);
    lab.take_offline("old");
    lab.m_ok(&["config", "gc.worktreePruneExpire", "never"]);
    lab.m_ok(&["gc", "-q"]);
    assert_eq!(lab.registered(), names(&["old"]));
    // The knob also governs the annotation only through `--expire`; plain
    // `git worktree prune` ignores the config and still removes it.
    lab.m_ok(&["worktree", "prune"]);
    assert!(lab.registered().is_empty());
}

#[test]
fn gc_worktree_prune_expire_now_prunes_young_ones_too() {
    let mut lab = Lab::new("gc-now");
    lab.add_worktree("young");
    lab.age_index("young", YOUNG_DAYS);
    lab.take_offline("young");
    lab.m_ok(&["config", "gc.worktreePruneExpire", "now"]);
    lab.m_ok(&["gc", "-q"]);
    assert!(lab.registered().is_empty());
}

#[test]
fn auto_gc_does_nothing_on_a_small_repo_and_prunes_when_it_does_run() {
    let mut lab = Lab::new("gc-auto");
    lab.add_worktree("old");
    lab.age_index("old", OLD_DAYS);
    lab.take_offline("old");

    // Defaults: the thresholds are not met, so `gc --auto` does not run and
    // does not prune.
    lab.m_ok(&["gc", "--auto", "-q"]);
    assert_eq!(lab.registered(), names(&["old"]));

    // Force the "too many packs" trigger: two packs with a limit of one. The
    // auto gc runs in the foreground (autoDetach=false); no process is left.
    let main = lab.main.clone();
    fs::write(main.join("a.txt"), "a").unwrap();
    lab.m_ok(&["add", "a.txt"]);
    lab.m_ok(&["commit", "-q", "-m", "a"]);
    lab.m_ok(&["repack", "-q"]);
    fs::write(main.join("b.txt"), "b").unwrap();
    lab.m_ok(&["add", "b.txt"]);
    lab.m_ok(&["commit", "-q", "-m", "b"]);
    lab.m_ok(&["repack", "-q"]);
    lab.m_ok(&[
        "-c",
        "gc.autoPackLimit=1",
        "-c",
        "gc.autoDetach=false",
        "gc",
        "--auto",
        "-q",
    ]);
    assert!(lab.registered().is_empty(), "auto gc did not run or prune");
}

#[test]
fn other_commands_do_not_prune() {
    let mut lab = Lab::new("no-incidental-prune");
    lab.add_worktree("old");
    lab.age_index("old", OLD_DAYS);
    lab.take_offline("old");
    // Adding another worktree, status and commit in main leave the stale
    // registration alone.
    lab.add_worktree("other");
    lab.m_ok(&["status", "-s"]);
    lab.m_ok(&["commit", "-q", "--allow-empty", "-m", "more"]);
    lab.m_ok(&["worktree", "list"]);
    lab.m_ok(&["worktree", "repair"]);
    assert_eq!(lab.registered(), names(&["old", "other"]));
}

// ---------------------------------------------------------------------------
// 4. Pruning protection: the lock
// ---------------------------------------------------------------------------

#[test]
fn a_lock_stops_prune_and_gc_even_for_an_old_missing_worktree() {
    let mut lab = Lab::new("lock-protects");
    lab.add_worktree("plain");
    lab.add_worktree("locked");
    lab.age_index("plain", OLD_DAYS);
    lab.age_index("locked", OLD_DAYS);
    // Lock after the volume is already gone: lock needs only the registration.
    lab.take_offline("plain");
    lab.take_offline("locked");
    let path = lab.path("locked");
    lab.m_ok(&[
        "worktree",
        "lock",
        "--reason",
        "removable volume",
        path.to_str().unwrap(),
    ]);

    let list = lab.list(None);
    assert!(list["plain"].prunable);
    assert!(!list["locked"].prunable, "{list:?}");
    assert_eq!(list["locked"].locked.as_deref(), Some("removable volume"));
    // The lock is a plain file in the registration.
    // The reason is the file's content, written with a trailing newline.
    assert_eq!(
        fs::read_to_string(lab.admin("locked").join("locked")).unwrap(),
        "removable volume\n"
    );

    lab.m_ok(&["worktree", "prune"]);
    assert_eq!(lab.registered(), names(&["locked"]));
    lab.m_ok(&["gc", "-q"]);
    assert_eq!(lab.registered(), names(&["locked"]));

    // Unlocking makes it prunable again (old enough for the default expiry).
    lab.m_ok(&["worktree", "unlock", path.to_str().unwrap()]);
    lab.m_ok(&["gc", "-q"]);
    assert!(lab.registered().is_empty());
}

#[test]
fn a_user_lock_survives_a_second_lock_and_its_reason_is_readable() {
    let mut lab = Lab::new("user-lock");
    lab.add_worktree("mine");
    lab.add_worktree("bare");
    let mine = lab.path("mine");
    let bare = lab.path("bare");
    lab.m_ok(&[
        "worktree",
        "lock",
        "--reason",
        "my usb disk",
        mine.to_str().unwrap(),
    ]);
    lab.m_ok(&["worktree", "lock", bare.to_str().unwrap()]);

    // A second lock is an error and leaves the lock file as the user wrote it.
    let again = lab.m(&[
        "worktree",
        "lock",
        "--reason",
        "treepool: removable volume",
        mine.to_str().unwrap(),
    ]);
    assert_ne!(again.rc, 0);
    assert!(again.text().contains("already locked"), "{}", again.text());
    assert!(again.text().contains("my usb disk"), "{}", again.text());
    assert_eq!(
        fs::read_to_string(lab.admin("mine").join("locked")).unwrap(),
        "my usb disk\n"
    );

    // Check-first is possible from porcelain: a lock with no reason prints a
    // bare `locked`, an unlocked worktree prints no such line.
    let list = lab.list(None);
    assert_eq!(list["mine"].locked.as_deref(), Some("my usb disk"));
    assert_eq!(list["bare"].locked.as_deref(), Some(""));
    assert_eq!(list["main"].locked, None);

    // Unlocking something that is not locked is an error: a caller must check
    // (and must not unlock a lock it did not set).
    lab.add_worktree("free");
    let free = lab.path("free");
    let unlock = lab.m(&["worktree", "unlock", free.to_str().unwrap()]);
    assert_ne!(unlock.rc, 0);
    assert!(unlock.text().contains("not locked"), "{}", unlock.text());
}

// ---------------------------------------------------------------------------
// 5. The lock is not write exclusion
// ---------------------------------------------------------------------------

#[test]
fn a_lock_does_not_exclude_writes_it_only_guards_the_registration() {
    let mut lab = Lab::new("lock-not-exclusion");
    let wt = lab.add_worktree("locked");
    let wt_free = lab.add_worktree("free");
    let locked = wt.to_str().unwrap().to_string();
    lab.m_ok(&["worktree", "lock", "--reason", "removable volume", &locked]);

    // Ordinary writes inside a locked worktree are untouched.
    fs::write(wt.join("x.txt"), "x").unwrap();
    lab.git_ok(&wt, &["add", "x.txt"]);
    lab.git_ok(&wt, &["commit", "-q", "-m", "work"]);
    lab.git_ok(&wt, &["checkout", "-q", "-b", "side"]);
    // Another process can modify the files directly, and can even delete the
    // directory. Git does not stop it.
    fs::write(wt.join("x.txt"), "changed by someone else").unwrap();

    // Lock guards: remove, move.
    let rm = lab.m(&["worktree", "remove", &locked]);
    assert_ne!(rm.rc, 0);
    assert!(rm.text().contains("locked"), "{}", rm.text());
    let mv = lab.m(&[
        "worktree",
        "move",
        &locked,
        lab.path("moved").to_str().unwrap(),
    ]);
    assert_ne!(mv.rc, 0);
    assert!(mv.text().contains("locked"), "{}", mv.text());

    // Control: the same two operations succeed on an unlocked worktree.
    let free_path = wt_free.to_str().unwrap().to_string();
    lab.m_ok(&[
        "worktree",
        "move",
        &free_path,
        lab.path("free2").to_str().unwrap(),
    ]);
    lab.m_ok(&["worktree", "remove", lab.path("free2").to_str().unwrap()]);

    // The locked worktree is now on branch `side` (checkout -b above); that
    // branch is protected the same way.
    let del_locked = lab.m(&["branch", "-D", "side"]);
    assert_ne!(del_locked.rc, 0, "{}", del_locked.text());
    assert!(
        del_locked.text().contains("used by worktree"),
        "{}",
        del_locked.text()
    );
    let dup_locked = lab.m(&[
        "worktree",
        "add",
        lab.path("dup-locked").to_str().unwrap(),
        "side",
    ]);
    assert_ne!(dup_locked.rc, 0);
    assert!(
        dup_locked.text().contains("already used by worktree"),
        "{}",
        dup_locked.text()
    );

    // Branch protection is NOT from the lock: it comes from registration alone.
    // The branch of an unlocked worktree is protected the same way.
    lab.add_worktree("unlocked-branch");
    let del = lab.m(&["branch", "-D", "unlocked-branch"]);
    assert_ne!(del.rc, 0, "{}", del.text());
    assert!(del.text().contains("used by worktree"), "{}", del.text());
    let again = lab.m(&[
        "worktree",
        "add",
        lab.path("dup").to_str().unwrap(),
        "unlocked-branch",
    ]);
    assert_ne!(again.rc, 0);
    assert!(
        again.text().contains("already used by worktree"),
        "{}",
        again.text()
    );

    // Deleting the directory by hand is not prevented by the lock. The
    // registration stays and stays unprunable.
    fs::remove_dir_all(&wt).unwrap();
    assert_eq!(lab.registered(), names(&["locked", "unlocked-branch"]));
    lab.m_ok(&["worktree", "prune"]);
    assert_eq!(lab.registered(), names(&["locked", "unlocked-branch"]));
    let list = lab.list(None);
    assert!(!list["locked"].prunable);
}

#[test]
fn a_locked_missing_path_cannot_be_registered_over_without_a_double_force() {
    let mut lab = Lab::new("lock-add-over");
    lab.add_worktree("wt1");
    let path = lab.path("wt1");
    let p = path.to_str().unwrap().to_string();
    lab.m_ok(&["worktree", "lock", "--reason", "removable volume", &p]);
    lab.take_offline("wt1");

    // `remove` needs the lock gone or a double force.
    let rm = lab.m(&["worktree", "remove", "-f", &p]);
    assert_ne!(rm.rc, 0, "{}", rm.text());
    assert!(lab.admin("wt1").exists());

    // `add` over the same path: refused without force, still refused with one
    // force, accepted only with two.
    let add = lab.m(&["worktree", "add", &p, "wt1"]);
    assert_ne!(add.rc, 0, "{}", add.text());
    let add_f = lab.m(&["worktree", "add", "-f", &p, "wt1"]);
    assert_ne!(add_f.rc, 0, "{}", add_f.text());
    assert!(lab.admin("wt1").exists());
    let add_ff = lab.m(&["worktree", "add", "-f", "-f", &p, "wt1"]);
    assert!(add_ff.ok(), "{}", add_ff.text());

    // And `remove -f -f` overrides the lock on a missing path.
    let mut lab = Lab::new("lock-remove-ff");
    lab.add_worktree("wt2");
    let p2 = lab.path("wt2").to_str().unwrap().to_string();
    lab.m_ok(&["worktree", "lock", &p2]);
    lab.take_offline("wt2");
    assert!(lab.m(&["worktree", "remove", "-f", &p2]).rc != 0);
    lab.m_ok(&["worktree", "remove", "-f", "-f", &p2]);
    assert!(lab.registered().is_empty());
}

// ---------------------------------------------------------------------------
// 6. What a prune loses
// ---------------------------------------------------------------------------

#[test]
fn a_pruned_registration_loses_the_index_and_detached_head_and_does_not_come_back() {
    let mut lab = Lab::new("prune-loss");
    let wt = lab.add_worktree("wt1");
    let det = lab.add_detached("det");
    // Staged-only change in the branch worktree.
    fs::write(wt.join("staged.txt"), "staged only").unwrap();
    lab.git_ok(&wt, &["add", "staged.txt"]);
    // A commit reachable only from a detached HEAD.
    fs::write(det.join("d.txt"), "detached work").unwrap();
    lab.git_ok(&det, &["add", "d.txt"]);
    lab.git_ok(&det, &["commit", "-q", "-m", "detached only"]);
    let detached_commit = lab
        .git_ok(&det, &["rev-parse", "HEAD"])
        .stdout
        .trim()
        .to_string();

    lab.take_offline("wt1");
    lab.take_offline("det");
    lab.m_ok(&["worktree", "prune"]);
    assert!(lab.registered().is_empty());

    // The branch ref survives; the per-worktree state is gone.
    assert!(lab.branch_exists("wt1"));
    // Volume returns: the directory is no longer a worktree.
    lab.bring_online("wt1");
    lab.bring_online("det");
    let status = lab.git(&wt, &["status"]);
    assert_ne!(status.rc, 0);
    assert!(
        status.text().contains("not a git repository"),
        "{}",
        status.text()
    );
    // `repair` cannot rebuild a registration that no longer exists.
    let repair = lab.m(&["worktree", "repair", wt.to_str().unwrap()]);
    assert_ne!(repair.rc, 0, "{}", repair.text());
    assert!(lab.registered().is_empty());

    // The detached-only commit is now just a dangling object, found only by
    // fsck and lost to the next gc. [Reflog and index lived in the registration.]
    let fsck = lab.m_ok(&["fsck", "--lost-found", "--no-reflogs"]);
    assert!(
        fsck.text()
            .contains(&format!("dangling commit {detached_commit}")),
        "{}",
        fsck.text()
    );
}

#[test]
fn a_locked_worktree_survives_the_same_offline_period_with_its_state_intact() {
    let mut lab = Lab::new("lock-keeps-state");
    let wt = lab.add_worktree("wt1");
    let det = lab.add_detached("det");
    fs::write(wt.join("staged.txt"), "staged only").unwrap();
    lab.git_ok(&wt, &["add", "staged.txt"]);
    fs::write(det.join("d.txt"), "detached work").unwrap();
    lab.git_ok(&det, &["add", "d.txt"]);
    lab.git_ok(&det, &["commit", "-q", "-m", "detached only"]);
    let head = lab
        .git_ok(&det, &["rev-parse", "HEAD"])
        .stdout
        .trim()
        .to_string();
    for id in ["wt1", "det"] {
        lab.age_index(id, OLD_DAYS);
        let p = lab.path(id);
        lab.m_ok(&[
            "worktree",
            "lock",
            "--reason",
            "removable volume",
            p.to_str().unwrap(),
        ]);
        lab.take_offline(id);
    }
    lab.m_ok(&["worktree", "prune"]);
    lab.m_ok(&["gc", "-q"]);
    assert_eq!(lab.registered(), names(&["det", "wt1"]));
    lab.bring_online("wt1");
    lab.bring_online("det");
    let status = lab.git_ok(&wt, &["status", "--porcelain"]);
    assert_eq!(status.stdout.trim(), "A  staged.txt");
    assert_eq!(lab.git_ok(&det, &["rev-parse", "HEAD"]).stdout.trim(), head);
}

// ---------------------------------------------------------------------------
// 7. A real unmount (isolated hdiutil image)
// ---------------------------------------------------------------------------

struct Image {
    /// Forgotten (left on disk) when the image cannot be confirmed detached: deleting the
    /// directory of an image that is still a device strands the device.
    dir: Option<ScratchDir>,
    mount: PathBuf,
    attached: bool,
}

impl Image {
    fn create(root: &Path) -> Result<Image, String> {
        let dir = ScratchDir::new("prune-image").map_err(|e| e.to_string())?;
        let mount = root.join("mnt");
        fs::create_dir(&mount).map_err(|e| e.to_string())?;
        let image = dir.path().join("vol.sparseimage");
        let out = Command::new("hdiutil")
            .args([
                "create",
                "-size",
                "32m",
                "-fs",
                "APFS",
                "-volname",
                "treepool-e13",
            ])
            .args(["-type", "SPARSE"])
            .arg(&image)
            .output()
            .map_err(|e| format!("hdiutil create: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        let mut img = Image {
            dir: Some(dir),
            mount,
            attached: false,
        };
        img.attach()?;
        Ok(img)
    }

    fn image(&self) -> PathBuf {
        self.dir
            .as_ref()
            .expect("the directory is kept until the image is confirmed detached")
            .path()
            .join("vol.sparseimage")
    }

    fn attach(&mut self) -> Result<(), String> {
        let out = Command::new("hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-noverify",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&self.mount)
            .arg(self.image())
            .output()
            .map_err(|e| format!("hdiutil attach: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        self.attached = true;
        Ok(())
    }

    /// Detached through the shared helper: the mount is gone and `hdiutil info` no longer
    /// lists the image (CI run 47873334162, PR #114 review).
    fn detach(&mut self) -> Result<(), String> {
        treepool_conformance::physical::detach_and_confirm(&self.mount, &self.image())?;
        self.attached = false;
        Ok(())
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if self.attached {
            if let Err(e) = self.detach() {
                eprintln!(
                    "prune: could not detach {} ({e}); leaving its image",
                    self.mount.display()
                );
                if let Some(dir) = self.dir.take() {
                    std::mem::forget(dir);
                }
            }
        }
    }
}

#[test]
fn a_really_unmounted_volume_behaves_like_the_renamed_directory() {
    let mut lab = Lab::new("real-unmount");
    let mut img = match Image::create(&lab.root.clone()) {
        Ok(i) => i,
        Err(e) => {
            assert!(
                std::env::var(REQUIRE_VOLUME_ENV).as_deref() != Ok("1"),
                "isolated APFS image required: {e}"
            );
            eprintln!("SKIPPED real-unmount: cannot create an isolated image ({e}).");
            lab.log.push(json!({ "skipped": e }));
            return;
        }
    };
    let locked = img.mount.join("locked");
    let plain = img.mount.join("plain");
    for (p, b) in [(&locked, "locked"), (&plain, "plain")] {
        lab.m_ok(&["worktree", "add", "-q", "-b", b, p.to_str().unwrap()]);
        fs::write(p.join("staged.txt"), "staged only").unwrap();
        lab.git_ok(p, &["add", "staged.txt"]);
    }
    lab.m_ok(&[
        "worktree",
        "lock",
        "--reason",
        "removable volume",
        locked.to_str().unwrap(),
    ]);

    // Unmount for real.
    img.detach().expect("detach");
    assert!(!locked.exists() && !plain.exists());
    let list = lab.list(None);
    assert!(list["plain"].prunable, "{list:?}");
    assert!(!list["locked"].prunable, "{list:?}");
    // Main repository on the other volume is unaffected.
    lab.m_ok(&["status", "-s"]);

    lab.m_ok(&["worktree", "prune"]);
    assert_eq!(lab.registered(), names(&["locked"]));

    // Remount: the locked worktree is whole, the pruned one is not a worktree.
    img.attach().expect("attach");
    let status = lab.git_ok(&locked, &["status", "--porcelain"]);
    assert_eq!(status.stdout.trim(), "A  staged.txt");
    let gone = lab.git(&plain, &["status"]);
    assert_ne!(gone.rc, 0);
    assert!(
        gone.text().contains("not a git repository"),
        "{}",
        gone.text()
    );
    // The files themselves were never touched by prune.
    assert_eq!(
        fs::read_to_string(plain.join("staged.txt")).unwrap(),
        "staged only"
    );
}

#[test]
fn the_git_in_use_is_recorded() {
    // Not an assertion about behaviour: the evidence names the tool. The case
    // fails only if Git cannot run at all.
    let mut lab = Lab::new("tool-version");
    let v = lab.m_ok(&["--version"]).stdout;
    assert!(v.starts_with("git version"), "{v}");
}
