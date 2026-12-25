import XCTest
import os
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

    /// Every path is the same checkout each time it is asked, so a finished scan can be kept.
    private let identities: @Sendable ([String]) async -> [String: CheckoutStamp] = { paths in
        Dictionary(
            paths.compactMap { path in
                CheckoutStamp(path: path, lookUp: { _ in CheckoutStamp.Entry(path: "/") }).map { (path, $0) }
            }, uniquingKeysWith: { first, _ in first })
    }

    /// Git could not list the ignored folders of the `failing` paths.
    private struct PartlyFailing: IgnoredScanner {
        let failing: Set<String>
        let result: IgnoredScan
        func scan(worktreePath: String) async -> IgnoredScan {
            failing.contains(worktreePath) ? .unavailable("made up") : result
        }
    }

    private func scanned(_ list: [Worktree], failing: Set<String>) async -> SpaceStorageModel {
        let model = SpaceStorageModel(repoId: "repo_a1b2c3", scanner: PartlyFailing(failing: failing, result: result))
        model.readStamps = identities
        model.isOnScreen = true
        model.update(list)
        await model.scanAll()
        return model
    }

    func testAScanGitCouldNotListIsNotCountedAsScanned() async throws {
        let list = try golden()
        let one = await scanned(list, failing: [list[1].path])
        XCTAssertEqual(
            one.status, "Ignored folders scanned in \(list.count - 1) of \(list.count) worktrees; could not scan 1")

        let every = await scanned(list, failing: Set(list.map(\.path)))
        XCTAssertEqual(every.status, "Could not scan ignored folders in \(list.count) of \(list.count) worktrees")
    }

    /// A kept scan of `wt_feat01`, and a second model handed a list from before that checkout was there.
    private func handedOver() async throws -> (SpaceStorageModel, [Worktree], [String: KeptScan], OSAllocatedUnfairLock<[String]>) {
        let list = try golden()
        let (first, _) = make(list)
        first.readStamps = identities
        await first.scan(worktreeId: "wt_feat01")
        let kept = first.finishedScans
        XCTAssertNotNil(kept["wt_feat01"])

        let asked = OSAllocatedUnfairLock(initialState: [String]())
        let second = SpaceStorageModel(repoId: "repo_a1b2c3", scanner: FakeScanner(log: ScanLog(), result: result, gate: nil))
        second.readStamps = { [identities] paths in
            asked.withLock { $0 += paths }
            return await identities(paths)
        }
        second.seed(list.filter { $0.id != "wt_feat01" })
        await second.restore(kept).value
        second.isOnScreen = true
        await second.checking?.value
        return (second, list, kept, asked)
    }

    func testAKeptScanAnOlderListDoesNotNameWaitsForAFreshList() async throws {
        let (model, list, kept, asked) = try await handedOver()
        XCTAssertEqual(asked.withLock { $0 }, [], "no disk read for a checkout no list has named")
        XCTAssertEqual(model.finishedScans, kept, "not lost if the screen goes now")

        model.update(list)
        await model.checking?.value

        XCTAssertEqual(model.section("wt_feat01")?.directories.map(\.name), ["node_modules"])
    }

    func testAFreshListThatDoesNotNameAKeptScanDropsIt() async throws {
        let (model, list, _, _) = try await handedOver()

        model.update(list.filter { $0.id != "wt_feat01" })
        await model.checking?.value
        XCTAssertEqual(model.finishedScans, [:])

        model.update(list)
        await model.checking?.value
        XCTAssertEqual(model.section("wt_feat01")?.foldersText, "Ignored folders not scanned")
    }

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

    /// Rows are worded on the main actor, before any scan is asked for. A file URL made from a path without a
    /// directory hint asks the disk, so a slow volume would stop the window (ADR-4). The words come from the text.
    func testWordingARowNeverAsksTheDisk() throws {
        let sources = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources")
        for file in [
            "Space/SpaceStorageModel.swift", "Space/SpaceStorageViews.swift", "Space/SpacePresentation.swift",
            "Core/DetachedFolders.swift",
        ] {
            let text = try String(contentsOf: sources.appendingPathComponent(file), encoding: .utf8)
            for asks in ["fileURLWithPath", "FileManager"] {
                XCTAssertFalse(text.contains(asks), "\(file) uses \(asks)")
            }
        }
        let (model, _) = make(try golden())
        let detached = try XCTUnwrap(golden().first { $0.branch == nil })
        XCTAssertEqual(model.section(detached.id)?.title, (detached.path as NSString).lastPathComponent)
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
