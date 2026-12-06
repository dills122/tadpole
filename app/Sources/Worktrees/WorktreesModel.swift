import Foundation
import Observation
import TreepoolClient

/// Where the model reads from. The live one wraps `DaemonClient`; tests use a fake.
public protocol WorktreesSource: Sendable {
    func load(repoId: String) async throws -> [Worktree]
}

public struct DaemonWorktreesSource: WorktreesSource {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func load(repoId: String) async throws -> [Worktree] {
        try await client.worktreesList(repoId: repoId).worktrees
    }
}

/// The worktree list of one repository. Notifications are hints, so every relevant one
/// triggers a refetch.
@MainActor
@Observable
public final class WorktreesModel {
    public let repoId: String
    public private(set) var presentation: WorktreesPresentation = .empty
    public private(set) var hasLoaded = false
    /// Set when the last refresh failed. The previous list stays on screen.
    public private(set) var loadError: String?

    @ObservationIgnored private let source: WorktreesSource
    @ObservationIgnored private var task: Task<Void, Never>?

    public init(repoId: String, source: WorktreesSource) {
        self.repoId = repoId
        self.source = source
    }

    public func refresh() async {
        do {
            presentation = WorktreesPresentation.make(worktrees: try await source.load(repoId: repoId))
            hasLoaded = true
            loadError = nil
        } catch {
            loadError = "\(error)"
        }
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        task?.cancel()
        let repoId = self.repoId
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                switch event {
                case .connected, .notification(.resync):
                    await self?.refresh()
                case .notification(.repoChanged(let c)) where c.repoId == repoId:
                    await self?.refresh()
                case .notification(.worktreeChanged(let c)) where c.repoId == repoId:
                    await self?.refresh()
                default:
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
