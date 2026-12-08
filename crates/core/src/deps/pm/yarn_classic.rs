//! yarn classic (1.x): the berry header test and the one read-only check.

use std::collections::BTreeSet;

use super::{CheckVerdict, PmOutput};

/// How much of `yarn.lock` is read to look for the berry header.
pub const HEADER_BYTES: usize = 4096;

/// `yarn check --integrity`: reads `node_modules/.yarn-integrity` and compares it with the
/// lockfile and manifests. The spike's second command, `yarn install --frozen-lockfile
/// --offline`, is deliberately **not** used: an install command can write (design 4.4).
pub fn check_args() -> Vec<String> {
    vec!["check".into(), "--integrity".into()]
}

/// A berry (yarn 2 and later) lockfile starts with a `__metadata:` mapping after its
/// comments; a classic one never has it. Only the head of the file is looked at, so a
/// package whose text mentions the word later cannot flip the answer.
pub fn is_berry(head: &[u8]) -> bool {
    let head = &head[..head.len().min(HEADER_BYTES)];
    String::from_utf8_lossy(head)
        .lines()
        .any(|l| l.trim_end() == "__metadata:")
}

/// Reduces the check's output to the exit status and a keyword set.
pub fn parse_check(out: &PmOutput) -> CheckVerdict {
    // The wording is yarn 1.22's; T1b confirms it on a fixture (design 4.4, "[unverified]").
    let text = format!("{}\n{}", out.stdout, out.stderr);
    let mut flags = BTreeSet::new();
    for (needle, flag) in [
        ("Integrity check failed", "integrity-check-failed"),
        ("Integrity check: ", "integrity-check-reported"),
    ] {
        if text.contains(needle) {
            flags.insert(flag.to_string());
        }
    }
    CheckVerdict {
        exit: out.status,
        flags,
    }
}
