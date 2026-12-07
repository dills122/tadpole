# V.1 run summary (full, status: ok)

Targets are fixed in docs/gates/vfs-v1-targets.md and were not changed (scan: the owner's 250 ms floor, docs/brief.md). Soft mounts were used; the production decision is a hard mount (measured in V.3). Every number below is measured on this machine unless marked otherwise.

Setup: macos 26.6.2 (25G83), arch arm64, git git version 2.50.1 (Apple Git-155), rustc rustc 1.97.1 (8bab26f4f 2026-07-14), cargo cargo 1.97.1 (c980f4866 2026-06-30), python 3.14.6, mount_nfs /sbin/mount_nfs (system), nfsserve 0.11.0 (BSD-3-Clause), vendored fork vfs/vendor/nfsserve, toolchain_pin 1.97.1. Fixture commit 259d3e91de61, 4324 tracked files, 34756633 bytes.
Provenance: revision 15f13ad05582, tpvfs ab8a271f5838, tp-scan 6ee720c182b2, harness ulimit -n [256, 9223372036854775807], server nofile (before, after, hard) 256,10240,9223372036854775807, isolated HOME $TMPDIR/tpv1-run.UADa7m/home, mount options `ro,vers=3,tcp,soft,timeo=50,retrans=3,locallocks,port={p},mountport={p}`.

Preflight: **PASS**; plain single-view status [0.139, 0.118, 0.053] s, NFS status 1 and 2 [1.413, 0.053] s. Projection: {'parts': {'status': 37.6, 'scan': 106.7, 'build': 301.5}, 'total': 445.8, 'remaining_budget_s': 890.6, 'single_view_s': {'scan/nfs': 0.197, 'scan/plain': 0.288, 'build/nfs': 1.098, 'build/plain': 1.414, 'status/nfs': 0.053, 'status/plain': 0.118}}

| Workload | Mode | Trials plain/NFS | Plain median (min-max) s | NFS median (min-max) s | Ratio | Ratio range | Limit | Within limit |
|---|---|---|---|---|---|---|---|---|
| status | S | 9/9 of 9 | 0.755 (0.628-0.870) | 0.773 (0.670-1.001) | 1.02x | 0.77 to 1.59 | 1.133 s | yes |
| status | C | 9/9 of 9 | 0.163 (0.133-0.330) | 0.192 (0.147-0.267) | 1.18x | 0.45 to 2.01 | 0.244 s | yes |
| scan | S | 9/9 of 9 | 2.739 (2.443-3.114) | 2.997 (2.333-7.087) | 1.09x | 0.75 to 2.90 | 4.108 s | yes |
| scan | C | 9/9 of 9 | 1.463 (1.180-1.541) | 1.655 (1.187-2.928) | 1.13x | 0.77 to 2.48 | 2.195 s | yes |
| build | S | 5/5 of 5 | 10.625 (10.074-11.922) | 11.483 (10.329-13.026) | 1.08x | 0.87 to 1.29 | 13.812 s | yes |
| build | C | 5/5 of 5 | 2.669 (2.268-3.117) | 2.703 (2.050-3.362) | 1.01x | 0.66 to 1.48 | 3.470 s | yes |

## Result per target

- status: **MET** (limit 1.5x, owner). A target is met only if both the sequential (S) and concurrent (C) medians are within the limit over the full set of trials and no trial failed. INCOMPLETE means the run stopped before every trial ran.
- scan: **MET** (limit 1.5x, owner: 1.5x with a 250 ms floor, max(1.5 x plain, plain + 250 ms)). A target is met only if both the sequential (S) and concurrent (C) medians are within the limit over the full set of trials and no trial failed. INCOMPLETE means the run stopped before every trial ran.
- build: **MET** (limit 1.3x, owner). A target is met only if both the sequential (S) and concurrent (C) medians are within the limit over the full set of trials and no trial failed. INCOMPLETE means the run stopped before every trial ran.

Plain-language result: status met; scan met; build met. Targets were not tuned. A miss is a result.
Decision-rule inputs (the orchestrator applies the rule): all three met in both modes: yes; failures recorded: 0; telemetry complete: yes.

Mount time per view: median 0.0209 s, each [0.035, 0.0209, 0.0191, 0.0219, 0.0201, 0.0198, 0.0208, 0.0214, 0.0429, 0.0195]. Unmount each: [0.0262, 0.0289, 0.0267, 0.0302, 0.0317, 0.0333, 0.0301, 0.0267, 0.1215, 0.0302].

## Server and client cost per NFS trial pass (measured)

Server CPU is the tpvfs process (rusage, from synchronous snapshots at pass boundaries). Client CPU is the CPU of the child tools (git, tp-scan, cargo) and is measured the same way in both arms. Kernel NFS client time is not attributed to anyone.
- status/S: server CPU s per pass 0.0-0.0; RPCs per pass at dispatch 10-19; nfsstat Requests delta per pass 10-19; server peak RSS 20.7 MB; client CPU s per pass {'plain': [0.52, 0.48, 0.47, 0.53, 0.5, 0.49, 0.52, 0.48, 0.47], 'nfs': [0.69, 0.81, 0.79, 0.68, 0.92, 0.85, 0.72, 0.75, 0.85]}; first pass: {'plain': 1.401, 'nfs': 19.745}
- status/C: server CPU s per pass 0.0-0.0; RPCs per pass at dispatch 10-20; nfsstat Requests delta per pass 10-20; server peak RSS 20.7 MB; client CPU s per pass {'plain': [0.47, 0.52, 0.5, 0.5, 0.45, 0.47, 0.57, 0.47, 0.55], 'nfs': [0.6, 0.58, 0.59, 0.57, 0.55, 0.56, 0.62, 0.58, 0.63]}; first pass: {'plain': 0.255, 'nfs': 0.264}
- scan/S: server CPU s per pass 0.01-0.89; RPCs per pass at dispatch 35-30315; nfsstat Requests delta per pass 35-30315; server peak RSS 20.8 MB; client CPU s per pass {'plain': [2.35, 2.37, 2.22, 2.28, 2.2, 2.22, 2.4, 2.26, 2.24], 'nfs': [2.22, 2.21, 3.29, 2.53, 2.29, 2.09, 2.06, 2.29, 2.25]}; first pass: {'plain': 2.357, 'nfs': 2.687}
- scan/C: server CPU s per pass 0.01-0.47; RPCs per pass at dispatch 116-15984; nfsstat Requests delta per pass 116-15984; server peak RSS 20.8 MB; client CPU s per pass {'plain': [7.51, 7.41, 6.94, 5.59, 7.66, 7.41, 5.84, 7.06, 6.67], 'nfs': [5.57, 3.49, 6.35, 5.23, 4.56, 5.63, 4.44, 4.1, 5.62]}; first pass: {'plain': 1.429, 'nfs': 2.614}
- build/S: server CPU s per pass 0.0-0.26; RPCs per pass at dispatch 30-6100; nfsstat Requests delta per pass 30-6100; server peak RSS 20.8 MB; client CPU s per pass {'plain': [11.41, 10.78, 10.59, 9.94, 10.0], 'nfs': [11.37, 11.11, 10.52, 9.85, 9.75]}; first pass: {'plain': 11.695, 'nfs': 12.412}
- build/C: server CPU s per pass 0.0-0.15; RPCs per pass at dispatch 20-6092; nfsstat Requests delta per pass 20-6092; server peak RSS 20.9 MB; client CPU s per pass {'plain': [10.94, 10.99, 10.55, 10.52, 10.59], 'nfs': [10.97, 10.62, 10.85, 10.74, 10.52]}; first pass: {'plain': 4.145, 'nfs': 3.671}
- check_info/S: server CPU s per pass 0.0-0.13; RPCs per pass at dispatch 20-5363; nfsstat Requests delta per pass 20-5363; server peak RSS 20.9 MB; client CPU s per pass {'plain': [2.3, 2.16, 2.21], 'nfs': [2.3, 2.35, 2.15]}; first pass: {'plain': 3.068, 'nfs': 3.079}

## Informational arms (ungated, no baseline)

- cold_client_status: {'seconds': 1.865, 'client_cpu_s': 2.17, 'nfsstat': {'rpc.Getattr': 48, 'rpc.Lookup': 43760, 'rpc.Read': 20, 'rpc.RdirPlus': 460, 'rpc.Access': 490, 'rpc.Fsstat': 22, 'info.Requests': 44800}, 'server': {'rusage_user_s': 0.446, 'rusage_system_s': 0.81, 'maxrss_mb': 21.4, 'seq': [123, 124], 'rpc': {'getattr': {'count': 48, 'mean_us': 2.1}, 'lookup': {'count': 43760, 'mean_us': 2.9}, 'access': {'count': 490, 'mean_us': 2.4}, 'read': {'count': 20, 'mean_us': 10.0}, 'readdirplus': {'count': 460, 'mean_us': 66.5}, 'fsstat': {'count': 22, 'mean_us': 4.5}}, 'handler': {'lookup': {'count': 43760, 'mean_us': 0.39}, 'getattr': {'count': 88550, 'mean_us': 0.39}, 'read': {'count': 20, 'mean_us': 5.0}, 'readdir': {'count': 460, 'mean_us': 25.0}}, 'errors': {'lookup:NFS3ERR_NOENT': 10}, 'fd_open_failures': 0, 'fd_cache_clears': 0, 'fd_budget_refusals': 0}, 'note': 'informational, ungated, NFS arm only, mode S'}
- cold_client_scan: {'seconds': 8.413, 'client_cpu_s': 3.25, 'nfsstat': {'rpc.Readlink': 100, 'rpc.Read': 43130, 'rpc.Access': 43230, 'rpc.Fsstat': 103, 'info.Requests': 86563}, 'server': {'rusage_user_s': 0.948, 'rusage_system_s': 2.479, 'maxrss_mb': 21.5, 'seq': [125, 126], 'rpc': {'access': {'count': 43230, 'mean_us': 1.5}, 'readlink': {'count': 100, 'mean_us': 7.0}, 'read': {'count': 43130, 'mean_us': 38.4}, 'fsstat': {'count': 103, 'mean_us': 3.9}}, 'handler': {'getattr': {'count': 86563, 'mean_us': 0.34}, 'read': {'count': 43130, 'mean_us': 36.08}, 'readlink': {'count': 100, 'mean_us': 5.0}}, 'errors': {}, 'fd_open_failures': 0, 'fd_cache_clears': 0, 'fd_budget_refusals': 0}, 'note': 'informational, ungated, NFS arm only, mode S'}
- after_idle_status: {'seconds': 2.103, 'client_cpu_s': 1.43, 'nfsstat': {'rpc.Getattr': 43703, 'rpc.RdirPlus': 460, 'rpc.Access': 530, 'rpc.Fsstat': 16, 'info.Requests': 44709}, 'server': {'rusage_user_s': 0.33, 'rusage_system_s': 0.644, 'maxrss_mb': 21.5, 'seq': [127, 128], 'rpc': {'getattr': {'count': 43703, 'mean_us': 1.3}, 'access': {'count': 530, 'mean_us': 2.1}, 'readdirplus': {'count': 460, 'mean_us': 71.7}, 'fsstat': {'count': 16, 'mean_us': 6.3}}, 'handler': {'getattr': {'count': 44709, 'mean_us': 0.47}, 'readdir': {'count': 460, 'mean_us': 28.04}}, 'errors': {}, 'fd_open_failures': 0, 'fd_cache_clears': 0, 'fd_budget_refusals': 0}, 'note': 'informational, ungated, NFS arm only, mode S'}
- after_idle_scan: {'seconds': 4.619, 'client_cpu_s': 3.06, 'nfsstat': {'rpc.Getattr': 10, 'rpc.RdirPlus': 460, 'rpc.Access': 43690, 'rpc.Fsstat': 52, 'info.Requests': 44212}, 'server': {'rusage_user_s': 0.421, 'rusage_system_s': 0.518, 'maxrss_mb': 21.5, 'seq': [129, 130], 'rpc': {'getattr': {'count': 10, 'mean_us': 10.0}, 'access': {'count': 43690, 'mean_us': 1.2}, 'readdirplus': {'count': 460, 'mean_us': 70.0}, 'fsstat': {'count': 52, 'mean_us': 1.9}}, 'handler': {'getattr': {'count': 44212, 'mean_us': 0.47}, 'readdir': {'count': 460, 'mean_us': 28.26}}, 'errors': {}, 'fd_open_failures': 0, 'fd_cache_clears': 0, 'fd_budget_refusals': 0}, 'note': 'informational, ungated, NFS arm only, mode S'}
- check_info (informational): S plain [3.156, 2.931, 2.728] NFS [2.997, 3.604, 2.91]

## Semantic probes (raw)

- listing_equal: True
- listing_only_in_src: []
- listing_only_in_mount: []
- modes: {'m0644': 'same', 'm0755': 'same', 'm0600': 'same', 'm0444': 'same', 'm0000': 'same', 'a.txt': 'same', 'sub': 'same', 'empty': 'same', 'one': 'same'}
- times_a_txt_src_vs_mount: {'blocks': (8, 1)}
- mtime_ns_on_mount: 1700000123000000000
- exec_bit_runs_script: EXC PermissionError: [Errno 13] Permission denied: '$TMPDIR/tpv1-run.UADa7m/mnt-probe/exec.sh'
- read_m0000_mount: errno 13 (Permission denied)
- read_m0000_src: errno 13 (Permission denied)
- read_m0600: m0600
- symlink_readlinks_src_vs_mount: {'link_rel': ('a.txt', 'a.txt'), 'link_abs': ('$TMPDIR/tpv1-run.UADa7m/probesrc/a.txt', '$TMPDIR/tpv1-run.UADa7m/probesrc/a.txt'), 'link_dangling': ('nowhere', 'nowhere'), 'link_dir': ('sub', 'sub')}
- symlink_follow_rel: hello

- symlink_follow_abs_leaves_mount: hello

- symlink_dangling_open: errno 2 (No such file or directory)
- symlink_dir_listing: ['inner']
- hardlink_nlink_and_same_ino: (2, True)
- case_lookup_A.TXT_mount: ok
- case_lookup_A.TXT_src: ok
- case_listing_preserves: ['a.txt']
- case_create_variant: errno 17 (File exists)
- unicode_names_listed: ['café_nfc.txt', 'nfd_é.txt']
- unicode_nfc_looked_up_as_nfd_mount: ok
- unicode_nfc_looked_up_as_nfd_src: ok
- unicode_nfd_looked_up_as_nfc_mount: ok
- long_name_255: long
- empty_file: (0, b'')
- big_file_hash_equal: True
- sparse_5GiB_tail_read: (5368709120, b'END-OF-SPARSE!!\n')
- mmap_read: True
- flock_shared: ok
- fcntl_lock_shared: ok
- xattr_list_src: EXC AttributeError: module 'os' has no attribute 'listxattr'
- xattr_list_mount: EXC AttributeError: module 'os' has no attribute 'listxattr'
- statvfs: {'f_bsize': 1048576, 'f_blocks': 2147483648, 'f_files': 1073741824}
- ino_stable_two_stats: True
- ino_same_as_src: False
- ro_create: errno 30 (Read-only file system)
- ro_write_existing: errno 30 (Read-only file system)
- ro_unlink: errno 30 (Read-only file system)
- ro_rename: errno 30 (Read-only file system)
- ro_mkdir: errno 30 (Read-only file system)
- ro_chmod: errno 30 (Read-only file system)
- ro_truncate: errno 30 (Read-only file system)
- ro_symlink: errno 30 (Read-only file system)
- ro_hardlink: errno 30 (Read-only file system)
- source_untouched: True
- wrong_token_mount: refused: mount_nfs: can't mount /00000000000000000000000000000000/probe from 127.0.0.1 onto $TMPDIR/tpv1-run.UADa7m/mnt-
- listener_addresses: ['COMMAND   PID    USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME', 'tpvfs   98702 USER    9u  IPv4 0x8a3bd9a8ed48357a      0t0  TCP 127.0.0.1:65040 (LISTEN)', 'tpvfs   98702 USER   10u  IPv4 0x2bcc3b5b7d36182c      0t0  TCP 127.0.0.1:65040->127.0.0.1:49503 (ESTABLISHED)', 'tpvfs   98702 USER   12u  IPv4 0x201967baada07d77      0t0  TCP 127.0.0.1:65040->127.0.0.1:49504 (ESTABLISHED)', 'tpvfs   98702 USER   13u  IPv4 0xd58abd839efbe220      0t0  TCP 127.0.0.1:65040->127.0.0.1:49505 (ESTABLISHED)', 'tpvfs   98702 USER   14u  IPv4 0xca64d7772f3acef1      0t0  TCP 127.0.0.1:65040->127.0.0.1:49506 (ESTABLISHED)', 'tpvfs   98702 USER   15u  IPv4 0x24ef868bbacd73f4      0t0  TCP 127.0.0.1:65040->127.0.0.1:49507 (ESTABLISHED)', 'tpvfs   98702 USER   16u  IPv4 0x6a911d63bfa5bd0c      0t0  TCP 127.0.0.1:65040->127.0.0.1:49508 (ESTABLISHED)', 'tpvfs   98702 USER   17u  IPv4 0x71a34c015be2d3cc      0t0  TCP 127.0.0.1:65040->127.0.0.1:49509 (ESTABLISHED)', 'tpvfs   98702 USER   18u  IPv4 0x80616477a33e7dad      0t0  TCP 127.0.0.1:65040->127.0.0.1:49510 (ESTABLISHED)', 'tpvfs   98702 USER   19u  IPv4 0xf45a68b413e43af0      0t0  TCP 127.0.0.1:65040->127.0.0.1:49511 (ESTABLISHED)', 'tpvfs   98702 USER   20u  IPv4 0xedb8dddaf1691e3f      0t0  TCP 127.0.0.1:65040->127.0.0.1:49512 (ESTABLISHED)', 'tpvfs   98702 USER  191u  IPv4 0x1ae07ffc1f47484c      0t0  TCP 127.0.0.1:65040->127.0.0.1:49695 (ESTABLISHED)']

## Failures (0)


Cleanup: {'ok': True, 'mounts_left': []}
