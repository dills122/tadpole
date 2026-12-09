import Foundation
import TadpoleClient
@testable import TadpoleCleanup

func goldenURL(_ name: String, from file: String = #filePath) -> URL {
    var root = URL(fileURLWithPath: file)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    return root.appendingPathComponent("api/golden/\(name)")
}

/// The golden JSON for `method`, optionally edited, decoded with the real client models.
func golden<R: Codable & Sendable>(_ method: String, edit: (inout [String: Any]) -> Void = { _ in }) throws -> R {
    let data = try Data(contentsOf: goldenURL("\(method).response.json"))
    var root = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = root["result"] as! [String: Any]
    edit(&result)
    root["result"] = result
    return try TadpoleCoding.makeDecoder().decode(
        RPCResponse<R>.self, from: JSONSerialization.data(withJSONObject: root)).result
}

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
        return try (dryRun ? dryRunResult : realResult).get()
    }

    func idleDays(repoId: String) async throws -> Int? { idleDaysValue }

    func setIdleDays(repoId: String, days: Int) async throws {
        lock.withLock { _calls.append("idle \(repoId) \(days)") }
        if let setIdleError { throw setIdleError }
        idleDaysValue = days
    }
}
