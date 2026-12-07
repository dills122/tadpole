//! Treepool V.1: per-procedure counters taken where requests are dispatched, so they count
//! RPCs on the wire (decoded requests that reached a handler), not file-system method calls.
//! Time is from the start of dispatch (after the request header is decoded) until the reply
//! has been written to the reply buffer. It includes handler time, XDR encoding and awaits,
//! but not the socket write, kernel time or client time. Handler-only time is measured
//! separately by the file system implementation; the two must not be mixed up.

use std::sync::atomic::{AtomicU64, Ordering};

const NFS_PROCS: usize = 22; // NFSv3 procedures 0..=21
// buckets: 0..=21 NFS procedures, 22 = mount program, 23 = portmap, 24 = other programs
const BUCKETS: usize = NFS_PROCS + 3;
const NAMES: [&str; BUCKETS] = [
    "null", "getattr", "setattr", "lookup", "access", "readlink", "read", "write", "create", "mkdir",
    "symlink", "mknod", "remove", "rmdir", "rename", "link", "readdir", "readdirplus", "fsstat",
    "fsinfo", "pathconf", "commit", "mount", "portmap", "other",
];

struct Bucket {
    count: AtomicU64,
    errors: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
}

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: Bucket = Bucket {
    count: AtomicU64::new(0),
    errors: AtomicU64::new(0),
    total_ns: AtomicU64::new(0),
    max_ns: AtomicU64::new(0),
};
static STATS: [Bucket; BUCKETS] = [ZERO; BUCKETS];

pub(crate) fn bucket_for(prog: u32, proc: u32) -> usize {
    if prog == crate::nfs::PROGRAM {
        if (proc as usize) < NFS_PROCS {
            proc as usize
        } else {
            BUCKETS - 1
        }
    } else if prog == crate::mount::PROGRAM {
        NFS_PROCS
    } else if prog == crate::portmap::PROGRAM {
        NFS_PROCS + 1
    } else {
        BUCKETS - 1
    }
}

pub(crate) fn record(bucket: usize, ns: u64, failed: bool) {
    let b = &STATS[bucket];
    b.count.fetch_add(1, Ordering::Relaxed);
    b.total_ns.fetch_add(ns, Ordering::Relaxed);
    b.max_ns.fetch_max(ns, Ordering::Relaxed);
    if failed {
        b.errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// Total decoded requests dispatched so far.
pub fn total_requests() -> u64 {
    STATS.iter().map(|b| b.count.load(Ordering::Relaxed)).sum()
}

/// All buckets as one JSON object: `{"getattr":{"count":..,"errors":..,"mean_us":..,"max_us":..}, ...}`.
/// `errors` counts dispatches that returned an RPC-level error, not NFS error statuses.
pub fn snapshot_json() -> String {
    let mut parts = Vec::new();
    for (i, name) in NAMES.iter().enumerate() {
        let b = &STATS[i];
        let c = b.count.load(Ordering::Relaxed);
        if c == 0 {
            continue;
        }
        let t = b.total_ns.load(Ordering::Relaxed);
        parts.push(format!(
            "\"{name}\":{{\"count\":{c},\"errors\":{},\"mean_us\":{:.2},\"max_us\":{:.2},\"total_ms\":{:.1}}}",
            b.errors.load(Ordering::Relaxed),
            t as f64 / c as f64 / 1000.0,
            b.max_ns.load(Ordering::Relaxed) as f64 / 1000.0,
            t as f64 / 1e6
        ));
    }
    format!("{{{}}}", parts.join(","))
}
