import Foundation
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleCleanup
import TadpoleSpace
import TadpoleRepos
@testable import TadpoleApp

/// Golden JSON for `method`, optionally edited, decoded with the real client models.
func goldenResult<R: Codable & Sendable>(_ method: String, from file: String = #filePath,
                                         edit: (inout [String: Any]) -> Void = { _ in }) throws -> R {
    var root = URL(fileURLWithPath: file)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    let data = try Data(contentsOf: root.appendingPathComponent("api/golden/\(method).response.json"))
    var doc = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = doc["result"] as! [String: Any]
    edit(&result)
    doc["result"] = result
    return try TadpoleCoding.makeDecoder().decode(
        RPCResponse<R>.self, from: JSONSerialization.data(withJSONObject: doc)).result
}

/// Serves `repos.list` from the golden file (or with no repositories), with no daemon.
struct FakeReposSource: ReposSource {
    let empty: Bool
    func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
        let list: ReposListResult = try goldenResult("repos.list") { r in
            if empty { r["repos"] = [] }
        }
        return (list, [])
    }
}

/// An in-memory first-launch flag: tests never touch UserDefaults.
final class MemoryFirstLaunchStore: FirstLaunchStore, @unchecked Sendable {
    private let lock = NSLock()
    private var _decided: Bool
    init(decided: Bool = false) { _decided = decided }
    var hasDecided: Bool { lock.withLock { _decided } }
    func markDecided() { lock.withLock { _decided = true } }
}

/// A cleanup performer whose real removal waits until the test lets it finish, so a test can
/// look at the app while a removal is running.
final class GatedCleanupPerformer: CleanupPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var released = false
    private(set) var realRemovals = 0
    /// Also hold the preview (dry run) until `release()`.
    private let gateDryRun: Bool

    init(gateDryRun: Bool = false) { self.gateDryRun = gateDryRun }

    func candidates(repoId: String?) async throws -> CandidatesResult { try goldenResult("cleanup.candidates") }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        if !dryRun || gateDryRun {
            if !dryRun { lock.withLock { realRemovals += 1 } }
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                let resumeNow = lock.withLock { () -> Bool in
                    if released { return true }
                    continuation = c
                    return false
                }
                if resumeNow { c.resume() }
            }
        }
        return try goldenResult("cleanup.remove") { r in
            r["dry_run"] = dryRun
            r["skipped"] = []
            r["failed"] = []
        }
    }

    func release() {
        let c = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            released = true
            defer { continuation = nil }
            return continuation
        }
        c?.resume()
    }
}

final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
    func status() -> LaunchAgentStatus { .notFound }
    func register() throws { XCTFail("tests must never register") }
    func unregister() throws { XCTFail("tests must never unregister") }
}

/// A model with no daemon behind it (the socket does not exist), optionally with a fake
/// repository list and a fake cleanup performer.
@MainActor
func makeWindowTestModel(
    store: FirstLaunchStore = MemoryFirstLaunchStore(), emptyRepos: Bool? = nil, cleanup: CleanupPerformer? = nil,
    space: WorktreesSource? = nil
) -> AppModel {
    let client = DaemonClient(
        socketPath: NSTemporaryDirectory() + "tp-ui1-\(UInt32.random(in: 0..<999_999))/s.sock",
        policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
    return AppModel(
        client: client, registrar: NoLaunchd(), firstLaunch: store,
        repos: emptyRepos.map { ReposModel(source: FakeReposSource(empty: $0)) },
        cleanupPerformer: cleanup, spaceSource: space)
}

/// A cleanup performer the test steers: which list the next read answers (or that it fails), and what a real removal
/// does. No daemon.
final class ScriptedCleanupPerformer: CleanupPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _lists: [CandidatesResult]
    private var _failNext = false
    private(set) var dryRuns = 0
    init(lists: [CandidatesResult]) { _lists = lists }
    var failNext: Bool {
        get { lock.withLock { _failNext } }
        set { lock.withLock { _failNext = newValue } }
    }

    func candidates(repoId: String?) async throws -> CandidatesResult {
        try lock.withLock {
            if _failNext { throw ClientError.notConnected }
            return _lists.count > 1 ? _lists.removeFirst() : _lists[0]
        }
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        if dryRun { lock.withLock { dryRuns += 1 } }
        return try goldenResult("cleanup.remove") { r in
            r["dry_run"] = dryRun
            r["skipped"] = []
            r["failed"] = []
        }
    }
}

struct ScriptedSpaceSource: WorktreesSource {
    let lists: [[Worktree]]
    private let box = Box()
    final class Box: @unchecked Sendable { var n = 0; let lock = NSLock() }
    init(lists: [[Worktree]]) { self.lists = lists }
    func load(repoId: String) async throws -> [Worktree] {
        box.lock.withLock { () -> [Worktree] in
            defer { box.n += 1 }
            return lists[min(box.n, lists.count - 1)]
        }
    }
}
