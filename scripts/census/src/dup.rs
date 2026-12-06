//! Read-only measure of byte-identical duplication across the existing
//! worktrees of one repository.
//!
//! For every worktree whose directory exists, the tracked files (`git ls-files`)
//! and the ignored files (`git ls-files --others --ignored --exclude-standard`)
//! are read and hashed (SHA-256, streaming). Nothing is written. A file counts
//! once per `(device, inode)`, so hard links are not double counted; each extra
//! name is reported separately. Files over [`MAX_HASH_BYTES`] are not hashed and
//! are reported as skipped. Only counts and bytes leave this module.
//!
//! "Duplicate bytes" = bytes of all files minus bytes of distinct contents. It
//! is what a content-addressed store, or a clone-based sharing scheme, could
//! save at most. It says nothing about what is physically shared today (APFS
//! clones are not visible to `stat`); that is not measured here.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::gitcmd::split_nul;
use crate::repo::{Options, RepoInput};

/// Files larger than this are counted but not hashed.
pub const MAX_HASH_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Tracked,
    Ignored,
}

struct Item {
    class: Class,
    /// Index into the list of measured worktrees (0 is the main worktree).
    wt: usize,
    rel: Vec<u8>,
    abs: PathBuf,
    size: u64,
}

type Digest32 = [u8; 32];

fn hash_file(p: &std::path::Path) -> Option<Digest32> {
    let mut f = File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return None,
        }
    }
    Some(h.finalize().into())
}

#[derive(Default)]
struct Totals {
    files: u64,
    bytes: u64,
    unique_bytes: u64,
}

fn totals(items: &[(usize, Digest32)], all: &[Item], want: &dyn Fn(Class) -> bool) -> Totals {
    let mut t = Totals::default();
    let mut seen: HashSet<(Digest32, u64)> = HashSet::new();
    for (i, d) in items {
        let it = &all[*i];
        if !want(it.class) {
            continue;
        }
        t.files += 1;
        t.bytes += it.size;
        if seen.insert((*d, it.size)) {
            t.unique_bytes += it.size;
        }
    }
    t
}

fn totals_json(t: &Totals) -> Value {
    let dup = t.bytes - t.unique_bytes;
    json!({
        "files": t.files,
        "bytes": t.bytes,
        "unique_bytes": t.unique_bytes,
        "dup_bytes": dup,
        "dup_share": if t.bytes == 0 { 0.0 } else { dup as f64 / t.bytes as f64 },
    })
}

pub fn measure(input: &RepoInput, opts: &Options) -> Result<Value, String> {
    let started = Instant::now();
    let env = opts.env();
    let git = opts.core_git();

    // Worktrees that exist on disk, main first.
    let listed = git.worktree_list(input.path).map_err(|e| {
        format!(
            "worktree list failed: {}",
            e.to_string()
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
        )
    })?;
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut missing = 0u64;
    for w in &listed {
        if w.path.is_dir() {
            dirs.push(w.path.clone());
        } else {
            missing += 1;
        }
    }
    if dirs.is_empty() {
        return Err("no worktree directory exists".into());
    }

    // Collect files, dedupe by (dev, ino).
    let mut items: Vec<Item> = Vec::new();
    let mut seen_inode: HashSet<(u64, u64)> = HashSet::new();
    let (mut link_files, mut link_bytes) = (0u64, 0u64);
    let (mut non_regular, mut list_errors) = (0u64, 0u64);
    for (wi, dir) in dirs.iter().enumerate() {
        for (class, args) in [
            (Class::Tracked, vec!["ls-files", "-z"]),
            (
                Class::Ignored,
                vec![
                    "ls-files",
                    "-z",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                ],
            ),
        ] {
            let out = match env.out(dir, &args) {
                Ok(o) => o,
                Err(_) => {
                    list_errors += 1;
                    continue;
                }
            };
            for rec in split_nul(&out) {
                let abs = dir.join(std::ffi::OsStr::from_bytes(rec));
                match std::fs::symlink_metadata(&abs) {
                    Ok(m) if m.is_file() => {
                        if !seen_inode.insert((m.dev(), m.ino())) {
                            link_files += 1;
                            link_bytes += m.len();
                            continue;
                        }
                        items.push(Item {
                            class,
                            wt: wi,
                            rel: rec.to_vec(),
                            abs,
                            size: m.len(),
                        });
                    }
                    _ => non_regular += 1,
                }
            }
        }
    }

    // Hash in parallel; large files are skipped.
    let (mut skipped_n, mut skipped_bytes) = (0u64, 0u64);
    let hashable: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            if it.size > MAX_HASH_BYTES {
                skipped_n += 1;
                skipped_bytes += it.size;
                None
            } else {
                Some(i)
            }
        })
        .collect();
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(2, 6);
    let mut hashed: Vec<(usize, Option<Digest32>)> = Vec::with_capacity(hashable.len());
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&i) = hashable.get(k) else { break };
                        local.push((i, hash_file(&items[i].abs)));
                    }
                    local
                })
            })
            .collect();
        for h in handles {
            hashed.extend(h.join().expect("hash thread"));
        }
    });
    let hash_errors = hashed.iter().filter(|(_, d)| d.is_none()).count() as u64;
    let ok: Vec<(usize, Digest32)> = hashed
        .into_iter()
        .filter_map(|(i, d)| d.map(|d| (i, d)))
        .collect();

    let tracked = totals(&ok, &items, &|c| c == Class::Tracked);
    let ignored = totals(&ok, &items, &|c| c == Class::Ignored);
    let all = totals(&ok, &items, &|_| true);

    // Tracked files of every other worktree against the main worktree, by path.
    let mut main_hash: HashMap<&[u8], (Digest32, u64)> = HashMap::new();
    for (i, d) in &ok {
        let it = &items[*i];
        if it.class == Class::Tracked && it.wt == 0 {
            main_hash.insert(it.rel.as_slice(), (*d, it.size));
        }
    }
    let (mut same_files, mut same_bytes, mut diff_files, mut diff_bytes, mut no_main) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    for (i, d) in &ok {
        let it = &items[*i];
        if it.class != Class::Tracked || it.wt == 0 {
            continue;
        }
        match main_hash.get(it.rel.as_slice()) {
            Some((md, ms)) if md == d && *ms == it.size => {
                same_files += 1;
                same_bytes += it.size;
            }
            Some(_) => {
                diff_files += 1;
                diff_bytes += it.size;
            }
            None => no_main += 1,
        }
    }

    Ok(json!({
        "id": input.id,
        "class": input.class,
        "kind": "dup",
        "worktrees_listed": listed.len(),
        "worktrees_measured": dirs.len(),
        "worktrees_missing": missing,
        "tracked": totals_json(&tracked),
        "ignored": totals_json(&ignored),
        "all": totals_json(&all),
        "same_path_vs_main": {
            "identical_files": same_files,
            "identical_bytes": same_bytes,
            "differing_files": diff_files,
            "differing_bytes": diff_bytes,
            "not_in_main_files": no_main,
        },
        "hardlink_extra_names": link_files,
        "hardlink_extra_bytes": link_bytes,
        "non_regular_skipped": non_regular,
        "large_files_not_hashed": skipped_n,
        "large_bytes_not_hashed": skipped_bytes,
        "hash_errors": hash_errors,
        "list_errors": list_errors,
        "max_hash_bytes": MAX_HASH_BYTES,
        "threads": threads,
        "seconds": started.elapsed().as_secs_f64(),
    }))
}
