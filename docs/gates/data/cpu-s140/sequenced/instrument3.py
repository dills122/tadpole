"""Adds counting lines to an exported source tree. Temp builds only, never committed.

usage: instrument3.py <tree>

With TADPOLE_COUNT_LOG set, the daemon appends one line per idle walk, per look
(background or foreground) and per space scan that really runs.
"""

import os
import sys

HELPER = """
#[doc(hidden)]
#[allow(dead_code)]
fn bench_count(kind: &str, detail: &str) {
    use std::io::Write;
    if let Some(p) = std::env::var_os("TADPOLE_COUNT_LOG") {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = f.write_all(format!("{ms}\\t{kind}\\t{detail}\\n").as_bytes());
        }
    }
}
"""

SPAN = """
struct BenchSpan(&'static str, String, u64);

fn bench_cpu_us() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

impl BenchSpan {
    fn new(kind: &'static str, what: String) -> Self {
        bench_count(kind, &what);
        Self(kind, what, bench_cpu_us())
    }
}

impl Drop for BenchSpan {
    fn drop(&mut self) {
        let used = bench_cpu_us() - self.2;
        bench_count(&format!("{}-done", self.0), &format!("{}\\t{used}", self.1));
    }
}
"""

WALK_GUARD = """
struct BenchWalk(std::path::PathBuf, usize);

impl Drop for BenchWalk {
    fn drop(&mut self) {
        bench_count("walk", &format!("{}\\t{}", self.0.display(), self.1));
    }
}
"""


def edit(path, changes, tail):
    with open(path) as f:
        text = f.read()
    for after, anchor, new, before, count in changes:
        start = text.index(after)
        found = text[start:].count(anchor)
        assert found >= 1, (path, anchor)
        at = start
        for _ in range(count):
            at = text.index(anchor, at)
            if before:
                text = text[:at] + new + text[at:]
                at += len(new) + len(anchor)
            else:
                at += len(anchor)
                text = text[:at] + new + text[at:]
                at += len(new)
    with open(path, "w") as f:
        f.write(text + tail)


def main(tree):
    idle = os.path.join(tree, "crates/core/src/clone/idle.rs")
    edit(
        idle,
        [
            ("\nfn scan_changes(", "    if recent(root_meta, settle, now) {\n",
             "    let mut bench = BenchWalk(root.to_path_buf(), 0);\n", True, 1),
            ("\nfn scan_changes(", "for entry in entries {\n", "            bench.1 += 1;\n", False, 1),
        ],
        WALK_GUARD + HELPER,
    )
    removal = os.path.join(tree, "crates/daemon/src/server/removal.rs")
    edit(
        removal,
        [
            ("\nfn take_look(", "let after = take_look(\n",
             'let _bench = BenchSpan::new("look-bg", job.w.path.display().to_string());\n            ', True, 1),
            ("\nfn take_look(", "let glance = take_look(\n",
             'let _bench = BenchSpan::new("look-fg", w.path.display().to_string());\n            ', True, 1),
            ("\nfn take_look(", "self.finish(&job, after);",
             'bench_count("look-result", &format!("{}\\t{:?}", job.w.path.display(), '
             'after.as_ref().map(|g| &g.classification.reasons)));\n            ', True, 1),
        ],
        SPAN + HELPER,
    )
    space = os.path.join(tree, "crates/daemon/src/space_report.rs")
    edit(
        space,
        [
            ("    fn scan(&self", "return Vec::new();\n        }\n",
             '        let _bench = BenchSpan::new("space-scan", plan.common_dir.display().to_string());\n', False, 1),
        ],
        SPAN + HELPER,
    )
    print("instrumented", tree)


main(sys.argv[1])
