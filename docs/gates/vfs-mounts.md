# V.0 Mount mechanism study

Research only. Date: 2026-12-05. Backlog item V.0 in the [backlog](../superpowers/plans/2026-12-05-treepool-mvp-backlog.md). Design context: Track V and the four-part promotion gate in the [MVP design](../superpowers/specs/2026-12-05-treepool-mvp-design.md). Gate folder: [README](README.md).

Nothing was installed, downloaded, mounted, registered or reconfigured to produce this file. Local checks were read-only. Everything else is web reading and reasoning. This is evidence for the owner. It is not a decision. Decisions go in [docs/brief.md](../brief.md) after the owner answers the questions at the end.

## How to read the labels

- **[src: ID]** the claim comes from a source listed under Sources, which has a URL and retrieval date. Where a source is a user's forum post or a search-result summary rather than a vendor page, the source entry says so.
- **[local]** measured or read on this machine, read-only (see "This machine").
- **[inferred]** my reasoning from the sources, from general macOS and Git behavior, or from how Treepool would use the mount. Not confirmed by any source. Treat as a hypothesis for V.1 to test.
- **[unknown]** no source found. Stated so the gap is visible.

Method note: Apple's developer documentation pages for FSKit returned only their titles when fetched, so Apple-side facts below come from the local SDK headers [local] and from Apple Developer Forum threads (some replies are from Apple Developer Technical Support, some are from other developers). Web pages other than the local checks were read by research helper agents, and the quotes are as they reported them. Two pages could not be read: forum thread 798328 (HTTP 429) and the FUSE-T "FUSE T wiki" subpage (failed to load).

## Summary

| | FSKit (direct) | macFUSE kernel backend | macFUSE FSKit backend | NFS loopback |
|---|---|---|---|---|
| Where it runs | user-space app extension that Apple hosts [src: A1, L3] | kernel extension [src: M4] | FSKit extension plus macFUSE and libfuse3 [src: M1, M3] | user-space NFS server plus the built-in macOS NFS client [src: N1] |
| Install without lowering system protections | Plausible. Needs an entitlement, an app bundle and a user toggle in System Settings. Unconfirmed for Developer ID [inferred] | **No** on Apple Silicon by default. Needs Reduced Security and a Recovery boot [src: M4] | Yes per the vendor: no kernel extension, no Recovery step [src: M3]. Extension toggle may still be needed [src: M8] | Plausibly nothing to install [src: N4] [inferred] |
| Minimum macOS | 26.0 for non-block-device (URL) volumes [local] [src: A2]. 15.4 for the framework [local] | "macOS 12 or later" [src: M2] | 15.4 for local volumes, 26 for non-local [src: M1]. Read-only mounts on 26.4+ [src: M9] | Any macOS with `mount_nfs` [inferred] |
| Biggest risk | Maturity, performance, unknown crash behavior, entitlement path | Fails gate test 1 as published. Closed-source kernel extension. Commercial bundling needs permission [src: M5, M7] | Experimental. Slower than the kernel backend [src: M3]. Same limits as FSKit plus licensing | Hard-mount hangs if the server dies [src: L2]. Locks, xattrs and Spotlight semantics weak [inferred] |
| Measured first in V.1? | Second | Drop | Drop (reserve) | **First** |

## This machine

All read-only [local].

- `sw_vers`: macOS 26.6.2 (build 25G83). `uname -m`: arm64 (Apple Silicon, kernel Darwin 25.6.0). Xcode 26.6.
- SIP: `csrutil status` reports enabled.
- `systemextensionsctl list`: three network extensions only (Proton VPN OpenVPN and WireGuard, Tailscale). No file-system or kernel extensions.
- No macFUSE, no FUSE-T: `/Library/Filesystems` lists only Apple types; `/Library/Extensions` holds three unrelated `.kext` bundles (HighPoint, SoftRAID); `pkgutil --pkgs` matches no "fuse" package; no `mount_macfuse`.
- NFS tooling present: `/sbin/mount_nfs`, `/sbin/nfsd`, `/usr/bin/showmount`. Apple's `nfsd` is enabled as a service but not running. `/etc/nfs.conf` has no active settings.
- FSKit in the SDK: `FSKit.framework` headers exist (20 headers) in the Xcode 26.6 SDK. Availability macros: V1 = macOS 15.4, V2 = macOS 26.0, V2_4 = macOS 26.4 (`FSKitDefines.h`). `FSPathURLResource` and `FSGenericURLResource` are V2 (26.0). Operation protocols present: `FSVolumeOperations`, `FSVolumeOpenCloseOperations`, `FSVolumeReadWriteOperations`, `FSVolumeXattrOperations`, `FSVolumeAccessCheckOperations`, `FSVolumeRenameOperations`, `FSVolumePreallocateOperations`, `FSVolumeItemDeactivation`, `FSVolumePathConfOperations`. Volume properties include `caseFormat` (sensitive, insensitive, insensitive case-preserving) and `supportsHardLinks`. There is no protocol for byte-range or whole-file locks in this SDK.
- Apple ships FSKit modules itself: `/System/Library/ExtensionKit/Extensions/` holds `com.apple.fskit.exfat.appex`, `.ftp.appex` and `.msdos.appex`. The exfat module's extension point is `com.apple.fskit.fsmodule` and its entitlements include `com.apple.developer.fskit.fsmodule` and `com.apple.security.app-sandbox`.

Consequence: V.1 on this machine can only test macOS 26.6.x. Older and newer versions (including the macOS 27 beta that forum posters mention [src: A4]) cannot be tested here.

## The four promotion-gate tests

From the [design](../superpowers/specs/2026-12-05-treepool-mvp-design.md), all on the 10-worktree fixture:

1. Install path a developer can complete without disabling system protections, or explicit owner acceptance of the cost.
2. `git status`, a real build and an editor-style scan within agreed multiples of plain Git. Numbers chosen before the run.
3. Kill and restart the service during writes, renames and commits: no lost acknowledged edit, no empty-mount view, working offline export.
4. Full conformance: Git-visible results match plain Git at every lifecycle step, 20-cycle disk use returns toward baseline.

Test 4 is mostly about Treepool's own write layer and journal (V.2 to V.5), not the mount. The mount matters to it only through what semantics it exposes (rename atomicity, stat fields, mmap, locks, xattrs, case).

## What Git needs from a mount [inferred]

None of this comes from a source. It is general Git behavior and the checklist V.1 should turn into tests.

- Correct `lstat` and `readdir` at high rates. `git status` compares every tracked file's stat data (size, mtime, ctime, inode, mode, uid, gid) with the index. Unstable inode numbers, coarse mtimes or changing ctimes force rehashing of whole files and make `git status` slow.
- Atomic create-exclusive and rename: `index.lock` and `*.lock` files use `O_CREAT|O_EXCL` then `rename`. Object writes use temp files, then link or rename.
- Executable bit, symlinks, and reading and writing every permission mode the checkout contains.
- `mmap` for reading packfiles and the index. Writable `MAP_SHARED` mappings are used by some build tools and editors.
- `fsync` that really reaches the write layer, and `ftruncate`.
- Case sensitivity must match what the repo expects. APFS default is case-insensitive and case-preserving. A case-sensitive mount changes which repos check out cleanly, and a mismatch makes Git-visible results differ from the clone backend.
- Hard links are optional (Git falls back), but build tools and package managers sometimes use them.
- Optional accelerators: `core.fsmonitor` (FSEvents-based on macOS) and `core.untrackedCache`. Both depend on change notifications and directory mtimes behaving.

## FSKit (direct)

What it is: Apple's user-space file-system framework. A module is an app extension. Apple describes it as running in user space and compatible with Mac App Store distribution [src: A5 via search summary]. Added in macOS 15.4 [local]. Mounting a file system backed by a path or URL instead of a block device needs macOS 26.0 [local] [src: A2, user statement].

**Permissions and approvals**
- The module needs the `com.apple.developer.fskit.fsmodule` entitlement [local, seen on Apple's own exfat module]. Whether Apple grants it for Developer ID (non-App-Store) distribution is [unknown]. A forum summary says a paid Developer Program membership is needed to develop and locally test FSKit extensions, and the entitlement must be in the provisioning profile [src: A6, search summary only, thread not read].
- The user must enable the extension in System Settings > General > Login Items & Extensions > File System Extensions [src: M8]. A forum post says unattended enablement is not possible, for example in CI [src: A3, an unanswered developer question]. A search summary says enablement is per user [src: A7-search, not verified].
- Sandboxed apps cannot call `mount` [src: A1]. Apple's engineer asked for a bug report and said they are "actively looking at" a sandbox-friendly mount API [src: A1]. Treepool's Rust daemon is not sandboxed, so this should not apply, but only V.1 can confirm [inferred].
- Mounting: Apple's engineer says `/sbin/mount` is "the system's primary mounting interface" and calling it directly is fine [src: A1]. Whether a non-root user can mount a user-space FSKit volume on a directory they own is [unknown]. The exact `mount` invocation for a path resource is not in any source I could read [unknown].
- Extension discovery scans `/Applications`, `~/Applications` and `/Library/Filesystems`, per a developer's post that Apple's engineer did not dispute [src: A4]. A rebuilt extension can fail to register until the user toggles it off and on, or until `fskitd` is restarted [src: A4, user reports].

**Install steps and protections**: ship an app bundle with the extension, the user opens it, then approves the extension toggle [inferred from M8, A3, A4]. No Recovery boot, no SIP change, no kernel extension [inferred, because FSKit is user-space by design]. The toggle is a normal user approval, not a protection being disabled. Whether the owner counts it as acceptable for gate test 1 is the owner's call.

**Signing and notarization**: Apple requires the entitlement above. Whether a Developer ID build with notarization can carry it is [unknown]. Apple's engineer confirmed the FSKit entitlements exist for Mac App Store distribution [src: A6, search summary only].

**Minimum macOS**: 15.4 for FSKit and block-device volumes; 26.0 for URL and path resources [local]; 26.4 for some newer API [local, `FSKIT_API_AVAILABILITY_V2_4`]. This machine is 26.6.2 [local].

**Known limits**
- Locks: no lock operation exists in the SDK headers [local]. A forum thread lists byte-range locks and `flock` as absent, and Apple's reply to that list did not address locks [src: A2, the list is a developer's claim]. Treat locks as [unknown] until tested.
- xattrs: `FSVolumeXattrOperations` exists [local]. Apple's engineer pointed to it as the answer for xattrs [src: A2].
- Case sensitivity and hard links: volumes declare them (`caseFormat`, `supportsHardLinks`) [local].
- `mmap`: no source says anything [unknown]. Because FSKit goes through the normal vnode layer, mmap of read-only files probably works through ordinary reads, but writable shared mappings are unverified [inferred].
- Spotlight and FSEvents: no source [unknown]. Local volumes normally generate FSEvents at the VFS layer, so a mount's own writes may produce events [inferred].
- Apple's FUSE-gap replies: preallocation, access checks, seek-for-holes and reclaim have FSKit equivalents. `ioctl` "might" come later. `mknod` unaddressed [src: A2].
- Operations arrive over NSXPC on a serial queue [src: A4]. A serial queue is a throughput cap for ten busy agents [inferred].

**Stability and crash behavior**: no source describes what a mounted FSKit volume does when its extension process dies, hangs or is killed [unknown]. FSKit logs errors returned from a task and "terminates all activity in the container" [local, `FSTask.h`]. For Treepool, a dead extension probably means every agent's I/O fails or hangs at once [inferred]. Registration is fragile: developers report mount hangs on Apple Silicon macOS 26, extension lookups failing after rebuilds and "Failure to mount sometimes" [src: A4, A1]. Apple's engineer called LaunchServices failures "serious" and said they fix them [src: A4].

**Published performance**: one developer measured 100 to 150% CPU for FSKit against about 40% for macFUSE (kernel) on the same workload, and shelved the project [src: A1]. Apple's engineer said they "haven't done much to optimize" the read and write path and that performance "is not great" today, expecting it to improve [src: A1]. Apple's early tests of a C-callable fast path were "not great" [src: A2]. No `git status` figure was found anywhere [unknown].

**Maintenance**: Apple first-party, still gaining API (macOS 26.0, 26.4, and a macOS 27 beta exists [src: A4]). Apple staff said a FUSE layer on FSKit is "an excellent 3rd-party opportunity" [src: A2], which is what macFUSE and FUSE-T have since built.

**Gate tests it can plausibly meet**
1. Plausible, pending the Developer ID entitlement answer and the owner's view of the toggle.
2. Uncertain. Apple says the I/O path is unoptimized, and the serial queue is a concern. Stat-heavy work (`git status`) mainly hits lookup and getattr, which may fare better than bulk read and write [inferred].
3. Unknown. This is the biggest gap.
4. Depends on Treepool's write layer. FSKit gives enough operations (xattr, rename, preallocate, access) [local], but lock and mmap parity is unproven.

**V.1 must measure**: per-op latency for lookup, getattr, readdir, read; `git status` on 10 concurrent mounts; a build; an editor-style scan; CPU of the extension; kill the extension process mid-write and record what apps see, how long it hangs, whether the mount survives, and whether files appear empty; mmap read and write; `flock` and `fcntl` locks; xattrs; case behavior; FSEvents delivery; whether a non-root user can mount; how many prompts and manual steps the install needs; whether a Developer ID build works.

## macFUSE

Open-source status: since version 3.9 (2019) parts including the kernel extension are no longer open source [src: M5]. Latest release on the home page is 5.5.0, 2026-10-17; recent posts are 5.4.0 (2026-09-07), 5.3.x (June and July 2026), 5.2.0 (2026-04-09), 5.1.x (2025-10-30 and 2025-12-23) [src: M2]. The Troubleshooting page (edited 2026-11-09) mentions macFUSE 5.6.0 behavior, which I could not match to a release post [src: M8]. Frequent releases signal active maintenance. The copyright line names one person, so a single-maintainer risk is plausible [inferred].

**Licensing**: BSD-style terms, with condition 4: "Redistributions in binary form, bundled with commercial software, are not allowed without specific prior written permission. This includes the automated download or installation or both of the binary form in the context of commercial software." [src: M7]. "Commercial software" is not defined there. The wiki says bundling with commercial software needs a paid license [src: M5]. The installer does not include any FUSE file systems [src: M2]. If Treepool is ever sold, or even distributed alongside something sold, this matters. Treepool could instead ask users to install macFUSE themselves [inferred].

### macFUSE kernel backend

- **Install and approvals**: on Apple Silicon, third-party kernel extensions are off by default. The user must shut down, boot into Recovery, choose Reduced Security and enable "Allow user management of kernel extensions from identified developers", restart, then approve the macFUSE extension in System Settings. Approval is requested again "after installing a macFUSE update" [src: M4].
- **Fails gate test 1 as published.** Reduced Security is a lowered system protection. SIP itself stays on [src: M4, L1], but the owner's test says "without disabling system protections". This needs explicit owner acceptance or the backend is out [inferred].
- **Signing**: official releases are signed and notarized, compatible with Gatekeeper and SIP [src: M4].
- **Minimum macOS**: "macOS 12 or later" for 5.5.0 [src: M2]. Whether it still works on the newest macOS depends on Apple's continued kernel-extension support, which Apple has been narrowing [inferred].
- **Limits**: vendor says it "offers the best performance and full feature support" [src: M4]. `mmap` is unavailable with `direct_io` and the vendor warns of compatibility issues with high-level apps when it is on [src: M6]. Spotlight needs `allow_other` [src: M6]. xattr operations are supported [src: M10]. Remote advisory locking (`fcntl` and `flock`) arrived in 5.5.0, with timed locks unsupported [src: M9]. The FUSE-Features page still lists lock operations as unsupported and predates 5.5.0 [src: M10]. Case sensitivity is not documented in what I read [unknown].
- **Crash behavior**: the sources do not describe a dead FUSE server on a kernel mount [unknown]. 5.5.0 added a `daemon_timeout` option and disconnection of unresponsive servers, listed under the FSKit backend [src: M9]. From general experience, I expect I/O to return errors rather than hang, and the mount to stay until unmounted [inferred, unverified]. Either way an unmounted or erroring path gives agents an empty or failing tree.
- **Performance**: no `git status` figures found. Vendor claims best performance [src: M4]. A developer measured about 40% CPU versus 100 to 150% for FSKit on one workload [src: A1].
- **Gate tests**: 1 fails by default. 2 is the best candidate of the FUSE options on speed [inferred from M4, A1]. 3 unknown. 4 as for any mount.
- **V.1 should measure it only if the owner accepts Reduced Security.** Otherwise do not install it.

### macFUSE FSKit backend

- **What it is**: macFUSE can mount through FSKit with `-o backend=fskit`, using libfuse3. The kernel backend stays the default. macFUSE says it does "not require a kernel extension or any security configuration changes in Recovery Mode" for this backend [src: M1, M3, M4]. The 5.1.0 notes say to treat the option as experimental [src: M1].
- **Minimum macOS**: FSKit is "introduced in macOS 15.4". "Local" volumes work on 15.4 and later. "Non-local" (typically distributed file systems) needs macOS 26 [src: M1, M3]. A file system backed by a local directory is probably "non-local" in FSKit terms, so expect 26 [inferred]. Read-only mounts got support "on macOS 26.4 and later" in 5.5.0 [src: M9].
- **Install**: macFUSE's pkg installer. The installer needs the admin password [inferred]. The extension may need enabling in System Settings > General > Login Items & Extensions > File System Extensions [src: M8]. macFUSE 5.6.0 is said to register `macfuse.app` automatically during install [src: M8].
- **Limits**: "The FUSE notification API is not supported, yet."; "Most mount options previously handled by the kernel are not implemented, yet."; "I/O performance of FSKit volumes is not on par with volumes using the kernel extension backend." [src: M3]. 5.5.0 notes a data-corruption mitigation in FSKit on macOS 26 and 27 (empty `FUSE_READ` replies are rejected with `EIO`) and that on macOS 27 `close(2)` cannot report flush errors [src: M9]. Lock, mmap and xattr behavior on this backend is [unknown]. 5.5.0 added `FUSE_FALLOCATE` and a `FUSE_REMOVEXATTR` fix for it [src: M9].
- **Crash behavior**: `daemon_timeout` and disconnection of unresponsive servers exist [src: M9]. What agents see is [unknown].
- **Performance**: not on par with the kernel backend [src: M3]. No numbers.
- **Gate tests**: same as FSKit direct, minus the entitlement burden on Treepool (macFUSE ships the extension), plus the licensing condition above and an extra layer. 2 is likely worse than FSKit direct because every call crosses FUSE then FSKit [inferred].
- **Role**: reserve option if building a Swift FSKit module proves too costly. Not worth a V.1 slot first, because its limits are FSKit's limits and it adds a dependency [inferred].

## NFS loopback mount

What it is: Treepool's daemon speaks NFS (v3, or v4) on a loopback port. The macOS built-in NFS client mounts it with `mount_nfs` or `mount -t nfs`. No kernel extension, no system extension, no third-party installer [src: N1, N4]. Several projects work this way: rclone `serve nfs` (experimental since v1.65; "enable the mount command on recent macOS versions where installing FUSE is very cumbersome") [src: N1], `nfsserve` (Rust, NFSv3, BSD-3-Clause, "incomplete but very functional") [src: N3], hf-mount (NFS is its recommended macOS backend, "no root, no kernel extension") [src: N4], and FUSE-T (see below).

**Permissions and approvals**
- Apple's `mount_nfs` man page says "root permission is required to mount using resvport", which implies a mount without `resvport` does not need root [local, man page]. Documented working example: `mount_nfs -o nolocks,vers=3,tcp,rsize=131072,actimeo=120,port=11111,mountport=11111 localhost:/ demo` [src: N3]. rclone's: `mount -t nfs -o port=$PORT,mountport=$PORT,tcp $HOSTNAME:/ path/to/mountpoint` [src: N1]. Neither page says whether sudo is needed on macOS [src: N1, N3]. hf-mount says no root [src: N4]. Treat unprivileged mounting as [inferred, V.1 to confirm], including who must own the mount point.
- Apple's own `nfsd` setting `nfs.server.mount.require_resv_port` (default 1) is for Apple's server, not a third-party server on a high port [local, `nfs.conf` man page] [inferred].
- A macOS privacy prompt may appear: FUSE-T's README says "Operation not permitted" can occur unless "Network Volumes" is enabled in Privacy & Security > Files and Folders [src: F1]. hf-mount says VS Code needs Full Disk Access to open files in a mount [src: N4]. These are TCC approvals, not protection changes, but the owner should count the clicks [inferred].
- Security: the NFS server has no authentication, so any local client can connect; bind to loopback only [src: N1]. Any local user process can mount or read it [inferred]. Treepool would need to limit this (random high port, export checks, file-handle secrecy) [inferred].

**Install steps**: none beyond the Treepool daemon itself [inferred from N4]. Fully scriptable and CI-friendly, unlike FSKit [inferred from A3].

**Signing and notarization**: none for a mount. The server is an ordinary signed binary [inferred]. No entitlement.

**Minimum macOS**: no documented minimum. The NFS client has been in macOS for decades [inferred]. Works on this machine's client, whose `mount_nfs` supports `vers=` 2 to 4 [local].

**Known limits**
- Locks: `nolocks` returns `ENOTSUP` for lock calls; `locallocks` handles locks locally on the client with no server awareness [local, man page]. For Treepool's single client per path, `locallocks` may be enough [inferred]. FUSE-T claims NFSv4 gives better lock support, and its README says locks are "Work in progress" and "currently bypassing FUSE calls" [src: F1, N8-search].
- xattrs: NFSv3 has no xattrs. Apple's man page says `ls -l` style performance "may not be helped much when the file system does not natively support extended attributes" [local]. FUSE-T claims NFSv4 for xattr support [src: N8-search]. Whether the macOS NFS client fakes xattrs with `._` files is [unknown].
- Attribute cache: default minimum 5 s and maximum 60 s [local, man page]. `noac` or `actimeo=0` disables caching but costs a round trip per `stat`. Because Treepool's server is the only writer, a long cache is mostly safe for `git status` speed, but a second writer (an out-of-band `export` or reclaim) could be missed [inferred].
- Directory reads: `rdirplus` (READDIRPLUS) is on by default, which helps `git status` [local, man page]. `nfsserve` implements READDIRPLUS [src: N3].
- Hard links: `nfsserve` does not support link creation [src: N3]. rclone does not mention hard links [src: N1].
- `mmap`: unsourced. The NFS client supports mmap through the page cache in practice [inferred]. Coherence with the write layer is untested.
- Case sensitivity: depends on what the server reports. Unsourced [unknown].
- Spotlight: network mounts are not indexed by default [inferred]. Probably acceptable, even useful (agents' worktrees do not need to be indexed). Unverified.
- FSEvents: the client likely sees events for writes made through the same mount, but not for server-side changes [inferred]. Anything that depends on `core.fsmonitor` is suspect [inferred].
- Staleness: rclone's handle cache is in memory by default, so a server restart gives clients "stale handle errors". The on-disk handle cache lets the server "be restarted at will without affecting the connected clients" [src: N1]. Treepool's journal would need stable file handles across restarts [inferred].
- Writes: "Modifying files through the NFS protocol requires VFS caching" in rclone (a rclone design point, not an NFS limit) [src: N1].

**Stability and crash behavior**: Apple's man page: "If the server becomes unresponsive while an NFS file system is mounted, any new or outstanding file operations on that file system will hang uninterruptibly until the server comes back (or that NFS file system is forcibly unmounted)." `-o intr` makes calls interruptible; `-o soft` makes them fail instead [local, man page]. So by default a dead Treepool daemon freezes every agent's I/O on all mounts, with the mount still present. It does not produce an empty tree, and it recovers if the daemon returns with the same handles [inferred]. That fits gate test 3's "no empty-mount view" better than a mount that vanishes. With `soft`, calls return errors after retries and risk short writes the app may not check [inferred]. Forcible unmount leaves the empty directory underneath [inferred]. FUSE-T's design, where the mount disappears when its file-system process dies ("it also unmounts the folder"), is the opposite and risks an empty-mount view [src: F1] [inferred]. Whether a custom server avoids that depends on whether Treepool unmounts on exit. It should not.

**Published performance**: none for `git status`. rclone and `nfsserve` publish no numbers [src: N1, N3]. `nfsserve` lists "many many perf optimizations" as TODO [src: N3]. An OSNews commenter called the NFS-client-plus-TCP-plus-emulation stack a hack and suggested testing with many small files, which is the `git status` pattern [src: N5, search summary only]. FUSE-T claims "good performance" without numbers [src: F1]. So the stat-heavy NFS number is entirely unmeasured [unknown]. Loopback NFS adds a TCP hop and XDR encode and decode per call, but attribute caching and READDIRPLUS can cut round trips below what a FUSE-style per-call model needs [inferred].

**Maintenance**: depends on what Treepool builds on. `nfsserve` is BSD-3, now under the huggingface organization, labeled incomplete [src: N3]. rclone's NFS server is Go and experimental [src: N1]. Treepool would likely own a thin NFS server layer on top of its Rust core. The NFS protocol and the macOS client are stable [inferred], which is the main appeal, but Apple's NFS client has quirks only V.1 can show.

### FUSE-T (a variant, not a separate recommendation)

FUSE-T is a kext-less FUSE implementation that serves NFS v4 locally (it also lists SMB3 and an FSKit backend; the default is NFS) [src: F1]. Install is `brew` or a pkg; admin and approval requirements are not stated [src: F1]. License and latest release date could not be read [unknown]. Limits: locks work in progress, ioctl, bmap and fallocate unsupported, notifications unsupported on NFS and FSKit, access and modification times cannot be set separately [src: F1]. It is a bridge for existing FUSE file systems, and the project's own FAQ calls it "useless for an end user unless you install another package that depends on it" [src: F2]. For Treepool, which would write its own server, a direct NFS server removes a dependency, so FUSE-T is not on the list to measure [inferred].

## Which gate tests each mechanism can plausibly meet

| Test | FSKit direct | macFUSE kernel | macFUSE FSKit | NFS loopback |
|---|---|---|---|---|
| 1 Install, no protections lowered | Plausible; entitlement route and per-user toggle unconfirmed | Fails unless owner accepts Reduced Security | Plausible; adds macFUSE install and licensing | Best: no install |
| 2 Speed multiples | Uncertain; Apple says unoptimized | Best of the FUSE-style options on vendor claim | Likely worse than FSKit direct | Unknown; attribute cache and READDIRPLUS help stat-heavy work |
| 3 Kill and restart, no empty view | Unknown | Unknown; probably errors | Unknown; `daemon_timeout` exists | Hang, then recovery, if handles are stable; mount stays visible |
| 4 Conformance | Needs lock and mmap parity checks | Fullest feature set per vendor | Same as FSKit | Weakest semantics (locks, xattr, hard links), but Treepool's own layer must pass |

All of this is [inferred] from the sourced facts above, not measured.

## What V.1 should measure, per mechanism

Common to all, on this machine, at macOS 26.6.2, 10 mounts of one pinned tree, against plain Git on a clone-backend copy:

- Setup: steps, prompts, admin passwords, reboots, time. This is test 1 evidence.
- Speed: `git status` cold and warm, one and ten at once; a real build (S6 from the backlog); an editor-style scan (`rg` plus `find` plus `stat`); server CPU and memory. Targets must be set before the run.
- Semantics: `mmap` read and writable shared mapping; `flock` and `fcntl` locks; xattrs (`com.apple.quarantine`, `com.apple.provenance`); case behavior and Unicode normalization; rename atomicity and `O_EXCL` create (Git lockfiles); symlinks; mode bits; hard links; `st_ino` stability; mtime and ctime resolution; `fsync`.
- Watchers: FSEvents delivery for writes through the mount, `core.fsmonitor` behavior, Spotlight (`mdutil -s`).
- Death: kill the server (and, for FSKit, the extension host) during writes, renames and commits. Record what each op returns, how long it blocks, whether the mount persists, whether any path looks empty, and whether restart restores access. Record whether `umount` or force unmount is needed.
- Export: offline export works with the service down.

Mechanism-specific:
- FSKit direct: can a non-root user mount; Developer ID entitlement result; the serial queue ceiling; behavior across two logged-in users.
- NFS loopback: `soft` versus `hard` versus `intr` on server death; stable file-handle scheme across restart; `locallocks` versus `nolocks`; `actimeo` setting versus staleness; unprivileged mount and mount-point ownership; local-process access control on the server port.

V.1 involves mounting, so it needs the owner's go-ahead (see questions). Installing an FSKit extension also needs separate explicit approval [S58 in [sources](../sources.md)].

## Recommendation

**Measure NFS loopback first.** It is the only mechanism that clears gate test 1 with nothing to install, so V.1 can run on a developer machine with no approvals beyond a possible privacy prompt. It can be built on the existing Rust core with an NFS server library, and it needs no entitlement. Its likely weak points (locks, xattrs, hard links, FSEvents) can be measured in the first sprint and each has a documented mount option or a fallback. Its crash mode (hang then recover) matches gate test 3 better than a vanishing mount.

**Measure FSKit direct second, only if NFS clears the semantics tests but fails test 2 or 3, or if the owner wants the long-term Apple-native path.** It is the strategic target because Apple is investing in it, but today it has the most unknowns: Developer ID entitlement path, crash behavior, performance Apple calls "not great", and a manual per-user toggle that CI cannot do [src: A1, A3]. It costs a Swift extension, a Developer Program account and an app bundle.

**Drop the macFUSE kernel backend.** It fails test 1 as published (Reduced Security and a Recovery boot on Apple Silicon [src: M4]), relies on a closed-source kernel extension [src: M5], carries a bundling restriction [src: M7], and adds nothing the other paths lack except speed. Revive it only if the owner accepts Reduced Security and NFS and FSKit both fail speed.

**Park the macFUSE FSKit backend as reserve.** Its limits are FSKit's limits plus macFUSE's licensing and experimental status [src: M1, M3, M7]. Only build it if writing the FSKit module directly turns out to be the blocker.

**Do not measure FUSE-T**, for the reason given in its section.

These are inferences from the evidence above. The owner decides.

## Questions only the owner can answer

1. Would you accept Reduced Security (Recovery boot, user-managed kernel extensions) as the install cost of the macFUSE kernel backend? Default assumption here is no, which drops it.
2. Do you count a one-time System Settings toggle (FSKit extension) or a privacy prompt (Network Volumes, Files and Folders) as "not disabling system protections" for gate test 1?
3. What is the minimum macOS Treepool supports? FSKit with path resources needs 26.0, and some newer features 26.4. This machine can only test 26.6.2.
4. Is there a paid Apple Developer Program account to use for FSKit entitlements and signing, and do you intend Developer ID or Mac App Store distribution?
5. Will Treepool be sold, or shipped inside something sold? macFUSE's license restricts bundling with commercial software [src: M7].
6. Do you approve V.1 mounting things? A loopback NFS mount in disposable directories needs no install. An FSKit extension or macFUSE install needs separate explicit approval [S58].
7. Is a local TCP listener on loopback acceptable for the daemon, given that it needs access control?
8. What numbers define gate test 2? The multiples of plain Git for `git status`, the build and the editor scan must be chosen before the run.
9. On server death, which failure is acceptable to agents: hang until restart (NFS default), or errors after a timeout (`soft`)? Gate test 3 forbids an empty-mount view but does not say which.
10. Which case behavior should the mount present: case-insensitive and case-preserving like default APFS, or case-sensitive?
11. Should macOS versions other than this machine's (older macOS, the macOS 27 beta) be in V.1 scope, and is there another machine to test on?

## Gaps this study could not close

- Whether Apple grants the FSKit entitlement for Developer ID distribution.
- What a mounted FSKit volume does when its extension dies.
- Whether a non-root user can mount a user-space FSKit volume, and the exact `mount` call.
- Whether macOS unprivileged NFS loopback mount works without any prompt on 26.6.2 (implied by the man page, untested).
- Any `git status` benchmark on any of these mechanisms.
- `mmap`, lock and Spotlight behavior on FSKit and the macFUSE FSKit backend.
- The FUSE-T license and latest release date; the macFUSE 5.6.0 release status.

## Sources

Retrieved 2026-12-05 unless noted. IDs here are local to this file for the orchestrator to fold into the register.

**macFUSE**
- M1: macFUSE 5.1.0 release notes, 2025-10-30. https://macfuse.github.io/2025/10/30/macfuse-5.1.0.html
- M2: macFUSE home page (version list, 5.5.0 requirement). https://macfuse.github.io
- M3: macFUSE wiki, FUSE Backends (edited 2026-10-19). https://github.com/macfuse/macfuse/wiki/FUSE-Backends
- M4: macFUSE wiki, Getting Started (edited 2026-02-17). https://github.com/macfuse/macfuse/wiki/Getting-Started
- M5: macFUSE wiki, Open Source Status (edited 2025-07-10). https://github.com/macfuse/macfuse/wiki/Open-Source-Status
- M6: macFUSE wiki, Mount Options (edited 2024-12-03, written for the kernel era). https://github.com/macfuse/macfuse/wiki/Mount-Options
- M7: macFUSE LICENSE.txt. https://raw.githubusercontent.com/macfuse/macfuse/release/macfuse/LICENSE.txt
- M8: macFUSE wiki, Troubleshooting (edited 2026-11-09). https://github.com/macfuse/macfuse/wiki/Troubleshooting
- M9: macFUSE 5.5.0 release notes, 2026-10-17. https://macfuse.github.io/2026/10/17/macfuse-5.5.0.html
- M10: macFUSE wiki, FUSE Features (edited 2025-03-08, stale on locks). https://github.com/macfuse/macfuse/wiki/FUSE-Features

**Apple FSKit**
- A1: Apple Developer Forums, "Mounting FSKit with FSPathURLResource programatically in MacOS 26", with replies from Apple DTS, Sep 2025. https://developer.apple.com/forums/thread/799283
- A2: Apple Developer Forums, "FUSE compat surface plans?", Jun to Oct 2026, a developer's list of missing operations with Apple replies. https://developer.apple.com/forums/thread/831338
- A3: Apple Developer Forums, "FSKit and CI Automation for Filesystem Development", Jul 2026, unanswered. https://developer.apple.com/forums/thread/838060
- A4: Apple Developer Forums, "Failure to mount an FSKit volume *sometimes*", Oct 2025 to Jul 2026. https://developer.apple.com/forums/thread/804432
- A5: Apple FSKit documentation overview. Page body did not render when fetched, so used only through a search-result summary describing it as a user-space file-system framework delivered as an app extension. https://developer.apple.com/documentation/fskit
- A6: Apple Developer Forums, "FSKit entitlements, sandboxed mounting and unmounting for Mac App Store distribution". Search-result summary only; page not read. https://developer.apple.com/forums/thread/860680
- A7-search: Apple Developer Forums, "FSKit volume mount fails with 'Permission denied'". Fetch returned HTTP 429, not read. Only the title and a search summary (per-user enablement, `mount -F -t` failure) were seen. https://developer.apple.com/forums/thread/798328
- L1 to L5, local read-only checks on this machine, 2026-12-05: L1 `sw_vers`, `uname -m`, `csrutil status`, `systemextensionsctl list`, `pkgutil --pkgs`; L2 `man mount_nfs`; L3 FSKit headers under the Xcode 26.6 SDK `MacOSX.sdk/System/Library/Frameworks/FSKit.framework/Headers`; L4 `/System/Library/ExtensionKit/Extensions/com.apple.fskit.exfat.appex` Info.plist and `codesign -d --entitlements`; L5 `man nfs.conf`, `/etc/nfs.conf`, `/Library/Filesystems`, `/Library/Extensions`. Cited in the text as [local].

**NFS loopback and FUSE-T**
- N1: rclone `serve nfs` documentation. https://rclone.org/commands/rclone_serve_nfs/
- N2: rclone forum, "Mounting on macOS using NFS is now on master", Oct 2023. https://forum.rclone.org/t/mounting-on-macos-using-nfs-is-now-on-master/42194
- N3: `nfsserve` README (Rust NFSv3 server, fetched from the repository now under huggingface). https://github.com/huggingface/nfsserve
- N4: hf-mount README. https://github.com/huggingface/hf-mount
- N5: OSNews, "userspace fuse for macos". Search-result summary only; page not read. https://www.osnews.com/story/135263/userspace-fuse-for-macos/
- N8-search: FUSE-T project description of NFSv4 for xattrs and locks, from a search-result summary of the project page. https://github.com/macos-fuse-t/fuse-t
- F1: FUSE-T README. https://github.com/macos-fuse-t/fuse-t
- F2: FUSE-T wiki home (edited 2026-04-02). https://github.com/macos-fuse-t/fuse-t/wiki
