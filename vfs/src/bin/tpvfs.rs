//! `tpvfs`: serves read-only NFSv3 views on 127.0.0.1 only.
//!
//! tpvfs --ready-file F [--stats-file F] --view NAME=SRC[|GITDIR] [--view ...]
//!
//! Binds an ephemeral port on 127.0.0.1, then writes `port=`, `token=` and
//! `pid=`, `nofile=` (soft limit before, after, hard) and `threads=` lines to the
//! ready file. With `--stats-file`, per-operation counts, latency and errors are
//! written there as JSON every second and at exit. Mount with
//! `mount_nfs ... localhost:/<token>/<view-name>`. The token is a per-run
//! random export name; it limits who can mount, but it is not authentication.
//! It never mounts or unmounts anything itself.

use std::path::PathBuf;
use std::time::Duration;

use nfsserve::tcp::{NFSTcp, NFSTcpListener};
use treepool_vfs_v1::{raise_nofile_limit, random_bytes, PassthroughFs, ViewSpec};

fn usage() -> ! {
    eprintln!("usage: tpvfs --ready-file FILE --view NAME=SRC[|GITDIR] [--view ...]");
    std::process::exit(2)
}

fn write_stats(path: &std::path::Path, json: &str) {
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[tokio::main]
async fn main() {
    let mut ready: Option<PathBuf> = None;
    let mut stats_file: Option<PathBuf> = None;
    let mut views = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--stats-file" => stats_file = Some(args.next().unwrap_or_else(|| usage()).into()),
            "--ready-file" => ready = Some(args.next().unwrap_or_else(|| usage()).into()),
            "--view" => {
                let v = args.next().unwrap_or_else(|| usage());
                let (name, rest) = v.split_once('=').unwrap_or_else(|| usage());
                let (src, git) = match rest.split_once('|') {
                    Some((s, g)) => (s, Some(PathBuf::from(g))),
                    None => (rest, None),
                };
                if name.is_empty() || name.contains('/') {
                    usage();
                }
                views.push(ViewSpec {
                    name: name.to_string(),
                    src: PathBuf::from(src),
                    git_dir: git,
                });
            }
            _ => usage(),
        }
    }
    let ready = ready.unwrap_or_else(|| usage());
    if views.is_empty() {
        usage();
    }

    // The macOS default soft limit is 256 descriptors. Raise it before serving.
    let (nofile_before, nofile_after, nofile_hard) = raise_nofile_limit();
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let fs = PassthroughFs::new(views).expect("init");
    let stats = fs.stats.clone();
    // Keep a handle on the counters: the listener owns the filesystem.
    let mut tok = [0u8; 16];
    random_bytes(&mut tok);
    let token: String = tok.iter().map(|b| format!("{b:02x}")).collect();

    // Loopback only. Never bind another address.
    let mut listener = NFSTcpListener::bind("127.0.0.1:0", fs)
        .await
        .expect("bind 127.0.0.1");
    listener.with_export_name(&token);
    let port = listener.get_listen_port();
    assert!(listener.get_listen_ip().is_loopback());

    let tmp = ready.with_extension("tmp");
    std::fs::write(
        &tmp,
        format!(
            "port={port}\ntoken={token}\npid={}\nnofile={nofile_before},{nofile_after},{nofile_hard}\nthreads={threads}\n",
            std::process::id()
        ),
    )
    .expect("ready file");
    std::fs::rename(&tmp, &ready).expect("ready file rename");

    let dump = {
        let stats = stats.clone();
        let stats_file = stats_file.clone();
        async move {
            let Some(path) = stats_file else {
                return std::future::pending::<()>().await;
            };
            loop {
                write_stats(&path, &stats.to_json());
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    let parent = std::os::unix::process::parent_id();
    let watch = async move {
        // Exit when the launching harness dies, so the server is never orphaned.
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if std::os::unix::process::parent_id() != parent {
                return;
            }
        }
    };
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
    let mut int =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).unwrap();
    let mut hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).unwrap();
    tokio::select! {
        r = listener.handle_forever() => { eprintln!("server stopped: {r:?}"); }
        _ = term.recv() => {}
        _ = int.recv() => {}
        _ = hup.recv() => {}
        _ = watch => {}
        _ = dump => {}
    }
    if let Some(path) = &stats_file {
        write_stats(path, &stats.to_json());
    }
    let _ = std::fs::remove_file(&ready);
}
