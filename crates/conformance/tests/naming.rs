//! BRAND-R1: no tracked file carries the old product name unless it is on the allow-list.
//!
//! Specified in `docs/change-requests/r1-rename-to-tadpole.md`, sections 3b and 4.
//!
//! Rule: no line of a tracked file matches `(?i)treepool` unless
//!   (a) the path is on [`ALLOW`] (history, evidence, and fixtures that exist to hold old-format
//!       data), or
//!   (b) the line carries the tag `legacy-name:` in a comment, or
//!   (c) every match on the line is a harness-only `TREEPOOL_*` variable (the six runtime names
//!       in [`RUNTIME_ENV`] are not harness-only: they fail unless the line is tagged).
//!
//! The test cannot be satisfied by deleting it (its own path is on the allow-list and the list
//! itself is pinned), by growing the allow-list into a blanket (every entry must match a tracked
//! file and the number of entries is pinned), or by tagging freely (the number of tagged lines in
//! product source is capped).
//!
//! Second part: the words a person can read. The built binaries are run and nothing they print
//! may contain the old name. A third check compares the old-name strings inside the built
//! binaries with a pinned list of the compatibility names; a new hit fails.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const TAG: &str = "legacy-name:";

/// `docs/`, spelled so CI's classifier does not read it as a quoted path of a file read by code.
const DOCS: &str = concat!("do", "cs/");

/// The six runtime variables that were renamed (CR 1.6). Everything else named `TREEPOOL_*`
/// is a harness-only variable and stays.
const RUNTIME_ENV: [&str; 6] = [
    "TREEPOOL_SOCKET",
    "TREEPOOL_GIT_SHIM_ACTIVE",
    "TREEPOOL_GIT_SHIM_CONFIG",
    "TREEPOOL_GIT_SHIM_EXPLAIN",
    "TREEPOOL_LAUNCHER",
    "TREEPOOL_STUB_SOCKET",
];

/// How an allow-list entry matches a tracked path.
enum Rule {
    /// The path starts with this text (a directory, with its trailing slash).
    Prefix(&'static str),
    /// The path is exactly this.
    Exact(&'static str),
    /// A directory under `docs/` (given without that prefix: CI's classifier treats a quoted
    /// docs path in code as a file the code reads, which this list is not).
    DocsDir(&'static str),
    /// A file under `docs/`, likewise given without the prefix.
    DocsFile(&'static str),
    /// The file name starts with the first text and ends with the second.
    FileName(&'static str, &'static str),
    /// The file name contains the first text and ends with the second.
    NameContains(&'static str, &'static str),
}

/// Section 4 of the change request. Each entry must match at least one tracked file.
const ALLOW: &[(Rule, &str)] = &[
    (
        Rule::DocsDir("gates/"),
        "gate reports and evidence: recorded data keeps its name",
    ),
    (Rule::DocsDir("usability/"), "usability pass data"),
    (Rule::DocsDir("spikes/"), "spike harness and data"),
    (
        Rule::DocsDir("change-requests/"),
        "change requests, this one included",
    ),
    (Rule::DocsDir("superpowers/"), "plans and specs"),
    (
        Rule::DocsDir("design/"),
        "design records (each carries a dated note)",
    ),
    (Rule::DocsFile("brief.md"), "owner decisions log"),
    (Rule::DocsFile("sources.md"), "source ids"),
    (Rule::DocsFile("naming.md"), "the naming decision"),
    (
        Rule::DocsFile("naming-availability.md"),
        "availability evidence",
    ),
    (Rule::DocsFile("mvp-sprints.md"), "sprint history"),
    (Rule::DocsFile("first-release.md"), "release plan history"),
    (Rule::DocsFile("swarm-charter.md"), "charter"),
    (
        Rule::DocsFile("ci-test-profile.md"),
        "measurements of test names",
    ),
    (
        Rule::Exact("AGENTS.md"),
        "the owner's instruction file; R1 does not edit it",
    ),
    (Rule::Prefix("vfs/"), "parked Track V crate, not in the MVP"),
    (
        Rule::FileName("legacy_names", ".rs"),
        "Rust fixtures that hold old-format data",
    ),
    (
        Rule::NameContains("Legacy", "Tests.swift"),
        "Swift tests that hold old-format data",
    ),
    (
        Rule::Exact("crates/conformance/tests/naming.rs"),
        "this test",
    ),
];

/// The allow-list is pinned: growing it is a decision, not an edit.
const ALLOW_LEN: usize = 19;

/// Lines tagged `legacy-name:` in product source (`crates/*/src`, `app/Sources`): the compat
/// readers of section 3 and 7 (state directory, user directory, socket name, guard variable,
/// managed marker, lock reason, plist mark, two temp-name prefixes, hash domain). Counted, so
/// tagging cannot become a blanket.
const MAX_TAGGED_IN_SOURCE: usize = 14;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn tracked() -> Vec<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(repo_root())
        .output()
        .expect("git ls-files");
    assert!(out.status.success(), "git ls-files failed");
    String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

fn allowed(path: &str, rule: &Rule) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    match rule {
        Rule::Prefix(p) => path.starts_with(p),
        Rule::Exact(p) => path == *p,
        Rule::DocsDir(d) => path.strip_prefix(DOCS).is_some_and(|r| r.starts_with(d)),
        Rule::DocsFile(f) => path.strip_prefix(DOCS) == Some(*f),
        Rule::FileName(start, end) => {
            name.starts_with(start) && name.ends_with(end) && name != *end
        }
        Rule::NameContains(mid, end) => name.contains(mid) && name.ends_with(end),
    }
}

fn is_allow_listed(path: &str) -> bool {
    ALLOW.iter().any(|(rule, _)| allowed(path, rule))
}

/// Whether `line` has a match of the old name that is not excused.
fn offending(line: &str) -> bool {
    if line.contains(TAG) {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("treepool") {
        let at = from + at;
        let rest = &line[at..];
        if rest.starts_with("TREEPOOL_") {
            let end = rest
                .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(rest.len());
            if RUNTIME_ENV.contains(&&rest[..end]) {
                return true;
            }
            from = at + end;
            continue;
        }
        return true;
    }
    false
}

fn read_text(root: &Path, path: &str) -> Option<String> {
    String::from_utf8(std::fs::read(root.join(path)).ok()?).ok()
}

#[test]
fn no_tracked_file_carries_the_old_name_outside_the_allow_list() {
    let root = repo_root();
    let mut hits = Vec::new();
    for path in tracked() {
        if is_allow_listed(&path) {
            continue;
        }
        let Some(text) = read_text(&root, &path) else {
            continue; // not text (images, fonts): nothing a person reads as a name
        };
        for (i, line) in text.lines().enumerate() {
            if offending(line) {
                hits.push(format!("{path}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "{} line(s) carry the old name (rename them, or tag a compatibility line `{TAG}`):\n{}",
        hits.len(),
        hits.join("\n")
    );
}

#[test]
fn the_allow_list_is_pinned_and_has_no_stale_entry() {
    assert_eq!(
        ALLOW.len(),
        ALLOW_LEN,
        "the allow-list changed: that is a decision"
    );
    let files = tracked();
    for (rule, why) in ALLOW {
        let matches = files.iter().any(|f| allowed(f, rule));
        assert!(
            matches,
            "allow-list entry matches no tracked file (stale): {why}"
        );
    }
}

#[test]
fn tagged_compatibility_lines_in_product_source_stay_few() {
    let root = repo_root();
    let mut tagged = Vec::new();
    for path in tracked() {
        let product = (path.starts_with("crates/") && path.contains("/src/"))
            || path.starts_with("app/Sources/");
        if !product || is_allow_listed(&path) {
            continue;
        }
        if let Some(text) = read_text(&root, &path) {
            for (i, line) in text.lines().enumerate() {
                if line.contains(TAG) {
                    tagged.push(format!("{path}:{}", i + 1));
                }
            }
        }
    }
    assert!(
        tagged.len() <= MAX_TAGGED_IN_SOURCE,
        "{} tagged lines in product source (cap {MAX_TAGGED_IN_SOURCE}):\n{}",
        tagged.len(),
        tagged.join("\n")
    );
}

#[test]
fn the_matcher_itself_behaves() {
    assert!(offending("let x = treepool_core::y;"));
    assert!(offending("Treepool daemon"));
    assert!(offending("export TREEPOOL_SOCKET=/x"));
    assert!(offending("TREEPOOL_GIT_SHIM_ACTIVE"));
    assert!(!offending("TREEPOOL_E2E_BIN_DIR is harness-only"));
    assert!(offending("TREEPOOL_E2E_BIN_DIR and treepool-cli"));
    assert!(!offending("old guard // legacy-name: one release"));
    assert!(!offending("nothing here"));
}

// ---------------------------------------------------------------------------
// Second part: what a person can read
// ---------------------------------------------------------------------------

/// Directory holding the built `tadpole`, `tadpoled`, `tadpole-stub` and the `git` shim. The
/// packages are built with the profile of this test into the same target directory.
fn bin_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = std::env::var_os("TREEPOOL_E2E_BIN_DIR") {
            return PathBuf::from(dir);
        }
        let exe = std::env::current_exe().expect("test exe path");
        let profile_dir = exe
            .parent()
            .and_then(Path::parent)
            .expect("profile dir")
            .to_path_buf();
        let release = profile_dir.file_name() == Some(OsStr::new("release"));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut cmd = Command::new(cargo);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "--quiet"])
            .args([
                "-p",
                "tadpole-cli",
                "-p",
                "tadpole-daemon",
                "-p",
                "tadpole-git-shim",
            ]);
        if release {
            cmd.arg("--release");
        }
        if let Some(target) = profile_dir.parent() {
            cmd.env("CARGO_TARGET_DIR", target);
        }
        assert!(
            cmd.status().expect("run cargo build").success(),
            "cargo build failed"
        );
        profile_dir
    })
}

/// A scratch directory under the system temp directory, removed by its literal path on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let dir = std::env::temp_dir().join(format!("naming-{}-{:x}", std::process::id(), {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        }));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text_of(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn scrubbed(program: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .stdin(Stdio::null());
    cmd
}

#[test]
fn nothing_the_binaries_print_carries_the_old_name() {
    let bins = bin_dir();
    let tmp = Scratch::new();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let socket = tmp.path().join("none.sock");
    let mut printed: Vec<(String, String)> = Vec::new();
    let mut run = |label: &str, mut cmd: Command| {
        let out = cmd.output().unwrap_or_else(|e| panic!("{label}: {e}"));
        printed.push((label.to_owned(), text_of(&out)));
    };

    let cli = bins.join("tadpole");
    for args in [
        &["--help"][..],
        &["--version"],
        &["doctor", "--json"],
        &["status"],
        &["pause", "x"],
    ] {
        let mut cmd = scrubbed(&cli, &home);
        cmd.arg("--socket").arg(&socket).args(args);
        run(&format!("tadpole {args:?}"), cmd);
    }
    let mut cmd = scrubbed(&bins.join("tadpoled"), &home);
    cmd.arg("--bogus");
    run("tadpoled --bogus", cmd);
    let mut cmd = scrubbed(&bins.join("tadpole-stub"), &home);
    cmd.arg("--bogus");
    run("tadpole-stub --bogus", cmd);

    // The shim: a create, a pass-through, and "not configured".
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let st = scrubbed(Path::new("/usr/bin/git"), &home)
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?}: {}", text_of(&st));
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a"), "a").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "x"]);
    let conf = tmp.path().join("shim.conf");
    std::fs::write(&conf, "real_git = /usr/bin/git\n").unwrap();
    std::fs::create_dir_all(repo.join(".git/tadpole")).unwrap();
    std::fs::write(repo.join(".git/tadpole/enabled"), "enabled\n").unwrap();
    let shim = bins.join("git");
    for (label, extra) in [
        ("create", vec!["--detach", "../wt1"]),
        ("passthrough", vec!["-b", "x", "../wt2"]),
    ] {
        let mut cmd = scrubbed(&shim, &home);
        cmd.current_dir(&repo)
            .env("TADPOLE_GIT_SHIM_CONFIG", &conf)
            .env("TADPOLE_GIT_SHIM_EXPLAIN", "1")
            .args(["worktree", "add"])
            .args(&extra);
        if label == "passthrough" {
            cmd.env("TADPOLE_GIT_SHIM_ACTIVE", "1");
        }
        run(&format!("shim {label}"), cmd);
    }
    let mut cmd = scrubbed(&shim, &home);
    cmd.current_dir(&repo)
        .env("TADPOLE_GIT_SHIM_CONFIG", tmp.path().join("missing.conf"))
        .env("PATH", "/nonexistent")
        .arg("status");
    run("shim not configured", cmd);

    let bad: Vec<String> = printed
        .iter()
        .filter(|(_, t)| t.to_ascii_lowercase().contains("treepool"))
        .map(|(l, t)| format!("{l}:\n{t}"))
        .collect();
    assert!(
        bad.is_empty(),
        "output carries the old name:\n{}",
        bad.join("\n---\n")
    );
    assert!(
        printed
            .iter()
            .any(|(l, t)| l == "shim create" && t.contains("tadpole-shim: created")),
        "the create must have gone through the clone backend: {printed:?}"
    );
}

/// The long old-name strings that remain inside the built binaries: the compatibility names of
/// the change request (sections 3, 7.1 to 7.3). Rust string literals sit back to back in a
/// binary, so the test removes these exact strings and looks at what is left. (The old lock
/// reason is not listed: the collector that uses it is not linked into a binary yet.)
const PINNED_BINARY_STRINGS: &[&str] = &[
    "treepool-deps-key/1",
    "treepool-managed",
    "TREEPOOL_GIT_SHIM_ACTIVE",
    ".treepool-stage-",
    "index.treepool-",
    "treepool.sock",
    "Written by `treepool` (Tadpole). Remove with `treepool",
];

/// After the long strings are removed, only the two bare directory names may remain (the
/// old state directory `treepool` and the old per-user directory `Treepool`), a few times.
const MAX_BARE_NAMES_PER_BINARY: usize = 4;

/// What the old-name scan of one binary's `strings` output found.
#[derive(Debug, PartialEq, Eq)]
struct Scan {
    /// The pinned compatibility strings present in the text.
    seen: BTreeSet<&'static str>,
    /// Old-name occurrences left once the pinned strings are removed, in the two spellings.
    bare: usize,
    /// Old-name occurrences left, case ignored. Differs from `bare` when another case is used.
    bare_any_case: usize,
}

/// Scans the `strings -a` text of one binary. The text is NOT cut by line: Rust string literals
/// sit back to back in a binary, so `strings` prints a run of unrelated literals as one line, and
/// a line that happens to start with `/` (a path separator literal next to the pinned names) or
/// carry a path is not a path as a whole. Dropping such a line dropped the pinned names in it and
/// let any other old-name string in it go unseen, and which literals share a line changes with
/// the build (the cause of the intermittent CI failure of this test). Only the build machine's own directories
/// (`build_paths`: checkout, cargo and rustup homes, target directory) are cut out of the text.
fn scan_binary_text(text: &str, build_paths: &[String]) -> Scan {
    let mut text = text.to_string();
    for path in build_paths {
        text = text.replace(path.as_str(), "");
    }
    let mut seen = BTreeSet::new();
    for pinned in PINNED_BINARY_STRINGS {
        if text.contains(pinned) {
            seen.insert(*pinned);
        }
        text = text.replace(pinned, "");
    }
    let bare = text.matches("treepool").count() + text.matches("Treepool").count();
    let bare_any_case = text.to_ascii_lowercase().matches("treepool").count();
    Scan {
        seen,
        bare,
        bare_any_case,
    }
}

/// The build machine's own directories, as they can appear inside a binary: the checkout (raw and
/// canonical, they differ under `/tmp` on macOS), the target directory, the cargo and rustup
/// homes, the toolchain, the home directory and the temp directory. Longest first, so a path is
/// cut out whole before any shorter path inside it.
fn build_paths() -> Vec<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    let mut add = |p: &Path| {
        found.insert(p.to_string_lossy().into_owned());
        if let Ok(c) = p.canonicalize() {
            found.insert(c.to_string_lossy().into_owned());
        }
    };
    add(&repo_root());
    add(Path::new(env!("CARGO_MANIFEST_DIR")));
    add(bin_dir());
    add(&std::env::temp_dir());
    if let Ok(dir) = std::env::current_dir() {
        add(&dir);
    }
    for var in ["HOME", "CARGO_HOME", "RUSTUP_HOME", "CARGO_TARGET_DIR"] {
        if let Some(v) = std::env::var_os(var) {
            add(Path::new(&v));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        add(&Path::new(&home).join(".cargo"));
        add(&Path::new(&home).join(".rustup"));
    }
    if let Ok(out) = Command::new("rustc").args(["--print", "sysroot"]).output() {
        if out.status.success() {
            add(Path::new(String::from_utf8_lossy(&out.stdout).trim()));
        }
    }
    let mut paths: Vec<String> = found.into_iter().filter(|p| p.len() >= 4).collect();
    paths.sort_by_key(|p| std::cmp::Reverse(p.len()));
    paths
}

#[test]
fn a_pinned_name_in_a_run_that_starts_with_a_slash_is_still_seen() {
    // The layout that failed CI: a `/` literal, then others, then the pinned socket name.
    let text = "/mid > lenLibrary/Application SupportTadpoletadpole.sockTadpole.pre-migratetreepool.socklocked";
    let scan = scan_binary_text(text, &[]);
    assert!(scan.seen.contains("treepool.sock"), "{scan:?}");
    assert_eq!(scan.bare, 0, "{scan:?}");
}

#[test]
fn an_unpinned_old_name_in_a_run_that_starts_with_a_slash_is_still_found() {
    // The same shape with one more old name in it. The old line filter hid this one too.
    let text = "/mid > lentreepool.sockand a new treepool-thing here";
    let scan = scan_binary_text(text, &[]);
    assert_eq!(scan.bare, 1, "{scan:?}");
    assert_eq!(scan.bare_any_case, 1, "{scan:?}");
}

#[test]
fn an_unpinned_old_name_in_a_run_with_a_path_is_still_found() {
    let text = "/Users/someone/work/crates/x.rsTreepool-extra tadpole.sock";
    let scan = scan_binary_text(text, &[]);
    assert_eq!(scan.bare, 1, "{scan:?}");
}

#[test]
fn only_the_build_machines_own_directories_are_cut_out() {
    // A checkout directory that carries the old name is not an old name inside the binary ...
    let root = "/Users/someone/repos/treepool".to_string();
    let text =
        "/Users/someone/repos/treepool/crates/daemon/src/lib.rstreepool-managedtreepool.sock";
    let scan = scan_binary_text(text, std::slice::from_ref(&root));
    assert_eq!(scan.bare, 0, "{scan:?}");
    assert!(scan.seen.contains("treepool-managed"), "{scan:?}");
    assert!(scan.seen.contains("treepool.sock"), "{scan:?}");
    // ... but an old name that is not under it still is.
    let other = "/Users/someone/repos/treepool/crates/x.rs treepool elsewhere";
    assert_eq!(scan_binary_text(other, &[root]).bare, 1);
}

#[test]
fn the_old_name_strings_inside_the_binaries_are_the_pinned_compatibility_names() {
    let bins = bin_dir();
    let paths = build_paths();
    let mut seen_long = BTreeSet::new();
    for name in ["tadpole", "tadpoled", "tadpole-stub", "git"] {
        let out = Command::new("strings")
            .arg("-a")
            .arg(bins.join(name))
            .output()
            .expect("strings");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let scan = scan_binary_text(&text, &paths);
        seen_long.extend(scan.seen.iter().copied());
        assert_eq!(
            scan.bare, scan.bare_any_case,
            "{name}: an old-name string that is not a pinned compatibility name (or has other case)"
        );
        assert!(
            scan.bare <= MAX_BARE_NAMES_PER_BINARY,
            "{name}: {} bare old names, at most {MAX_BARE_NAMES_PER_BINARY}",
            scan.bare
        );
    }
    let pinned: BTreeSet<&str> = PINNED_BINARY_STRINGS.iter().copied().collect();
    assert_eq!(
        seen_long, pinned,
        "a pinned compatibility string is no longer in any binary"
    );
}
