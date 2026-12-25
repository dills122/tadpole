import TadpoleClient
import TadpoleCore

/// What an event says may no longer be true of the table on screen (#999).
enum WorktreesHint: Equatable {
    /// One worktree may differ: its actions wait for a new list.
    case row(String)
    /// Any of them may differ: events were lost, the connection is new, or the repository went.
    case everything
    /// The list is worth reading again, and nothing on screen is less safe to act on: a size was measured, or the
    /// repository's own record changed (the service itself refuses a removal in a paused repository).
    case list

    /// Nil when the event cannot change this repository's table. `EventScope` decides that (ADR-5.3).
    init?(_ event: ClientEvent, repoId: String) {
        guard event.affects(.repository(repoId)) else { return nil }
        switch event {
        case .notification(.repoChanged(let change)) where change.change == .updated:
            self = .list
        case .notification(.worktreeChanged(let change)) where change.change == .updated && change.fields == [.space]:
            self = .list
        case .notification(.worktreeChanged(let change)):
            self = .row(change.worktreeId)
        default:
            self = .everything
        }
    }
}

/// The rows whose actions wait for a new list.
struct WorktreesHeld: Equatable {
    var all = false
    var rows: Set<String> = []

    func holds(_ id: String) -> Bool { all || rows.contains(id) }
}

/// What a hint held that was not held before.
enum WorktreesNewlyHeld: Equatable {
    case nothing
    case row(String)
    case everything
}

/// Which rows have changed since the list on screen was asked for. A list releases what was noted before it was asked
/// for, and nothing noted since.
struct WorktreesTrust {
    /// Rises with every hint.
    private(set) var sequence = 0
    private var everything: Int?
    private var rows: [String: Int] = [:]

    var held: WorktreesHeld { WorktreesHeld(all: everything != nil, rows: Set(rows.keys)) }

    @discardableResult
    mutating func note(_ hint: WorktreesHint) -> WorktreesNewlyHeld {
        sequence += 1
        switch hint {
        case .row(let id):
            let isNew = rows.updateValue(sequence, forKey: id) == nil
            return isNew && everything == nil ? .row(id) : .nothing
        case .everything:
            let isNew = everything == nil
            everything = sequence
            return isNew ? .everything : .nothing
        case .list:
            return .nothing
        }
    }

    /// A list that was asked for when `sequence` was `asked` is on screen.
    mutating func accept(askedAt asked: Int) {
        if let noted = everything, noted <= asked { everything = nil }
        rows = rows.filter { $0.value > asked }
    }
}
