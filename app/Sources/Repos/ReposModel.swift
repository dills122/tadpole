import Foundation
import Observation
import TreepoolClient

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

/// Holds the latest presentation. Notifications are hints, so every relevant one just
/// triggers a refetch.
@MainActor
@Observable
public final class ReposModel {
    public private(set) var presentation: ReposPresentation = .empty
    public private(set) var hasLoaded = false
    /// Set when the last refresh failed. The previous presentation stays on screen.
    public private(set) var loadError: String?

    @ObservationIgnored private let source: ReposSource
    @ObservationIgnored private var task: Task<Void, Never>?

    public init(source: ReposSource) { self.source = source }

    public func refresh() async {
        do {
            let loaded = try await source.load()
            presentation = ReposPresentation.make(list: loaded.list, attention: loaded.attention)
            hasLoaded = true
            loadError = nil
        } catch {
            loadError = "\(error)"
        }
    }

    /// Refreshes on every event that can change the list, and first right away unless
    /// `refreshNow` is false (the client's `.connected` event already triggers one).
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        task?.cancel()
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                switch event {
                case .connected, .notification(.repoChanged), .notification(.worktreeChanged),
                    .notification(.attentionChanged), .notification(.resync):
                    await self?.refresh()
                case .notification(.settingsChanged):
                    break
                }
            }
        }
    }

    public func stop() {
        task?.cancel()
        task = nil
    }
}
