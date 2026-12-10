import Foundation
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

func removal(
    _ id: String, status: String, reason: String? = nil, estimated: Int = 0, measured: Int? = nil, pending: Int = 0
) -> [String: Any] {
    [
        "worktree_id": id, "path": "/w/\(id)", "status": status, "reason": reason as Any? ?? NSNull(),
        "estimated_bytes": estimated, "measured_reclaimed_bytes": measured as Any? ?? NSNull(),
        "pending_free_bytes": pending,
    ]
}

func removeResult(
    dryRun: Bool, removed: [[String: Any]] = [], skipped: [[String: Any]] = [], failed: [[String: Any]] = [],
    estimate: Int = 0, measured: Int = 0
) throws -> CleanupRemoveResult {
    try golden("cleanup.remove") { r in
        r["dry_run"] = dryRun
        r["removed"] = removed
        r["skipped"] = skipped
        r["failed"] = failed
        r["combined_estimate_bytes"] = estimate
        r["measured_reclaimed_bytes"] = measured
    }
}

final class FakePerformer: CleanupPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    var calls: [String] { lock.withLock { _calls } }
    var candidatesResult: Result<CandidatesResult, Error>
    var dryRunResult: Result<CleanupRemoveResult, Error>
    var realResult: Result<CleanupRemoveResult, Error>
    /// The per-repository idle days the service would answer, and the error a change would meet.
    var idleDaysValue: Int?
    var setIdleError: Error?
    /// When set, the real removal waits here until the test opens it.
    var realGate: Gate?

    init(
        candidates: Result<CandidatesResult, Error>? = nil,
        dryRun: Result<CleanupRemoveResult, Error>? = nil,
        real: Result<CleanupRemoveResult, Error>? = nil
    ) throws {
        candidatesResult = try candidates ?? .success(golden("cleanup.candidates"))
        dryRunResult = try dryRun ?? .success(removeResult(
            dryRun: true, removed: [removal("wt_feat01", status: "removed", estimated: 48_000_000)], estimate: 48_000_000))
        realResult = try real ?? .success(removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 48_000_000, measured: 47_296_512)],
            estimate: 48_000_000, measured: 47_296_512))
    }

    func candidates(repoId: String?) async throws -> CandidatesResult {
        lock.withLock { _calls.append("candidates \(repoId ?? "all")") }
        return try candidatesResult.get()
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        lock.withLock { _calls.append("remove \(worktreeIds.joined(separator: ",")) dry=\(dryRun)") }
        if !dryRun, let realGate { await realGate.pass() }
        return try (dryRun ? dryRunResult : realResult).get()
    }

    func idleDays(repoId: String) async throws -> Int? { idleDaysValue }

    func setIdleDays(repoId: String, days: Int) async throws {
        lock.withLock { _calls.append("idle \(repoId) \(days)") }
        if let setIdleError { throw setIdleError }
        idleDaysValue = days
    }
}
