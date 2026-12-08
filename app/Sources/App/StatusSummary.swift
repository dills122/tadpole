import Foundation

/// The two header lines of the menu bar window. Words only; the numbers come from the
/// daemon's `diagnostics.status`.
enum StatusSummary {
    static func counts(repos: Int, worktrees: Int) -> String {
        "\(repos) \(repos == 1 ? "repository" : "repositories"), \(worktrees) \(worktrees == 1 ? "worktree" : "worktrees")"
    }

    /// Each attention item is one thing the daemon wants looked at (for example one worktree
    /// that no launcher covered). They are listed under Settings and attention.
    static func attention(count: Int) -> String? {
        guard count > 0 else { return nil }
        let items = count == 1 ? "1 item needs" : "\(count) items need"
        return "\(items) attention. See Settings and attention."
    }
}
