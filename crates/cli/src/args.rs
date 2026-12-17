//! Command-line parsing. No dependencies: the grammar is small and fixed.

use std::path::PathBuf;

use crate::error::CliError;
use crate::setup::{path_line::Shell, shell_inventory::Selection};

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
pub fn topic_help(words: &[String]) -> Option<&'static str> {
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
                     Combine only with --yes, --dry-run, --restore-state or --keep-app.
  --restore-state    With --rollback: put the saved state back even when the old service gave no such sign (it
                     did not start for another reason). A copy of the current state is kept first.
  --remove-added-shell-lines
                     With --rollback to a version that cannot change the newer PATH records: first remove
                     exactly each PATH line Tadpole added beyond the single one that version records. Without
                     it, those lines stay in place and recorded, and that version's uninstall and launchers
                     commands refuse until you update again.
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

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Enroll {
        path: Option<String>,
    },
    Pause {
        repo: Option<String>,
    },
    Resume {
        repo: Option<String>,
    },
    Release {
        repo: Option<String>,
        purge: bool,
        yes: bool,
    },
    Status,
    /// `launchers list [--all]`: read only.
    LaunchersList {
        all: bool,
    },
    /// `launchers verify <name|all>`: read only.
    LaunchersProbe {
        name: String,
    },
    LaunchersVerify {
        name: String,
    },
    /// `launchers setup <name> [--dry-run] [--yes] [--add-path-line] [--shell <zsh|bash|fish>]`.
    LaunchersSetup {
        name: String,
        dry_run: bool,
        yes: bool,
        add_path_line: bool,
        shell: Option<String>,
    },
    /// `launchers undo <name|all> [--dry-run] [--yes] [--expect-line keep|remove]`.
    LaunchersUndo {
        name: String,
        dry_run: bool,
        yes: bool,
        /// What the preview the person confirmed said about the PATH line: `Some(true)` remove,
        /// `Some(false)` keep. The run stops when its own plan disagrees.
        expect_remove_line: Option<bool>,
    },
    Inventory {
        repo: Option<String>,
    },
    /// `cleanup [<repo>] [--dry-run | --apply [--yes]]`.
    Cleanup {
        repo: Option<String>,
        apply: bool,
        yes: bool,
    },
    /// `settings [get [<repo>]]`.
    Settings {
        repo: Option<String>,
    },
    /// `settings set <key> <value> [--repo <repo>]`.
    SettingsSet {
        key: String,
        value: String,
        repo: Option<String>,
    },
    Space {
        repo: Option<String>,
    },
    /// `remove <path-or-worktree-id> [--yes]`: one worktree, never forced.
    Remove {
        target: String,
        yes: bool,
    },
    Coverage,
    /// `trust [--paths]`: read-only facts report.
    Trust {
        paths: bool,
    },
    ShellDoctor {
        probe: Option<Shell>,
    },
    Doctor {
        shim_dir: Option<String>,
    },
    DepsStatus {
        path: Option<String>,
    },
    ShimInstall {
        dir: String,
        shim: Option<String>,
    },
    ServiceStart {
        dir: Option<String>,
        daemon: Option<String>,
    },
    ServiceStop {
        dir: Option<String>,
    },
    ServiceStatus {
        dir: Option<String>,
    },
    ServiceInstall {
        dir: Option<String>,
        daemon: Option<String>,
    },
    ServiceUninstall {
        dir: Option<String>,
    },
    AppInstallLogin,
    AppUninstallLogin,
    Uninstall {
        dry_run: bool,
        yes: bool,
        purge: bool,
    },
    ShellPlan(crate::setup::shell_inventory::write::Request),
    Setup {
        dry_run: bool,
        yes: bool,
        flags: crate::setup::Flags,
    },
    Help,
    /// `--help` after one of the commands that has its own text (see [`topic_help`]).
    HelpTopic(&'static str),
    Version,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Invocation {
    pub json: bool,
    pub socket: Option<PathBuf>,
    pub command: Command,
}

/// Check a `settings set` line before anything is sent. Only `inactivity_days` can be set
/// here: a whole number of days, at least 1; `default` clears a repository's own number.
fn settings_value(key: &str, value: &str, for_repo: bool) -> Result<(), CliError> {
    if key != "inactivity_days" {
        return Err(CliError::Usage(format!(
            "`{key}` cannot be set here. The setting you can change is `inactivity_days`."
        )));
    }
    if value == "default" {
        return if for_repo {
            Ok(())
        } else {
            Err(CliError::Usage(
                "`default` only applies with --repo <repo> (it gives the repository back the app default). Give a number of days.".into(),
            ))
        };
    }
    // The cleanup policy ignores anything above this (it falls back to its default), so a
    // larger number would be accepted, stored and then silently not used.
    const MAX_DAYS: u32 = tadpole_core::classify::activity::MAX_INACTIVITY_DAYS;
    match value.parse::<u32>() {
        Ok(n) if (1..=MAX_DAYS).contains(&n) => Ok(()),
        _ => Err(CliError::Usage(format!(
            "`inactivity_days` is a whole number of days from 1 to {MAX_DAYS} (or `default` with --repo). Got `{value}`."
        ))),
    }
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Invocation, CliError> {
    let mut json = false;
    let mut socket = None;
    let mut positional: Vec<String> = Vec::new();
    // Per-command options; each is checked against the command below.
    let mut dir = None;
    let mut shim = None;
    let mut daemon = None;
    let mut shim_dir = None;
    let mut expect_line: Option<String> = None;
    let mut repo_opt = None;
    let mut repos_all: Vec<String> = Vec::new();
    let mut purge = false;
    let mut apply = false;
    let mut dry_run = false;
    let mut yes = false;
    let mut paths = false;
    let mut all = false;
    let mut setup = crate::setup::Flags::default();
    let mut named = Vec::new();
    let mut probe_login = false;
    let mut repeated = false;
    let mut bulk = None;
    let mut fingerprint = None;
    let mut shell_plan = false;
    let mut doctor_shells = false;
    let mut probe_shell = None;
    // The first setup-only option given, to refuse it on any other command.
    let mut setup_given: Option<&'static str> = None;
    let mut help = false;
    let mut version = false;
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--socket" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--socket needs a path.".into()))?;
                socket = Some(PathBuf::from(v));
            }
            other if other.starts_with("--socket=") => {
                socket = Some(PathBuf::from(&other["--socket=".len()..]));
            }
            "--purge" => purge = true,
            "--apply" => apply = true,
            "--dry-run" => dry_run = true,
            "--yes" | "-y" => yes = true,
            "--paths" => paths = true,
            "--all" => all = true,
            "--add-path-line"
            | "--login-service"
            | "--login-app"
            | "--no-service"
            | "--self-test"
            | "--rollback"
            | "--restore-state"
            | "--keep-app"
            | "--remove-added-shell-lines"
            | "--retire-rollback"
            | "--upgrade-only"
            | "--events"
            | "--release-hold" => {
                let (name, slot): (&'static str, &mut bool) = match arg.as_str() {
                    "--add-path-line" => ("--add-path-line", &mut setup.add_path_line),
                    "--login-service" => ("--login-service", &mut setup.login_service),
                    "--login-app" => ("--login-app", &mut setup.login_app),
                    "--self-test" => ("--self-test", &mut setup.self_test),
                    "--rollback" => ("--rollback", &mut setup.rollback),
                    "--restore-state" => ("--restore-state", &mut setup.restore_state),
                    "--keep-app" => ("--keep-app", &mut setup.keep_app),
                    "--remove-added-shell-lines" => (
                        "--remove-added-shell-lines",
                        &mut setup.remove_added_shell_lines,
                    ),
                    "--retire-rollback" => ("--retire-rollback", &mut setup.retire_rollback),
                    "--upgrade-only" => ("--upgrade-only", &mut setup.upgrade_only),
                    "--events" => ("--events", &mut setup.events),
                    "--release-hold" => ("--release-hold", &mut setup.release_hold),
                    _ => ("--no-service", &mut setup.no_service),
                };
                *slot = true;
                setup_given.get_or_insert(name);
            }
            "--only" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--only needs a step name.".into()))?;
                setup.only.push(v);
                setup_given.get_or_insert("--only");
            }
            "--probe-login-shell" => probe_login = true,
            "--shell-plan" => shell_plan = true,
            "--apply-shell-plan" => {
                let fp = args
                    .next()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or_else(|| {
                        CliError::Usage("Give the fingerprint from the shell preview.".into())
                    })?;
                if fingerprint.replace(fp).is_some() {
                    return Err(CliError::Usage(
                        "Give only one shell plan fingerprint.".into(),
                    ));
                }
            }
            "--shells" => {
                if bulk.is_some() || doctor_shells {
                    return Err(CliError::Usage("Give --shells only once.".into()));
                }
                if !matches!(args.peek().map(String::as_str), Some("detected" | "all")) {
                    doctor_shells = true;
                    continue;
                }
                bulk = Some(match args.next().as_deref() {
                    Some("detected") => Selection::Detected,
                    Some("all") => Selection::All,
                    _ => return Err(CliError::Usage("--shells needs detected or all.".into())),
                });
            }
            "--probe-shell" => {
                if probe_shell.is_some() {
                    return Err(CliError::Usage("Probe one shell at a time.".into()));
                }
                probe_shell = Some(
                    args.next()
                        .as_deref()
                        .and_then(Shell::from_name)
                        .ok_or_else(|| {
                            CliError::Usage("--probe-shell needs zsh, bash or fish.".into())
                        })?,
                );
            }
            "--shell" => {
                let name = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--shell needs a name.".into()))?;
                let shell = Shell::from_name(&name).ok_or_else(|| {
                    CliError::Usage(format!("Unknown shell {name}. Use zsh, bash or fish."))
                })?;
                if !named.contains(&shell) {
                    named.push(shell);
                }
                if setup.shell.is_some() {
                    // Even a repeated identical name must never enter the single-file writer.
                    repeated = true;
                }
                setup.shell = Some(name);
                setup_given.get_or_insert("--shell");
            }
            "--from" | "--app" | "--git" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("{arg} needs a value.")))?;
                let (name, slot): (&'static str, &mut Option<String>) = match arg.as_str() {
                    "--from" => ("--from", &mut setup.from),
                    "--app" => ("--app", &mut setup.app),
                    _ => ("--git", &mut setup.git),
                };
                *slot = Some(v);
                setup_given.get_or_insert(name);
            }
            "--expect-line" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage("--expect-line needs keep or remove.".into()))?;
                expect_line = Some(v);
            }
            "--dir" | "--shim" | "--daemon" | "--shim-dir" | "--repo" => {
                let v = args
                    .next()
                    .ok_or_else(|| CliError::Usage(format!("{arg} needs a value.")))?;
                match arg.as_str() {
                    "--dir" => dir = Some(v),
                    "--shim" => shim = Some(v),
                    "--daemon" => daemon = Some(v),
                    "--repo" => {
                        repos_all.push(v.clone());
                        repo_opt = Some(v);
                    }
                    _ => shim_dir = Some(v),
                }
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(CliError::Usage(format!("Unknown option {other}.")));
            }
            _ => positional.push(arg),
        }
    }
    let make = |command| Invocation {
        json,
        socket: socket.clone(),
        command,
    };
    if help {
        return Ok(make(
            topic_help(&positional).map_or(Command::Help, Command::HelpTopic),
        ));
    }
    if version {
        return Ok(make(Command::Version));
    }
    let mut positional = positional.into_iter();
    let Some(name) = positional.next() else {
        return Err(CliError::Usage("No command given.".into()));
    };
    let rest: Vec<String> = positional.collect();
    // An option given to a command that does not take it is a mistake, not a no-op.
    let only = |allowed: &[&str]| -> Result<(), CliError> {
        let given = [
            ("--dir", dir.is_some()),
            ("--shim", shim.is_some()),
            ("--daemon", daemon.is_some()),
            ("--shim-dir", shim_dir.is_some()),
            ("--probe-login-shell", probe_login),
            ("--expect-line", expect_line.is_some()),
            ("--repo", repo_opt.is_some()),
            ("--purge", purge),
            ("--apply", apply),
            ("--dry-run", dry_run),
            ("--yes", yes),
            ("--paths", paths),
            ("--all", all),
        ];
        // `launchers setup` takes the two setup options that choose and allow the PATH line.
        let launchers_setup = name == "launchers"
            && rest
                .first()
                .is_some_and(|s| s == "setup" || (s == "undo" && !named.is_empty()))
            && setup_given.is_some_and(|f| f == "--add-path-line" || f == "--shell")
            && !(!setup.only.is_empty()
                || setup.login_service
                || setup.login_app
                || setup.no_service
                || setup.self_test
                || setup.rollback
                || setup.restore_state
                || setup.keep_app
                || setup.remove_added_shell_lines
                || setup.retire_rollback
                || setup.upgrade_only
                || setup.events
                || setup.release_hold
                || setup.from.is_some()
                || setup.app.is_some()
                || setup.git.is_some());
        if name != "setup" && !launchers_setup {
            if let Some(flag) = setup_given {
                return Err(CliError::Usage(format!(
                    "`{flag}` does not apply to `{name}`."
                )));
            }
        }
        match given
            .iter()
            .find(|(flag, set)| *set && !allowed.contains(flag))
        {
            Some((flag, _)) => Err(CliError::Usage(format!(
                "`{flag}` does not apply to `{name}`."
            ))),
            None => Ok(()),
        }
    };
    if doctor_shells || probe_shell.is_some() {
        if name != "doctor"
            || !doctor_shells
            || !rest.is_empty()
            || shell_plan
            || fingerprint.is_some()
        {
            return Err(CliError::Usage(
                "Use doctor --shells [--probe-shell zsh|bash|fish] or setup --shells detected|all."
                    .into(),
            ));
        }
        only(&[])?;
        return Ok(make(Command::ShellDoctor { probe: probe_shell }));
    }
    if repeated
        || bulk.is_some()
        || fingerprint.is_some()
        || shell_plan
        || (name == "launchers" && rest.first().is_some_and(|s| s == "undo") && !named.is_empty())
    {
        let (launcher, undo) = match (name.as_str(), rest.as_slice()) {
            ("setup", []) => (None, false),
            ("launchers", [sub, id]) if sub == "setup" || sub == "undo" => {
                (Some(id.clone()), sub == "undo")
            }
            _ => {
                return Err(CliError::Usage(
                    "Shell plans require setup, launchers setup or launchers undo.".into(),
                ))
            }
        };
        only(&["--dry-run", "--yes"])?;
        if bulk.is_some() && !named.is_empty() {
            return Err(CliError::Usage(
                "Choose --shell or --shells, not both.".into(),
            ));
        }
        if dry_run && fingerprint.is_some() {
            return Err(CliError::Usage(
                "Preview and apply the shell plan separately.".into(),
            ));
        }
        if named.is_empty() && bulk.is_none() && !undo {
            return Err(CliError::Usage("Choose the shells to review.".into()));
        }
        setup.shell = None;
        if setup != crate::setup::Flags::default() {
            return Err(CliError::Usage(
                "Use shell plans separately from other setup flags.".into(),
            ));
        }
        let prompt = bulk.is_none() && !shell_plan && !yes && !dry_run;
        let grant_single = undo
            && yes
            && !dry_run
            && !shell_plan
            && !repeated
            && bulk.is_none()
            && named.len() == 1
            && fingerprint.is_none();
        let selection = bulk.unwrap_or({
            if named.is_empty() {
                Selection::All
            } else {
                Selection::Named(named)
            }
        });
        return Ok(make(Command::ShellPlan(
            crate::setup::shell_inventory::write::Request {
                selection,
                launcher,
                undo,
                fingerprint,
                prompt,
                grant_single,
            },
        )));
    }
    let no_args = |command: Command, rest: &[String]| {
        only(&[])?;
        if rest.is_empty() {
            Ok(make(command))
        } else {
            Err(CliError::Usage(format!("`{name}` takes no arguments.")))
        }
    };
    let one_optional = |rest: &[String]| match rest {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        _ => Err(CliError::Usage(format!(
            "`{name}` takes at most one argument."
        ))),
    };
    match name.as_str() {
        "enroll" => {
            only(&[])?;
            Ok(make(Command::Enroll {
                path: one_optional(&rest)?,
            }))
        }
        "pause" => {
            only(&[])?;
            Ok(make(Command::Pause {
                repo: one_optional(&rest)?,
            }))
        }
        "resume" => {
            only(&[])?;
            Ok(make(Command::Resume {
                repo: one_optional(&rest)?,
            }))
        }
        "release" => {
            only(&["--purge", "--yes"])?;
            if yes && !purge {
                return Err(CliError::Usage(
                    "`--yes` only answers the question `--purge` asks.".into(),
                ));
            }
            Ok(make(Command::Release {
                repo: one_optional(&rest)?,
                purge,
                yes,
            }))
        }
        "cleanup" => {
            only(&["--apply", "--dry-run", "--yes"])?;
            if apply && dry_run {
                return Err(CliError::Usage(
                    "Use either --dry-run (the default: show what would be removed) or --apply, not both.".into(),
                ));
            }
            if yes && !apply {
                return Err(CliError::Usage(
                    "`--yes` only answers the question `--apply` asks.".into(),
                ));
            }
            Ok(make(Command::Cleanup {
                repo: one_optional(&rest)?,
                apply,
                yes,
            }))
        }
        "remove" => {
            only(&["--yes"])?;
            let Some(target) = one_optional(&rest)? else {
                return Err(CliError::Usage(
                    "`remove` needs the worktree's folder (or its id): `tadpole remove <path>`."
                        .into(),
                ));
            };
            Ok(make(Command::Remove { target, yes }))
        }
        "uninstall" => {
            only(&["--yes", "--dry-run", "--purge"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`uninstall` takes no arguments.".into()));
            }
            Ok(make(Command::Uninstall {
                dry_run,
                yes,
                purge,
            }))
        }
        "setup" => {
            only(&["--yes", "--dry-run", "--repo"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`setup` takes no arguments.".into()));
            }
            if !setup.only.is_empty() && setup.rollback {
                return Err(CliError::Usage(
                    "`--only` chooses steps of a setup run; it does not go with `--rollback`."
                        .into(),
                ));
            }
            if setup.restore_state && !setup.rollback {
                return Err(CliError::Usage(
                    "`--restore-state` goes only with `--rollback`.".into(),
                ));
            }
            if setup.remove_added_shell_lines && !setup.rollback {
                return Err(CliError::Usage(
                    "`--remove-added-shell-lines` goes only with `--rollback`.".into(),
                ));
            }
            if setup.release_hold && !setup.upgrade_only {
                return Err(CliError::Usage(
                    "`--release-hold` goes only with `--upgrade-only`.".into(),
                ));
            }
            if setup.upgrade_only {
                // #909: finishing an update changes nothing else, so nothing else is accepted.
                let other = [
                    ("--dry-run", dry_run),
                    ("--rollback", setup.rollback),
                    ("--restore-state", setup.restore_state),
                    ("--retire-rollback", setup.retire_rollback),
                    ("--remove-added-shell-lines", setup.remove_added_shell_lines),
                    ("--add-path-line", setup.add_path_line),
                    ("--shell", setup.shell.is_some()),
                    ("--login-service", setup.login_service),
                    ("--login-app", setup.login_app),
                    ("--no-service", setup.no_service),
                    ("--repo", !repos_all.is_empty()),
                    ("--self-test", setup.self_test),
                    ("--only", !setup.only.is_empty()),
                    ("--from", setup.from.is_some()),
                ];
                if let Some((flag, _)) = other.iter().find(|(_, set)| *set) {
                    return Err(CliError::Usage(format!(
                        "`{flag}` does not go with `--upgrade-only`: finishing an update changes only Tadpole's programs in ~/.tadpole."
                    )));
                }
            }
            if setup.events && (dry_run || setup.rollback || setup.retire_rollback) {
                return Err(CliError::Usage(
                    "`--events` reports the steps of a setup run that changes something; it does not go with `--dry-run`, `--rollback` or `--retire-rollback`.".into(),
                ));
            }
            if setup.retire_rollback {
                let lone = crate::setup::Flags {
                    retire_rollback: true,
                    ..crate::setup::Flags::default()
                };
                if setup != lone || !repos_all.is_empty() {
                    return Err(CliError::Usage(
                        "`--retire-rollback` goes only with `--yes` or `--dry-run`.".into(),
                    ));
                }
            }
            setup.repos = repos_all.clone();
            Ok(make(Command::Setup {
                dry_run,
                yes,
                flags: setup,
            }))
        }
        "inventory" => {
            only(&[])?;
            Ok(make(Command::Inventory {
                repo: one_optional(&rest)?,
            }))
        }
        "settings" => match rest.as_slice() {
            [] => {
                only(&[])?;
                Ok(make(Command::Settings { repo: None }))
            }
            [sub] if sub == "get" => {
                only(&[])?;
                Ok(make(Command::Settings { repo: None }))
            }
            [sub, repo] if sub == "get" => {
                only(&[])?;
                Ok(make(Command::Settings {
                    repo: Some(repo.clone()),
                }))
            }
            [sub, key, value] if sub == "set" => {
                only(&["--repo"])?;
                settings_value(key, value, repo_opt.is_some())?;
                Ok(make(Command::SettingsSet {
                    key: key.clone(),
                    value: value.clone(),
                    repo: repo_opt.clone(),
                }))
            }
            _ => Err(CliError::Usage(
                "Use `tadpole settings`, `tadpole settings get [<repo>]` or `tadpole settings set inactivity_days <days|default> [--repo <repo>]`."
                    .into(),
            )),
        },
        "space" => {
            only(&[])?;
            Ok(make(Command::Space {
                repo: one_optional(&rest)?,
            }))
        }
        "status" => no_args(Command::Status, &rest),
        "launchers" => match rest.as_slice() {
            [sub] if sub == "list" => {
                only(&["--all"])?;
                Ok(make(Command::LaunchersList { all }))
            }
            [sub, which] if sub == "verify" => {
                only(&["--probe-login-shell"])?;
                if probe_login{return Ok(make(Command::LaunchersProbe{name:which.clone()}));}
                Ok(make(Command::LaunchersVerify {
                    name: which.clone(),
                }))
            }
            [sub, which] if sub == "setup" => {
                only(&["--dry-run", "--yes"])?;
                Ok(make(Command::LaunchersSetup {
                    name: which.clone(),
                    dry_run,
                    yes,
                    add_path_line: setup.add_path_line,
                    shell: setup.shell.clone(),
                }))
            }
            [sub, which] if sub == "undo" => {
                only(&["--dry-run", "--yes", "--expect-line"])?;
                let expect_remove_line = match expect_line.as_deref() {
                    None => None,
                    Some("remove") => Some(true),
                    Some("keep") => Some(false),
                    Some(other) => {
                        return Err(CliError::Usage(format!(
                            "`--expect-line {other}`: use keep or remove."
                        )))
                    }
                };
                Ok(make(Command::LaunchersUndo {
                    name: which.clone(),
                    dry_run,
                    yes,
                    expect_remove_line,
                }))
            }
            _ => Err(CliError::Usage(
                "Use `tadpole launchers list [--all]`, `verify <name|all>`, `setup <name>` or `undo <name|all>`."
                    .into(),
            )),
        },
        "coverage" => no_args(Command::Coverage, &rest),
        "trust" => {
            only(&["--paths"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`trust` takes no arguments.".into()));
            }
            Ok(make(Command::Trust { paths }))
        }
        "doctor" => {
            only(&["--shim-dir"])?;
            if !rest.is_empty() {
                return Err(CliError::Usage("`doctor` takes no arguments.".into()));
            }
            Ok(make(Command::Doctor { shim_dir }))
        }
        "help" => no_args(Command::Help, &rest),
        "deps" => {
            only(&[])?;
            match rest.as_slice() {
                [sub] if sub == "status" => Ok(make(Command::DepsStatus { path: None })),
                [sub, path] if sub == "status" => Ok(make(Command::DepsStatus {
                    path: Some(path.clone()),
                })),
                _ => Err(CliError::Usage(
                    "Use `tadpole deps status [<path>]`.".into(),
                )),
            }
        }
        "shim" => {
            only(&["--dir", "--shim"])?;
            match rest.as_slice() {
                [sub] if sub == "install" => {
                    let dir = dir.clone().ok_or_else(|| {
                        CliError::Usage(
                            "`shim install` needs --dir <dir>: the directory to put the shim in. \
                             Tadpole never picks a directory on your PATH for you."
                                .into(),
                        )
                    })?;
                    Ok(make(Command::ShimInstall {
                        dir,
                        shim: shim.clone(),
                    }))
                }
                _ => Err(CliError::Usage(
                    "Use `tadpole shim install --dir <dir>`.".into(),
                )),
            }
        }
        "service" => {
            only(&["--dir", "--daemon"])?;
            let no_daemon = |sub: &str| {
                if daemon.is_some() {
                    Err(CliError::Usage(format!(
                        "`--daemon` does not apply to `service {sub}`."
                    )))
                } else {
                    Ok(())
                }
            };
            match rest.as_slice() {
                [sub] if sub == "start" => Ok(make(Command::ServiceStart {
                    dir: dir.clone(),
                    daemon: daemon.clone(),
                })),
                [sub] if sub == "install" => Ok(make(Command::ServiceInstall {
                    dir: dir.clone(),
                    daemon: daemon.clone(),
                })),
                [sub] if sub == "stop" => {
                    no_daemon("stop")?;
                    Ok(make(Command::ServiceStop { dir: dir.clone() }))
                }
                [sub] if sub == "status" => {
                    no_daemon("status")?;
                    Ok(make(Command::ServiceStatus { dir: dir.clone() }))
                }
                [sub] if sub == "uninstall" => {
                    no_daemon("uninstall")?;
                    Ok(make(Command::ServiceUninstall { dir: dir.clone() }))
                }
                _ => Err(CliError::Usage(
                    "Use `tadpole service start`, `stop`, `status`, `install` or `uninstall`."
                        .into(),
                )),
            }
        }
        "app" => {
            only(&[])?;
            match rest.as_slice() {
                [sub] if sub == "install-login" => Ok(make(Command::AppInstallLogin)),
                [sub] if sub == "uninstall-login" => Ok(make(Command::AppUninstallLogin)),
                _ => Err(CliError::Usage(
                    "Use `tadpole app install-login` or `tadpole app uninstall-login`.".into(),
                )),
            }
        }
        other => Err(CliError::Usage(format!(
            "Unknown command `{other}`.{}",
            did_you_mean(other)
        ))),
    }
}

/// Every first word `parse` accepts, for the "did you mean" hint.
const COMMAND_NAMES: [&str; 21] = [
    "enroll",
    "pause",
    "resume",
    "release",
    "status",
    "inventory",
    "cleanup",
    "settings",
    "space",
    "remove",
    "coverage",
    "deps",
    "launchers",
    "doctor",
    "trust",
    "shim",
    "setup",
    "uninstall",
    "service",
    "app",
    "help",
];

/// Commands that remove something. A near miss may name one of these only after a single slip:
/// two edits away is a different word (`install` is two from `uninstall`), and a hint that points
/// a person at the command that takes Tadpole or their worktrees away is worse than no hint.
const DESTRUCTIVE_COMMANDS: [&str; 4] = ["uninstall", "remove", "release", "cleanup"];

/// Words a person types when they want to install Tadpole. Nothing named `install` exists at the top
/// level; the answer is `setup`.
const INSTALL_WORDS: [&str; 3] = ["install", "installs", "instal"];

/// ` Did you mean `status`?` when `typed` is a close miss of one command, else nothing. Close
/// means one slip (an insert, a delete, a replaced letter or two letters swapped), or two for a
/// word of six letters or more. A command that removes things needs the one slip, whatever the
/// length. A word for installing is answered with `setup`.
fn did_you_mean(typed: &str) -> String {
    let typed = typed.to_lowercase();
    if INSTALL_WORDS.contains(&typed.as_str()) || edit_distance(&typed, "install") <= 1 {
        return " Did you mean `setup`? (`tadpole setup` installs Tadpole.)".into();
    }
    let allowed = if typed.chars().count() >= 6 { 2 } else { 1 };
    COMMAND_NAMES
        .iter()
        .map(|name| (edit_distance(&typed, name), name))
        .filter(|(d, name)| {
            let limit = if DESTRUCTIVE_COMMANDS.contains(name) {
                allowed.min(1)
            } else {
                allowed
            };
            *d <= limit
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, name)| format!(" Did you mean `{name}`?"))
        .unwrap_or_default()
}

/// Edit distance with insertions, deletions, replacements and a swap of two neighbouring letters,
/// one each (optimal string alignment).
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut grid: Vec<Vec<usize>> = (0..=a.len())
        .map(|i| {
            let mut row = vec![0usize; b.len() + 1];
            row[0] = i;
            row
        })
        .collect();
    grid[0] = (0..=b.len()).collect();
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let same = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (grid[i - 1][j - 1] + same)
                .min(grid[i][j - 1] + 1)
                .min(grid[i - 1][j] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(grid[i - 2][j - 2] + 1);
            }
            grid[i][j] = best;
        }
    }
    grid[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Invocation, CliError> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn global_flags_may_come_anywhere() {
        let a = p(&["--json", "status"]).unwrap();
        let b = p(&["status", "--json"]).unwrap();
        assert_eq!(a, b);
        assert!(a.json);
    }

    #[test]
    fn socket_forms() {
        assert_eq!(
            p(&["--socket", "/s", "status"]).unwrap().socket,
            Some("/s".into())
        );
        assert_eq!(
            p(&["--socket=/t", "status"]).unwrap().socket,
            Some("/t".into())
        );
        assert!(p(&["status", "--socket"]).is_err());
    }

    #[test]
    fn repo_argument_is_optional() {
        assert_eq!(
            p(&["pause"]).unwrap().command,
            Command::Pause { repo: None }
        );
        assert_eq!(
            p(&["pause", "acme"]).unwrap().command,
            Command::Pause {
                repo: Some("acme".into())
            }
        );
        assert!(p(&["pause", "a", "b"]).is_err());
    }

    #[test]
    fn bad_lines_are_usage_errors() {
        for bad in [&[][..], &["nope"], &["status", "x"], &["--wat", "status"]] {
            assert!(matches!(p(bad), Err(CliError::Usage(_))), "{bad:?}");
        }
    }

    #[test]
    fn help_after_a_service_or_app_command_is_that_commands_own_text() {
        // #290: these used to print the general usage.
        for (line, needle) in [
            (&["service", "install", "--help"][..], "Writes: "),
            (&["--help", "service", "install"], "Writes: "),
            (&["service", "uninstall", "-h"], "Writes: "),
            (&["service", "status", "--help"], "Writes: "),
            (&["service", "start", "--help"], "Writes: "),
            (&["service", "stop", "--help"], "Writes: "),
            (&["app", "install-login", "--help"], "Writes: "),
            (&["app", "uninstall-login", "--help"], "Writes: "),
        ] {
            let Command::HelpTopic(text) = p(line).unwrap().command else {
                panic!("{line:?} did not give a topic help");
            };
            assert!(text.contains(needle), "{line:?}: {text}");
            assert!(text.starts_with("tadpole "), "{text}");
            assert!(text.contains("Refuses: "), "{line:?}: {text}");
            assert!(!text.contains("exit codes:"), "not the general usage");
        }
        // Anything else keeps the general text.
        assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(p(&["service", "--help"]).unwrap().command, Command::Help);
        assert_eq!(
            p(&["launchers", "list", "--help"]).unwrap().command,
            Command::Help
        );
    }

    #[test]
    fn everyday_commands_have_their_own_help_in_the_same_shape() {
        for command in [
            "status",
            "cleanup",
            "remove",
            "enroll",
            "pause",
            "resume",
            "release",
            "inventory",
            "space",
            "settings",
            "coverage",
            "doctor",
            "trust",
        ] {
            // Before and after the command word, and with an argument in between.
            for line in [
                vec![command, "--help"],
                vec!["--help", command],
                vec![command, "some-arg", "-h"],
            ] {
                let Command::HelpTopic(text) = p(&line).unwrap().command else {
                    panic!("{line:?} did not give a topic help");
                };
                assert!(
                    text.starts_with(&format!("tadpole {command}")),
                    "{line:?}: {text}"
                );
                for part in ["Writes: ", "Refuses: "] {
                    assert!(text.contains(part), "{line:?} lacks {part:?}: {text}");
                }
                assert!(!text.contains("exit codes:"), "not the general usage");
            }
        }
    }

    #[test]
    fn the_three_most_used_commands_show_examples() {
        for command in ["status", "cleanup", "remove"] {
            let Command::HelpTopic(text) = p(&[command, "--help"]).unwrap().command else {
                panic!("{command}: no topic help");
            };
            assert!(text.contains("Examples:\n  tadpole "), "{command}: {text}");
        }
    }

    #[test]
    fn the_general_help_points_at_the_command_help() {
        assert!(USAGE.contains("`tadpole <command> --help`"));
        for first in ["tadpole status", "tadpole cleanup", "tadpole remove <path>"] {
            assert!(USAGE.contains(&format!("  {first} ")), "{first}");
        }
    }

    #[test]
    fn a_mistyped_command_names_the_close_one() {
        for (typed, wanted) in [
            ("statu", "status"),
            ("stauts", "status"),
            ("cleaup", "cleanup"),
            ("remov", "remove"),
            ("Status", "status"),
            ("enrol", "enroll"),
            ("pasue", "pause"),
            ("serivce", "service"),
            ("unistall", "uninstall"),
        ] {
            let Err(CliError::Usage(m)) = p(&[typed]) else {
                panic!("{typed}: not a usage error");
            };
            assert!(
                m.starts_with(&format!(
                    "Unknown command `{typed}`. Did you mean `{wanted}`?"
                )),
                "{typed}: {m}"
            );
        }
    }

    #[test]
    fn a_word_for_installing_is_pointed_at_setup_never_at_uninstall() {
        for typed in ["install", "Install", "installs", "instal", "intall"] {
            let Err(CliError::Usage(m)) = p(&[typed]) else {
                panic!("{typed}: not a usage error");
            };
            assert!(!m.contains("uninstall"), "{typed}: {m}");
            assert!(m.contains("Did you mean `setup`?"), "{typed}: {m}");
            assert!(
                m.contains("`tadpole setup` installs Tadpole"),
                "{typed}: {m}"
            );
        }
    }

    #[test]
    fn a_destructive_command_is_only_guessed_for_a_single_slip() {
        // Two edits from a command that removes things is a different word, not a typo of it.
        for typed in [
            "install",
            "uninst",
            "unins",
            "uninstal-all",
            "reinstall",
            "clean",
            "clea",
            "remotes",
            "removal",
            "relay",
            "reload",
            "unmount",
            "uni",
            "stall",
        ] {
            let Err(CliError::Usage(m)) = p(&[typed]) else {
                panic!("{typed}: not a usage error");
            };
            for destructive in DESTRUCTIVE_COMMANDS {
                assert!(
                    !m.contains(&format!("`{destructive}`")),
                    "{typed} must not suggest {destructive}: {m}"
                );
            }
        }
        // One slip still finds it.
        for (typed, wanted) in [
            ("unistall", "uninstall"),
            ("uninstal", "uninstall"),
            ("uninstalll", "uninstall"),
            ("remov", "remove"),
            ("remvoe", "remove"),
            ("cleaup", "cleanup"),
            ("relase", "release"),
        ] {
            let Err(CliError::Usage(m)) = p(&[typed]) else {
                panic!("{typed}: not a usage error");
            };
            assert!(
                m.contains(&format!("Did you mean `{wanted}`?")),
                "{typed}: {m}"
            );
        }
    }

    #[test]
    fn no_two_edit_slip_of_a_destructive_command_suggests_it() {
        // Every way to drop two letters from each destructive name: never a suggestion for it.
        for name in DESTRUCTIVE_COMMANDS {
            let chars: Vec<char> = name.chars().collect();
            for i in 0..chars.len() {
                for j in (i + 1)..chars.len() {
                    let typed: String = chars
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| *k != i && *k != j)
                        .map(|(_, c)| *c)
                        .collect();
                    assert!(
                        !did_you_mean(&typed).contains(&format!("`{name}`")),
                        "{typed} suggests {name}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_short_word_gets_a_guess_for_one_slip_only() {
        // `stop` is not a slip of `setup`; a swapped pair still is one slip.
        assert_eq!(did_you_mean("stop"), "");
        assert_eq!(did_you_mean("pasue"), " Did you mean `pause`?");
        assert_eq!(did_you_mean("stauts"), " Did you mean `status`?");
    }

    #[test]
    fn a_command_that_is_nothing_like_one_gets_no_guess() {
        for typed in ["frobnicate", "x", "ab", "nope", "statusquo-ante"] {
            let Err(CliError::Usage(m)) = p(&[typed]) else {
                panic!("{typed}: not a usage error");
            };
            assert_eq!(m, format!("Unknown command `{typed}`."), "{typed}");
        }
    }

    #[test]
    fn every_name_in_the_hint_list_is_a_real_command() {
        // Guards the list against drifting from `parse`: a real command never reads "Unknown".
        for name in COMMAND_NAMES {
            if let Err(CliError::Usage(m)) = p(&[name]) {
                assert!(!m.starts_with("Unknown command"), "{name}: {m}");
            }
        }
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(p(&["status", "-V"]).unwrap().command, Command::Version);
    }

    #[test]
    fn release_purge_and_yes() {
        assert_eq!(
            p(&["release", "--purge", "--yes", "acme"]).unwrap().command,
            Command::Release {
                repo: Some("acme".into()),
                purge: true,
                yes: true
            }
        );
        assert_eq!(
            p(&["release"]).unwrap().command,
            Command::Release {
                repo: None,
                purge: false,
                yes: false
            }
        );
        // --yes alone would be a silent no-op; refuse it.
        assert!(p(&["release", "--yes"]).is_err());
        assert!(p(&["pause", "--purge"]).is_err());
    }

    #[test]
    fn shim_install_needs_a_directory() {
        assert_eq!(
            p(&["shim", "install", "--dir", "/d"]).unwrap().command,
            Command::ShimInstall {
                dir: "/d".into(),
                shim: None
            }
        );
        let err = p(&["shim", "install"]).unwrap_err().human();
        assert!(err.contains("--dir"), "{err}");
        assert!(p(&["shim"]).is_err());
        assert!(p(&["shim", "uninstall", "--dir", "/d"]).is_err());
        assert!(p(&["shim", "install", "--dir"]).is_err());
    }

    #[test]
    fn service_subcommands() {
        assert_eq!(
            p(&["service", "start"]).unwrap().command,
            Command::ServiceStart {
                dir: None,
                daemon: None
            }
        );
        assert_eq!(
            p(&["service", "stop", "--dir", "/s"]).unwrap().command,
            Command::ServiceStop {
                dir: Some("/s".into())
            }
        );
        assert_eq!(
            p(&["service", "install", "--dir", "/s", "--daemon", "/d"])
                .unwrap()
                .command,
            Command::ServiceInstall {
                dir: Some("/s".into()),
                daemon: Some("/d".into())
            }
        );
        assert_eq!(
            p(&["service", "uninstall"]).unwrap().command,
            Command::ServiceUninstall { dir: None }
        );
        assert_eq!(
            p(&["service", "status", "--dir", "/s"]).unwrap().command,
            Command::ServiceStatus {
                dir: Some("/s".into())
            }
        );
        assert!(p(&["service", "uninstall", "--daemon", "/x"]).is_err());
        assert!(p(&["service", "status", "--daemon", "/x"]).is_err());
        assert!(p(&["service"]).is_err());
        assert!(p(&["service", "restart"]).is_err());
        assert!(p(&["service", "stop", "--daemon", "/x"]).is_err());
        assert!(p(&["status", "--dir", "/x"]).is_err());
    }

    #[test]
    fn app_login_subcommands() {
        assert_eq!(
            p(&["app", "install-login"]).unwrap().command,
            Command::AppInstallLogin
        );
        assert_eq!(
            p(&["app", "uninstall-login"]).unwrap().command,
            Command::AppUninstallLogin
        );
        assert!(p(&["app"]).is_err());
        assert!(p(&["app", "install"]).is_err());
        assert!(p(&["app", "install-login", "--dir", "/x"]).is_err());
    }

    #[test]
    fn launchers_list_and_verify() {
        assert_eq!(
            p(&["launchers", "list"]).unwrap().command,
            Command::LaunchersList { all: false }
        );
        assert_eq!(
            p(&["launchers", "list", "--all", "--json"])
                .unwrap()
                .command,
            Command::LaunchersList { all: true }
        );
        assert_eq!(
            p(&["launchers", "verify", "claude_cli"]).unwrap().command,
            Command::LaunchersVerify {
                name: "claude_cli".into()
            }
        );
        assert!(p(&["launchers"]).is_err());
        assert!(p(&["launchers", "verify"]).is_err());
        assert!(p(&["launchers", "verify", "a", "b"]).is_err());
        assert!(p(&["launchers", "verify", "all", "--all"]).is_err());
        assert_eq!(
            p(&[
                "launchers",
                "setup",
                "claude_desktop",
                "--dry-run",
                "--json"
            ])
            .unwrap()
            .command,
            Command::LaunchersSetup {
                name: "claude_desktop".into(),
                dry_run: true,
                yes: false,
                add_path_line: false,
                shell: None,
            }
        );
        assert_eq!(
            p(&[
                "launchers",
                "setup",
                "orchestrator",
                "--yes",
                "--add-path-line",
                "--shell",
                "fish"
            ])
            .unwrap()
            .command,
            Command::LaunchersSetup {
                name: "orchestrator".into(),
                dry_run: false,
                yes: true,
                add_path_line: true,
                shell: Some("fish".into()),
            }
        );
        assert_eq!(
            p(&["launchers", "undo", "all", "--yes"]).unwrap().command,
            Command::LaunchersUndo {
                name: "all".into(),
                dry_run: false,
                yes: true,
                expect_remove_line: None,
            }
        );
        assert_eq!(
            p(&["launchers", "undo", "x", "--yes", "--expect-line", "keep"])
                .unwrap()
                .command,
            Command::LaunchersUndo {
                name: "x".into(),
                dry_run: false,
                yes: true,
                expect_remove_line: Some(false),
            }
        );
        assert!(p(&["launchers", "undo", "x", "--expect-line", "maybe"]).is_err());
        assert!(p(&["launchers", "setup", "x", "--expect-line", "keep"]).is_err());
        // Only the two PATH-line options of setup apply, and only to `launchers setup`.
        assert!(p(&["launchers", "setup", "x", "--login-app"]).is_err());
        assert!(p(&["launchers", "setup", "x", "--add-path-line", "--rollback"]).is_err());
        assert!(p(&["launchers", "setup", "x", "--shell", "tcsh"]).is_err());
        assert!(p(&["launchers", "setup", "x", "--all"]).is_err());
        assert!(p(&["launchers", "setup"]).is_err());
        assert!(p(&["launchers", "undo", "x", "--add-path-line"]).is_err());
        assert!(p(&["launchers", "verify", "x", "--add-path-line"]).is_err());
        assert!(p(&["status", "--add-path-line"]).is_err());
        // Slice 2 builds Set up and Undo (this replaces slice 1's "not parsed yet" check on
        // purpose): both parse, and both need a name.
        for sub in ["setup", "undo"] {
            assert!(p(&["launchers", sub, "claude_cli"]).is_ok(), "{sub}");
            assert!(p(&["launchers", sub]).is_err(), "{sub}");
        }
        assert!(p(&["status", "--all"]).is_err());
    }

    #[test]
    fn shell_doctor_is_a_separate_opt_in() {
        assert!(p(&["doctor", "--shells", "--json"]).is_ok());
        assert!(p(&["doctor", "--shells", "--shell-plan"]).is_err());
        assert!(p(&["doctor", "--shells", "--apply-shell-plan", &"a".repeat(64)]).is_err());
        assert!(p(&["--shells", "doctor", "--probe-shell", "zsh"]).is_ok());
        for args in [
            &["doctor", "--probe-shell", "zsh"][..],
            &["doctor", "--shells", "--probe-shell", "/tmp/zsh"],
            &["doctor", "--shells", "--probe-shell", "tcsh"],
            &[
                "doctor",
                "--shells",
                "--probe-shell",
                "bash",
                "--probe-shell",
                "fish",
            ],
            &["doctor", "--shells", "--shells"],
            &["doctor", "--shells", "all"],
            &["doctor", "--shells", "--yes"],
            &["setup", "--shells"],
            &["setup", "--shells", "all", "--probe-shell", "zsh"],
            &["status", "--shells"],
        ] {
            assert!(p(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn doctor_and_coverage() {
        assert_eq!(
            p(&["doctor"]).unwrap().command,
            Command::Doctor { shim_dir: None }
        );
        assert_eq!(
            p(&["doctor", "--shim-dir", "/d"]).unwrap().command,
            Command::Doctor {
                shim_dir: Some("/d".into())
            }
        );
        assert_eq!(p(&["coverage"]).unwrap().command, Command::Coverage);
        assert!(p(&["coverage", "x"]).is_err());
    }

    #[test]
    fn keep_app_is_a_setup_flag_and_is_refused_on_any_other_command() {
        // #435: the app that starts setup itself must not be asked to quit.
        let Command::Setup { flags, .. } = p(&["setup", "--keep-app"]).unwrap().command else {
            panic!("not `setup`");
        };
        assert!(flags.keep_app);
        let Command::Setup { flags, .. } = p(&["setup"]).unwrap().command else {
            panic!("not `setup`");
        };
        assert!(!flags.keep_app, "off unless it is given");
        let err = p(&["status", "--keep-app"]).unwrap_err().human();
        assert!(
            err.contains("`--keep-app` does not apply to `status`"),
            "{err}"
        );
    }

    #[test]
    fn only_names_setup_steps_and_is_refused_where_it_does_not_apply() {
        // #430: the app runs one step at a time.
        let Command::Setup { flags, .. } =
            p(&["setup", "--only", "manifest", "--only", "shim", "--json"])
                .unwrap()
                .command
        else {
            panic!("not `setup`");
        };
        assert_eq!(flags.only, ["manifest", "shim"]);
        let Command::Setup { flags, .. } = p(&["setup"]).unwrap().command else {
            panic!("not `setup`");
        };
        assert!(flags.only.is_empty(), "every step unless it is given");
        assert!(p(&["setup", "--only"]).is_err(), "needs a name");
        assert!(p(&["setup", "--only", "shim", "--rollback"]).is_err());
        assert!(p(&["status", "--only", "shim"])
            .unwrap_err()
            .human()
            .contains("`--only` does not apply to `status`"));
        assert!(p(&["launchers", "setup", "x", "--only", "shim"]).is_err());
    }

    #[test]
    fn the_909_finish_flags_take_only_what_finishing_an_update_needs() {
        // What the app runs.
        let Command::Setup {
            flags,
            yes,
            dry_run,
        } = p(&[
            "setup",
            "--yes",
            "--keep-app",
            "--upgrade-only",
            "--events",
            "--app",
            "/A.app",
            "--json",
        ])
        .unwrap()
        .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.upgrade_only && flags.events && flags.keep_app && yes && !dry_run);
        assert!(!flags.release_hold);
        // Update now, and a Git the person picked.
        let Command::Setup { flags, .. } = p(&[
            "setup",
            "--yes",
            "--upgrade-only",
            "--release-hold",
            "--git",
            "/usr/bin/git",
        ])
        .unwrap()
        .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.release_hold && flags.git.is_some());
        // Nothing else goes with --upgrade-only.
        for extra in [
            &["--dry-run"][..],
            &["--rollback"],
            &["--restore-state"],
            &["--retire-rollback"],
            &["--add-path-line"],
            &["--shell", "zsh"],
            &["--login-service"],
            &["--login-app"],
            &["--no-service"],
            &["--repo", "/r"],
            &["--self-test"],
            &["--only", "shim"],
            &["--from", "/x"],
        ] {
            let mut args = vec!["setup", "--yes", "--upgrade-only"];
            args.extend_from_slice(extra);
            let err = p(&args).unwrap_err().human();
            assert!(
                err.contains("does not go with `--upgrade-only`") || err.contains("only with"),
                "{extra:?}: {err}"
            );
        }
        assert!(p(&["setup", "--yes", "--release-hold"])
            .unwrap_err()
            .human()
            .contains("`--release-hold` goes only with `--upgrade-only`"));
        for args in [
            &["setup", "--events", "--dry-run"][..],
            &["setup", "--events", "--rollback", "--yes"],
            &["setup", "--events", "--retire-rollback", "--yes"],
        ] {
            assert!(
                p(args).unwrap_err().human().contains("`--events`"),
                "{args:?}"
            );
        }
        // Go back from the app: --rollback --keep-app.
        let Command::Setup { flags, .. } = p(&["setup", "--rollback", "--keep-app", "--yes"])
            .unwrap()
            .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.rollback && flags.keep_app);
        for flag in ["--upgrade-only", "--events", "--release-hold"] {
            assert!(p(&["status", flag])
                .unwrap_err()
                .human()
                .contains(&format!("`{flag}` does not apply to `status`")));
        }
    }

    #[test]
    fn the_871_rollback_flags_go_only_where_they_mean_something() {
        let Command::Setup { flags, .. } =
            p(&["setup", "--rollback", "--remove-added-shell-lines", "--yes"])
                .unwrap()
                .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.rollback && flags.remove_added_shell_lines);
        let err = p(&["setup", "--remove-added-shell-lines"])
            .unwrap_err()
            .human();
        assert!(err.contains("--rollback"), "{err}");
        let Command::Setup { flags, dry_run, .. } = p(&["setup", "--retire-rollback", "--dry-run"])
            .unwrap()
            .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.retire_rollback && dry_run);
        for other in [
            &["setup", "--retire-rollback", "--rollback"][..],
            &["setup", "--retire-rollback", "--add-path-line"],
            &["setup", "--retire-rollback", "--repo", "/r"],
            &["setup", "--retire-rollback", "--only", "shim"],
        ] {
            let err = p(other).unwrap_err().human();
            assert!(err.contains("--retire-rollback"), "{other:?}: {err}");
        }
        for name in ["status", "uninstall"] {
            let err = p(&[name, "--retire-rollback"]).unwrap_err().human();
            assert!(err.contains("does not apply"), "{err}");
        }
    }

    #[test]
    fn restore_state_goes_only_with_rollback() {
        // #513: putting the saved state back is the person's choice, made with --rollback.
        let Command::Setup { flags, .. } = p(&["setup", "--rollback", "--restore-state"])
            .unwrap()
            .command
        else {
            panic!("not `setup`");
        };
        assert!(flags.rollback && flags.restore_state);
        let err = p(&["setup", "--restore-state"]).unwrap_err().human();
        assert!(
            err.contains("--restore-state") && err.contains("--rollback"),
            "{err}"
        );
        let err = p(&["status", "--restore-state"]).unwrap_err().human();
        assert!(err.contains("does not apply to `status`"), "{err}");
    }

    #[test]
    fn trust_takes_only_paths() {
        assert_eq!(
            p(&["trust"]).unwrap().command,
            Command::Trust { paths: false }
        );
        assert_eq!(
            p(&["trust", "--paths"]).unwrap().command,
            Command::Trust { paths: true }
        );
        assert!(p(&["trust", "x"]).is_err());
        assert!(p(&["trust", "--yes"]).is_err());
        assert!(p(&["status", "--paths"]).is_err());
    }

    #[test]
    fn deps_status() {
        assert_eq!(
            p(&["deps", "status"]).unwrap().command,
            Command::DepsStatus { path: None }
        );
        assert_eq!(
            p(&["deps", "status", "/r", "--json"]).unwrap().command,
            Command::DepsStatus {
                path: Some("/r".into())
            }
        );
        assert!(p(&["deps"]).is_err());
        assert!(p(&["deps", "remove"]).is_err());
        assert!(p(&["deps", "status", "a", "b"]).is_err());
        assert!(p(&["deps", "status", "--purge"]).is_err());
    }
}
