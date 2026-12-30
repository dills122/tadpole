use std::fs::OpenOptions;
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::macos::fs::MetadataExt as MacMetadataExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

// ---------------------------------------------------------------------------
// Physical extents (test-only: the E24 inventory maps files for `inspect`)
// ---------------------------------------------------------------------------

/// Device byte ranges of a regular file's data, merged and sorted, or `None`
/// when they cannot be trusted (compressed, sparse, unmappable). Reads sizes
/// and offsets only, never contents.
#[cfg(test)]
pub(super) fn extents(path: &Path) -> Option<Vec<Range<u64>>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.st_flags() & libc::UF_COMPRESSED != 0 {
        return None;
    }
    let size = meta.len();
    if size == 0 {
        return Some(Vec::new());
    }
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: valid descriptor and out pointer.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs succeeded.
    let bs = unsafe { st.assume_init() }.f_frsize;
    if bs == 0 {
        return None;
    }
    // SAFETY: valid descriptor; lseek has no memory arguments.
    let hole = unsafe { libc::lseek(file.as_raw_fd(), 0, libc::SEEK_HOLE) };
    if hole < 0 || (hole as u64) < size {
        return None;
    }
    let mut ranges = Vec::new();
    let mut pos = 0u64;
    while pos < size {
        let mut l2p = libc::log2phys {
            l2p_flags: 0,
            l2p_contigbytes: (size - pos) as libc::off_t,
            l2p_devoffset: pos as libc::off_t,
        };
        // SAFETY: F_LOG2PHYS_EXT reads and writes a `struct log2phys`; `l2p` is
        // one and outlives the call.
        let rc = unsafe {
            libc::fcntl(
                file.as_raw_fd(),
                libc::F_LOG2PHYS_EXT,
                &mut l2p as *mut libc::log2phys,
            )
        };
        if rc == -1 || l2p.l2p_contigbytes <= 0 || l2p.l2p_devoffset < 0 {
            return None;
        }
        let (len, dev) = (l2p.l2p_contigbytes as u64, l2p.l2p_devoffset as u64);
        if dev % bs != 0 {
            return None;
        }
        let take = len.min(size - pos);
        ranges.push(dev..dev + take.div_ceil(bs) * bs);
        pos += take;
    }
    // Unchanged size means the mapping described the whole file.
    if file.metadata().ok()?.len() != size {
        return None;
    }
    Some(merge(ranges))
}

#[cfg(test)]
pub(super) fn merge(mut ranges: Vec<Range<u64>>) -> Vec<Range<u64>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

#[cfg(test)]
pub(super) fn span_bytes(a: &[Range<u64>]) -> u64 {
    a.iter().map(|r| r.end - r.start).sum()
}

/// Bytes covered by both sorted, merged range lists.
#[cfg(test)]
pub(super) fn overlap_bytes(a: &[Range<u64>], b: &[Range<u64>]) -> u64 {
    let (mut i, mut j, mut total) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        let lo = a[i].start.max(b[j].start);
        let hi = a[i].end.min(b[j].end);
        if lo < hi {
            total += hi - lo;
        }
        if a[i].end < b[j].end {
            i += 1;
        } else {
            j += 1;
        }
    }
    total
}
