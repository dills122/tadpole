import Foundation

/// The header line of the menu bar window. Words only; the numbers come from the
/// daemon's `diagnostics.status`.
enum StatusSummary {
    static func counts(repos: Int, worktrees: Int) -> String {
        "\(repos) \(repos == 1 ? "repository" : "repositories"), \(worktrees) \(worktrees == 1 ? "worktree" : "worktrees")"
    }
}
