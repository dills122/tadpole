import Foundation

// One typed wrapper per API method (api/schema.json x-methods). No logic: the daemon
// owns every rule, the app only asks and renders. The three removal calls use the longer
// `removalTimeout` (issue #525), previews included: a preview can still be cancelled.
// The six reads pass `cancellable: true` (ADR-4); nothing that changes state does.
extension DaemonClient {
    public func reposList(volumeId: String? = nil) async throws -> ReposListResult {
        try await call("repos.list", ReposListParams(volumeId: volumeId), cancellable: true)
    }
    public func reposEnroll(path: String) async throws -> EnrollResult {
        try await call("repos.enroll", EnrollParams(path: path))
    }
    public func reposPause(repoId: String) async throws -> RepoResult {
        try await call("repos.pause", RepoIdParams(repoId: repoId))
    }
    public func reposResume(repoId: String) async throws -> ResumeResult {
        try await call("repos.resume", RepoIdParams(repoId: repoId))
    }
    public func reposRemove(repoId: String) async throws -> RepoRemoveResult {
        try await call("repos.remove", RepoIdParams(repoId: repoId))
    }
    public func worktreesList(repoId: String? = nil) async throws -> WorktreesListResult {
        try await call("worktrees.list", WorktreesListParams(repoId: repoId), cancellable: true)
    }
    public func worktreesInspect(worktreeId: String) async throws -> InspectResult {
        try await call("worktrees.inspect", WorktreeIdParams(worktreeId: worktreeId), cancellable: true)
    }
    public func worktreesRemove(worktreeId: String, dryRun: Bool? = nil) async throws -> WorktreeRemoveResult {
        try await call("worktrees.remove", WorktreeRemoveParams(worktreeId: worktreeId, dryRun: dryRun), timeout: removalTimeout)
    }
    public func worktreesForceRemove(worktreeId: String, confirmPath: String) async throws -> ForceRemoveResult {
        try await call("worktrees.forceRemove", ForceRemoveParams(worktreeId: worktreeId, confirmPath: confirmPath), timeout: removalTimeout)
    }
    public func cleanupCandidates(repoId: String? = nil, groups: [CleanupGroup]? = nil) async throws -> CandidatesResult {
        try await call("cleanup.candidates", CandidatesParams(repoId: repoId, groups: groups), cancellable: true)
    }
    public func cleanupRemove(worktreeIds: [String], dryRun: Bool? = nil) async throws -> CleanupRemoveResult {
        try await call("cleanup.remove", CleanupRemoveParams(worktreeIds: worktreeIds, dryRun: dryRun), timeout: removalTimeout)
    }
    /// With `repoId`, `resolved.*.effective` is the value the daemon applies to that repo.
    public func settingsGet(repoId: String? = nil) async throws -> SettingsGetResult {
        try await call("settings.get", SettingsGetParams(repoId: repoId), cancellable: true)
    }
    public func settingsSet(_ params: SettingsSetParams) async throws -> SettingsView {
        try await call("settings.set", params)
    }
    public func status() async throws -> StatusResult {
        try await call("diagnostics.status", NoParams(), cancellable: true)
    }
}
