//! The help texts: the general one ([`USAGE`]) and those for `setup`, `uninstall`, `service` and
//! `app`. `topic_help` picks the text for one command, and asks `help.rs` for the others.
//!
//! Only text lives here. What a command does is decided where it is parsed and run.

pub const USAGE: &str = "\
Tadpole command line (binary: tadpole)

usage: tadpole [--json] [--socket <path>] <command> [args]

Start with:
  tadpole status                Is it running, and what needs your attention?
  tadpole cleanup               See which finished worktrees could go. Removes nothing.
  tadpole remove <path>         Remove one worktree's folder, after you confirm.
`tadpole <command> --help` says what one command writes, what it refuses, and shows examples.

commands:
  enroll [<path>]      Put the repository containing <path> (default: here) under Tadpole.
  pause [<repo>]       Stop Tadpole creating worktrees in that repository. Git is unchanged.
  resume [<repo>]      Start again after a pause.
  status               Show the service, volumes, coverage and anything needing attention.
  inventory [<repo>]   List repositories and their worktrees.
  cleanup [<repo>] [--dry-run | --apply]
                       List the worktrees Tadpole thinks are done with and say what a cleanup would
                       remove. Without --apply nothing is removed (the default is --dry-run).
    --apply            Remove exactly what the dry run said it would, after you type
                       `remove <n>`. Branches stay. Add --yes to skip the question in a script.
  settings [get [<repo>]]
                       Show the app settings, the per-repository overrides and, with <repo>, what
                       applies to it. Reads only.
  settings set inactivity_days <days|default> [--repo <repo>]
                       Change after how many days without activity a worktree counts as idle
                       (default: 14). With --repo it is that repository's own number; `default`
                       gives it the app default back. Changes nothing else.
  space [<repo>]       Show what each worktree uses on disk and what removing it could free
                       (an estimate). Reads only; changes nothing.
  remove <path|id> [--yes]
                       Remove one worktree's folder: a dry run first, then you type the folder name
                       to confirm (--yes skips the question in a script). Never forced: a worktree
                       with changes, a commit at risk, a nested repository, or in use is refused.
                       The branch stays. The main checkout cannot be removed.
  release [<repo>]     Take a repository out of Tadpole. Deletes nothing.
    --purge            Also remove the repository's `tadpole/` state directory
                       (journal, marker). Refuses while kept copies of files
                       (`conflicts/`, `swap/`) or unfinished operations are in it. Asks first; add --yes to skip the question.
                       Never deletes worktrees or the repository itself.
  coverage             Show which launchers and worktrees Tadpole saw, and what it handed to Git.
  deps status [<path>] Show Tadpole's dependency seeds for the repository containing <path>
                       (default: here): count, size, age, what was done or refused, and the
                       command that removes them. Reads only; works without the service.
  launchers list [--all]
                       List the coding-agent programs found on this Mac (Claude Code and Claude
                       desktop, Codex, OpenCode, Cursor, VS Code, Orchestrator) and, for each, whether
                       its `git` is the Tadpole shim. Programs that are not installed are left out
                       (--all lists them). Reads only; changes nothing.
  launchers verify <name|all> [--probe-login-shell]
                       Check running processes and observed use in the last 7 days.
                       --probe-login-shell runs your shell startup code. Exit 5 for attention.
  launchers setup <name> [--dry-run] [--yes] [--add-path-line] [--shell zsh|bash|fish]
                       Wire one program to the shim: make sure the PATH line is in your login
                       shell's startup file and record that this program relies on it. Shows what
                       will change and asks first (default no); --yes never adds the line, only
                       --add-path-line or your answer in a terminal does. Never quits or restarts
                       the program: it says when to quit and reopen it.
                       Repeat --shell to review each file. --shells detected|all only previews.
                       Use --apply-shell-plan <fingerprint> with the same selection to apply.
  launchers undo <name|all> [--dry-run] [--yes] [--expect-line keep|remove]
                       Take back exactly what `launchers setup` recorded. The line goes only when
                       `launchers setup` added it and no other program set up still relies on it.
                       --expect-line says what the preview you agreed to showed for the line; the
                       run stops, changing nothing, when its own plan differs.
  doctor --shells      Show Git order, shell files and launcher reach. No shell starts by default.
  doctor               Check the shim, the service and the repository markers; say what to fix.
    --shim-dir <dir>   Also check the shim installed in <dir> (default: look along PATH).
  trust                Print the facts about this Tadpole to check or paste into an issue: version,
                       program checksums, the shim, the app's signature checks, what it manages
                       and its last actions. Reads only. Tadpole opens no network connection;
                       macOS's own `spctl` check, which it runs, may ask Apple about the app.
    --paths            Also show repository paths (left out by default).
  shim install --dir <dir>
                       Copy the Tadpole git shim into <dir> as `git`, pin the real Git, and
                       print the one `export PATH=...` line for this terminal. Never touches PATH.
    --shim <path>      The shim binary to copy (default: the `git` next to this program).
  setup                Put Tadpole in place: checks this Mac, copies the programs and the Git shim
                       to ~/.tadpole, starts the service, and records what it did in
                       ~/.tadpole/install.json. Shows every step first and asks before changing
                       anything.
    --dry-run          Show the steps and change nothing.
    --yes              Go ahead without the question (needed when there is no terminal).
    --add-path-line    Also add one PATH line to your shell file (never done on a plain yes).
    --login-service    Also make the service start at every login.
    --login-app        Also open the app at every login.
    --no-service       Do not start the service.
    --repo <path>      Enrol this repository (repeat for more), after showing what it holds. --self-test
                       tries the whole path on a throwaway repository.
    --only <step>      Run only this step (repeat for more) and report only it. `tadpole setup --help` lists them.
    --shells detected|all  Preview shell files. Apply only with --apply-shell-plan <fingerprint>.
    --from <dir>, --app <path>, --git <path>, --shell zsh|bash|fish
                       Where the programs are, where Tadpole.app is, which real Git to pin, which
                       shell file gets the line. `tadpole setup --help` has the details.
  uninstall            Undo what setup did, exactly as recorded, and say what it leaves.
    --dry-run          Show what would be removed and change nothing.
    --yes              Go ahead without the question.
    --purge            Also remove the registry and log folders and the state folder of each
                       repository setup enrolled, after a second question. A repository enrolled
                       with `tadpole enroll` keeps its folder: run `tadpole release --purge` there
                       first. Never deletes worktrees.
  service start        Start the Tadpole service (runs `tadpoled`): as a background child process,
                       or through its launchd agent once `service install` has been run.
  service stop         Stop it again. Never installs a login item or launchd job by itself.
  service status       Say whether the service is running, how (launchd agent or manual process)
                       and since when. Exit 3 when it is not running.
  service install      Opt in: make the service start by itself at login and after a restart, as a
                       launchd user agent (io.github.dills122.tadpole.service) in
                       ~/Library/LaunchAgents. Refuses as root and off macOS. Safe to repeat.
  service uninstall    Undo `service install`: unload the agent and delete the file it wrote.
                       Leaves the service's state, logs and the shim in place.
  app install-login    Opt in: open ~/.tadpole/Tadpole.app at every login (a launchd user agent,
                       io.github.dills122.tadpole.app). Needs the bundle: scripts/make-app-bundle.sh.
  app uninstall-login  Undo it. Does not quit the app or delete the bundle.
    --dir <dir>        Where the service keeps its socket, registry, log and pid file
                       (default: ~/Library/Application Support/Tadpole, where
                       `tadpole status` and the app look).
    --daemon <path>    The `tadpoled` to run (start: next to this program; install: the recorded ~/.tadpole/bin copy).

<repo> is a repository id, its name, or a path inside it (default: here).

options:
  --json               Print one JSON document instead of text. Errors too.
  --socket <path>      Service socket (default: $TADPOLE_SOCKET, else
                       ~/Library/Application Support/Tadpole/tadpole.sock).
  -h, --help           Show this text.
  -V, --version        Show the version.

exit codes:
  0  done
  1  unexpected failure (timeout, unreadable reply, local error)
  2  wrong command line
  3  the Tadpole service is not running (a normal state)
  4  the service refused the request and said why
  5  doctor found something that needs a look";

/// Help for one command, for the commands that write or change something outside the
/// service: what it does, what it writes, what it refuses. `None` for everything else, which
/// keeps the general text.
pub(super) fn topic_help(words: &[String]) -> Option<&'static str> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    Some(match words.as_slice() {
        ["setup"] => SETUP_HELP,
        ["uninstall"] => UNINSTALL_HELP,
        ["service", "start"] => SERVICE_START_HELP,
        ["service", "stop"] => SERVICE_STOP_HELP,
        ["service", "status"] => SERVICE_STATUS_HELP,
        ["service", "install"] => SERVICE_INSTALL_HELP,
        ["service", "uninstall"] => SERVICE_UNINSTALL_HELP,
        ["app", "install-login"] => APP_INSTALL_LOGIN_HELP,
        ["app", "uninstall-login"] => APP_UNINSTALL_LOGIN_HELP,
        other => return crate::help::command_help(other),
    })
}

const SETUP_HELP: &str = "\
tadpole setup [--dry-run] [--yes]

Check this Mac and put Tadpole in place, one step at a time. It prints every step first and asks
before it changes anything; it never uses sudo and never downloads anything. Safe to repeat: a step
that is already done says so, and a run that stopped half way is finished by the next one.
Writes: ~/.tadpole/install.json (the record of what setup did, so it can be undone), the programs in ~/.tadpole/bin and
the Git shim in ~/.tadpole/shimbin (with the real Git pinned), and starts the service. Only with their own flag or a
yes: one PATH line in your shell file, a launchd agent for the service at login, a launchd agent for the app at login.
Refuses: as root, off macOS or before macOS 14, on a Mac without Apple silicon, when the home folder
is not on APFS, when there is no real Git, and when ~/.tadpole/install.json is there but unreadable
or is a link (it is never overwritten).
  --dry-run          Print the steps and what each would do. Changes nothing.
  --yes              Answer the question with yes. Without a terminal and without --yes, nothing runs.
                     It never adds the PATH line or a login agent by itself; those need their own flag below.
  --add-path-line    Add one line to ~/.zprofile (zsh), ~/.config/fish/config.fish (fish) or, for bash, the first of
                     ~/.bash_profile, ~/.bash_login and ~/.profile that exists (~/.bash_profile if none does).
                     `tadpole uninstall` removes exactly that line. Other shells: setup prints the line, edits nothing.
  --login-service    Make the service start at every login (launchd agent, runs ~/.tadpole/bin/tadpoled).
  --login-app        Open the app at every login (launchd agent, opens the recorded Tadpole.app).
  --no-service       Do not start the service.
  --repo <path>      Enrol this repository, after a read-only look at it (disk, worktrees already there,
                     submodules, LFS and filters, hooks). Repeat for more. Without it, setup asks about the
                     repository you are standing in and never searches your folders.
  --self-test        Make a throwaway repository in the temporary folder, create one worktree through the
                     shim, check it was made by cloning, delete everything. Touches none of your repositories.
  --rollback         Put the one previous version back (kept in ~/.tadpole/previous by the last upgrade) and start
                     it. The service's state is put back from the copy taken before the upgrade only when the old
                     service says the state is too new for it; a copy of the current state is kept first.
                     Not to 0.1.0-alpha.1, alpha.2 or alpha.3: it says how to install those again.
                     Combine only with --yes, --dry-run, --restore-state or --keep-app.
  --restore-state    With --rollback: put the saved state back even when the old service gave no such sign (it
                     did not start for another reason). A copy of the current state is kept first.
  --retire-rollback  Stop keeping the previous version for --rollback: move ~/.tadpole/previous/<version> to
                     ~/.tadpole/retired/. Needed before adding shell lines when that version cannot keep them.
                     Combine only with --yes or --dry-run.
  --keep-app         When setup upgrades the programs, or with --rollback, leave the Tadpole app that is running
                     open instead of asking it to quit. Restart the app yourself afterwards if you want.
  --upgrade-only     Finish an update and nothing else: replace the programs in ~/.tadpole with this version's,
                     keep the previous ones and restart the service. Never touches shell files, login items or
                     repositories. Stops with nothing changed when a decision is needed (not set up, a kept version
                     in the way, programs changed outside Tadpole, a rollback you chose, a downgrade, a missing
                     pinned Git). Goes only with --yes, --keep-app, --app, --events, --git and --release-hold.
                     Output gains `finish` (what is true afterwards).
  --release-hold     With --upgrade-only: you went back with --rollback and now want this version again.
  --events           Print progress on stderr, one JSON object per line (plan, step started/done/failed, waiting).
  --only <step>      Run, and report, only this step; repeat for more. The steps, in order: preflight, manifest,
                     upgrade-prep, binaries, shim, path-line, service-login, service, upgrade-verify, enrol,
                     selftest, app, app-login. Every step is still looked at (nothing is written for the ones left
                     out), and a step that needs an earlier one which is not done yet stops with nothing changed
                     and names it. Output gains `only`; each step keeps its own number. No doctor report or what-now list at
                     the end. Does not go with --rollback.
  --from <dir>       The folder holding tadpole, tadpoled and the shim (default: where this program is).
  --app <path>       Where Tadpole.app is (default: the app this program is inside, else ~/.tadpole/Tadpole.app).
  --git <path>       The real Git for the shim to pin (default: the first real Git on PATH; kept once chosen).
  --shell <name>     zsh, bash or fish: which shell's file gets the PATH line (default: from $SHELL).
                     Repeat to review each file separately in a terminal. Default No.
  --shell-plan       Preview just the specified shell files, including a single --shell.
  --apply-shell-plan <fingerprint>
                     Apply this exact preview with the same selectors. Install first.
                     No other setup step runs. A link needs terminal confirmation.
  --shells detected  Preview detected shells without running them. No setup steps run.
  --shells all       Also show missing supported shells. Neither preview writes, even with --yes.
                     Use --json for shell_inventory. Do not combine --shells and --shell.
Undo: `tadpole uninstall`.";

const UNINSTALL_HELP: &str = "\
tadpole uninstall [--dry-run] [--yes] [--purge]

Undo what `tadpole setup` did, as recorded in ~/.tadpole/install.json, and nothing else: the PATH line (only
if it is still exactly that line), the login agents, the service, and the programs and shim setup placed (only
while they are still the files setup placed). Safe to stop half way and to run again.
Writes: removes those things and, last, ~/.tadpole/install.json. It leaves your repositories and every
worktree, the Tadpole app, and (without --purge) the registry in ~/Library/Application Support/Tadpole, the log
in ~/Library/Logs/Tadpole and each enrolled repository's `.git/tadpole` marker; it says so.
Refuses: when ~/.tadpole/install.json is there but unreadable (nothing is guessed). Without a terminal and
without --yes nothing runs.
  --dry-run          Print what would be removed. Changes nothing.
  --yes              Answer the questions with yes.
  --purge            Also release and purge the repositories setup enrolled (while the service is up), and, after
                     a second question naming them, delete the registry and log folders. Worktrees stay.
                     Only the repositories setup enrolled: one enrolled with `tadpole enroll` is not in the
                     record and keeps its `.git/tadpole` folder; run `tadpole release --purge <repo>` there first.";

const SERVICE_START_HELP: &str = "\
tadpole service start [--dir <dir>] [--daemon <path>]

Start the Tadpole service (`tadpoled`): through its launchd agent if `service install` has
been run, otherwise as a background child process.
Writes: the service's own socket, registry, log and pid file in --dir (default: ~/Library/Application Support/Tadpole).
Refuses: when the --daemon program is not there, or when something else is listening on the socket.
If the service is already running it says so and starts nothing.
  --dir <dir>        Where the service keeps its files.
  --daemon <path>    The `tadpoled` to run (default: the one next to this program).";

const SERVICE_STOP_HELP: &str = "\
tadpole service stop [--dir <dir>]

Stop the Tadpole service. Plain Git and the shim keep working.
Writes: nothing outside the service's own files; it removes no login item and no launchd agent.
Refuses: nothing; it says so when the service is not running.
  --dir <dir>        Where the service keeps its files.";

const SERVICE_STATUS_HELP: &str = "\
tadpole service status [--dir <dir>]

Say whether the service is running, how (launchd agent or manual process) and since when.
Writes: nothing.
Refuses: nothing. Exit code 3 means it is not running (a normal state).
  --dir <dir>        Where the service keeps its files.";

const SERVICE_INSTALL_HELP: &str = "\
tadpole service install [--dir <dir>] [--daemon <path>]

Opt in: make the service start by itself at login and after a restart, as a launchd user
agent (io.github.dills122.tadpole.service). Safe to repeat: the same agent again changes
nothing, a different program reloads it.
Writes: one file, ~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist, and loads it for your user.
Refuses: as root, off macOS, when the --daemon program is not there, when a manual service holds the socket,
and when a file of that name exists that Tadpole did not write (it is left alone).
Undo: `tadpole service uninstall`.
  --dir <dir>        Where the service keeps its files.
  --daemon <path>    The `tadpoled` the agent runs (default: ~/.tadpole/bin/tadpoled from the install record). App bundle paths are refused.";

const SERVICE_UNINSTALL_HELP: &str = "\
tadpole service uninstall [--dir <dir>]

Undo `service install`: unload the agent and delete the file it wrote.
Writes: nothing new; it deletes only the agent file that carries Tadpole's mark. The service's
state, logs and the shim stay in place.
Refuses: as root and off macOS; a file of that name that Tadpole did not write is left alone.
  --dir <dir>        Where the service keeps its files.";

const APP_INSTALL_LOGIN_HELP: &str = "\
tadpole app install-login

Opt in: open ~/.tadpole/Tadpole.app at every login, as a launchd user agent
(io.github.dills122.tadpole.app). Safe to repeat.
Writes: one file, ~/Library/LaunchAgents/io.github.dills122.tadpole.app.plist. It loads nothing now and starts no app.
Refuses: as root, off macOS, when there is no ~/.tadpole/Tadpole.app (build it with
scripts/make-app-bundle.sh), and when a file of that name exists that Tadpole did not write.
Undo: `tadpole app uninstall-login`.";

const APP_UNINSTALL_LOGIN_HELP: &str = "\
tadpole app uninstall-login

Undo `app install-login`: delete the login agent file it wrote.
Writes: nothing new; it deletes only the agent file that carries Tadpole's mark. It does not quit
the app or delete the bundle.
Refuses: as root and off macOS; a file of that name that Tadpole did not write is left alone.";
