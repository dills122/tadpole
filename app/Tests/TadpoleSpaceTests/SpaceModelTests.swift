import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleCore
@testable import TadpoleSpace

struct FakeSource: WorktreesSource {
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
    /// When set, a scan waits here until the test opens the gate: a scan that is still running,
    /// held, with no clock.
    var gate: Gate?
    func scan(worktreePath: String) async -> IgnoredScan {
        await log.add(worktreePath)
        await gate?.pass()
        return result
    }
}

@MainActor
final class SpaceModelTests: XCTestCase {
    let scanResult = IgnoredScan(
        directories: [IgnoredDirectory(name: "node_modules", stats: DirectoryStats(
            files: 2, logicalBytes: 2000, allocatedBytes: 8192, hardLinkedFiles: 0, truncated: false))],
        looseFiles: nil, packageManagers: [.npm])

    func make(presence: String = "present", fail: Bool = false, gate: Gate? = nil) throws -> (SpaceModel, ScanLog, [Worktree]) {
        let ws = try worktrees(space: ["shared_bytes": 1000, "private_bytes": 2000, "estimated_reclaimable_bytes": 0], presence: presence)
        let log = ScanLog()
        let m = SpaceModel(
            repoId: "repo_a1b2c3", source: FakeSource(list: ws, fail: fail),
            scanner: FakeScanner(log: log, result: scanResult, gate: gate))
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
        let gate = Gate()
        let (m, log, ws) = try make(gate: gate)
        await m.refresh()
        let first = Task { await m.scan(worktreeId: ws[0].id) }
        await gate.reached()  // the first scan is running, held
        XCTAssertEqual(m.presentation.sections.first { $0.id == ws[0].id }?.scanText, "Scanning ignored folders")
        await m.scan(worktreeId: ws[0].id)
        gate.open()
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

    /// #378: a failed read is said in plain words, never as the developer text of the error.
    func testAFailedRefreshSaysItInPlainWords() async throws {
        let (m, _, _) = try make(fail: true)
        await m.refresh()
        XCTAssertEqual(m.loadError, RepoActionWording.failure(ClientError.notConnected))
        XCTAssertFalse(try XCTUnwrap(m.loadError).contains("daemon not connected"))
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

final class FlakySource: WorktreesSource, @unchecked Sendable {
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

/// Runs until it is cancelled, so a test can stop it without waiting on the clock.
struct UntilCancelledScanner: IgnoredScanner {
    let log: ScanLog
    func scan(worktreePath: String) async -> IgnoredScan {
        await log.add(worktreePath)
        while !Task.isCancelled { await Task.yield() }
        return IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// #313: Stop ends a running scan and keeps nothing from it.
@MainActor
final class StopScanTests: XCTestCase {
    func waitUntilScanning(_ m: SpaceModel) async {
        for _ in 0..<10_000 where !m.presentation.canStop { await Task.yield() }
    }

    func testStopEndsTheRunningScanAndKeepsNoNumbers() async throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0])
        let m = SpaceModel(repoId: "r", source: FakeSource(list: ws), scanner: UntilCancelledScanner(log: ScanLog()))
        await m.refresh()
        XCTAssertFalse(m.presentation.canStop, "nothing to stop before a scan")
        let running = Task { await m.scan(worktreeId: ws[0].id) }
        await waitUntilScanning(m)
        XCTAssertTrue(m.presentation.canStop)
        m.stopScans()
        XCTAssertFalse(m.presentation.canStop)
        XCTAssertEqual(m.presentation.sections.first { $0.id == ws[0].id }?.scanText, "Ignored folders not scanned yet")
        await running.value
        XCTAssertEqual(m.presentation.sections.first { $0.id == ws[0].id }?.scanText, "Ignored folders not scanned yet",
                       "the stopped scan's answer is dropped, not shown as done")
        XCTAssertTrue(m.presentation.sections.allSatisfy(\.canScan), "the worktree can be scanned again")
    }

    func testStopAlsoEndsScanAllBeforeTheNextWorktree() async throws {
        let ws = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0],
                                         ["shared_bytes": 1, "private_bytes": 3, "estimated_reclaimable_bytes": 0]])
        let log = ScanLog()
        let m = SpaceModel(repoId: "r", source: FakeSource(list: ws), scanner: UntilCancelledScanner(log: log))
        await m.refresh()
        let all = Task { await m.scanAll() }
        await waitUntilScanning(m)
        while await log.paths.isEmpty { await Task.yield() }  // Stop before the walk starts would start none
        m.stopScans()
        await all.value
        let count = await log.paths.count
        XCTAssertEqual(count, 1, "the second worktree is never started")
        XCTAssertFalse(m.presentation.canStop)
        XCTAssertTrue(m.presentation.sections.allSatisfy { $0.scanText == "Ignored folders not scanned yet" })
    }

    func testStopWithNothingRunningChangesNothing() async throws {
        let ws = try worktrees(space: ["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0])
        let m = SpaceModel(repoId: "r", source: FakeSource(list: ws), scanner: UntilCancelledScanner(log: ScanLog()))
        await m.refresh()
        let before = m.presentation
        m.stopScans()
        XCTAssertEqual(m.presentation, before)
    }
}

/// UI-6: "Scan all" walks each present worktree once, one after the other, and never one that is gone.
@MainActor
final class ScanAllTests: XCTestCase {
    func testScanAllScansEveryPresentWorktreeOnceAndSkipsOthers() async throws {
        var ws = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 2, "estimated_reclaimable_bytes": 0],
                                         ["shared_bytes": 1, "private_bytes": 3, "estimated_reclaimable_bytes": 0]])
        ws.append(contentsOf: try worktrees(space: ["shared_bytes": 1, "private_bytes": 1, "estimated_reclaimable_bytes": 0], presence: "missing").prefix(1))
        let log = ScanLog()
        let scan = IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
        let m = SpaceModel(repoId: "r", source: FakeSource(list: ws), scanner: FakeScanner(log: log, result: scan))
        await m.refresh()
        await m.scanAll()
        let paths = await log.paths
        XCTAssertEqual(paths.count, 2, "the missing folder is not scanned")
        XCTAssertTrue(m.presentation.sections.filter(\.canScan).isEmpty == false, "scanned rows can be scanned again")
        XCTAssertEqual(m.presentation.sections.filter { $0.foldersText == "Nothing ignored by Git" }.count, 2)
    }
}

/// Issue #327: the Space screen paints at once from the last list and refreshes in the background.
@MainActor
final class SpaceSeedTests: XCTestCase {
    func testASeededModelPaintsAtOnceAndTheRefreshReplacesIt() async throws {
        let ws = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 10, "estimated_reclaimable_bytes": 0]])
        let m = SpaceModel(repoId: "r", source: FakeSource(list: ws), scanner: FakeScanner(log: ScanLog(), result: IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
        m.seed(ws)
        XCTAssertTrue(m.hasLoaded)
        XCTAssertEqual(m.presentation.sections.count, 1)
        XCTAssertTrue(m.isFromLastTime, "marked until the service has answered")
        XCTAssertNil(m.worktreesSnapshot, "a seed is not passed on again until it has been refreshed")
        await m.refresh()
        XCTAssertFalse(m.isFromLastTime)
        XCTAssertEqual(m.worktreesSnapshot, ws)
        let more = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 10, "estimated_reclaimable_bytes": 0], ["shared_bytes": 1, "private_bytes": 20, "estimated_reclaimable_bytes": 0]])
        let fresh = SpaceModel(repoId: "r", source: FakeSource(list: more))
        fresh.seed(ws)
        await fresh.refresh()
        XCTAssertEqual(fresh.presentation.sections.count, 2)
    }

    func testAFailedRefreshLeavesTheSeedMarkedAndNotKept() async throws {
        let ws = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 10, "estimated_reclaimable_bytes": 0]])
        let m = SpaceModel(repoId: "r", source: FakeSource(list: [], fail: true))
        m.seed(ws)
        await m.refresh()
        XCTAssertTrue(m.isFromLastTime)
        XCTAssertNotNil(m.loadError)
        XCTAssertNil(m.worktreesSnapshot)
    }

    func testASeedNeverOverwritesAListTheServiceAlreadyAnswered() async throws {
        let fresh = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 10, "estimated_reclaimable_bytes": 0], ["shared_bytes": 1, "private_bytes": 20, "estimated_reclaimable_bytes": 0]])
        let old = Array(fresh.prefix(1))
        let m = SpaceModel(repoId: "r", source: FakeSource(list: fresh))
        await m.refresh()
        m.seed(old)  // a late call
        XCTAssertEqual(m.presentation.sections.count, 2)
        XCTAssertFalse(m.isFromLastTime)
    }
}

/// FIX-SECTION-SWAP: the "from the last time" note waits, so a quick answer shows no note that comes and goes.
@MainActor
final class SpaceFromLastTimeNoticeTests: XCTestCase {
    private let wait = Gate()

    private func make(fail: Bool = false) throws -> (SpaceModel, [Worktree]) {
        let ws = try worktrees(spaces: [["shared_bytes": 1, "private_bytes": 10, "estimated_reclaimable_bytes": 0]])
        let gate = wait
        let m = SpaceModel(
            repoId: "r", source: FakeSource(list: ws, fail: fail),
            fromLastTimeNotice: FromLastTimeNotice(wait: { await gate.pass() }))
        return (m, ws)
    }

    /// Main-actor turns until `done` holds (the note's task runs on the main actor once its wait returns).
    private func turns(until done: () -> Bool, _ what: String) async {
        for _ in 0..<200 where !done() { await Task.yield() }
        XCTAssertTrue(done(), what)
    }

    func testAQuickAnswerShowsNoNoteAtAll() async throws {
        let (m, ws) = try make()
        m.seed(ws)
        XCTAssertTrue(m.isFromLastTime, "the list is still marked from the last time")
        XCTAssertFalse(m.showsFromLastTimeNotice, "no note at first paint")
        await m.refresh()
        XCTAssertFalse(m.showsFromLastTimeNotice)
        wait.open()  // the wait ends after the answer
        for _ in 0..<20 { await Task.yield() }
        XCTAssertFalse(m.showsFromLastTimeNotice, "a wait that ends after the answer shows nothing")
        m.stop()
    }

    func testASlowAnswerShowsTheNoteUntilItLands() async throws {
        let (m, ws) = try make()
        m.seed(ws)
        await wait.reached()
        wait.open()
        await turns(until: { m.showsFromLastTimeNotice }, "the note shows once the wait is over")
        await m.refresh()
        XCTAssertFalse(m.showsFromLastTimeNotice, "and goes when the answer lands")
        XCTAssertFalse(m.isFromLastTime)
        m.stop()
    }

    func testAFailedRefreshSaysSoAtOnce() async throws {
        let (m, ws) = try make(fail: true)
        m.seed(ws)
        await m.refresh()
        XCTAssertTrue(m.showsFromLastTimeNotice, "an old list that could not be refreshed is not left unexplained")
        XCTAssertTrue(m.isFromLastTime)
        m.stop()
    }

    func testStoppingEndsTheWait() async throws {
        let (m, ws) = try make()
        m.seed(ws)
        await wait.reached()
        m.stop()
        wait.open()
        for _ in 0..<20 { await Task.yield() }
        XCTAssertFalse(m.showsFromLastTimeNotice, "a stopped screen shows no late note")
    }
}


/// A list that answers from a queue, then keeps repeating its last answer.
final class SequenceSource: WorktreesSource, @unchecked Sendable {
    // Guarded by `lock`, the only way in.
    private let lock = NSLock()
    private var answers: [[Worktree]]
    private var count = 0
    init(_ answers: [[Worktree]]) { self.answers = answers }
    var loads: Int { lock.lock(); defer { lock.unlock() }; return count }
    func load(repoId: String) async throws -> [Worktree] {
        next()
    }
    private func next() -> [Worktree] {
        lock.withLock {
            count += 1
            return answers.count > 1 ? answers.removeFirst() : answers[0]
        }
    }
}

/// #260: the Space screen says "Measuring…" while the service has not measured a worktree, and the row fills in when the numbers arrive.
@MainActor
final class SpaceMeasuringTests: XCTestCase {
    func unmeasured() throws -> [Worktree] {
        try worktrees(space: ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0])
    }

    func measured() throws -> [Worktree] {
        try worktrees(space: ["shared_bytes": 1000, "private_bytes": 2000, "estimated_reclaimable_bytes": 500])
    }

    func testAColdCacheShowsMeasuringAndTheNextAnswerReplacesIt() async throws {
        let source = SequenceSource([try unmeasured(), try measured()])
        // The poll wait is long: this test drives the second read itself, so nothing depends on time passing.
        let m = SpaceModel(repoId: "r", source: source, pollInterval: .seconds(600), maxPolls: 10)
        await m.refresh()
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Measuring…"])
        await m.refresh()
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["2.0 KB"])
        XCTAssertEqual(source.loads, 2)
        m.stop()
    }

    func testMeasuringStaysVisibleUntilTheLastPollAnswers() async throws {
        let source = SequenceSource([try unmeasured()])
        let m = SpaceModel(repoId: "r", source: source, maxPolls: 1)
        let retry = Gate()
        m.pollSleeper = { _ in await retry.pass() }
        defer { m.stop() }

        await m.refresh()
        await retry.reached()
        XCTAssertEqual(source.loads, 1)
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Measuring…"])
        m.forgetScans()  // A scan-only rebuild must keep the same measurement status.
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Measuring…"])

        retry.open()
        await Wait.until("the last poll answers") {
            source.loads == 2 && m.presentation.sections.first?.privateText == "Space not measured"
        }
        XCTAssertEqual(source.loads, 2)
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Space not measured"])
    }

    func testWhenTheAppIsNotAskingAnymoreTheWordsChangeToNotMeasured() async throws {
        let m = SpaceModel(repoId: "r", source: SequenceSource([try unmeasured()]), pollInterval: .seconds(600), maxPolls: 0)
        await m.refresh()
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Space not measured"])
        m.stop()
    }

    func testSeededFirstPaintAlsoSaysMeasuring() async throws {
        let m = SpaceModel(repoId: "r", source: SequenceSource([try unmeasured()]), pollInterval: .seconds(600))
        m.seed(try unmeasured())
        XCTAssertEqual(Set(m.presentation.sections.map(\.privateText)), ["Measuring…"])
        m.stop()
    }
}
