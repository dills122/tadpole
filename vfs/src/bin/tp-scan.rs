//! `tp-scan ROOT`: editor-style scan. Walks ROOT without following symlinks,
//! skips `.git`, `lstat`s every entry, reads every regular file completely in
//! 64 KiB reads, and `readlink`s every symlink. Prints entry count, byte count
//! and an order-independent-of-timing FNV-1a hash of names and contents in
//! sorted order. Single-threaded on purpose.

use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

struct Fnv(u64);
impl Fnv {
    fn feed(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

fn walk(
    dir: &Path,
    rel: &Path,
    h: &mut Fnv,
    entries: &mut u64,
    bytes: &mut u64,
    buf: &mut [u8],
) -> std::io::Result<()> {
    let mut names: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let name = e.file_name();
        if rel.as_os_str().is_empty() && name.as_bytes() == b".git" {
            continue;
        }
        let path = e.path();
        let md = std::fs::symlink_metadata(&path)?;
        *entries += 1;
        let relp = rel.join(&name);
        h.feed(relp.as_os_str().as_bytes());
        h.feed(&[0]);
        let ft = md.file_type();
        if ft.is_dir() {
            h.feed(b"D");
            walk(&path, &relp, h, entries, bytes, buf)?;
        } else if ft.is_symlink() {
            h.feed(b"L");
            h.feed(std::fs::read_link(&path)?.as_os_str().as_bytes());
        } else if ft.is_file() {
            h.feed(b"F");
            let mut f = std::fs::File::open(&path)?;
            loop {
                let n = f.read(buf)?;
                if n == 0 {
                    break;
                }
                *bytes += n as u64;
                h.feed(&buf[..n]);
            }
        }
        h.feed(&[0]);
    }
    Ok(())
}

fn main() {
    let root = std::env::args().nth(1).expect("usage: tp-scan ROOT");
    let mut h = Fnv(0xcbf29ce484222325);
    let (mut entries, mut bytes) = (0u64, 0u64);
    let mut buf = vec![0u8; 64 * 1024];
    if let Err(e) = walk(
        Path::new(&root),
        Path::new(""),
        &mut h,
        &mut entries,
        &mut bytes,
        &mut buf,
    ) {
        eprintln!("tp-scan: {e}");
        std::process::exit(1);
    }
    println!("entries={entries} bytes={bytes} hash={:016x}", h.0);
}
