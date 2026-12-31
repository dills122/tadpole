//! Which of two versions is newer, and which ones setup does not go back to.
//!
//! The app has the same two rules, in `SetupNeed.swift` and `UpdateStatus.swift`. Change both
//! sides together.

/// The release a version belongs to when it is one that setup no longer goes back to: 0.1.0-alpha.1,
/// alpha.2 and alpha.3 (owner decision 2026-12-30, S147), a rehearsal (`-rc<N>`) or build of them
/// included. They cannot read the install record later versions write. Updating from them works.
pub(crate) fn early_alpha(version: &str) -> Option<&'static str> {
    let version = version.split('+').next().unwrap_or(version);
    ["0.1.0-alpha.1", "0.1.0-alpha.2", "0.1.0-alpha.3"]
        .into_iter()
        .find(|v| {
            version.strip_prefix(v).is_some_and(|rest| {
                rest.is_empty()
                    || rest
                        .strip_prefix("-rc")
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
        })
}

/// Version order, as the app's `SetupNeed.swift` has it since #875: the numbers, then the
/// pre-release by SemVer (a version with one sorts before the same numbers without), then a
/// trailing `-rc<N>` rehearsal sorts before the same version without it, rc numbers numeric.
/// Build metadata (`+...`) is ignored.
pub(crate) fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn split(v: &str) -> (Vec<&str>, Option<Vec<&str>>, Option<u64>) {
        let mut text = v.split('+').next().unwrap_or(v);
        let mut rc = None;
        if let Some(dash) = text.rfind('-').filter(|&d| d > 0) {
            let tail = &text[dash + 1..];
            if let Some(digits) = tail.strip_prefix("rc") {
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(n) = digits.parse::<u64>() {
                        rc = Some(n);
                        text = &text[..dash];
                    }
                }
            }
        }
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre.split('.').collect())),
            None => (text, None),
        };
        (core.split('.').collect(), pre, rc)
    }
    fn ident(x: &str, y: &str) -> Ordering {
        match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        }
    }
    fn list(a: &[&str], b: &[&str]) -> Ordering {
        for (x, y) in a.iter().zip(b) {
            let o = ident(x, y);
            if o != Ordering::Equal {
                return o;
            }
        }
        a.len().cmp(&b.len())
    }
    let (ac, ap, ar) = split(a);
    let (bc, bp, br) = split(b);
    let core = list(&ac, &bc);
    if core != Ordering::Equal {
        return core;
    }
    let pre = match (&ap, &bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(p), Some(q)) => list(p, q),
    };
    if pre != Ordering::Equal {
        return pre;
    }
    match (ar, br) {
        (Some(m), Some(n)) => m.cmp(&n),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
