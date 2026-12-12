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
    public private(set) var presentation: ReposPresentation = .empty
    public private(set) var hasLoaded = false
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public private(set) var lastUpdated: Date?
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last refresh failed. The previous presentation stays on screen.
    public private(set) var loadError: String?
    /// Technical text behind `loadError`, shown only behind a Details control.
    public private(set) var loadErrorDetails: String?

    /// The action waiting for the user's yes or no. Nothing is sent until `confirmPending()`.
    public private(set) var pending: RepoAction?
    /// An action is being sent to the daemon.
    public private(set) var isPerforming = false
    /// The result of the last confirmed action, until dismissed.
    public private(set) var outcome: RepoActionOutcome?

    @ObservationIgnored private let source: ReposSource
    @ObservationIgnored private let actions: RepoActionsPerformer?
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var coalescer: RefreshCoalescer?
    /// Only the newest read applies its answer, and none after `stop()` (swift-audit B1).
    @ObservationIgnored private var newest = NewestAnswer()
    /// How the window after a read is waited out; tests replace it.
    @ObservationIgnored var refreshSleeper: RefreshCoalescer.Sleeper = { try? await Task.sleep(for: $0) }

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
        let ticket = newest.begin()
        do {
            let loaded = try await source.load()
            guard newest.accepts(ticket) else { return }
            presentation = ReposPresentation.make(list: loaded.list, attention: loaded.attention)
            hasLoaded = true
            lastUpdated = refreshDate()
            loadError = nil
            loadErrorDetails = nil
        } catch {
            guard newest.accepts(ticket) else { return }
            loadError = RepoActionWording.failure(error)
            loadErrorDetails = RepoActionWording.developerDetails(error)
        }
    }

    /// Refreshes on every event that can change the list, and first right away unless
    /// `refreshNow` is false (the client's `.connected` event already triggers one).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        newest.resume()
        task?.cancel()
        coalescer?.cancel()
        let coalescer = RefreshCoalescer(sleeper: refreshSleeper) { [weak self] in await self?.refresh() }
        self.coalescer = coalescer
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                switch event {
                case .connected, .notification(.repoChanged), .notification(.worktreeChanged),
                    .notification(.attentionChanged), .notification(.resync):
                    coalescer.request()
                case .notification(.settingsChanged):
                    break
                }
            }
        }
    }

    public func stop() {
        newest.stop()
        task?.cancel()
        task = nil
        coalescer?.cancel()
        coalescer = nil
    }
}
