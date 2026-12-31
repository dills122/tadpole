//! The "did you mean" hint after a first word that is not a command.
//!
//! A hint must not point a person at a command that takes something away:
//!
//! - a command in `DESTRUCTIVE_COMMANDS` is named only when it is at most one slip away, however
//!   long the word is;
//! - a word for installing, or one slip from `install`, is answered with `setup` before any
//!   command is compared, so it never leads to `uninstall`.

/// Every first word `parse` accepts, for the "did you mean" hint.
pub(super) const COMMAND_NAMES: [&str; 21] = [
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
pub(super) const DESTRUCTIVE_COMMANDS: [&str; 4] = ["uninstall", "remove", "release", "cleanup"];

/// Words a person types when they want to install Tadpole. Nothing named `install` exists at the top
/// level; the answer is `setup`.
const INSTALL_WORDS: [&str; 3] = ["install", "installs", "instal"];

/// ` Did you mean `status`?` when `typed` is a close miss of one command, else nothing. Close
/// means one slip (an insert, a delete, a replaced letter or two letters swapped), or two for a
/// word of six letters or more. A command that removes things needs the one slip, whatever the
/// length. A word for installing is answered with `setup`.
pub(super) fn did_you_mean(typed: &str) -> String {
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
