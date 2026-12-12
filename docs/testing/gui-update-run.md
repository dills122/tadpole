# GUI test of the quit and relaunch fix (#647), in scratch

This runbook checks, on a real Mac, the parts of the quit fix (PR #650) that the
headless tests could not see. It uses a **scratch copy** of the app with its own
identity, a throwaway update key, a local update feed and a scratch background
service. The real Tadpole, its service, its socket, `~/.tadpole` and the
keychain are not used. It is an on-demand test with no CI job.

The script is [gui-update-run.sh](../../scripts/gui-update-run.sh). Its self-tests are
[test-gui-update-run.sh](../../scripts/test-gui-update-run.sh) (fakes only, no window).

| Still unverified after PR #650 | Scenario |
| --- | --- |
| Install and Relaunch works with the About sheet open (the reported bug) | S1 |
| The popover's Quit works with a sheet open | S2 |
| The "still working" alert is visible and in front | S3 |
| An update waits for a running setup and then installs by itself | S4 |
| Quit with nothing open still quits at once (no regression) | S5 |

**Not covered (by hand):** the retry after a *refused* update quit
(`RelaunchGate.resumeAfterRefusedQuit`). It needs work to start in the
sub-second gap between Sparkle's one "may I relaunch?" question and its quit
event, which no person can click in time. S4 covers the hold path that Sparkle
asks first. The retry stays covered only by `WorkGuardTests` [unverified on a
real Mac]. Driving it would need a small test seam, see [Follow-ups](#follow-ups).
The alert with **no window open** (pure accessory mode) is not reachable either:
the only busy states are setup and removal screens, and they are sheets in the
window. S3 step 4 shows the alert while another app is in front instead.

## What it builds and what it launches

`prepare` is headless: it builds, signs, starts two background processes and
prints the steps. It opens no window and starts no app.

| Part | Where | Notes |
| --- | --- | --- |
| Scratch root | `/private/tmp/tp-gui.XXXXXX` | Marked; removed by `teardown`. |
| Evidence folder | `/private/tmp/tp-gui-evidence.XXXXXX` | Kept after teardown: results, canary, timelines, logs. |
| OLD app | `<root>/Applications/Tadpole.app` | Version `9.0.0-guirun.1`, build 900001. |
| NEW app | `<root>/feed/Tadpole-9.0.0-guirun.2.zip` | Same code, `9.0.0-guirun.2`, build 900002. |
| Feed server | Python, `127.0.0.1`, random port | Serves only `<root>/feed`; logs each request. |
| Scratch service | `tadpoled --socket <root>/home/…/tadpole.sock` | Sandboxed: writes only in the root, no IP network, no keychain, no real socket. |
| Probe app | `<root>/probe/GuirunProbe.app` | Background only (no window, no menu bar item). Run by `start` only. |

Both apps are built from one source (`--ref`, default `origin/main`) with the
project's own [bundle script](../../scripts/make-app-bundle.sh), then changed
**in the scratch copy only**:

- Identifier `io.github.dills122.tadpole.guirun`, so preferences, Sparkle's
  cache and installer jobs, and LaunchServices entries never share the real
  app's. The app reads no identifier from its bundle; its fixed names (log
  subsystem, show-window channel, login-item label) do not depend on it.
  Its log lines therefore carry the real subsystem name, so `log show` filters
  by the scratch path instead.
- `LSEnvironment` names `CFFIXED_USER_HOME`, `HOME`, `TADPOLE_SOCKET` and
  `TMPDIR`. Foundation ignores `HOME`, but honours `CFFIXED_USER_HOME` for the
  home folder, the single-instance lock and caches [measured 2026-12-11, a
  command-line probe]. LaunchServices applies `CFFIXED_USER_HOME` and
  `TADPOLE_SOCKET`, but keeps its own `HOME` and `TMPDIR`; Foundation then
  reports the home through the `/tmp` alias of `/private/tmp` [measured at the
  GUI run, probe app]. It also applies them to Sparkle's relaunch of NEW: the
  relaunched app's lock was in the scratch home [measured, S1]. The app's
  temporary files (setup's stderr file, deleted after each run) therefore go to
  the account's temporary folder.
- `SUFeedURL` in the Info.plist is `https://127.0.0.1:9/appcast.xml`: the app
  only builds its updater for an `https` address
  (`UpdateConfiguration.isUsable`), and that one can never answer. The real
  feed is `http://127.0.0.1:<port>/appcast.xml`, written as `SUFeedURL` into
  the scratch identifier's preferences. Sparkle 2.10.1 documents that a feed
  address in the user defaults wins over the Info.plist (`SPUUpdater.h`,
  `clearFeedURLFromUserDefaults`). No repository code is changed for this.
- `SUPublicEDKey` is the public half of a throwaway Ed25519 key made in memory
  (the update rehearsal's `throwaway_key`). The private half is passed only on
  stdin to `generate_appcast` and `sign_update`, each call with an explicit
  `--ed-key-file -`, and then dropped. Never `generate_keys`, the keychain or
  the release key. The Sparkle tools run as signed scratch copies, in the
  rehearsal's sandbox (writes only in the root, no network, no account-home
  reads, keychain services denied).
- An ATS exception for local plain-HTTP loads (`NSAllowsLocalNetworking`).
- `Contents/Helpers/tadpole` is a **stub**, not the real command line. The app
  runs only the bundled program for setup, the update check and Launchers.
  The stub answers `tadpole --json setup` with fixed reports and refuses
  everything else. A real **Set Up** run waits while `<root>/state/hold`
  exists, so the app's setup screen stays on "working" and `WorkGuard` reports
  busy. That is how S3 and S4 make Tadpole busy without changing product code.
  The stub refuses to run unless its `HOME` is the marked scratch home.

The scratch app itself is not sandboxed: it runs as you, like any app. Its
redirection is checked twice by `start`, before scenarios begin:

1. The probe app is opened through LaunchServices with the same
   `LSEnvironment`. It must report the scratch home from Foundation. If not,
   the scratch app is **not** started.
2. After the scratch app starts, `lsof` must show its `tray.lock` inside the
   scratch home. If not, it is stopped at once.

**Outside the scratch root, by design, for the scratch identifiers only:** the
preferences file `io.github.dills122.tadpole.guirun.plist` (the feed override and
Sparkle's own keys), Sparkle's installer cache in
`~/Library/Caches/io.github.dills122.tadpole.guirun`, its transient installer jobs
`io.github.dills122.tadpole.guirun-sparkle-updater` and `-sparkle-progress`, and
LaunchServices entries for the scratch bundles. `teardown` removes exactly these
and lists anything else that remains. `log show` is read-only.

## The owner canary

`prepare` records, read-only, before anything else: the real service's state and
PID (`launchctl print`, read-only), the real socket's inode, the checksums of
`~/.tadpole/bin` programs and the shim, `install.json`, the launch agent file,
`/Applications/Tadpole.app` metadata and contents listing, and `~/.zprofile`. It
reuses the update rehearsal's
[safety library](../../scripts/lib-update-safety.py). The same check runs after
`prepare`, in every `status` and in `teardown`. A change is reported as a
failure with the surface's name; the cause is not attributed. Login-keychain and
live service-state metadata are informational only, as in the rehearsal.

## Running it

```sh
scripts/gui-update-run.sh prepare            # headless; prints the root, evidence folder and steps
# ... wait for GO ...
scripts/gui-update-run.sh start --go         # the ONLY command that opens anything on screen
scripts/gui-update-run.sh scenario S5        # interactive: steps, Return, y/n questions, PASS/FAIL
scripts/gui-update-run.sh status
scripts/gui-update-run.sh teardown
```

Without a terminal (an operator relaying the owner's answers), split each
scenario: `scenario S1 begin`, the owner does the steps, then
`scenario S1 end --answers y,y`. `busy on` / `busy off` hold and release the
scratch setup run; S3 and S4 turn it on at `begin`. `reset` quits the scratch
app and puts OLD back, because S1 and S4 each use up the one update.

Options for `prepare`: `--ref REF`, `--app-bin PATH` (a built `TadpoleMenuBar`
next to its resource bundle and `Sparkle.framework`), `--daemon-bin PATH`,
`--sparkle-bin DIR`. Without them it runs `swift build -c release` in a scratch
build folder (SwiftPM uses its own caches as for any build) and an **offline**
`cargo build` of `tadpoled` with the rehearsal's scratch Cargo home.

### Before GO

- Quit the real Tadpole (menu bar icon > **Quit Tadpole**). Its background
  service keeps running. `start` refuses while it runs: two identical icons
  would be confusing, and both apps listen on the same show-window channel.
- During the run do not use: Settings toggles, **Start service**, **Enroll**,
  **Launchers**, **Remove**, **Cleanup**, **Skip This Version**.

### Order

| Step | Operator | Owner |
| --- | --- | --- |
| 1 | `start --go`, `scenario S5 begin` | S5 |
| 2 | `scenario S5 end`, `start --go`, `scenario S2 begin` | S2 |
| 3 | `scenario S2 end`, `start --go`, `scenario S1 begin` | S1 |
| 4 | `scenario S1 end`, `reset`, `start --go`, `scenario S3 begin` | S3 |
| 5 | `scenario S3 end`, `scenario S4 begin` | **Done** on the S3 result, then S4 (operator runs `busy off` when told) |
| 6 | `scenario S4 end`, `teardown` | reopen the real Tadpole afterwards |

## Scenarios

Each scenario records the app's process ID and installed version before and
after, a timeline of both (`timeline-S*.tsv`, sampled every half second),
a process snapshot and `log show` for the scratch paths since `begin`. A
scenario is **PASS** only if the observed state matches and every answer is
`y`. `end --answers` must give exactly one answer per question; a wrong count is
refused and records nothing. `begin` refuses while an earlier held setup is still
finishing. Results go to `results.tsv` in the evidence folder. Please take the
screenshots asked for; the Orchestrator browser cannot capture the macOS
display.

### S1: Install and Relaunch with the About sheet open (the #647 bug)

1. Click the Tadpole menu bar icon, then **Open Tadpole**.
2. In the window's sidebar click **Settings**. Under **Updates** click **Check now**
   (Check now moved from About to Settings on 2026-12-11). Sparkle offers
   `9.0.0-guirun.2`. Click **Install Update**.
3. When Sparkle shows **Install and Relaunch**, open **Tadpole > About Tadpole** and
   leave the About sheet open.
4. Click **Install and Relaunch**. Do not close the About sheet first.

Expected: within about 10 seconds Tadpole quits and comes back by itself; **About
Tadpole** shows `9.0.0-guirun.2`. A "Finish updating" offer may appear; that is
expected here (the scratch record still says the old version).
FAIL: only a beep; Tadpole stays up; Force Quit needed; not back after 30 seconds.
Observed check: a new process, and the installed version is NEW.
Questions: quit and came back with no Force Quit? Back within about 10 seconds?

### S2: Quit from the menu bar popover with the About sheet open

1. Menu bar icon > **Open Tadpole**. 2. **Tadpole > About Tadpole**, leave it open.
3. Menu bar icon > **Quit Tadpole**.

Expected: the sheet closes and Tadpole quits within about 2 seconds.
FAIL: only a beep; nothing happens; Force Quit needed.
Observed check: no scratch app process afterwards.

### S3: Quit while a setup runs

The operator's `scenario S3 begin` turns busy on.

1. Menu bar icon > **Open Tadpole**.
2. **File > Set Up Tadpole…**, **Continue** on each screen, then **Set Up**. The
   screen stays on "working" (held on purpose; nothing changes on the Mac).
3. With the Tadpole window in front, press **Command-Q**.
   Expected: an alert **in front of every other window** with one plain message:
   "Tadpole is still setting up or removing something. Quitting now would leave
   it unfinished and you would not see how it ended. Wait for it to finish, then
   quit." Click OK. Tadpole is still running.
4. Click the desktop so Finder is in front. Menu bar icon > **Quit Tadpole**.
   Expected: the same alert comes to the front, over Finder. Tadpole still runs.

FAIL: no alert; an alert behind a window; other words; Tadpole quits.
Observed check: the same process, and the setup run is held. Screenshot each alert.
After the answers, `scenario S3 end` releases the held setup: click **Done** on its result.

### S4: Install and Relaunch while a setup runs

The operator's `scenario S4 begin` turns busy on.

0. No setup screen is open (S3's result was closed with **Done**).
1. **Settings** (sidebar) > **Updates** > **Check now**, **Install Update**. Wait
   until Sparkle shows **Install and Relaunch**; do not click it yet. No About
   sheet is needed (Check now is in Settings since 2026-12-11).
2. Close the popover (Esc) and click the Tadpole window's title bar, so the menu
   bar reads **Tadpole File Edit…**; another app in front shows its own menus.
   Then **File > Set Up Tadpole…**, **Continue** on each screen, **Set Up**. It
   stays on "working". **Do not click Install and Relaunch before this**: an early
   click installs the update at once (that is S1, not S4).
3. Click **Install and Relaunch** in Sparkle's window.
   Expected: Tadpole does **not** quit. The setup screen shows "An update is
   waiting. It installs when Tadpole has finished and you have closed this
   result." Screenshot this.
4. Tell the operator "S4 waiting seen". They run `busy off`; the setup shows its result.
5. Click **Done**.
   Expected: within about 5 seconds Tadpole quits and comes back as `9.0.0-guirun.2`.

FAIL: Tadpole quits while the setup works; no waiting line; nothing 30 seconds after
**Done**; Force Quit needed.
Observed check: a new process on NEW, and the stub log shows the setup was held.

### S5: Quit with nothing open and nothing running

1. Close the Tadpole window if it is open (no window, no sheet).
2. Menu bar icon > **Quit Tadpole**.

Expected: Tadpole quits at once. FAIL: an alert, a beep, a delay over 2 seconds.
Observed check: no scratch app process afterwards.

## Teardown

`teardown` stops the scenario watchers, then removes Sparkle's two scratch
installer jobs (so a waiting update cannot install and relaunch when the app
quits), then stops the scratch app (by its exact path), the probe, the feed
server and the scratch service, each only after checking that the process runs
from the scratch root. It waits until no scratch installer job is listed,
removes any that are left, unregisters the
scratch bundles from LaunchServices, deletes the scratch preferences domains and
the scratch identifiers' folders in `~/Library` (caches, HTTP storage, saved
state, WebKit, Application Support), compares the owner canary, removes the
root, and then lists what is still present: processes, LaunchServices entries,
account files, launchd jobs and login agents that name the scratch. Exit 1 if
anything remains or the canary changed. System logs keep their lines; they are
not deleted.

## Follow-ups

- A test seam to drive the refused-update-quit retry on a real Mac: for example,
  a scratch-only launch argument that marks the app busy for N seconds right
  after `RelaunchGate.postpone` answers "go". Not built here: no product code
  changes in this task.
- #662: while setup works, its sheet cannot be cancelled and every quit is
  refused; a hung setup leaves only Force Quit (owner decision needed).
- #663: a refused quit writes no `AppLog` line, so field reports cannot show it.
- After an update, the scratch record makes the app offer "Finish updating";
  the stub completes it without changes. The real Finish-updating path is the
  update rehearsal's ([update-rehearsal.md](update-rehearsal.md)).

## Recorded runs

[measured, 2026-12-11 Toronto] `prepare` and `teardown` were run headless on the
build Mac; see the PR for the output. No window was opened and no app was
started.

[measured, 2026-12-11 Toronto, owner's Mac, scratch build of `origin/main`
`3d744cc5`] The GUI run. `prepare` took 74 s (app build 27 s, offline daemon
build 41 s). The owner did the clicks; the operator ran the commands.

| Scenario | Result | Evidence |
| --- | --- | --- |
| S5 quit, nothing open | PASS | Quit at once, no alert or beep; process gone. |
| S2 popover Quit, About sheet open | PASS | Sheet closed, quit in about 2 s; process gone. |
| S1 Install and Relaunch, About sheet open (#647) | PASS | Back as `9.0.0-guirun.2`, owner: about 3 s; timeline: old process gone and new one up within one 0.5 s sample; screenshot of About on NEW. |
| S3 Command-Q and popover Quit while setup is busy | PASS | Alert in front with the plain sentence, both times (full-screen screenshot); same process; window list: a 260×266 window at the modal-panel level above the main window. |
| S4 update waits for a busy setup | NOT RUN | Owner's choice. One attempt was aborted: Install and Relaunch was clicked before the setup started and installed at once. |

The owner canary was unchanged at every check (prepare, before and after each
scenario, reset, teardown). Teardown left nothing: processes, LaunchServices,
preferences, caches, launchd jobs, login agents.

Lessons from the run, fixed in the harness:

- The first `start` was refused by its own gate (nothing opened): it compared
  the probe's home as text, and Foundation used the `/tmp` alias. It now
  compares resolved folders.
- A Shift-Command-4 window capture shows only the clicked window; the alert is
  a separate window. Ask for full-screen captures (Shift-Command-3).
- With a downloaded update waiting, Sparkle's scratch installer jobs are alive.
  `reset` and `teardown` now remove those two jobs **before** quitting the app,
  so Sparkle cannot install and relaunch on its exit.

Still unverified on a real Mac: S4 (an update held by a running setup and then
installed by itself), the refused-update-quit retry, and the alert with no
window open.
