import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleSpace

/// The golden worktree, once per entry: ids `wt_0`, `wt_1`, ..., at `path`, detached at `head` unless `branch` is set.
private func trees(
    _ entries: [(path: String, head: String, branch: String?)], presence: String = "present"
) throws -> [Worktree] {
    let data = try Data(contentsOf: goldenURL("worktrees.list.response.json"))
    var doc = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = doc["result"] as! [String: Any]
    let template = (result["worktrees"] as! [[String: Any]])[0]
    result["worktrees"] = entries.enumerated().map { i, entry -> [String: Any] in
        var w = template
        w["id"] = "wt_\(i)"
        w["path"] = entry.path
        w["head"] = entry.head
        w["branch"] = entry.branch as Any? ?? NSNull()
        w["presence"] = presence
        return w
    }
    doc["result"] = result
    return try TadpoleCoding.makeDecoder().decode(
        RPCResponse<WorktreesListResult>.self, from: JSONSerialization.data(withJSONObject: doc)).result.worktrees
}

private let head = "1a2b3c4d5e6f7a8b9c0d1a2b3c4d5e6f7a8b9c0d"

/// Issue #973: two detached worktrees at one commit must be told apart, on screen and by VoiceOver.
final class SpaceIdentityTests: XCTestCase {
    private func titles(_ paths: [String]) throws -> [String: String] {
        let list = try trees(paths.map { ($0, head, nil) })
        let p = SpacePresentation.make(worktrees: list, scans: [:])
        return Dictionary(uniqueKeysWithValues: p.sections.map { ($0.path, $0.title) })
    }

    func testADetachedWorktreeSaysItsCommitAndItsFolder() throws {
        XCTAssertEqual(
            try titles(["/made-up/alpha", "/made-up/beta"]),
            ["/made-up/alpha": "detached at 1a2b3c4 · alpha", "/made-up/beta": "detached at 1a2b3c4 · beta"])
    }

    func testTheSameFolderNameTakesAsManyParentsAsItNeeds() throws {
        XCTAssertEqual(
            try titles(["/made-up/one/app", "/made-up/two/app", "/made-up/x/two/app", "/made-up/other"]),
            [
                "/made-up/one/app": "detached at 1a2b3c4 · one/app",
                "/made-up/two/app": "detached at 1a2b3c4 · made-up/two/app",
                "/made-up/x/two/app": "detached at 1a2b3c4 · x/two/app",
                "/made-up/other": "detached at 1a2b3c4 · other",
            ])
    }

    /// One path can be the whole end of another: the shorter one shows its full path.
    func testAPathThatEndsAnotherShowsInFull() throws {
        XCTAssertEqual(
            try titles(["/app", "/made-up/app"]),
            ["/app": "detached at 1a2b3c4 · /app", "/made-up/app": "detached at 1a2b3c4 · made-up/app"])
    }

    func testEveryAccessibleLabelTellsTheTwoApart() throws {
        let p = SpacePresentation.make(
            worktrees: try trees([("/made-up/one/app", head, nil), ("/made-up/two/app", head, nil)]), scans: [:])
        XCTAssertEqual(Set(p.sections.map(\.privateLabel)).count, 2)
        XCTAssertEqual(Set(p.sections.map(\.sharedLabel)).count, 2)
        XCTAssertEqual(Set(p.sections.map(\.reclaimableLabel)).count, 2)
        XCTAssertTrue(p.sections.allSatisfy { $0.privateLabel.hasPrefix("\($0.title), ") })
    }

    func testABranchKeepsItsName() throws {
        let p = SpacePresentation.make(worktrees: try trees([("/made-up/alpha", head, "fix-login")]), scans: [:])
        XCTAssertEqual(p.sections.map(\.title), ["fix-login"])
    }
}

/// Issue #974: a scan belongs to the folder it walked.
@MainActor
final class SpaceScanPathTests: XCTestCase {
    func testAWorktreeThatMovedLosesItsScan() async throws {
        let before = try trees([("/made-up/alpha", head, "a")])
        let after = try trees([("/made-up/moved", head, "a")])
        let source = TwoLists(before, after)
        let model = SpaceModel(
            repoId: "r", source: source,
            scanner: FakeScanner(log: ScanLog(), result: IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
        await model.refresh()
        await model.scan(worktreeId: "wt_0")
        XCTAssertEqual(model.presentation.sections.first?.foldersText, "Nothing ignored by Git")

        source.moveOn()
        await model.refresh()

        XCTAssertEqual(model.presentation.sections.first?.foldersText, "Ignored folders not scanned")
        model.dispose()
    }

    /// The service keeps the row of a deleted folder, with the same id and path.
    func testAWorktreeThatIsNoLongerThereLosesItsScan() async throws {
        for presence in ["missing", "volume_offline", "unknown"] {
            let present = try trees([("/made-up/alpha", head, "a")])
            let gone = try trees([("/made-up/alpha", head, "a")], presence: presence)
            let source = TwoLists(present, gone)
            let model = SpaceModel(
                repoId: "r", source: source,
                scanner: FakeScanner(log: ScanLog(), result: IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
            await model.refresh()
            await model.scan(worktreeId: "wt_0")
            XCTAssertNotNil(model.presentation.sections.first?.logicalTotalText)

            source.moveOn()
            await model.refresh()

            XCTAssertNil(model.presentation.sections.first?.logicalTotalText, presence)
            XCTAssertTrue(model.finishedScans.isEmpty, presence)
            model.dispose()
        }
    }
}

private final class TwoLists: WorktreesSource, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var moved = false
    let first, second: [Worktree]
    init(_ first: [Worktree], _ second: [Worktree]) { (self.first, self.second) = (first, second) }
    func moveOn() { lock.withLock { moved = true } }
    func load(repoId: String) async throws -> [Worktree] { lock.withLock { moved ? second : first } }
}

/// Issue #974: the service reuses ids and paths, and its events are hints that can be merged or lost, so only the disk
/// says whether a scan still describes the checkout at its path. Disposable folders with made-up names.
@MainActor
final class SpaceReplacedCheckoutTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private var checkout: URL { root.appendingPathComponent("alpha") }
    private let result = IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])

    override func setUp() async throws {
        let made = FileManager.default.temporaryDirectory.appendingPathComponent("tp-974-\(UUID().uuidString)")
        root = made
        addTeardownBlock { try FileManager.default.removeItem(at: made) }
        try makeCheckout()
    }

    private func makeCheckout() throws {
        try FileManager.default.createDirectory(at: checkout.appendingPathComponent(".git"), withIntermediateDirectories: true)
    }

    private func replaceFolder() throws {
        try FileManager.default.removeItem(at: checkout)
        try makeCheckout()
    }

    private func model(
        gate: Gate? = nil, log: ScanLog = ScanLog(), scanner: IgnoredScanner? = nil
    ) async throws -> SpaceModel {
        let model = SpaceModel(
            repoId: "r", source: FakeSource(list: try trees([(checkout.path, head, "a")])),
            scanner: scanner ?? FakeScanner(log: log, result: result, gate: gate))
        await model.refresh()
        return model
    }

    private func isScanned(_ model: SpaceModel) -> Bool { model.presentation.sections.first?.logicalTotalText != nil }

    func testAnUnchangedCheckoutKeepsItsScan() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        await first.refresh()
        XCTAssertTrue(isScanned(first))

        let second = try await model()
        await second.restore(first.finishedScans).value
        XCTAssertTrue(isScanned(second))
    }

    func testACheckoutMadeAgainAtTheSamePathLosesItsScan() async throws {
        let model = try await model()
        await model.scan(worktreeId: "wt_0")

        try replaceFolder()
        await model.refresh()

        XCTAssertFalse(isScanned(model))
        XCTAssertTrue(model.finishedScans.isEmpty)
    }

    func testAnotherRepositoryInTheSameFolderLosesTheScan() async throws {
        let model = try await model()
        await model.scan(worktreeId: "wt_0")

        try FileManager.default.removeItem(at: checkout.appendingPathComponent(".git"))
        try makeCheckout()
        await model.refresh()

        XCTAssertFalse(isScanned(model))
    }

    func testAResultFromBeforeTheReplacementIsNeverRestored() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let kept = first.finishedScans

        try replaceFolder()
        let second = try await model()
        await second.restore(kept).value

        XCTAssertFalse(isScanned(second))
    }

    /// A checkout that cannot be identified (here: no `.git` to read) may be shown, but nothing vouches for it later.
    func testAnUnreadableCheckoutIsShownButNeverKept() async throws {
        try FileManager.default.removeItem(at: checkout.appendingPathComponent(".git"))
        let model = try await model()

        await model.scan(worktreeId: "wt_0")

        XCTAssertTrue(isScanned(model))
        XCTAssertTrue(model.finishedScans.isEmpty)
    }

    /// The disk is read off the caller's turn: a volume that does not answer must not stop the window.
    func testRestoreShowsAResultOnlyAfterTheDiskAnswered() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let second = try await model()

        let checked = second.restore(first.finishedScans)

        XCTAssertFalse(isScanned(second))
        XCTAssertEqual(second.finishedScans, first.finishedScans, "not lost if the screen goes now")
        await checked.value
        XCTAssertTrue(isScanned(second))
    }

    func testForgettingDropsAResultStillBeingChecked() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let second = try await model()

        let checked = second.restore(first.finishedScans)
        second.forgetScans()
        await checked.value

        XCTAssertFalse(isScanned(second))
        XCTAssertTrue(second.finishedScans.isEmpty)
    }

    /// Owner decision 2026-12-24: retained results are checked against the disk only for the screen being looked at.
    func testAScreenNotLookedAtChecksNoDiskUntilItIs() async throws {
        let model = try await model()
        await model.scan(worktreeId: "wt_0")
        model.isOnScreen = false
        try replaceFolder()

        await model.refresh()
        XCTAssertTrue(isScanned(model), "no check while it is not looked at")

        model.isOnScreen = true
        await model.checking?.value
        XCTAssertFalse(isScanned(model))
    }

    func testRestoringAScreenNotLookedAtReadsNothingYet() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let second = try await model()
        second.isOnScreen = false

        await second.restore(first.finishedScans).value
        XCTAssertFalse(isScanned(second))
        XCTAssertEqual(second.finishedScans, first.finishedScans)

        second.isOnScreen = true
        await second.checking?.value
        XCTAssertTrue(isScanned(second))
    }

    func testRestoringAndRefreshingWalkNothing() async throws {
        let log = ScanLog()
        let first = try await model(log: log)
        await first.scan(worktreeId: "wt_0")
        let second = try await model(log: log)
        await second.restore(first.finishedScans).value
        await second.refresh()

        let walks = await log.paths.count
        XCTAssertEqual(walks, 1, "only the walk that was asked for")
    }

    func testStopAfterAReplacementBringsNothingBack() async throws {
        let scanner = HoldSecondScanner(result: result)
        let model = try await model(scanner: scanner)
        await model.scan(worktreeId: "wt_0")
        try replaceFolder()
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await scanner.gate.reached()

        model.stopScans()
        XCTAssertFalse(isScanned(model))
        scanner.gate.open()
        await walk.value

        XCTAssertFalse(isScanned(model))
    }

    func testAWalkThatSpansTheReplacementShowsNothing() async throws {
        let gate = Gate()
        let model = try await model(gate: gate)
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await gate.reached()

        try replaceFolder()
        gate.open()
        await walk.value

        XCTAssertFalse(isScanned(model))
        XCTAssertTrue(model.finishedScans.isEmpty)
        XCTAssertFalse(model.presentation.canStop, "nothing is left scanning")
    }
}

/// Answers the first walk at once and holds every later one at `gate`.
private final class HoldSecondScanner: IgnoredScanner, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var count = 0
    let gate = Gate()
    let result: IgnoredScan
    init(result: IgnoredScan) { self.result = result }

    func scan(worktreePath: String) async -> IgnoredScan {
        let mine = lock.withLock { () -> Int in
            count += 1
            return count
        }
        if mine > 1 { await gate.pass() }
        return result
    }
}
