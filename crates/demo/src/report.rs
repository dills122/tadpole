//! The result of a run, as a table or as JSON.
//!
//! Every figure on screen was measured on this run and the text says so. The
//! caveats are part of the report, not a footnote.

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::arm::{ArmKind, ArmResult, Measure, Via};

/// The source repository, as read.
#[derive(Debug, Clone)]
pub struct SourceSummary {
    pub tracked_files: u64,
    pub tracked_alloc_bytes: u64,
    pub git_alloc_bytes: u64,
}

/// One arm, reduced to what the table shows.
#[derive(Debug, Clone)]
pub struct ArmSummary {
    pub create_ms: Vec<f64>,
    /// Worktrees the clone backend made.
    pub by_clone: usize,
    /// Why the backend delegated, one per delegated worktree.
    pub delegated: Vec<String>,
    /// Sum of file sizes of one worktree, outside `.git`.
    pub logical_bytes: u64,
    pub files: u64,
    /// What `du` would add up for one worktree: each file's allocation counted
    /// again even where blocks are shared.
    pub du_style_bytes: u64,
    pub used_bytes: Option<u64>,
    pub measure: Measure,
    pub unmeasurable_files: usize,
}

impl ArmSummary {
    pub fn from_result(r: &ArmResult) -> Self {
        let first = r.snaps.first();
        Self {
            create_ms: r.create_ms.clone(),
            by_clone: r.via.iter().filter(|v| **v == Via::Clone).count(),
            delegated: r
                .via
                .iter()
                .filter_map(|v| match v {
                    Via::PlainGit(Some(why)) if r.kind == ArmKind::Clone => Some(why.clone()),
                    _ => None,
                })
                .collect(),
            logical_bytes: first.map_or(0, |s| s.allocation.logical_bytes),
            files: first.map_or(0, |s| s.allocation.files),
            du_style_bytes: first.map_or(0, |s| s.allocation.worktree_bytes),
            used_bytes: r.used_bytes,
            measure: r.measure,
            unmeasurable_files: r.unmeasurable_files,
        }
    }

    pub fn median_ms(&self) -> f64 {
        let mut v = self.create_ms.clone();
        v.sort_by(f64::total_cmp);
        match v.len() {
            0 => 0.0,
            n if n % 2 == 1 => v[n / 2],
            n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
        }
    }
}

/// Parity of worktree `index` between the arms.
#[derive(Debug, Clone)]
pub struct ParityRow {
    pub index: usize,
    /// Oracle fields that differ (allocation excluded). Empty means equal.
    pub differs: Vec<String>,
    /// `git status` was empty in both.
    pub status_clean: bool,
    pub files: usize,
}

/// A worktree set left behind by `--keep`.
#[derive(Debug, Clone)]
pub struct KeptArm {
    pub arm: String,
    pub root: PathBuf,
}

/// The whole run.
#[derive(Debug, Clone)]
pub struct Report {
    pub source: SourceSummary,
    pub worktrees: usize,
    pub host_load_1m: Option<f64>,
    pub plain: ArmSummary,
    pub clone: ArmSummary,
    pub parity: Vec<ParityRow>,
    pub notes: Vec<String>,
    pub kept: Vec<KeptArm>,
}

impl Report {
    /// Every worktree matched plain Git on every compared field and was clean.
    pub fn parity_ok(&self) -> bool {
        !self.parity.is_empty()
            && self
                .parity
                .iter()
                .all(|p| p.differs.is_empty() && p.status_clean)
    }

    /// `(difference_bytes, percent)` of plain Git's disk use that Tadpole
    /// saved, when both arms were measured the same way. Signed: negative means
    /// Tadpole used MORE disk, and the percentage is then negative too.
    pub fn savings(&self) -> Option<(i64, f64)> {
        let (p, c) = (self.plain.used_bytes?, self.clone.used_bytes?);
        if p == 0 || self.plain.measure != self.clone.measure {
            return None;
        }
        let diff = i64::try_from(p).ok()? - i64::try_from(c).ok()?;
        Some((diff, diff as f64 / p as f64 * 100.0))
    }
}

/// Binary units, one decimal.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} s", v / 1000.0)
    } else {
        format!("{v:.0} ms")
    }
}

fn used(a: &ArmSummary) -> String {
    a.used_bytes.map_or("not measured".to_string(), bytes)
}

fn per_wt(a: &ArmSummary, n: usize) -> String {
    a.used_bytes
        .map_or("not measured".to_string(), |b| bytes(b / n.max(1) as u64))
}

/// The table for a terminal.
pub fn to_text(r: &Report) -> String {
    let n = r.worktrees;
    let mut s = String::new();
    let _ = writeln!(s, "Tadpole savings demo");
    let _ = writeln!(
        s,
        "Disposable copy only. Your repository was read, never changed.\n"
    );
    let _ = writeln!(
        s,
        "Repository   {} tracked files, {} checked out, {} in .git",
        r.source.tracked_files,
        bytes(r.source.tracked_alloc_bytes),
        bytes(r.source.git_alloc_bytes)
    );
    let _ = writeln!(s, "Worktrees    {n} per comparison");
    if let Some(l) = r.host_load_1m {
        let _ = writeln!(
            s,
            "Host load    {l:.1} (1-minute average){}",
            if l > 8.0 {
                "  HIGH: timings below are unreliable"
            } else {
                ""
            }
        );
    }
    let _ = writeln!(s);

    let w = 34;
    let c1 = "plain Git";
    let c2 = "Tadpole";
    let row = |s: &mut String, label: &str, a: &str, b: &str| {
        let _ = writeln!(s, "{label:<w$}{a:>16}  {b:>16}");
    };
    row(&mut s, "", c1, c2);
    row(&mut s, "", "---------", "-------");
    row(
        &mut s,
        "Created by shared storage",
        "n/a",
        &format!("{} of {n}", r.clone.by_clone),
    );
    row(
        &mut s,
        "Creation time, median per worktree",
        &ms(r.plain.median_ms()),
        &ms(r.clone.median_ms()),
    );
    row(
        &mut s,
        "Creation time, total",
        &ms(r.plain.create_ms.iter().sum()),
        &ms(r.clone.create_ms.iter().sum()),
    );
    row(
        &mut s,
        "Logical size, per worktree",
        &bytes(r.plain.logical_bytes),
        &bytes(r.clone.logical_bytes),
    );
    row(
        &mut s,
        "What `du` adds up, per worktree",
        &bytes(r.plain.du_style_bytes),
        &bytes(r.clone.du_style_bytes),
    );
    row(
        &mut s,
        &format!("Disk used by all {n} worktrees"),
        &used(&r.plain),
        &used(&r.clone),
    );
    row(
        &mut s,
        "Disk used, per worktree",
        &per_wt(&r.plain, n),
        &per_wt(&r.clone, n),
    );
    let _ = writeln!(s);
    match r.savings() {
        Some((diff, pct)) if diff < 0 => {
            let _ = writeln!(
                s,
                "Savings      {pct:.1}%  ({} MORE disk for {n} worktrees: shared storage used more than plain Git here)",
                bytes(diff.unsigned_abs())
            );
        }
        Some((diff, pct)) => {
            let _ = writeln!(
                s,
                "Savings      {pct:.1}%  ({} less disk for {n} worktrees)",
                bytes(diff.unsigned_abs())
            );
        }
        None => {
            let _ = writeln!(s, "Savings      not available (a measurement is missing)");
        }
    }
    let basis = match r.plain.measure {
        Measure::FreeSpace => {
            "Disk figures are the exact free-space change of an isolated APFS disk image, \
             one per arm, after the repository copy and before the worktrees."
        }
        Measure::Extents => {
            "Disk figures are physical extents of the new worktrees (not free space): \
             no disk image was available. Unmapped files are left out, so they are a lower bound."
        }
    };
    let _ = writeln!(s, "             {basis}");
    if r.plain.unmeasurable_files + r.clone.unmeasurable_files > 0 {
        let _ = writeln!(
            s,
            "             {} file(s) could not be mapped and are not counted.",
            r.plain.unmeasurable_files + r.clone.unmeasurable_files
        );
    }
    let _ = writeln!(s);

    if r.parity_ok() {
        let files = r.parity.first().map_or(0, |p| p.files);
        let _ = writeln!(
            s,
            "Parity       PASS. All {n} worktrees match plain Git: same commit and branch, \
             same index, empty git status, {files} files byte-equal with the same modes."
        );
    } else {
        let _ = writeln!(s, "Parity       FAIL. Differences from plain Git:");
        for p in r
            .parity
            .iter()
            .filter(|p| !p.differs.is_empty() || !p.status_clean)
        {
            let _ = writeln!(
                s,
                "             worktree {}: differs in [{}]{}",
                p.index,
                p.differs.join(", "),
                if p.status_clean {
                    ""
                } else {
                    "; git status not empty"
                }
            );
        }
    }
    if !r.clone.delegated.is_empty() {
        let _ = writeln!(
            s,
            "\nPlain Git made {} of {n} Tadpole worktrees (shared storage declined them, as designed):",
            r.clone.delegated.len()
        );
        for d in &r.clone.delegated {
            let _ = writeln!(s, "  - {d}");
        }
    }
    for note in &r.notes {
        let _ = writeln!(s, "\nNote: {note}.");
    }

    let _ = writeln!(s, "\nRead this honestly");
    for c in caveats(r) {
        let _ = writeln!(s, "  - {c}");
    }
    if r.kept.is_empty() {
        let _ = writeln!(s, "\nCleaned up: everything the demo created is removed.");
    } else {
        let _ = writeln!(s, "\nKept for inspection (--keep):");
        for k in &r.kept {
            let _ = writeln!(s, "  {}: {}", k.arm, k.root.display());
        }
        let _ = writeln!(s, "Remove them when done:");
        for k in &r.kept {
            let _ = writeln!(s, "  {}", cleanup_command(&k.root));
        }
    }
    s
}

/// Shell command that removes a kept arm. An image arm lives in
/// `<dir>/mnt`; a plain scratch arm is the directory itself.
pub fn cleanup_command(root: &std::path::Path) -> String {
    let is_image = root.file_name().is_some_and(|n| n == "mnt")
        && root
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n.to_string_lossy().starts_with("treepool-volume-"));
    match (is_image, root.parent()) {
        (true, Some(dir)) => image_cleanup(root, dir),
        _ => format!("rm -rf '{}'", root.display()),
    }
}

/// The cleanup of a kept image arm. A bare `hdiutil detach <mnt> && rm -rf <dir>`
/// fails for two reasons seen on CI and both leave the user stuck: the volume is busy
/// for a moment (`couldn't eject "disk9" - Resource busy`), or `hdiutil` unmounts and then
/// fails to eject, after which `hdiutil detach <mnt>` only answers "No such file or
/// directory" and the `&&` never reaches the `rm`. So, in a subshell (nothing leaks into
/// the user's shell), run by `sh -c '...'` so it parses in any interactive shell (fish
/// included):
///
/// 1. while the mount point is still a mount (a directory on a different device from its
///    parent), detach it, with `-force` from the sixth try, waiting 2 s between tries;
/// 2. if the image is still attached as a device after being unmounted, eject it and
///    check `hdiutil info` after each try: plain for the first five tries, `-force` for
///    the rest, 2 s apart, at most ten (CI run 47908080650: `couldn't eject "disk7" -
///    Resource busy` to a plain and a forced eject made back to back);
/// 3. delete the directory only when `hdiutil info` has been read again and no longer
///    lists the image **and** the mount point is not a mount. Otherwise (still mounted,
///    still attached, or `hdiutil info` unreadable) say so and fail without touching it:
///    deleting the image file of an attached device strands the device.
///
/// Running it twice is harmless: a directory that is already gone is already clean.
fn image_cleanup(mnt: &std::path::Path, dir: &std::path::Path) -> String {
    const TEMPLATE: &str = concat!(
        "( m() { [ -d '@M@' ] && [ \"$(stat -f %d '@M@')\" != \"$(stat -f %d '@D@')\" ]; }; ",
        "dev() { o=$(hdiutil info) || return 1; ",
        "printf '%s\\n' \"$o\" | awk '/^image-path/{on=index($0,\"@N@\")>0} on && /^\\/dev\\/disk[0-9]+[ \\t]/{print $1; exit}'; }; ",
        "i=0; ",
        "while m && [ $i -lt 10 ]; do ",
        "i=$((i+1)); ",
        "if [ $i -gt 5 ]; then hdiutil detach -force '@M@'; else hdiutil detach '@M@'; fi || sleep 2; ",
        "done; ",
        "d=$(dev) || { echo \"cannot read hdiutil info, not removing '@D@'\" >&2; exit 1; }; ",
        "j=0; while [ -n \"$d\" ] && [ $j -lt 10 ]; do ",
        "j=$((j+1)); ",
        "if [ $j -gt 5 ]; then hdiutil detach -force \"$d\"; else hdiutil detach \"$d\"; fi; ",
        "d=$(dev) || { echo \"cannot read hdiutil info, not removing '@D@'\" >&2; exit 1; }; ",
        "[ -z \"$d\" ] || sleep 2; ",
        "done; ",
        "if m || [ -n \"$d\" ]; then echo \"still mounted or attached, not removing '@D@'\" >&2; false; else rm -rf '@D@'; fi )"
    );
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let script = TEMPLATE
        .replace("@M@", &mnt.display().to_string())
        .replace("@D@", &dir.display().to_string())
        .replace("@N@", &name);
    // The text is printed for a person to paste into their own interactive shell, which may
    // be fish (`m() { }` and a leading `(` are syntax errors there). Handing the whole
    // script to `sh -c` in single quotes behaves the same in every shell; each single quote
    // inside it (around the paths) becomes `'\''`.
    format!("sh -c '{}'", script.replace('\'', r"'\''"))
}

fn caveats(r: &Report) -> Vec<String> {
    let mut v = vec![
        "Every number above was measured on this run, on this machine, once. It is a demonstration, not a benchmark: no repeated pairs, no warm-up, and other work on the machine moves the timings.".to_string(),
        "Creating a worktree with shared storage is currently slower than plain Git for repositories of many small files; it is closer to even for large files. In our own timing runs on an unloaded machine it was 5.1 to 5.7 times plain Git at 2,000 files of 2 KiB and 1.25 times at 20 large files (docs/gates/evidence/e1.md). The saving is disk, not creation time.".to_string(),
        "The saving applies to files that stay identical to the main checkout. Edits, builds and new files in a worktree take their own space, and shared space is returned only when the sharing worktrees are removed.".to_string(),
        "Only the last commit was copied. Ignored and untracked files, hooks and your Git configuration were not, so a real project with build output or dependencies installed will show different numbers.".to_string(),
    ];
    if r.plain.measure == Measure::Extents {
        v.push("No isolated disk image was available, so disk use comes from physical extents, which counts data blocks only; allocation metadata is not included.".to_string());
    }
    v
}

fn arm_json(a: &ArmSummary, n: usize) -> Value {
    json!({
        "create_ms": a.create_ms,
        "create_ms_median": a.median_ms(),
        "created_by_shared_storage": a.by_clone,
        "delegated": a.delegated,
        "logical_bytes_per_worktree": a.logical_bytes,
        "files_per_worktree": a.files,
        "du_style_bytes_per_worktree": a.du_style_bytes,
        "disk_used_bytes": a.used_bytes,
        "disk_used_bytes_per_worktree": a.used_bytes.map(|b| b / n.max(1) as u64),
        "measure": match a.measure {
            Measure::FreeSpace => "free-space delta of isolated APFS image",
            Measure::Extents => "physical extents",
        },
        "unmeasurable_files": a.unmeasurable_files,
    })
}

/// The run as JSON. Numbers are [measured] on this run.
pub fn to_json(r: &Report) -> String {
    let savings = r.savings();
    let v = json!({
        "label": "measured on this run, this host, single pass",
        "worktrees": r.worktrees,
        "host_load_1m": r.host_load_1m,
        "source": {
            "tracked_files": r.source.tracked_files,
            "tracked_alloc_bytes": r.source.tracked_alloc_bytes,
            "git_alloc_bytes": r.source.git_alloc_bytes,
        },
        "plain_git": arm_json(&r.plain, r.worktrees),
        "tadpole": arm_json(&r.clone, r.worktrees),
        "savings_bytes": savings.map(|s| s.0),
        "savings_percent": savings.map(|s| s.1),
        "disk_difference": savings.map(|s| match s.0.cmp(&0) {
            std::cmp::Ordering::Greater => "less",
            std::cmp::Ordering::Less => "more",
            std::cmp::Ordering::Equal => "equal",
        }),
        "parity": {
            "ok": r.parity_ok(),
            "worktrees": r.parity.iter().map(|p| json!({
                "worktree": p.index,
                "differs": p.differs,
                "status_clean": p.status_clean,
                "files": p.files,
            })).collect::<Vec<_>>(),
        },
        "notes": r.notes,
        "caveats": caveats(r),
        "kept": r.kept.iter().map(|k| json!({
            "arm": k.arm,
            "root": k.root.to_string_lossy(),
            "cleanup": cleanup_command(&k.root),
        })).collect::<Vec<_>>(),
    });
    serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_formats() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1024), "1.0 KiB");
        assert_eq!(bytes(5 * 1024 * 1024 + 512 * 1024), "5.5 MiB");
    }

    fn arm(create: &[f64], used: Option<u64>, measure: Measure) -> ArmSummary {
        ArmSummary {
            create_ms: create.to_vec(),
            by_clone: 0,
            delegated: vec![],
            logical_bytes: 10,
            files: 2,
            du_style_bytes: 10,
            used_bytes: used,
            measure,
            unmeasurable_files: 0,
        }
    }

    fn report(plain: ArmSummary, clone: ArmSummary) -> Report {
        Report {
            source: SourceSummary {
                tracked_files: 2,
                tracked_alloc_bytes: 8192,
                git_alloc_bytes: 4096,
            },
            worktrees: 2,
            host_load_1m: Some(1.0),
            plain,
            clone,
            parity: vec![ParityRow {
                index: 1,
                differs: vec![],
                status_clean: true,
                files: 2,
            }],
            notes: vec![],
            kept: vec![],
        }
    }

    #[test]
    fn median_handles_odd_even_empty() {
        assert_eq!(arm(&[], None, Measure::FreeSpace).median_ms(), 0.0);
        assert_eq!(
            arm(&[3.0, 1.0, 2.0], None, Measure::FreeSpace).median_ms(),
            2.0
        );
        assert_eq!(arm(&[4.0, 1.0], None, Measure::FreeSpace).median_ms(), 2.5);
    }

    #[test]
    fn savings_percent_and_mismatched_measures() {
        let r = report(
            arm(&[1.0], Some(1000), Measure::FreeSpace),
            arm(&[1.0], Some(250), Measure::FreeSpace),
        );
        let (saved, pct) = r.savings().unwrap();
        assert_eq!(saved, 750);
        assert!((pct - 75.0).abs() < 1e-9);
        let mixed = report(
            arm(&[1.0], Some(1000), Measure::FreeSpace),
            arm(&[1.0], Some(250), Measure::Extents),
        );
        assert!(mixed.savings().is_none());
        let missing = report(
            arm(&[1.0], None, Measure::FreeSpace),
            arm(&[1.0], Some(1), Measure::FreeSpace),
        );
        assert!(missing.savings().is_none());
    }

    #[test]
    fn clone_using_more_disk_is_a_negative_saving_shown_in_text_and_json() {
        let r = report(
            arm(&[1.0], Some(1000), Measure::FreeSpace),
            arm(&[1.0], Some(1250), Measure::FreeSpace),
        );
        let (saved, pct) = r.savings().unwrap();
        assert_eq!(saved, -250);
        assert!((pct + 25.0).abs() < 1e-9, "{pct}");
        let t = to_text(&r);
        assert!(t.contains("-25.0%"), "{t}");
        assert!(t.contains("250 B MORE disk"), "{t}");
        assert!(!t.contains("less disk"), "{t}");
        let v: Value = serde_json::from_str(&to_json(&r)).unwrap();
        assert_eq!(v["savings_bytes"], -250);
        assert_eq!(v["disk_difference"], "more");
        assert!((v["savings_percent"].as_f64().unwrap() + 25.0).abs() < 1e-9);
    }

    #[test]
    fn text_has_the_table_and_the_caveats() {
        let t = to_text(&report(
            arm(&[10.0, 20.0], Some(2048), Measure::FreeSpace),
            arm(&[30.0, 40.0], Some(512), Measure::FreeSpace),
        ));
        for needle in [
            "Tadpole savings demo",
            "plain Git",
            "Disk used by all 2 worktrees",
            "Savings      75.0%",
            "Parity       PASS",
            "Read this honestly",
            "slower than plain Git",
            "measured on this run",
            "Cleaned up",
        ] {
            assert!(t.contains(needle), "missing {needle:?} in\n{t}");
        }
    }

    #[test]
    fn parity_failure_is_shown_not_hidden() {
        let mut r = report(
            arm(&[1.0], Some(10), Measure::FreeSpace),
            arm(&[1.0], Some(5), Measure::FreeSpace),
        );
        r.parity[0].differs = vec!["bytes".into()];
        assert!(!r.parity_ok());
        assert!(to_text(&r).contains("Parity       FAIL"));
    }

    #[test]
    fn json_is_valid_and_labelled() {
        let r = report(
            arm(&[1.0], Some(1000), Measure::FreeSpace),
            arm(&[1.0], Some(250), Measure::FreeSpace),
        );
        let v: Value = serde_json::from_str(&to_json(&r)).unwrap();
        assert_eq!(v["savings_bytes"], 750);
        assert_eq!(v["disk_difference"], "less");
        assert_eq!(v["parity"]["ok"], true);
        assert!(v["label"].as_str().unwrap().contains("measured"));
    }

    #[test]
    fn cleanup_commands() {
        let img = std::path::Path::new("/tmp/treepool-volume-1-2-3/mnt");
        let printed = cleanup_command(img);
        // Printed for pasting into any interactive shell (fish included): one `sh -c '...'`
        // word, with every inner single quote written as `'\''`.
        let inner = printed
            .strip_prefix("sh -c '")
            .and_then(|r| r.strip_suffix('\''))
            .unwrap_or_else(|| panic!("not an sh -c '...' command: {printed}"));
        assert!(!inner.replace("'\\''", "").contains('\''), "{printed}");
        let c = inner.replace("'\\''", "'");
        // Every step names the mount point and the directory exactly, and the
        // `rm -rf` is guarded by the mount check; behaviour is in tests/demo.rs.
        assert!(
            c.starts_with("( m() { [ -d '/tmp/treepool-volume-1-2-3/mnt' ]"),
            "{c}"
        );
        assert!(
            c.contains("hdiutil detach '/tmp/treepool-volume-1-2-3/mnt'"),
            "{c}"
        );
        assert!(
            c.contains("hdiutil detach -force '/tmp/treepool-volume-1-2-3/mnt'"),
            "{c}"
        );
        assert!(
            c.contains("else rm -rf '/tmp/treepool-volume-1-2-3'; fi )"),
            "{c}"
        );
        assert!(c.contains(r#"index($0,"treepool-volume-1-2-3")"#), "{c}");
        // The `rm` is reached only after `hdiutil info` was read a second time, and the
        // eject is plain before forced.
        let rm = c.find("rm -rf '/tmp/treepool-volume-1-2-3'").unwrap();
        assert_eq!(c[..rm].matches("d=$(dev)").count(), 2, "{c}");
        assert!(
            c.contains(
                r#"if [ $j -gt 5 ]; then hdiutil detach -force "$d"; else hdiutil detach "$d"; fi"#
            ),
            "{c}"
        );
        assert!(!c.contains(r#"detach "$d" -force;"#), "{c}");
        assert!(!c.contains("&& rm -rf"), "{c}");
        let scratch = std::path::Path::new("/tmp/treepool-demo-arena-1");
        assert_eq!(
            cleanup_command(scratch),
            "rm -rf '/tmp/treepool-demo-arena-1'"
        );
    }
}
