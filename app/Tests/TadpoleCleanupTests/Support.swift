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
    private var _failedReads = 0
    /// Candidate reads that ended with an error.
    var failedReads: Int { lock.withLock { _failedReads } }
    var candidatesResult: Result<CandidatesResult, Error>
    var dryRunResult: Result<CleanupRemoveResult, Error>
    var realResult: Result<CleanupRemoveResult, Error>
    /// The per-repository idle days the service would answer, and the error a change would meet.
    var idleDaysValue: Int?
    var setIdleError: Error?
    /// When set, the real removal waits here until the test opens it.
    var realGate: Gate?
    /// When set, the candidates read waits here until the test opens it.
    var candidatesGate: Gate?
    /// When set, the dry run waits here until the test opens it.
    var dryRunGate: Gate?
    /// When set, the idle days change waits here until the test opens it.
    var idleGate: Gate?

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
        try Task.checkCancellation()  // as the client: a cancelled caller sends nothing
        // The gate is taken with the call, so a test that sees the call may swap the gate (a `Gate` parks one waiter).
        let gate = lock.withLock {
            _calls.append("candidates \(repoId ?? "all")")
            return candidatesGate
        }
        if let gate { await gate.pass() }
        if case .failure = candidatesResult { lock.withLock { _failedReads += 1 } }
        return try candidatesResult.get()
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        let gate = lock.withLock {
            _calls.append("remove \(worktreeIds.joined(separator: ",")) dry=\(dryRun)")
            return dryRun ? dryRunGate : realGate
        }
        if let gate { await gate.pass() }
        return try (dryRun ? dryRunResult : realResult).get()
    }

    func idleDays(repoId: String) async throws -> Int? { idleDaysValue }

    func setIdleDays(repoId: String, days: Int) async throws {
        let gate = lock.withLock {
            _calls.append("idle \(repoId) \(days)")
            return idleGate
        }
        if let gate { await gate.pass() }
        if let setIdleError { throw setIdleError }
        idleDaysValue = days
    }
}

/// `n` selectable candidates made from the golden ones, each with its own id (`wt_0`, ...), branch, path and activity date.
func candidates(count n: Int) throws -> CandidatesResult {
    try golden("cleanup.candidates") { r in
        let base = r["candidates"] as! [[String: Any]]
        r["candidates"] = (0..<n).map { i -> [String: Any] in
            var c = base[i % base.count]
            var w = c["worktree"] as! [String: Any]
            w["id"] = "wt_\(i)"
            w["branch"] = "feature/b-\(i)"
            w["path"] = "/Users/dev/code/acme-worktrees/wt-\(i)"
            var a = w["activity"] as! [String: Any]
            a["last_observed"] = String(format: "2026-%02d-%02dT09:%02d:00Z", 1 + i % 11, 1 + i % 27, i % 60)
            w["activity"] = a
            c["worktree"] = w
            c["selectable"] = true
            return c
        }
    }
}

/// `n` candidates in the owner's large-repository ratio (76 Ready to remove : 121 Needs review, spike LIST-SCROLL),
/// each with its own id (`wt_0`, ...), branch, path, size and activity date; every 5th branch and 7th folder is long.
/// `sizeSalt` changes every size (a poll that measured something); `measuring` leaves every size unmeasured.
/// `bumped` adds one byte to that one row's size (a poll that measured one worktree).
func ownerRatioCandidates(count n: Int, sizeSalt: Int = 0, measuring: Bool = false, bumped: Int? = nil) throws -> CandidatesResult {
    try golden("cleanup.candidates") { r in
        let base = r["candidates"] as! [[String: Any]]
        let ready = base.first { (($0["worktree"] as! [String: Any])["cleanup"] as! [String: Any])["group"] as! String == "ready_to_remove" }!
        let review = base.first { (($0["worktree"] as! [String: Any])["cleanup"] as! [String: Any])["group"] as! String == "needs_review" }!
        r["candidates"] = (0..<n).map { i -> [String: Any] in
            var c = i % 197 < 76 ? ready : review
            var w = c["worktree"] as! [String: Any]
            w["id"] = "wt_\(i)"
            let long = "-with-a-much-longer-name-than-most-\(i)"
            w["branch"] = "feature/b-\(i)" + (i % 5 == 0 ? long : "")
            w["path"] = "/Users/dev/code/acme-worktrees/wt-\(i)" + (i % 7 == 0 ? long : "")
            var s = w["space"] as! [String: Any]
            if measuring {
                s["private_bytes"] = 0
                s["shared_bytes"] = 0
                s["estimated_reclaimable_bytes"] = 0
            } else {
                let bump = i == bumped ? 1 : 0
                s["private_bytes"] = 1_000_000 * (i % 97 + 1) + sizeSalt + bump
                s["estimated_reclaimable_bytes"] = 1_000_000 * (i % 97 + 1) + sizeSalt + bump
            }
            w["space"] = s
            var a = w["activity"] as! [String: Any]
            a["last_observed"] = String(format: "2026-%02d-%02dT09:%02d:00Z", 1 + i % 11, 1 + i % 27, i % 60)
            w["activity"] = a
            c["worktree"] = w
            return c
        }
    }
}
