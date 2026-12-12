import Foundation

/// What the body of a list screen shows (Space and Worktrees, issue #669 and #526 F8), decided from three facts.
///
/// A failed first load is `failed`, never `loading`: nothing is loading then, and the next try waits for Retry or for a
/// change from the service. This is the one copy of the rule; both screens used to carry an identical one.
public enum ListContent: Equatable, Sendable {
    case loading
    case failed(String)
    case empty
    case rows

    /// `hasLoaded` is "there is a list to show" (from the service or from the cache), `loadError` the words of the last
    /// failure, `isEmpty` whether the list holds nothing.
    public static func classify(hasLoaded: Bool, loadError: String?, isEmpty: Bool) -> ListContent {
        if !hasLoaded { return loadError.map { .failed($0) } ?? .loading }
        return isEmpty ? .empty : .rows
    }

    /// The "Could not refresh" banner is for a list already on screen; a failed first load says it itself.
    public static func showsRefreshBanner(hasLoaded: Bool, loadError: String?) -> Bool { hasLoaded && loadError != nil }
}
