import Foundation
import TadpoleClient

/// What a screen reads, as far as the service's events are concerned (ADR-5.3). A screen names its scope once, and
/// `ClientEvent.affects(_:)` says which events can change it.
public enum EventScope: Equatable, Sendable {
    /// The service's status (`diagnostics.status`): the badge, the Attention page, launcher coverage, volumes.
    /// Read by `StatusStore` only.
    case status
    /// The All repositories list.
    case repoList
    /// The Attention and Settings page: its settings, the repository list, and the status it shows.
    case settings
    /// The worktrees and the Space screen of one repository.
    case repository(String)
    /// The cleanup list of one repository, or of every repository when `repoId` is nil.
    case cleanup(repoId: String?)
}

extension ClientEvent {
    /// True when this event can change what `scope` shows, so the screen reads again. Events are hints: they say that
    /// something changed, never what.
    ///
    /// This is the one place the mapping lives. Each `switch` here is exhaustive on purpose: a new notification or a new
    /// scope does not compile until it is placed, and `EventScopeTests` lists the table row by row.
    ///
    /// A fresh connection is `.connected`: every list is read again, but not the status, which the handshake just
    /// delivered (`StatusStore` is seeded by it).
    public func affects(_ scope: EventScope) -> Bool {
        switch self {
        case .connected:
            switch scope {
            case .status: return false
            case .repoList, .settings, .repository, .cleanup: return true
            }
        case .notification(let notification):
            return notification.affects(scope)
        }
    }
}

extension ServerNotification {
    fileprivate func affects(_ scope: EventScope) -> Bool {
        switch self {
        case .resync:
            // Events were lost, or the service restarted: everything is read again.
            return true
        case .repoChanged(let change):
            switch scope {
            case .status: return false
            case .repoList, .settings: return true
            case .repository(let id): return change.repoId == id
            // Pause and resume publish only this, and they change which worktrees are candidates (#1003).
            case .cleanup(let id): return id == nil || change.repoId == id
            }
        case .worktreeChanged(let change):
            switch scope {
            case .status, .settings: return false
            case .repoList: return true
            case .repository(let id): return change.repoId == id
            case .cleanup(let id): return id == nil || change.repoId == id
            }
        case .attentionChanged:
            switch scope {
            case .status, .repoList, .settings: return true
            case .repository, .cleanup: return false
            }
        case .settingsChanged(let change):
            switch scope {
            case .settings: return true
            case .status, .repoList, .repository: return false
            // The idle period and the merge target decide what is a candidate (#1003).
            case .cleanup(let id): return id == nil || change.scope == .app || change.repoId == id
            }
        }
    }
}
