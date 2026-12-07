import Foundation
import TreepoolClient
import TreepoolEnroll
@testable import TreepoolRemove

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
    return try TreepoolCoding.makeDecoder().decode(
        RPCResponse<R>.self, from: JSONSerialization.data(withJSONObject: root)).result
}

func goldenError(_ name: String) throws -> RPCError {
    try TreepoolCoding.makeDecoder().decode(ErrorResponse.self, from: Data(contentsOf: goldenURL("\(name).json"))).error
}

let reviewedPath = "/Users/dev/code/acme-web-worktrees/fix-login"

/// A `worktrees.remove` reply built from the golden one.
func removeReply(
    dryRun: Bool = true, untracked: Int = 0, staged: Int = 0, commits: Int? = 0,
    blockers: [String] = [], nested: [String] = [], result: [String: Any]? = nil
) throws -> WorktreeRemoveResult {
    try golden("worktrees.remove") { r in
        r["dry_run"] = dryRun
        var p = r["preview"] as! [String: Any]
        p["local_data"] = [
            "staged_files": staged, "unstaged_files": 0, "untracked_files": untracked, "ignored_files": 0,
        ]
        p["commits_at_risk"] = commits as Any? ?? NSNull()
        p["blockers"] = blockers
        p["nested_repositories"] = nested
        r["preview"] = p
        r["result"] = result as Any? ?? NSNull()
    }
}

func removalResult(status: String, reason: String? = nil) -> [String: Any] {
    [
        "worktree_id": "wt_feat01", "path": reviewedPath, "status": status, "reason": reason as Any? ?? NSNull(),
        "estimated_bytes": 48_000_000, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0,
    ]
}

func forceResult(status: String = "removed", reason: String? = nil) throws -> RemovalResult {
    try TreepoolCoding.makeDecoder().decode(
        RemovalResult.self, from: JSONSerialization.data(withJSONObject: removalResult(status: status, reason: reason)))
}

/// Records what the force flow sends. Never talks to a daemon.
final class FakeForce: ForceRemovalPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    var calls: [String] { lock.withLock { _calls } }
    var previewResult: Result<WorktreeRemoveResult, Error>
    var forceResult: Result<RemovalResult, Error>

    init(
        preview: Result<WorktreeRemoveResult, Error>? = nil, force: Result<RemovalResult, Error>? = nil
    ) throws {
        previewResult = try preview ?? .success(removeReply(untracked: 3, commits: 1))
        forceResult = try force ?? .success(removalResultValue())
    }

    func preview(worktreeId: String) async throws -> WorktreeRemoveResult {
        lock.withLock { _calls.append("preview \(worktreeId)") }
        return try previewResult.get()
    }

    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        lock.withLock { _calls.append("force \(worktreeId) \(confirmPath)") }
        return try forceResult.get()
    }
}

func removalResultValue() throws -> RemovalResult { try forceResult() }

/// The normal single-worktree performer, for the flow tests.
final class FakeNormal: WorktreeRemovalPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    var calls: [String] { lock.withLock { _calls } }
    var dryRunReply: WorktreeRemoveResult
    var realReply: WorktreeRemoveResult

    init(real: WorktreeRemoveResult? = nil) throws {
        dryRunReply = try removeReply()
        realReply = try real ?? removeReply(dryRun: false, result: removalResult(status: "removed"))
    }

    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        lock.withLock { _calls.append("remove \(worktreeId) dry=\(dryRun)") }
        return dryRun ? dryRunReply : realReply
    }
}
