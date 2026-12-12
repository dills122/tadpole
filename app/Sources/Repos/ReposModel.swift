import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// Where the model reads from. The live one wraps `DaemonClient`; tests use a fake.
public protocol ReposSource: Sendable {
    func load() async throws -> (list: ReposListResult, attention: [AttentionItem])
}

public struct DaemonReposSource: ReposSource {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
        async let list = client.reposList()
        async let status = client.status()
        return try await (list, status.attention)
    }
}

public enum RepoActionKind: Equatable, Sendable { case pause, resume, remove }

/// Holds the latest presentation. Notifications are hints, so every relevant one just
/// triggers a refetch.
@MainActor
@Observable
public final class ReposModel {
    /// The list, how far to trust it, and the tasks that keep it fresh (ADR-2, ADR-3).
    @ObservationIgnored let feed = ScreenFeed<ReposPresentation>()
    /// The last answer; empty until the service has answered once.
    public var presentation: ReposPresentation { feed.state.value ?? .empty }
    public var hasLoaded: Bool { feed.state.hasValue }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last refresh failed. The previous presentation stays on screen.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }

    /// The action waiting for the user's yes or no. Nothing is sent until `confirmPending()`.
    public private(set) var pending: RepoAction?
    /// An action is being sent to the daemon.
    public private(set) var isPerforming = false
    /// The result of the last confirmed action, until dismissed.
    public private(set) var outcome: RepoActionOutcome?

    @ObservationIgnored private let source: ReposSource
    @ObservationIgnored private let actions: RepoActionsPerformer?
    /// How the window after a read is waited out; tests replace it.
    var refreshSleeper: RefreshCoalescer.Sleeper {
        get { feed.coalesceSleeper }
        set { feed.coalesceSleeper = newValue }
    }

    /// `actions` nil means this model is read only (previews, older tests).
    public init(source: ReposSource, actions: RepoActionsPerformer? = nil) {
        self.source = source
        self.actions = actions
    }

    // MARK: Actions

    /// Words of the open confirmation, if any.
    public var confirmation: ActionConfirmation? { pending.map(ActionConfirmation.make(for:)) }

    public var canAct: Bool { actions != nil && !isPerforming }

    /// Asks for confirmation. Sends nothing.
    public func request(_ action: RepoAction) {
        guard canAct else { return }
        outcome = nil
        pending = action
    }

    /// A repository's action, by list row id. Does nothing for an id the list does not hold.
    public func request(_ kind: RepoActionKind, repoId: String) {
        guard let row = presentation.groups.flatMap(\.rows).first(where: { $0.id == repoId }) else { return }
        switch kind {
        case .pause: request(.pause(row.ref))
        case .resume: request(.resume(row.ref))
        case .remove: request(.remove(row.ref))
        }
    }

    public func cancelPending() { pending = nil }

    public func dismissOutcome() { outcome = nil }

    /// The user said yes. Sends exactly the pending action, then refetches the list.
    public func confirmPending() async {
        guard let action = pending, let actions, !isPerforming else { return }
        pending = nil
        isPerforming = true
        outcome = nil
        do {
            switch action {
            case .enroll(let path):
                outcome = .done(RepoActionWording.success(try await actions.enroll(path: path)))
            case .pause(let repo):
                outcome = .done(RepoActionWording.success(try await actions.pause(repoId: repo.id), paused: true))
            case .resume(let repo):
                outcome = .done(RepoActionWording.success(try await actions.resume(repoId: repo.id)))
            case .remove(let repo):
                outcome = .done(RepoActionWording.success(try await actions.remove(repoId: repo.id), name: repo.name))
            }
        } catch {
            outcome = .failed(RepoActionWording.failure(error))
        }
        isPerforming = false
        // The daemon's answer may have changed the list, and a failed call may have too.
        await refresh()
    }

    public func refresh() async {
        let ticket = feed.begin()
        do {
            let loaded = try await source.load()
            guard feed.accepts(ticket) else { return }
            feed.succeeded(ReposPresentation.make(list: loaded.list, attention: loaded.attention), at: refreshDate())
        } catch is CancellationError {
            return  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard feed.accepts(ticket) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
        }
    }

    /// Refreshes on every event that can change the list, and first right away unless
    /// `refreshNow` is false (the client's `.connected` event already triggers one).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { event in
                switch event {
                case .connected, .notification(.repoChanged), .notification(.worktreeChanged),
                    .notification(.attentionChanged), .notification(.resync):
                    true
                case .notification(.settingsChanged):
                    false
                }
            },
            refresh: { [weak self] in await self?.refresh() })
    }

    public func stop() { feed.stop() }
}
