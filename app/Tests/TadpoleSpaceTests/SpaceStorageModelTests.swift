import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSpace

/// The scans behind the Worktrees table's storage detail (#1002): the Space screen's words and walks, over a list the
/// caller already has.
@MainActor
final class SpaceStorageModelTests: XCTestCase {
    private let result = IgnoredScan(
        directories: [IgnoredDirectory(name: "node_modules", stats: DirectoryStats(
            files: 2, logicalBytes: 2000, allocatedBytes: 8192, hardLinkedFiles: 0, truncated: false))],
        looseFiles: nil, packageManagers: [.npm])

    private func golden() throws -> [Worktree] {
        let list: WorktreesListResult = try TadpoleTestSupport.golden("worktrees.list")
        return list.worktrees
    }

    /// A model on screen with `list`, walking no real folder.
    private func make(_ list: [Worktree], gate: Gate? = nil) -> (SpaceStorageModel, ScanLog) {
        let log = ScanLog()
        let model = SpaceStorageModel(repoId: "repo_a1b2c3", scanner: FakeScanner(log: log, result: result, gate: gate))
        model.readStamps = { _ in [:] }
        model.isOnScreen = true
        model.update(list)
        return (model, log)
    }

    private func walked(_ log: ScanLog) async -> [String] { await log.paths }

    func testNothingIsWalkedUntilThePersonAsks() async throws {
        let list = try golden()
        let (model, log) = make(list)
        await model.checking?.value
        let paths = await walked(log)
        XCTAssertEqual(paths, [])
        XCTAssertEqual(model.section(list[0].id)?.foldersText, "Ignored folders not scanned")
        XCTAssertNil(model.section("wt_nope"))
        XCTAssertTrue(model.canScanAll)
        XCTAssertFalse(model.canStop)
    }

    func testTheDetailSaysWhatTheSpaceScreenSays() async throws {
        let list = try golden()
        let (model, _) = make(list)
        let screen = SpacePresentation.make(worktrees: list, scans: [:])
        XCTAssertFalse(screen.sections.isEmpty)
        for expected in screen.sections {
            let detail = try XCTUnwrap(model.section(expected.id), expected.id)
            XCTAssertEqual(detail.physicalText, expected.physicalText)
            XCTAssertEqual(detail.reclaimableText, expected.reclaimableText)
            XCTAssertEqual(detail.scanText, expected.scanText)
            XCTAssertEqual(detail.path, expected.path)
        }
        await model.scan(worktreeId: "wt_feat01")
        let done = try XCTUnwrap(model.section("wt_feat01"))
        XCTAssertEqual(done.scanText, "Scanned ignored folders")
        XCTAssertEqual(done.directories.map(\.name), ["node_modules"])
        XCTAssertFalse(done.advice.isEmpty)
    }

    func testScanAllWalksLargestFirstAsTheSpaceScreenDoes() async throws {
        let list = try golden()
        let (model, log) = make(list)
        await model.scanAll()
        let paths = await walked(log)
        XCTAssertEqual(paths, SpacePresentation.make(worktrees: list, scans: [:]).sections.map(\.path))
    }

    func testNothingStartsOffScreen() async throws {
        let (model, log) = make(try golden())
        model.isOnScreen = false
        await model.scan(worktreeId: "wt_feat01")
        await model.scanAll()
        let paths = await walked(log)
        XCTAssertEqual(paths, [])
    }

    func testTheStatusSaysHowFarTheScanGot() async throws {
        let list = try golden()
        let gate = Gate()
        let (model, _) = make(list, gate: gate)
        XCTAssertEqual(model.status, "Ignored folders not scanned")
        guard model.canScanAll else { return XCTFail("nothing to scan, so the gate would never be reached") }
        let walk = Task { await model.scanAll() }
        await gate.reached()
        XCTAssertEqual(model.status, "Scanning ignored folders…")
        XCTAssertTrue(model.canStop)
        XCTAssertFalse(model.canScanAll)
        gate.open()
        await walk.value
        XCTAssertEqual(model.status, "Ignored folders scanned in \(list.count) of \(list.count) worktrees")
    }

    /// The toolbar sits on a page that does not scroll, so its words must not set a tall least height (#692).
    func testTheToolbarKeepsASmallMinimumHeight() throws {
        let (model, _) = make(try golden())
        let probe = HostProbe(SpaceStorageToolbar(model: model), width: 600)
        defer { probe.close() }
        XCTAssertLessThan(probe.measure(width: 600).zeroByZero.height, 120)
    }

    /// ADR-3: nothing keeps a disposed model, a walk it ran included.
    func testADisposedModelIsFreed() async throws {
        let list = try golden()
        let result = result
        await assertFreed("SpaceStorageModel", build: {
            SpaceStorageModel(repoId: "repo_a1b2c3", scanner: FakeScanner(log: ScanLog(), result: result, gate: nil))
        }, use: { model in
            model.readStamps = { _ in [:] }
            model.isOnScreen = true
            model.update(list)
            await model.scanAll()
            model.dispose()
        })
    }

    func testAWorktreeThatLeftTheListLosesItsResult() async throws {
        let list = try golden()
        let (model, _) = make(list)
        await model.scan(worktreeId: "wt_feat01")
        model.update(list.filter { $0.id != "wt_feat01" })
        XCTAssertNil(model.section("wt_feat01"))
        model.update(list)
        XCTAssertEqual(model.section("wt_feat01")?.foldersText, "Ignored folders not scanned")
    }
}
