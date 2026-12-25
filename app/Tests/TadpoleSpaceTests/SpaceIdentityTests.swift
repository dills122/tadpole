import XCTest
import os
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

    func testSeedSupportsExplicitScansAndVerifiedRestoreEvenIfRefreshFails() async throws {
        let list = try trees([(checkout.path, head, "a")])
        let log = ScanLog()
        let scanner = FakeScanner(log: log, result: result)
        let source = FakeSource(list: [], fail: true)
        let first = SpaceModel(repoId: "r", source: source, scanner: scanner)
        first.seed(list)
        await first.scan(worktreeId: "wt_0")
        XCTAssertTrue(isScanned(first))
        await first.refresh()
        await first.scanAll()
        let kept = first.finishedScans
        XCTAssertNotNil(kept["wt_0"])
        first.dispose()

        let second = SpaceModel(repoId: "r", source: source, scanner: scanner)
        second.seed(list)
        await second.refresh()
        await second.restore(kept).value
        XCTAssertTrue(second.isFromLastTime)
        XCTAssertTrue(isScanned(second))
        XCTAssertNil(second.worktreesSnapshot)
        let walks = await log.paths.count
        XCTAssertEqual(walks, 2)
        second.dispose()
    }

    func testSecondExplicitRowCanScanWhileTheFirstIsHeld() async throws {
        let list = try trees([(checkout.path, head, "a"), ("/made-up/b", head, "b")])
        let gate = Gate()
        let scanner = HoldFirstScanner(gate: gate)
        let model = SpaceModel(repoId: "r", source: FakeSource(list: list), scanner: scanner)
        await model.refresh()
        let first = Task { await model.scan(worktreeId: "wt_0") }
        await gate.reached()
        await model.scan(worktreeId: "wt_1")
        XCTAssertNotNil(model.presentation.sections.first { $0.id == "wt_1" }?.logicalTotalText)
        model.stopScans()
        gate.open()
        await first.value
        XCTAssertNil(model.presentation.sections.first { $0.id == "wt_0" }?.logicalTotalText)
        XCTAssertNotNil(model.presentation.sections.first { $0.id == "wt_1" }?.logicalTotalText)
        model.dispose()
    }

    func testScanAllContinuesAfterOneRowMovesOrTheScreenHides() async throws {
        let initial = try trees([(checkout.path, head, "a"), ("/made-up/b", head, "b"), ("/made-up/c", head, "c")])
        let moved = try trees([("/made-up/moved", head, "a"), ("/made-up/b", head, "b"), ("/made-up/c", head, "c")])
        for hide in [false, true] {
            let source = TwoLists(initial, moved)
            let gate = Gate()
            let scanner = HoldFirstScanner(gate: gate)
            let model = SpaceModel(repoId: "r", source: source, scanner: scanner)
            let disk = Disk()
            model.readStamps = { await disk.read($0) }
            await model.refresh()
            let all = Task { await model.scanAll() }
            await gate.reached()
            if hide {
                model.isOnScreen = false
            } else {
                source.moveOn()
                await model.refresh()
            }
            gate.open()
            await all.value
            let walks = await scanner.walks
            let peak = await scanner.peak
            XCTAssertEqual(walks, 3)
            XCTAssertEqual(peak, 1)
            if hide {
                XCTAssertEqual(disk.reads, 6, "only the start and end of each requested walk")
                XCTAssertNotNil(model.finishedScans["wt_0"])
            } else {
                XCTAssertNil(model.presentation.sections.first { $0.id == "wt_0" }?.logicalTotalText)
            }
            model.dispose()
        }
    }

    func testStoppedBatchCannotResumeAfterItsReplacementFinishes() async throws {
        let list = try trees([(checkout.path, head, "a"), ("/made-up/b", head, "b")])
        let gate = Gate()
        let scanner = HoldFirstScanner(gate: gate)
        let model = SpaceModel(repoId: "r", source: FakeSource(list: list), scanner: scanner)
        await model.refresh()
        let first = Task { await model.scanAll() }
        await gate.reached()
        model.stopScans()
        try replaceFolder()
        await model.scanAll()
        let replacement = model.finishedScans
        XCTAssertNotNil(replacement["wt_0"])
        gate.open()
        await first.value
        let walks = await scanner.walks
        XCTAssertEqual(walks, 3, "one stopped walk and two in the replacement batch")
        XCTAssertEqual(model.finishedScans, replacement)
        XCTAssertFalse(model.presentation.canStop)
        model.dispose()
    }

    func testStoreWaitsForTheSuppliedListAndNeverRestoresAcrossRepositories() async throws {
        let list = try trees([(checkout.path, head, "a")])
        let log = ScanLog()
        let scanner = FakeScanner(log: log, result: result)
        let first = SpaceScanStore(repoId: "r", scanner: scanner)
        first.isOnScreen = true
        await first.update(list)
        await first.scan(worktreeId: "wt_0")
        let kept = first.finishedScans
        XCTAssertNotNil(kept["wt_0"])
        first.dispose()

        for repo in ["r", "other"] {
            let store = SpaceScanStore(repoId: repo, scanner: scanner)
            let disk = Disk()
            store.readStamps = { await disk.read($0) }
            store.isOnScreen = true
            await store.restore(kept).value
            XCTAssertTrue(store.scans.isEmpty)
            XCTAssertEqual(disk.reads, 0)
            await store.update(list)
            XCTAssertEqual(disk.reads, repo == "r" ? 1 : 0)
            XCTAssertEqual(store.scans["wt_0"], repo == "r" ? .done(result) : nil)
            store.dispose()
        }
        let walks = await log.paths.count
        XCTAssertEqual(walks, 1)
    }

    func testStoreDiscardsLateWalkAndDoesNotStartAnotherAfterDisposal() async throws {
        let gate = Gate()
        let log = ScanLog()
        let list = try trees([(checkout.path, head, "a")])
        let scanner = FakeScanner(log: log, result: result, gate: gate)
        await assertFreed("SpaceScanStore", build: { SpaceScanStore(repoId: "r", scanner: scanner) }) { store in
            store.isOnScreen = true
            await store.update(list)
            let run = Task { await store.scan(worktreeId: "wt_0") }
            await gate.reached()
            store.dispose()
            gate.open()
            await run.value
            await store.scan(worktreeId: "wt_0")
            XCTAssertTrue(store.scans.isEmpty)
            XCTAssertTrue(store.finishedScans.isEmpty)
        }
        let walks = await log.paths.count
        XCTAssertEqual(walks, 1)
    }

    func testStoreSkipsHiddenRequests() async throws {
        let log = ScanLog()
        let disk = Disk()
        let store = SpaceScanStore(repoId: "r", scanner: FakeScanner(log: log, result: result))
        store.readStamps = { await disk.read($0) }
        await store.update(try trees([(checkout.path, head, "a")]))
        await store.scan(worktreeId: "wt_0")
        await store.scanAll(worktreeIds: ["wt_0"])
        XCTAssertEqual(disk.reads, 0)
        let walks = await log.paths.count
        XCTAssertEqual(walks, 0)
        store.dispose()
    }

    func testStoreRejectsAWalkWhoseRowMoved() async throws {
        let gate = Gate()
        let disk = Disk()
        let store = SpaceScanStore(repoId: "r", scanner: FakeScanner(log: ScanLog(), result: result, gate: gate))
        store.readStamps = { await disk.read($0) }
        await store.update(try trees([(checkout.path, head, "a")]))
        store.isOnScreen = true
        let run = Task { await store.scan(worktreeId: "wt_0") }
        await gate.reached()
        await store.update(try trees([("/made-up/moved", head, "a")]))
        gate.open()
        await run.value
        XCTAssertEqual(disk.reads, 1, "the moved checkout gets no end check")
        XCTAssertTrue(store.scans.isEmpty)
        XCTAssertTrue(store.finishedScans.isEmpty)
        store.dispose()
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
        await model.refresh()
        XCTAssertTrue(isScanned(model), "the same screen can continue showing an unidentified walk")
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

    /// The two ways a screen stops being looked at.
    private static let leaving: [@MainActor (SpaceModel) -> Void] = [{ $0.isOnScreen = false }, { $0.dispose() }]

    /// A screen with a result waiting to be checked, not yet looked at, and the disk it will ask.
    private func waitingScreen(holding: Int? = nil) async throws -> (SpaceModel, Disk, [String: KeptScan]) {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let kept = first.finishedScans
        let second = try await model()
        let disk = Disk(holding: holding)
        second.readStamps = { await disk.read($0) }
        second.isOnScreen = false
        await second.restore(kept).value
        return (second, disk, kept)
    }

    func testACheckQueuedForAScreenThatLeftReadsNothing() async throws {
        for leave in Self.leaving {
            let (screen, disk, kept) = try await waitingScreen()
            screen.isOnScreen = true
            leave(screen)
            await screen.checking?.value

            XCTAssertEqual(disk.reads, 0)
            XCTAssertFalse(isScanned(screen))
            XCTAssertEqual(screen.finishedScans, kept)
        }
    }

    func testLeavingDuringACheckAsksTheDiskNoMoreAndDropsTheAnswer() async throws {
        for leave in Self.leaving {
            let (screen, disk, kept) = try await waitingScreen(holding: 1)
            screen.isOnScreen = true
            await disk.gate.reached()
            leave(screen)
            disk.gate.open()
            await screen.checking?.value

            XCTAssertEqual(disk.reads, 1)
            XCTAssertFalse(isScanned(screen))
            XCTAssertEqual(screen.finishedScans, kept)
        }
    }

    func testStopWhileTheDiskIsBeingAskedStartsNoWalk() async throws {
        let log = ScanLog()
        let model = try await model(log: log)
        let disk = Disk(holding: 1)
        model.readStamps = { await disk.read($0) }
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await disk.gate.reached()

        model.stopScans()
        disk.gate.open()
        await walk.value

        let walks = await log.paths.count
        XCTAssertEqual(walks, 0)
        XCTAssertFalse(isScanned(model))
    }

    func testStopDuringAWalkAsksTheDiskNoMore() async throws {
        let gate = Gate()
        let model = try await model(gate: gate)
        let disk = Disk()
        model.readStamps = { await disk.read($0) }
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await gate.reached()

        model.stopScans()
        gate.open()
        await walk.value

        XCTAssertEqual(disk.reads, 1, "only the one before the walk")
    }

    /// Owner decision S142: not one more lookup once the screen is left, also inside a read already running.
    func testLeavingDuringALookUpAsksForNothingMore() async throws {
        for leave in Self.leaving {
            let (screen, _, kept) = try await waitingScreen()
            let disk = SlowLookUp()
            screen.readStamps = { await CheckoutStamp.read($0, lookUp: disk.lookUp) }
            screen.isOnScreen = true
            await disk.reached()

            leave(screen)
            disk.release()
            await screen.checking?.value

            XCTAssertEqual(disk.lookUps, 1)
            XCTAssertFalse(isScanned(screen))
            XCTAssertEqual(screen.finishedScans, kept)
        }
    }

    func testStopDuringALookUpAsksForNothingMore() async throws {
        let log = ScanLog()
        let model = try await model(log: log)
        let disk = SlowLookUp()
        model.readStamps = { await CheckoutStamp.read($0, lookUp: disk.lookUp) }
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await disk.reached()

        model.stopScans()
        disk.release()
        await walk.value

        XCTAssertEqual(disk.lookUps, 1)
        let walks = await log.paths.count
        XCTAssertEqual(walks, 0)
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

    func testRestoreRejectsAMovedRowBeforeAskingAboutTheOldPath() async throws {
        let first = try await model()
        await first.scan(worktreeId: "wt_0")
        let second = SpaceModel(repoId: "r", source: FakeSource(list: try trees([("/made-up/moved", head, nil)])))
        await second.refresh()
        let disk = Disk()
        second.readStamps = { await disk.read($0) }
        await second.restore(first.finishedScans).value
        XCTAssertEqual(disk.reads, 0)
        XCTAssertFalse(isScanned(second))
        XCTAssertTrue(second.finishedScans.isEmpty)
    }

    func testHideDuringFirstIdentityReadPreservesAnExplicitScan() async throws {
        let model = try await model()
        let disk = Disk(holding: 1)
        model.readStamps = { await disk.read($0) }
        let run = Task { await model.scan(worktreeId: "wt_0") }
        await disk.gate.reached()
        model.isOnScreen = false
        disk.gate.open()
        await run.value
        XCTAssertNotNil(model.finishedScans["wt_0"])
        XCTAssertEqual(disk.reads, 2)
        await model.refresh()
        XCTAssertEqual(disk.reads, 2, "no hidden retained-result check")
        model.dispose()
    }

    func testRunningWalkCanFinishHiddenButRecheckingWaitsForVisibility() async throws {
        let gate = Gate()
        let log = ScanLog()
        let model = try await model(gate: gate, log: log)
        let disk = Disk()
        model.readStamps = { await disk.read($0) }
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await gate.reached()
        model.isOnScreen = false
        gate.open()
        await walk.value

        XCTAssertEqual(disk.reads, 2, "the requested walk includes its end check")
        XCTAssertNotNil(model.finishedScans["wt_0"])
        try replaceFolder()
        await model.refresh()
        XCTAssertEqual(disk.reads, 2)
        model.isOnScreen = true
        await model.checking?.value
        XCTAssertEqual(disk.reads, 3)
        XCTAssertFalse(isScanned(model))
        let count = await log.paths.count
        XCTAssertEqual(count, 1)
    }

    func testStopDuringFinalIdentityCheckCannotOverwriteANewerScan() async throws {
        let model = try await model()
        let disk = Disk(holding: 2)
        model.readStamps = { await disk.read($0) }
        let walk = Task { await model.scan(worktreeId: "wt_0") }
        await disk.gate.reached()
        model.stopScans()
        try replaceFolder()
        await model.scan(worktreeId: "wt_0")
        let latest = model.finishedScans
        XCTAssertNotNil(latest["wt_0"])
        disk.gate.open()
        await walk.value
        XCTAssertEqual(model.finishedScans, latest)
        XCTAssertTrue(isScanned(model))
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

/// Counts how often the disk is asked, and can hold one answer as a slow volume would.
private final class Disk: @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var count = 0
    private let held: Int?
    let gate = Gate()
    init(holding held: Int? = nil) { self.held = held }
    var reads: Int { lock.withLock { count } }

    func read(_ paths: [String]) async -> [String: CheckoutStamp] {
        let mine = lock.withLock { () -> Int in
            count += 1
            return count
        }
        if mine == held { await gate.pass() }
        return await CheckoutStamp.read(paths)
    }
}

/// Counts single lookups and holds the first one, as a volume that does not answer would.
private final class SlowLookUp: Sendable {
    private let count = OSAllocatedUnfairLock(initialState: 0)
    private let first = DispatchSemaphore(value: 0)
    private let arrivals = AsyncStream.makeStream(of: Void.self)
    var lookUps: Int { count.withLock { $0 } }

    @Sendable func lookUp(_ path: String) -> CheckoutStamp.Entry? {
        let mine = count.withLock { number -> Int in
            number += 1
            return number
        }
        if mine == 1 {
            arrivals.continuation.yield()
            first.wait()
        }
        return CheckoutStamp.Entry(path: path)
    }

    /// Returns once the first lookup is waiting.
    func reached() async {
        for await _ in arrivals.stream { return }
    }

    func release() { first.signal() }
}
