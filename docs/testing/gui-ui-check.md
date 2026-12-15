# Controlled GUI check of the UI fixes, in scratch (owner checklist)

This runbook lets the owner PASS or FAIL, by eye, the UI fixes whose PRs left an
"owner eye-check" list: #683, #684, #685, #686, #682, #687 (when merged) and,
later, the #667 contrast fix. It runs a **scratch copy** of Tadpole against a
**scratch service** filled with a fixture world of about 200 worktrees. The real
Tadpole, its service, its socket, `~/.tadpole`, `/Applications` and the
keychain are not used. It is an on-demand check with no CI job.

The script is [gui-ui-check.sh](../../scripts/gui-ui-check.sh). It reuses the
quit-fix harness, [gui-update-run.sh](../../scripts/gui-update-run.sh) and its
runbook [gui-update-run.md](gui-update-run.md): the same scratch bundle,
LaunchServices probe, single-instance lock check, owner canary, local update
feed and teardown. Its self-tests are
[test-gui-ui-check.sh](../../scripts/test-gui-ui-check.sh) (fakes only, no window).

**Owner time: about 25 to 30 minutes** for U1 to U11 (estimates per item below).
The operator runs every command; the owner only clicks in the app and answers
`U1 pass` or `U1 fail: what I saw`.

## What it builds and what it launches

`prepare` is headless. It builds, signs, starts two background processes (the
scratch service and a `127.0.0.1` feed server) and prints the steps. It opens no
window and starts no app. **Only `start --go` launches anything on the display**:
first a background-only probe (no window, no menu bar item), then the scratch
Tadpole app, whose window and menu bar icon appear. Nothing else opens a window.

| Part | Where | Notes |
| --- | --- | --- |
| Scratch root | `/private/tmp/tp-ui.XXXXXX` | Marked; removed by `teardown`. |
| Evidence folder | `/private/tmp/tp-ui-evidence.XXXXXX` | Kept: results, scenario log, canary, world, logs. |
| Scratch app | `<root>/Applications/Tadpole.app` | `9.0.0-guirun.1`, identifier `io.github.dills122.tadpole.uicheck`. |
| NEW app | `<root>/feed/…zip` on `127.0.0.1` | `9.0.0-guirun.2`, only for the held update (U11). |
| Scratch service | `tadpoled --socket <root>/home/…/tadpole.sock` | Sandboxed: writes only in the root, no IP network, no keychain. |
| Fixture world | `<root>/fixtures` | Below. Plain Git repositories made with `/usr/bin/git`, no global config. |

The scratch app is the GUI-run bundle (see [gui-update-run.md](gui-update-run.md),
"What it builds") with two differences. Its identifier is `.uicheck`, so it never
shares preferences, Sparkle caches or installer jobs with a GUI-run scratch app
or the real one. Its bundled `tadpole` helper is a stub
([lib-gui-ui-check-stub.sh](../../scripts/lib-gui-ui-check-stub.sh)) that also
answers the Launchers screen: two scratch launchers (Claude Code "Not set up",
Codex "Working"), and numbered previews ("Preview 1", "Preview 2", …) that can be
slowed down. Every real launcher change is refused; setup answers come from the
GUI-run stub, which holds a Set Up run on request. Nothing on the Mac changes.

### The fixture world

| Repository | Rows | Contents |
| --- | --- | --- |
| `large-project` | 200 | main + 199 linked worktrees: 76 idle 60 days and merged (Cleanup "Ready to remove" once the service has classified them), 19 idle with uncommitted files, 95 active (a commit today), 2 locked, 1 detached, 5 **missing** (folder deleted, `wt-195` to `wt-199`), and `deep-long-path-worktree`, 22 folders deep with a 90-character branch. Even rows have short branch names (`wt-012`), odd rows long ones. |
| `small-project` | 13 | main + 12: 4 idle and merged, 2 idle with uncommitted files, 5 active, 1 missing (`wt-012`). |
| `moved-project` | 1 | Enrolled, then its folder moved away: the Attention item "repository moved". |

Idle rows need the service's five-minute settle after the files were written
(it reads file change times, which cannot be set back). `prepare` makes the
fixture first, so most of that wait overlaps the build. The service then fills
the Cleanup groups in over a few minutes [measured 2026-12-11: about 8 minutes
after the fixture, large-project showed 24 Ready and 36 Needs review, and
small-project its 4 Ready]. Start the owner check at least 10 minutes after
`prepare` began.
**Not included:** an offline-volume row. It would need mounting a scratch disk
image, a system mount outside the repository; the missing rows use the same
dimmed row style that #667 is about.

## Operator commands

```sh
scripts/gui-ui-check.sh prepare --fetch --replace   # at GO: rebuild app AND daemon from the then-current origin/main (headless)
scripts/gui-ui-check.sh start --go                  # the ONLY command that opens anything on screen
scripts/gui-ui-check.sh scenario NAME               # switch the scratch world; the owner never runs commands
scripts/gui-ui-check.sh record U3 pass              # or: record U3 fail what the owner saw
scripts/gui-ui-check.sh status                      # processes, confinement, canary, world, scenario log
scripts/gui-ui-check.sh reset                       # quits the scratch app, puts the OLD version back
scripts/gui-ui-check.sh teardown                    # stops everything, removes the scratch, lists leftovers
```

| Scenario | Effect |
| --- | --- |
| `service-down` / `service-up` | Stops / starts the scratch service. The app shows it Down, then recovers on its next retry. |
| `space-fail` | The same as `service-down`. Space's first load then fails (the supported way: the service has no switch that refuses one call). |
| `busy-setup` / `busy-off` | Holds / releases the scratch Set Up run: the setup screen stays on "working". |
| `held-update` | `busy-setup`, after checking the scratch app is still the OLD version (else: `reset`, `start --go`). |
| `launchers-slow [S]` / `launchers-fast` | Launcher previews answer after S seconds (default 8) and are numbered from 1 again / answer at once. |
| `many` / `few` / `none` | Enrolled in the scratch service: large + small (200 and 13 rows) / small only / nothing. |

`prepare` prints which of the checked PRs the build contains (`#687 yes/NO`).
Skip an item whose fix is not in the build, or run it to record the "before".

## Before GO

- The operator runs `prepare --fetch --replace` without `--daemon-bin`, so the
  service is built from the same commit as the app, and waits for `READY` plus
  the settle above.
- The owner quits the real Tadpole (menu bar icon > **Quit Tadpole**). Its
  service keeps running. `start` refuses while the real app runs.
- During the whole check **do not click**: **Start service** (it would register a
  login item for the scratch app), any Settings switch, **Skip This Version**,
  any confirm button (**Remove Worktree**, **Force Remove**, **Set Up** in a
  Launchers sheet, **Enroll**), and do not run any command an update guide shows.
  Cancel and Close are always fine.
- Until U9, **do not open `small-project`** at all: U9 needs its Space screen
  opened for the first time with the service down.
- Light and dark: switching the Mac's appearance is the owner's own choice;
  the operator does not change system settings. Items say where dark matters.

## Owner checklist

The operator starts with `start --go` (state: `many`, service up, launchers fast).
Open the window with the menu bar icon > **Open Tadpole**; leave it at its first
size (1100 pt wide) with the sidebar shown. To open a repository, click it on
**Overview**; Worktrees, Space and Cleanup then show that repository.

### U1: Worktrees table keeps its place (#683) — about 4 min

1. Overview > **large-project** (opens Worktrees, 200 rows). Scroll to around
   row 140 (`wt-140`) and click it.
2. Close and reopen the inspector three times (toolbar inspector button).
3. With the inspector open, hide and show the sidebar three times (toolbar
   sidebar button).
4. Drag the window narrower until the **Branch** column disappears, then wider
   until it returns. Do it with the inspector open and closed.

PASS: the inspector opens with the same row highlighted and in view; the list
never jumps to the top; the highlight survives every inspector and sidebar
toggle and every resize; reopening the sidebar does not freeze; Branch hides
when narrow and returns when wide; State and Coverage stay readable.
FAIL: a jump to the top, a lost highlight, a freeze of a second or more,
overlapping or cut-off State/Coverage.
Answer: `U1 pass` or `U1 fail: …`

### U2: No hitches with 200 rows; a hidden window pauses (#685) — about 3 min

1. Still on large-project's Worktrees: scroll fast top to bottom and back, and
   toggle the sidebar a few times. While doing it, click the menu bar icon.
2. Type `wt-1` in the search field, click the **Name** header to sort, select a
   row. Click **Space**, then **Cleanup**, then **Worktrees** again.
3. Close the window (red button). Wait one minute. Menu bar icon > **Open
   Tadpole** > **Worktrees**.

PASS: scrolling and toggling stay smooth; the popover opens promptly; after
reopening, the search text, sort, selection and inspector are as you left them,
the ages ("… ago") are current, and the list does not stutter as it comes back.
FAIL: stutters or pauses while scrolling; a slow popover; lost search, sort or
selection after reopening; stale ages.
Answer: `U2 pass` or `U2 fail: …`

### U3: Lazy Cleanup, Overview and Space lists (#686) — about 3 min

1. **Cleanup** (large-project). Drag the window edge wider and narrower, and
   toggle the sidebar. Scroll fast from top to bottom.
2. Tick one checkbox in **Ready to remove**, then a second one, then **Clear**.
3. Click **Details** on a row; select its full path and copy it (Command-C).
4. Look at the gap between the **Ready to remove** and **Needs review** groups,
   and between groups on **Overview**.
5. **Space** (large-project): resize the window again.

PASS: resizing and the sidebar slide are smooth; no blank rows or pop-in while
scrolling; a tick changes only that box and the toolbar count (1, then 2, then
none); Details shows the full path and it copies; group gaps look as before.
FAIL: stutter on resize; blank rows; other rows flicker on a tick; the count
does not follow; the path cannot be selected.
Answer: `U3 pass` or `U3 fail: …`

### U4: Narrow Cleanup keeps names readable (#686) — about 2 min

1. Cleanup (large-project). Make the window as narrow as it goes (860 pt) and
   drag the sidebar divider to its widest.
2. Put the sidebar back to its usual width.
3. Make the window 1100 pt wide again. (Optional: repeat 1 in dark appearance.)

PASS: when narrow, each row has two lines: folder and path, then State on line 1;
Branch, Size and Last active on line 2; the header's second line sits over them;
folder names are readable, not a few letters and "…". At 1100 pt it is one line,
as before.
FAIL: names cut to a few letters; State overlapping the name; header and rows
not lined up.
Answer: `U4 pass` or `U4 fail: …`

### U5: One sheet at a time (#684) — about 5 min

Open each sheet below in turn. While it is up, check (a) to (d), then close it
with **Cancel** or **Close**:

- (a) File > **Enroll Repository…** and **Set Up Tadpole…**, Tadpole >
  **About Tadpole**, and Worktrees > **Remove Worktree…** are greyed out;
- (b) pressing **Shift-Command-E** does nothing: no sheet swap, no flicker;
- (c) the toolbar **+** (Enroll) is greyed; on Cleanup, **Clear** and
  **Review removal…** are greyed too;
- (d) the **Launchers** section (sidebar) looks dimmed behind the sheet.

Sheets: **A** Tadpole > About Tadpole. **B** File > Set Up Tadpole… (first
screen only). **C** Worktrees (large-project), row `wt-010`, inspector
**Remove…**. **D** Cleanup, tick one Ready row, **Review removal…**.
**E** Launchers, Claude Code **Set Up…**.

PASS: (a) to (d) hold for all five sheets, and each sheet closes normally.
FAIL: any item enabled, a second sheet, a flicker on Shift-Command-E.
Answer: `U5 pass` or `U5 fail: sheet …, …`

### U6: Long-path sheets fit (#687, when merged) — about 2 min

1. Worktrees (large-project), search `deep`, select `deep-long-path-worktree`.
2. Inspector > **Advanced** > **Force remove…**. Look, then **Cancel**. Do not
   type the path.
3. Inspector > **Remove…**. Look, then **Cancel**.
4. Make the window as short as it goes and repeat 2.

PASS: each sheet is no taller than about 500 pt and stays inside the window;
the long path wraps and is readable; the text scrolls if needed; Cancel and the
confirm button stay visible without resizing.
FAIL: a sheet taller than the window or screen; buttons cut off; the path
unreadable.
Answer: `U6 pass` or `U6 fail: …` (or `U6 skipped: #687 not in build`)

### U7: Launchers, cancel and reopen shows the current preview (#682) — about 2 min

Operator: `scenario launchers-slow` (previews answer after 8 s, numbered from 1).

1. **Launchers** section, Claude Code **Set Up…**. The sheet shows it is
   loading. Within 8 seconds click **Cancel**, then at once **Set Up…** again.
2. Wait for the sheet to fill. Read the preview number, then **Cancel**.
3. Codex **Undo…**: the same, cancel within 8 seconds and reopen at once.

PASS: the reopened sheet keeps loading, then shows **Preview 2** (Undo:
**Preview 4**); it never shows Preview 1 (or 3); its confirm button only
becomes clickable once the current preview is shown.
FAIL: the reopened sheet fills with the earlier number, or the confirm button
is clickable while it still loads.
Answer: `U7 pass` or `U7 fail: …`. Operator then: `scenario launchers-fast`.

### U8 and U9: Service down; Space's first load (#685, #686) — about 4 min

Operator: `scenario service-down`.

1. Watch the window (Worktrees, large-project) and the menu bar icon for one
   minute.
2. Go to **Overview** and click **small-project** (its Worktrees cannot load:
   expected). Then click **Space** in the sidebar.
3. Say "U9 up". Operator: `scenario service-up`. Watch the banner, then press
   **Retry** on Space.
4. Say "U9 down". Operator: `scenario service-down`. Look at Space.
5. Say "U9 done". Operator: `scenario service-up`.

U8 PASS: "Tadpole service is not running" shows and stays steady through the
retries, with no flash to "Connecting" every few seconds, and the menu bar
warning stays steady; after `service-up` it clears by itself within about 10
seconds. FAIL: the banner or icon flickers on each retry; no recovery.
U9 PASS: at step 2 Space shows "Could not load the worktrees: …" with **Retry**
and no spinner; at step 3 Retry shows the 13 rows; at step 4 a "Could not
refresh" banner appears over the rows and the rows stay.
FAIL: a spinner that never ends; an empty screen; rows vanish at step 4.
Answers: `U8 pass` / `U8 fail: …` and `U9 pass` / `U9 fail: …`

### U10: Popover Enroll with no repositories (#684) — about 2 min

Operator: `scenario none` (nothing enrolled in the scratch service).

1. Close any sheet. Click the menu bar icon: the popover's empty state shows
   **Enroll Repository…**. Do not click it.
2. In the window, Tadpole > **About Tadpole**. Click the menu bar icon again.
3. Close About. Click the menu bar icon again.

PASS: Enroll Repository… is enabled at 1 and 3, and greyed at 2.
FAIL: enabled while About is up, or greyed with no sheet up.
Answer: `U10 pass` or `U10 fail: …`. Operator then: `scenario many` (the
moved-project Attention item does not come back; that is expected).

### U11: Held update notice fits (#687, #684) — about 4 min

Operator: `scenario held-update` (the next Set Up stays on "working").

1. Open **Settings** in the sidebar and choose **Updates** > **Check now**.
   When Sparkle offers `9.0.0-guirun.2`, click **Install Update**. Wait for
   **Install and Relaunch** but do not click it yet.
2. File > **Set Up Tadpole…**, **Continue** on each screen, then **Set Up**. It
   stays on "working".
3. Click **Install and Relaunch** in Sparkle's window.
4. Click the menu bar icon. If you have a shorter second display, open the
   popover there too.
5. Say "U11 waiting seen". Operator: `scenario busy-off`. Click **Done** on the
   result.
6. When Tadpole is back: Tadpole > About Tadpole > **Finish Updating…** if it is
   offered. Look, then close the guide. Do not run anything it shows.

PASS: at 3 Tadpole stays open and the setup sheet shows "An update is waiting.
It installs when Tadpole has finished and you have closed this result.", with
title, notice and buttons all visible (sheet at most about 500 pt); at 4 the
popover shows the same notice and fits on the screen with its actions
reachable; at 5 Tadpole quits and comes back as `9.0.0-guirun.2` within about
5 seconds; at 6 About closes and the guide appears with no gap or double sheet.
FAIL: a cut-off notice or footer; a popover off the screen; Tadpole quits
during the setup; no relaunch after Done; two sheets at 6.
Answer: `U11 pass` or `U11 fail: step …, …`

### U12: Missing rows stay readable (#667, only when its fix is in the build) — about 1 min

Worktrees (large-project), scroll to the bottom: `wt-195` to `wt-199` are
missing. Look at them selected and unselected, in light appearance (and dark if
you like).

PASS: the name, path and "Missing" state read as clearly as other rows; the
row is marked as missing by its words and icon, not by fading the text.
FAIL: faded, hard-to-read text in light appearance.
Answer: `U12 pass`, `U12 fail: …` or `U12 skipped: #667 not in build`

## After the check

The operator records each answer (`record U<n> pass|fail …`) and runs
`teardown`. The owner reopens the real Tadpole. `teardown` stops the scratch
app, probe, feed server and service (each only after checking it runs from the
scratch root), waits for Sparkle's installer, removes the scratch installer
jobs, LaunchServices entries, preferences domain and `~/Library` folders of the
`.uicheck` identifier, compares the owner canary, removes the root, and lists
anything left. Exit 1 if anything remains or the canary changed.

## Owner canary

As in [gui-update-run.md](gui-update-run.md#the-owner-canary): before
anything else `prepare` records, read-only, the real service's state, the real
socket, `~/.tadpole` programs, `install.json`, the launch agent,
`/Applications/Tadpole.app` and `~/.zprofile`. The same check runs after
`prepare`, in every `status` and in `teardown`.

## Recorded runs

[measured, 2026-12-11 Toronto, build Mac] One headless `prepare` from
`origin/main` 727e453d (with a prebuilt `tadpoled` from the same commit, via
`--daemon-bin`), every scenario switch, `record`, `status` and `teardown`. No
window was opened and no app was started. Prepare printed `READY`; the world
check showed 200 rows (195 present, 5 missing) and 13 rows (12 present, 1
missing); the canary was unchanged after `prepare`, in `status` and in
`teardown` (the live service-state metadata changed, which is informational
only, as in the rehearsal). `teardown` reported nothing left: processes,
LaunchServices, account files, launchd jobs and login agents. That build
contained #682 to #686, not #687 or a #667 fix. The owner checklist has not
been run yet: every item is [unverified] on a real Mac.
