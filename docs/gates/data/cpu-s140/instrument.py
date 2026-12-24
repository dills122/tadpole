"""Adds counting lines to an exported source tree. Temp builds only, never committed.

usage: instrument.py <tree>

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
             'bench_count("look-bg", &job.w.path.display().to_string());\n                ', True, 1),
            ("\nfn take_look(", "let glance = take_look(\n",
             'bench_count("look-fg", &w.path.display().to_string());\n            ', True, 1),
        ],
        HELPER,
    )
    space = os.path.join(tree, "crates/daemon/src/space_report.rs")
    edit(
        space,
        [
            ("    fn scan(&self", "return Vec::new();\n        }\n",
             '        bench_count("space-scan", &format!("{}", plan.common_dir.display()));\n', False, 1),
        ],
        HELPER,
    )
    print("instrumented", tree)


main(sys.argv[1])
