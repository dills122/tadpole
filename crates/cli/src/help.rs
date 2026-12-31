//! Help for one everyday command, in the same shape as the help of `setup`, `uninstall` and the
//! service commands in `args/usage.rs`: the usage line, what the command does in plain words, then
//! `Writes:`, `Refuses:`, the options and, for the three most used commands, `Examples:`.
//!
//! Only text lives here. What each command does is decided where it is parsed and run.

/// Help for a command that talks to the service, picked by its first word. `None` for the
/// commands that keep the general text (`launchers`, `deps`, `shim`).
pub fn command_help(words: &[&str]) -> Option<&'static str> {
    Some(match words {
        ["status", ..] => STATUS_HELP,
        ["cleanup", ..] => CLEANUP_HELP,
        ["remove", ..] => REMOVE_HELP,
        ["enroll", ..] => ENROLL_HELP,
        ["pause", ..] => PAUSE_HELP,
        ["resume", ..] => RESUME_HELP,
        ["release", ..] => RELEASE_HELP,
        ["inventory", ..] => INVENTORY_HELP,
        ["space", ..] => SPACE_HELP,
        ["settings", ..] => SETTINGS_HELP,
        ["coverage", ..] => COVERAGE_HELP,
        ["doctor", ..] => DOCTOR_HELP,
        ["trust", ..] => TRUST_HELP,
        _ => return None,
    })
}

const STATUS_HELP: &str = "\
tadpole status

Show whether the service is running, the volumes it uses, what it covers and anything that needs
your attention.
Writes: nothing.
Refuses: nothing. Exit code 3 means the service is not running (a normal state; plain Git keeps working).
Examples:
  tadpole status               Show the state in words.
  tadpole --json status        The same as one JSON document, for a script.";

const CLEANUP_HELP: &str = "\
tadpole cleanup [<repo>] [--dry-run | --apply [--yes]]

List the worktrees Tadpole thinks you are done with and show what removing them would do. By
default it only looks (--dry-run): nothing is removed until you add --apply.
Writes: only with --apply, and only what the dry run listed: those worktree folders, after you
type `remove <n>` (n is how many). Their branches stay. Without a terminal, add --yes to answer
the question for a script; with neither, nothing is removed.
Refuses: --apply together with --dry-run, and --yes without --apply. Git can still refuse one
worktree (changes, a commit at risk, in use); it is listed as failed and the exit code is 4.
  <repo>             A repository id, its name, or a path inside it (default: all enrolled).
  --dry-run          Show what would be removed and change nothing (the default).
  --apply            Remove it, after the question.
  --yes              Answer the --apply question with yes.
Examples:
  tadpole cleanup                 See what is ready to go. Removes nothing.
  tadpole cleanup my-repo         The same for one repository.
  tadpole cleanup --apply         Remove exactly that list, after you type `remove 3` (or the count shown).";

const REMOVE_HELP: &str = "\
tadpole remove <path|id> [--yes]

Remove one worktree's folder. It shows a dry run first, then asks you to type the folder's name.
The branch stays.
Writes: the worktree's folder is deleted, and nothing else. --yes answers the question for a script.
Refuses: the main checkout; a worktree with changes, a commit at risk, a nested repository, or one
that is in use; or when Tadpole cannot tell whether there are changes or commits at risk (an unknown is
never taken as none). Nothing is forced and nothing is removed when it refuses (exit code 4).
  <path|id>          The worktree's folder or its id (`tadpole inventory` lists both).
  --yes              Answer the question with yes (needed when there is no terminal).
Examples:
  tadpole remove ~/work/my-repo-feature-x     Preview, then type `my-repo-feature-x` to confirm.
  tadpole remove ~/work/my-repo-feature-x --yes     Skip the question, for a script.";

const ENROLL_HELP: &str = "\
tadpole enroll [<path>]

Put the repository containing <path> (default: the current folder) under Tadpole, so worktrees
created from now on use it. Safe to repeat: it says so when the repository is already enrolled.
Writes: the repository's own `.git/tadpole` folder and an entry in the service's registry.
Refuses: whatever the service refuses (for example a folder that is not a Git repository), with its
reason (exit code 4).
  <path>             Any folder inside the repository.
Example:
  tadpole enroll ~/work/my-repo";

const PAUSE_HELP: &str = "\
tadpole pause [<repo>]

Stop Tadpole creating worktrees in that repository: new ones use plain Git until you resume. Git and
the worktrees already there are unchanged.
Writes: Tadpole's own record for that repository, nothing in Git.
Refuses: a repository the service does not know (exit code 4).
  <repo>             A repository id, its name, or a path inside it (default: here).
Undo: `tadpole resume`.";

const RESUME_HELP: &str = "\
tadpole resume [<repo>]

Start again after `tadpole pause`: new worktrees use Tadpole, and the repository is checked again.
Writes: Tadpole's own record for that repository, nothing in Git.
Refuses: a repository the service does not know (exit code 4).
  <repo>             A repository id, its name, or a path inside it (default: here).";

const RELEASE_HELP: &str = "\
tadpole release [<repo>] [--purge [--yes]]

Take a repository out of Tadpole. It deletes no worktree and no file of yours.
Writes: only with --purge, the repository's `tadpole/` state directory (journal, marker), after a
question. --yes answers it for a script.
Refuses: --purge while kept copies of files (`conflicts/`, `swap/`) or unfinished operations are
in that directory; and --yes without --purge. Nothing is changed when it refuses.
  <repo>             A repository id, its name, or a path inside it (default: here).
  --purge            Also remove the state directory.
  --yes              Answer the --purge question with yes.";

const INVENTORY_HELP: &str = "\
tadpole inventory [<repo>]

List the repositories under Tadpole and their worktrees, with the id and folder of each.
Writes: nothing.
Refuses: nothing. Exit code 3 means the service is not running.
  <repo>             Only this repository: an id, its name, or a path inside it.";

const SPACE_HELP: &str = "\
tadpole space [<repo>]

Show what each worktree uses on disk and what removing it could free. The figures are estimates.
Writes: nothing.
Refuses: nothing. Exit code 3 means the service is not running.
  <repo>             Only this repository: an id, its name, or a path inside it.";

const SETTINGS_HELP: &str = "\
tadpole settings [get [<repo>]]
tadpole settings set inactivity_days <days|default> [--repo <repo>]

Show the app settings and the per-repository overrides (with <repo>, what applies to that
repository), or change after how many days without activity a worktree counts as idle (the
default is 14).
Writes: `settings` and `settings get` write nothing. `settings set` changes that one number and
nothing else; with --repo it is that repository's own number, and `default` gives it the app's
number back.
Refuses: a number outside 1 to 10000 days, `default` without --repo, and any other setting name.
Examples:
  tadpole settings                                  Show everything.
  tadpole settings set inactivity_days 21           Idle after 21 days, everywhere.
  tadpole settings set inactivity_days 7 --repo my-repo";

const COVERAGE_HELP: &str = "\
tadpole coverage

Show which launchers and worktrees Tadpole saw, and what it handed to Git.
Writes: nothing.
Refuses: nothing. Exit code 3 means the service is not running.";

const DOCTOR_HELP: &str = "\
tadpole doctor [--shim-dir <dir>]
tadpole doctor --shells [--probe-shell zsh|bash|fish]

Check the shim, the service and the repository markers, and say what to fix.
  --shells           Separate, informational view of executable Git order on this PATH,
                     startup files and running launcher PATHs. No service or shell required.
                     A file alone cannot tell which Git a new login shell will find.
  --probe-shell      Only with --shells. Start one non-interactive login shell after a warning.
                     Its startup code may change files or run programs. Uses /bin/zsh,
                     /bin/bash or fish in /opt/homebrew/bin or /usr/local/bin.
Writes: Tadpole changes nothing. A requested probe runs your startup code.
Refuses: an unsupported probe. Ordinary doctor exits 5 when something needs a look.
  --shim-dir <dir>   Also check the shim installed in <dir> (default: look along PATH).";

const TRUST_HELP: &str = "\
tadpole trust [--paths]

Print the facts about this Tadpole, to check or paste into an issue: the version, program
checksums, the shim, the app's signature checks, what it manages and its last actions.
Writes: nothing. Tadpole opens no network connection; macOS's own `spctl` check, which it runs,
may ask Apple about the app.
Refuses: nothing.
  --paths            Also show repository paths (left out by default).";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_help_says_it_also_refuses_when_it_cannot_tell_h14() {
        let help = command_help(&["remove"]).unwrap();
        let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(
                "or when Tadpole cannot tell whether there are changes or commits at risk"
            ),
            "{help}"
        );
    }
}
