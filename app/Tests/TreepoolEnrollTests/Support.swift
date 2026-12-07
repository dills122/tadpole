import Foundation
import XCTest
import TreepoolClient
import TreepoolRepos
@testable import TreepoolEnroll

func goldenURL(_ name: String, from file: String = #filePath) -> URL {
    var root = URL(fileURLWithPath: file)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    return root.appendingPathComponent("api/golden/\(name)")
}

/// The golden JSON, optionally edited, decoded with the real client models.
func golden<R: Codable & Sendable>(
    _ method: String, edit: (inout [String: Any]) -> Void = { _ in }
) throws -> R {
    let data = try Data(contentsOf: goldenURL("\(method).response.json"))
    var root = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = root["result"] as! [String: Any]
    edit(&result)
    root["result"] = result
    let edited = try JSONSerialization.data(withJSONObject: root)
    return try TreepoolCoding.makeDecoder().decode(RPCResponse<R>.self, from: edited).result
}

func goldenError(_ name: String) throws -> RPCError {
    try TreepoolCoding.makeDecoder().decode(
        ErrorResponse.self, from: Data(contentsOf: goldenURL("\(name).json"))).error
}

/// Records what the dialog sends. Never talks to a daemon.
final class FakeActions: RepoActionsPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    var failure: Error?
    var calls: [String] { lock.lock(); defer { lock.unlock() }; return _calls }
    private func record(_ s: String) { lock.lock(); _calls.append(s); lock.unlock() }

    func enroll(path: String) async throws -> EnrollResult {
        record("enroll \(path)"); if let failure { throw failure }; return try golden("repos.enroll")
    }
    func pause(repoId: String) async throws -> RepoResult {
        record("pause \(repoId)"); if let failure { throw failure }; return try golden("repos.pause")
    }
    func resume(repoId: String) async throws -> ResumeResult {
        record("resume \(repoId)"); if let failure { throw failure }; return try golden("repos.resume")
    }
    func remove(repoId: String) async throws -> RepoRemoveResult {
        record("remove \(repoId)"); if let failure { throw failure }; return try golden("repos.remove")
    }
}

struct SourceDown: Error {}

final class FakeCoverage: CoverageSource, @unchecked Sendable {
    var fail = false
    func load() async throws -> (status: StatusResult, repos: [Repo]) {
        if fail { throw ClientError.notConnected }
        let status: StatusResult = try golden("diagnostics.status")
        let list: ReposListResult = try golden("repos.list")
        return (status, list.repos)
    }
}

final class FakeRemoval: WorktreeRemovalPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [Bool] = []
    var preview: (inout [String: Any]) -> Void = { _ in }
    var final: WorktreeRemoveResult?
    var failure: Error?
    private func record(_ d: Bool) { lock.lock(); _calls.append(d); lock.unlock() }
    var dryRuns: [Bool] { lock.lock(); defer { lock.unlock() }; return _calls }

    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        record(dryRun)
        if let failure { throw failure }
        if !dryRun, let final { return final }
        return try golden("worktrees.remove", edit: preview)
    }
}

func repoRef(_ id: String = "repo_a1b2c3", name: String = "acme-web", worktrees: Int = 5) -> RepoRef {
    RepoRef(id: id, name: name, path: "/Users/dev/code/acme-web", worktreeCount: worktrees)
}
