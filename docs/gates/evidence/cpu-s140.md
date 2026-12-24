# CPU-S140: background CPU after the visible-only refresh

2026-12-23 · worker session treepool-626 · [S140](../../sources.md), [brief](../../brief.md#2026-12-23-owner-decisions-visible-only-refresh-and-command-line-freshness-s140) · raw data and harness in [`../data/cpu-s140/`](../data/cpu-s140/)

## Sequenced scans: one round with the reads the app makes

Measured later on 2026-12-23 at `9c7e04e8`, where a space scan starts after the looks of the same read. Three arms: base `45311fcb`, first candidate `1723f845`, sequenced `9c7e04e8`. A read is `repos.list` and the list of the one repository whose screen is open. The sections after this one describe the first candidate and are kept as measured; their risk that scans coincide with looks is **superseded** by the sequencing.

All [measured], **one sample per arm**. CPU-seconds, then 1 s / 5 s peak in percent of one core.

| Phase | Seconds | Base | First candidate | Sequenced |
|---|---:|---:|---:|---:|
| launch and first list | 90 | 12.9 (312/161) | 12.2 (307/153) | 11.6 (304/140) |
| hidden, subscribed | 720 | 29.1 (418/217) | 1.0 (5/1) | 1.0 (5/1) |
| reopen | 90 | 6.7 (327/146) | 11.4 (334/159) | 10.7 (301/127) |
| on screen, no read | 270 | 15.7 (363/129) | 0.4 (4/1) | 0.4 (3/1) |
| read on the 6 min timer | 90 | 1.3 (72/27) | 11.1 (317/162) | 10.4 (294/132) |
| **total** | 1260 | **65.7** | **36.1** | **34.1** |
| hidden looks / space scans | | 26 / 2 | 0 / 0 | 0 / 0 |
| all looks / space scans | | 69 / 4 | 30 / 3 | 30 / 3 |

| Reopen, seconds after the first request | Base | First candidate | Sequenced |
|---|---:|---:|---:|
| both replies, one request after the other | 0.003 | 1.9 | 1.8 |
| every row looked at again | 2.2 | 1.9 | 2.1 |
| space numbers measured again | already fresh | 8.8 | 9.7 |

- **The reopen's extra 4.0 CPU-s over the base is one space scan** (6.15 thread CPU-s), less three looks the base made and the new head did not. The base had run that scan while hidden.
- The 1.8 s is two requests in turn, each waiting up to 1 s. The service runs list reads concurrently and the app's Worktrees screen sends one [from the code, not measured].
- Space numbers: looks end at 2.1 s, then 0.5 s of quiet, then a 7.0 s scan. The old numbers stay on screen meanwhile.
- The base's first reply showed the worktree edited while hidden as clean; both candidates showed the change.
- No look in either candidate found a worktree held by an open file. The base had two such findings.
- **Limits.** The three arms ran together, each on its own copy of the fixture, started 130 s apart. Another process used up to 92 % of a core during the reopen of the base and of the sequenced head, so neither is a clean sample. The second and third rounds were stopped to free the machine for the merge checks. The worst case (every repository's list) was not repeated. Later commits change the scan's wait only past 30 s, which these runs never reach, and app code this harness does not run.

The data is in [`../data/cpu-s140/sequenced/`](../data/cpu-s140/sequenced/). Two analysis faults were found after the round and put right in the stored results: readiness was timed from after `repos.list` replied, and a burst sampled just before a phase boundary was left out of the overlap check. `measure3.py` as committed has both fixes. Names of other processes are removed.

## First candidate: result

With a client subscribed and nothing on screen for 720 s, the service no longer walks or scans anything. The work moves to the moment somebody asks, and that moment is **not cheaper**: its peaks are about the same or higher.

All numbers are [measured], one run per arm. CPU is the daemon's own time plus that of the children it has reaped. Peaks are percent of one core, over 1 s and 5 s windows.

| Phase | Seconds | CPU-s base → new | 1 s peak | 5 s peak | Walks | Looks | Space scans |
|---|---:|---:|---:|---:|---:|---:|---:|
| launch and first lists | 90 | 19.3 → 20.2 | 317 → 297 % | 176 → 164 % | 22 → 13 | 13 → 13 | 4 → 4 |
| **hidden, subscribed** | 720 | **44.6 → 0.95** | **478 → 5 %** | **260 → 1 %** | **44 → 0** | **26 → 0** | **8 → 0** |
| reopen | 90 | 8.2 → 20.3 | 349 → 339 % | 178 → 211 % | 21 → 13 | 13 → 13 | 0 → 4 |
| on screen, no read | 270 | 21.7 → 0.36 | 331 → 4 % | 145 → 1 % | 21 → 0 | 13 → 0 | 4 → 0 |
| read on the 6 min timer | 90 | 8.5 → 21.0 | 381 → 337 % | 153 → 243 % | 21 → 13 | 13 → 13 | 0 → 4 |
| **total** | 1260 | **102.3 → 62.8** | | | **129 → 39** | **78 → 39** | **16 → 12** |

The baseline is the positive control: in the hidden phase its timer refreshed twice, at 330 s and 660 s.

## Latency

| | Base | New |
|---|---|---|
| reopen: `repos.list` reply | 1 ms, cached | 1.0 s |
| reopen: all four `worktrees.list` replies, one after another | 4 ms, cached | 3.9 s, each at most 1.0 s |
| reopen: all 13 rows looked at again | 4.0 s | 6.0 s |
| timer read: all 13 rows looked at again | 6.0 s | 6.4 s |
| reopen: the worktree edited 110 s earlier, first reply | `ready_to_remove`, no changes (**out of date**) | `current`, changes |

The “looked at again” times have a resolution of about 2 s, because the client reads again every 2 s. The 6 s of the new arm is mostly that: its first pass of four reads ended at 3.9 s, one row of 13 was still the old one, and the next read came 2 s later. The counter log puts the last idle walk's end about 4 s after the reopen.

## What costs the CPU when somebody asks

[inferred] Mostly space scans. The new arm's launch walked 139 572 entries and its reopen 285 424, for the same 20 CPU-s. The baseline's reopen and timer read, which had no space scan, cost about 8 CPU-s against about 20 for the same reads in the new arm. The 1 s peaks above three cores are the waited-for looks of four repositories running side by side, unpaced by design, with their Git children. The baseline reaches the same figure.

## Risks and gaps

- **Scans now coincide with looks.** A read after 5 min asks for both at once, so the 5 s peak at those moments is higher than before. The baseline spread some of this work by doing it on a timer.
- **A checkout can read `active` because of the service's own scan.** The `lone` main checkout ended `active` in the new arm and `unknown` in the baseline. [inferred] The idle check looks at every process, including the daemon, and a space scan of the same repository holds directories open. It happens in both arms when a look and a scan overlap; the new design makes them overlap on every read after 5 min. It errs towards "in use", never towards "safe to remove". No test demonstrates the mechanism.
- **Large trees are [unverified].** A look that has not started within the request's 1 s budget is paced, and takes its turn behind other repositories. A main checkout is looked at last. On a tree that takes a minute to walk, the new answer can arrive much later than on this fixture. The old answer is shown until then.
- **No removal reads a cached look.** Removal and cleanup check again, live.
- One run per arm, one after the other. The machine was busier during the new arm (1-minute load 5.8 to 10.2, against 3.0 to 7.6), so latencies and peaks are not controlled for load.
- The client is **simulated**: it speaks the protocol, with no app and no window. Hidden, minimised, covered and closed are one case here. AppKit's window states are unverified on a real Mac.
- The client reads all four repositories' lists. The app reads only what is on screen.
- Children's CPU is credited when they are reaped, which can raise a 1 s peak.
- How old the disk space numbers are after a reopen was not measured.
- In both arms the main checkouts' walks stopped early at launch: the daemon's own writes under `.git/tadpole` at start-up count as a recent change.

## Setup

macOS 26.6.2, Apple M1 Max, 10 cores, Git 2.50.1, rustc 1.97.1. Release builds of `tadpoled` with counting lines added by `instrument.py` in temporary copies only: base `45311fcb`, new `1723f845` (service and app code; later commits change tests and documents).

One disposable fixture, used by both arms: three repositories, each with a main checkout and three merged worktrees, and one main checkout with no worktrees; about 290 000 files; recorded activity set 40 days back; warm file cache. Each arm has its own home, database and socket. `measure2.py` runs the arms: 320 s settle, then launch, 720 s hidden with one file written in `r1-done1` at 700 s, reopen, and one read 360 s after the reopen.

Binaries (SHA-256): base `53398ab6…17ab5`, new `74401781…ab59f9cc`.
