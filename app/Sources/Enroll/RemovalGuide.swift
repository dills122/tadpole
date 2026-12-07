import Foundation

/// The three things a person can mean by "get rid of this", and what each one touches.
/// Static words, tested, so the dialogs cannot drift into blurring them. Exactly one of
/// the three deletes files, and it is the last.
public enum RemovalChoiceKind: String, CaseIterable, Equatable, Sendable {
    case disable, removeFromApp, removeWorktree
}

public struct RemovalChoice: Equatable, Sendable, Identifiable {
    public var id: RemovalChoiceKind { kind }
    public let kind: RemovalChoiceKind
    public let title: String
    /// What it does, one sentence.
    public let does: String
    /// What happens to files on disk, one sentence.
    public let files: String
    /// How to undo it, or why it cannot be undone.
    public let undo: String
    public let deletesFiles: Bool
}

public enum RemovalGuide {
    public static let all: [RemovalChoice] = [
        RemovalChoice(
            kind: .disable,
            title: "Pause a repository",
            does: "New worktrees in it are made by plain Git. Tadpole keeps it in the list.",
            files: "No file, branch or worktree is changed.",
            undo: "Resume it at any time.",
            deletesFiles: false),
        RemovalChoice(
            kind: .removeFromApp,
            title: "Remove a repository from Tadpole",
            does: "Tadpole forgets the repository and stops managing it. New worktrees are made by plain Git.",
            files: "No file, branch, commit or worktree is deleted.",
            undo: "Enroll the repository again at any time.",
            deletesFiles: false),
        RemovalChoice(
            kind: .removeWorktree,
            title: "Remove a worktree",
            does: "Asks Git to remove one worktree's folder from disk, after showing you what is in it.",
            files: "The folder and everything in it is deleted. Commits stay in the repository; "
                + "changes that were never committed are lost.",
            undo: "Cannot be undone from Tadpole. The main checkout and locked worktrees are refused.",
            deletesFiles: true),
    ]

    public static func choice(_ kind: RemovalChoiceKind) -> RemovalChoice {
        all.first { $0.kind == kind }!
    }

    /// The other two, shown under a dialog so the person can see they picked the right one.
    public static func alternatives(to kind: RemovalChoiceKind) -> [RemovalChoice] {
        all.filter { $0.kind != kind }
    }
}
