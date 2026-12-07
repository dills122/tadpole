import XCTest
import TreepoolClient
@testable import TreepoolSpace

struct FakeSource: SpaceSource {
    let list: [Worktree]
    var fail = false
    func load(repoId: String) async throws -> [Worktree] {
        if fail { throw ClientError.notConnected }
        return list
    }
}

actor ScanLog {
    private(set) var paths: [String] = []
    func add(_ p: String) { paths.append(p) }
}

struct FakeScanner: IgnoredScanner {
    let log: ScanLog
    let result: IgnoredScan
    var delayNanos: UInt64 = 0
    func scan(worktreePath: String) async -> IgnoredScan {
        await log.add(worktreePath)
        if delayNanos > 0 { try? await Task.sleep(nanoseconds: delayNanos) }
        return result
    }
}

@MainActor
final class SpaceModelTests: XCTestCase {
    let scanResult = IgnoredScan(
        directories: [IgnoredDirectory(name: "node_modules", stats: DirectoryStats(
            files: 2, logicalBytes: 2000, allocatedBytes: 8192, hardLinkedFiles: 0, truncated: false))],
        looseFiles: nil, packageManagers: [.npm])

    func make(presence: String = "present", fail: Bool = false, delay: UInt64 = 0) throws -> (SpaceModel, ScanLog, [Worktree]) {
        let ws = try worktrees(space: ["shared_bytes": 1000, "private_bytes": 2000, "estimated_reclaimable_bytes": 0], presence: presence)
        let log = ScanLog()
        let m = SpaceModel(
            repoId: "repo_a1b2c3", source: FakeSource(list: ws, fail: fail),
            scanner: FakeScanner(log: log, result: scanResult, delayNanos: delay))
        return (m, log, ws)
    }

    func testRefreshLoadsWorktreesAndScansNothingByItself() async throws {
        let (m, log, ws) = try make()
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertEqual(m.presentation.sections.count, ws.count)
        let n = await log.paths.count
        XCTAssertEqual(n, 0, "a scan walks the disk, so it only happens on request")
        XCTAssertTrue(m.presentation.sections.allSatisfy { $0.directories.isEmpty && $0.canScan })
    }

    func testScanRunsOnTheWorktreePathAndShowsTheResult() async throws {
        let (m, log, ws) = try make()
        await m.refresh()
        await m.scan(worktreeId: ws[0].id)
        let paths = await log.paths
        XCTAssertEqual(paths, [ws[0].path])
        let s = try XCTUnwrap(m.presentation.sections.first { $0.id == ws[0].id })
        XCTAssertEqual(s.directories.map(\.name), ["node_modules"])
        XCTAssertEqual(s.logicalTotalText, "Logical size of ignored folders: 2.0 KB")
        let other = m.presentation.sections.first { $0.id != ws[0].id }
        XCTAssertEqual(other?.directories.isEmpty, true)
    }

    func testMissingWorktreeIsNeverScanned() async throws {
        let (m, log, ws) = try make(presence: "missing")
        await m.refresh()
        await m.scan(worktreeId: ws[0].id)
        let n = await log.paths.count
        XCTAssertEqual(n, 0)
    }

    func testUnknownIdIsIgnored() async throws {
        let (m, log, _) = try make()
        await m.refresh()
        await m.scan(worktreeId: "wt_nope")
        let n = await log.paths.count
        XCTAssertEqual(n, 0)
    }

    func testSecondScanWhileOneIsRunningIsDropped() async throws {
        let (m, log, ws) = try make(delay: 200_000_000)
        await m.refresh()
        let first = Task { await m.scan(worktreeId: ws[0].id) }
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(m.presentation.sections.first { $0.id == ws[0].id }?.scanText, "Scanning ignored folders")
        await m.scan(worktreeId: ws[0].id)
        await first.value
        let n = await log.paths.count
        XCTAssertEqual(n, 1)
    }

    func testFailedRefreshKeepsThePreviousListAndSaysWhy() async throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0])
        let source = FlakySource(list: ws)
        let m = SpaceModel(repoId: "r", source: source, scanner: FakeScanner(log: ScanLog(), result: scanResult))
        await m.refresh()
        let before = m.presentation
        XCTAssertEqual(before.sections.count, ws.count)
        source.failing = true
        await m.refresh()
        XCTAssertNotNil(m.loadError)
        XCTAssertEqual(m.presentation, before)
        source.failing = false
        await m.refresh()
        XCTAssertNil(m.loadError)
    }

    func testARefreshThatDropsAWorktreeDropsItsScan() async throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0])
        let source = FlakySource(list: ws)
        let m = SpaceModel(repoId: "r", source: source, scanner: FakeScanner(log: ScanLog(), result: scanResult))
        await m.refresh()
        await m.scan(worktreeId: ws[0].id)
        source.list = Array(ws.dropFirst())
        await m.refresh()
        XCTAssertFalse(m.presentation.sections.contains { $0.id == ws[0].id })
        source.list = ws
        await m.refresh()
        XCTAssertEqual(m.presentation.sections.first { $0.id == ws[0].id }?.scanText, "Ignored folders not scanned yet")
    }
}

final class FlakySource: SpaceSource, @unchecked Sendable {
    private let lock = NSLock()
    private var _list: [Worktree]
    private var _failing = false
    init(list: [Worktree]) { _list = list }
    var list: [Worktree] {
        get { lock.withLock { _list } }
        set { lock.withLock { _list = newValue } }
    }
    var failing: Bool {
        get { lock.withLock { _failing } }
        set { lock.withLock { _failing = newValue } }
    }
    func load(repoId: String) async throws -> [Worktree] {
        if failing { throw ClientError.notConnected }
        return list
    }
}
