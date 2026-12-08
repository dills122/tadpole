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
    /// What `worktrees.inspect` answers for the dialog's extra look. Nil: the default answer (none).
    var inspected: Worktree?
    var inspectFailure: Error?
    private var _inspects = 0
    var inspectCount: Int { lock.withLock { _inspects } }
    private func record(_ d: Bool) { lock.lock(); _calls.append(d); lock.unlock() }
    var dryRuns: [Bool] { lock.lock(); defer { lock.unlock() }; return _calls }

    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        record(dryRun)
        if let failure { throw failure }
        if !dryRun, let final { return final }
        return try golden("worktrees.remove", edit: preview)
    }

    func inspect(worktreeId: String) async throws -> Worktree? {
        lock.withLock { _inspects += 1 }
        if let inspectFailure { throw inspectFailure }
        return inspected
    }
}

func repoRef(_ id: String = "repo_a1b2c3", name: String = "acme-web", worktrees: Int = 5) -> RepoRef {
    RepoRef(id: id, name: name, path: "/Users/dev/code/acme-web", worktreeCount: worktrees)
}

/// A coverage source whose answers are released by the test, in any order.
final class GatedCoverage: CoverageSource, @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var gates: [(Int, Bool)] = []  // (call index, fail)
    private var calls = 0

    private func enter() -> Int { lock.lock(); defer { lock.unlock() }; calls += 1; return calls - 1 }
    private func park(_ c: CheckedContinuation<Void, Never>) { lock.lock(); waiting.append(c); lock.unlock() }
    private func take(_ n: Int) -> CheckedContinuation<Void, Never> { lock.lock(); defer { lock.unlock() }; return waiting.remove(at: n) }

    var started: Int { lock.lock(); defer { lock.unlock() }; return calls }
    var parked: Int { lock.lock(); defer { lock.unlock() }; return waiting.count }

    /// `status` is edited per call so the test can tell whose answer it is looking at.
    func load() async throws -> (status: StatusResult, repos: [Repo]) {
        let n = enter()
        await withCheckedContinuation { park($0) }
        let status: StatusResult = try golden("diagnostics.status") { r in
            r["counts"] = ["repos": 1, "worktrees": 100 + n, "managed": 0, "pending": 0, "missed": 0, "unmanaged": 0, "unknown": 0]
        }
        return (status, [])
    }

    /// Lets the oldest parked call (index into the parked list) answer.
    func release(_ n: Int = 0) { take(n).resume() }
}

@MainActor func waitUntil(_ cond: () -> Bool) async {
    let deadline = ContinuousClock.now + .seconds(5)
    while !cond(), ContinuousClock.now < deadline { try? await Task.sleep(for: .milliseconds(2)) }
}
