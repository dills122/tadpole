import Foundation
import TadpoleClient

/// Where a per-repository screen reads its worktrees from. The live one wraps `DaemonClient`;
/// tests use a fake. Shared by the Worktrees and Space screens, which read the same list.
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
