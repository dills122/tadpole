import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// Where the model reads from. The live one wraps `DaemonClient`; tests use a fake.
public protocol ReposSource: Sendable {
    func load() async throws -> ReposListResult
}

public struct DaemonReposSource: ReposSource {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func load() async throws -> ReposListResult { try await client.reposList() }
}

public enum RepoActionKind: Equatable, Sendable { case pause, resume, remove }

/// Holds the latest presentation. Notifications are hints, so every relevant one just
/// triggers a refetch.
@MainActor
@Observable
public final class ReposModel {
    /// The list, how far to trust it, and the tasks that keep it fresh (ADR-2, ADR-3).
    @ObservationIgnored let feed = ScreenFeed<ReposListResult>()
    /// The last list, worded together with the attention items of the one status store (ADR-5.1). Empty until the
    /// service has answered once. It follows the store: a new status redraws it without a read of the list.
    public var presentation: ReposPresentation {
        guard let list = feed.state.value else { return .empty }
        let attention = status.lastKnown?.attention ?? []
        let revision = status.revision
        if let memo = presentationMemo, memo.list == listVersion, memo.status == revision { return memo.value }
        let made = ReposPresentation.make(list: list, attention: attention)
        presentationMemo = (listVersion, revision, made)
        return made
    }
    public var hasLoaded: Bool { feed.state.hasValue }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last refresh failed. The previous presentation stays on screen.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }

    @ObservationIgnored private let source: ReposSource
    @ObservationIgnored private let status: StatusStore
    /// Which list and which status the last `presentation` was made from, so a redraw does not make it again.
    @ObservationIgnored private var presentationMemo: (list: Int, status: Int, value: ReposPresentation)?
    @ObservationIgnored private var listVersion = 0
    /// The ticket of the newest read while it is still on the way.
    @ObservationIgnored private var pendingRead: Int?
    /// Told the ids of each list the service answers, so a screen of a repository that is gone can close.
    @ObservationIgnored public var onListed: (@MainActor (Set<String>) -> Void)?
    /// How the window after a read is waited out; tests replace it.
    var refreshSleeper: RefreshCoalescer.Sleeper {
        get { feed.coalesceSleeper }
        set { feed.coalesceSleeper = newValue }
    }

    public init(source: ReposSource, status: StatusStore) {
        self.source = source
        self.status = status
    }

    public func refresh() async { await read(begin()) }

    /// Starts a read without waiting for it. It is the newest from this call on, so an older one still on the way is
    /// dropped even if it lands first. With `onlyIfPending`, only such a read is replaced: none on the way, none started.
    public func startRefresh(onlyIfPending: Bool = false) {
        if onlyIfPending && pendingRead == nil { return }
        let ticket = begin()
        Task { [weak self] in await self?.read(ticket) }
    }

    private func begin() -> Int {
        let ticket = feed.begin()
        pendingRead = ticket
        return ticket
    }

    private func read(_ ticket: Int) async {
        defer {
            if pendingRead == ticket { pendingRead = nil }
            feed.ended(ticket)
        }
        do {
            let loaded = try await source.load()
            guard feed.accepts(ticket) else { return await feed.untilNewestReadEnds() }
            listVersion += 1
            feed.succeeded(loaded, at: refreshDate())
            onListed?(Set(loaded.repos.map(\.id)))
        } catch is CancellationError {
            return  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard feed.accepts(ticket) else { return await feed.untilNewestReadEnds() }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
        }
    }

    /// Refreshes on every event that can change the list, and first right away unless
    /// `refreshNow` is false (the client's `.connected` event already triggers one).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { $0.affects(.repoList) },
            refresh: { [weak self] in await self?.refresh() })
    }

    public func stop() { feed.stop() }
}
