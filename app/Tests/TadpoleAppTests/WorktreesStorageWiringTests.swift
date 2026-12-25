import XCTest
import os
import TadpoleClient
import TadpoleCore
@testable import TadpoleSpace
import TadpoleTestSupport
@testable import TadpoleWorktrees
@testable import TadpoleApp

private let notScanned = "Ignored folders not scanned"
private let nothingIgnored = "Nothing ignored by Git"

/// Answers every walk at once, except walk number `held`, which goes on until it is cancelled.
private final class Walks: IgnoredScanner, @unchecked Sendable {
    private let calls = OSAllocatedUnfairLock(initialState: 0)
    private let held: Int?
    var count: Int { calls.withLock { $0 } }
    init(holding held: Int? = nil) { self.held = held }

    func scan(worktreePath: String) async -> IgnoredScan {
        let mine = calls.withLock { n -> Int in
            n += 1
            return n
        }
        while mine == held, !Task.isCancelled { await Task.yield() }
        return IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// One list, counted. A test can change what the service answers.
private final class CountedSource: WorktreesSource, @unchecked Sendable {
    private let state: OSAllocatedUnfairLock<(list: [Worktree], loads: Int)>
    var loads: Int { state.withLock { $0.loads } }
    init(_ list: [Worktree]) { state = OSAllocatedUnfairLock(initialState: (list, 0)) }

    func answer(_ list: [Worktree]) { state.withLock { $0.list = list } }

    func load(repoId: String) async throws -> [Worktree] {
        state.withLock {
            $0.loads += 1
            return $0.list
        }
    }
}

/// The window's storage surface for the Worktrees table (#1002): staged behind a switch, fed by the table's own list,
/// and sharing finished scans with the Space screen (#974, S142).
@MainActor
final class WorktreesStorageWiringTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        let made = FileManager.default.temporaryDirectory.appendingPathComponent("tp-1002-\(UUID().uuidString)")
        root = made
        addTeardownBlock { try? FileManager.default.removeItem(at: made) }
    }

    /// The golden list with every checkout made on disk.
    private func checkouts() throws -> [Worktree] {
        var paths: [String] = []
        let list: WorktreesListResult = try golden("worktrees.list") { result in
            result["worktrees"] = (result["worktrees"] as! [[String: Any]]).enumerated().map { i, entry -> [String: Any] in
                var w = entry
                let path = root.appendingPathComponent("checkout-\(i)").path
                paths.append(path)
                w["path"] = path
                return w
            }
        }
        for path in paths {
            try FileManager.default.createDirectory(atPath: path + "/.git", withIntermediateDirectories: true)
        }
        return list.worktrees
    }

    private func makeWorkspace(_ walks: Walks, staged: Bool = true) throws -> (WindowWorkspace, CountedSource, [Worktree]) {
        let list = try checkouts()
        let source = CountedSource(list)
        let workspace = WindowWorkspace(
            client: absentClient("tp-1002"), cleanupPerformer: ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")]),
            spaceSource: source, worktreesSource: source)
        workspace.spaceScanner = walks
        workspace.stagesWorktreesStorage = staged
        return (workspace, source, list)
    }

    private func open(_ workspace: WindowWorkspace, _ repo: String = "made-up-repo") async throws -> WorktreesModel {
        XCTAssertTrue(workspace.navigateToRepository(repo))
        let worktrees = try XCTUnwrap(workspace.worktrees)
        await Wait.until("the list is loaded") { worktrees.hasLoaded && !worktrees.isFromLastTime }
        return worktrees
    }

    /// Opens the repository with the storage columns on.
    private func shown(_ workspace: WindowWorkspace, _ repo: String = "made-up-repo") async throws -> SpaceStorageModel {
        let worktrees = try await open(workspace, repo)
        worktrees.table.showsStorage = true
        let storage = try XCTUnwrap(workspace.storage)
        await storage.checking?.value
        return storage
    }

    private func texts(_ storage: SpaceStorageModel, _ list: [Worktree]) -> Set<String> {
        Set(list.compactMap { storage.section($0.id)?.foldersText })
    }

    private func settle() async {
        for _ in 0..<50 { await Task.yield() }
    }

    func testWithTheSwitchOffThereIsNoStorage() async throws {
        let (workspace, _, _) = try makeWorkspace(Walks(), staged: false)
        let worktrees = try await open(workspace)
        XCTAssertNil(workspace.storage)
        XCTAssertFalse(worktrees.table.offersStorage)
        workspace.stop()
    }

    func testTurningStorageOnReadsAndWalksNothing() async throws {
        let walks = Walks()
        let (workspace, source, list) = try makeWorkspace(walks)
        let worktrees = try await open(workspace)
        XCTAssertTrue(worktrees.table.offersStorage)
        let storage = try XCTUnwrap(workspace.storage)
        XCTAssertFalse(storage.isOnScreen, "the columns are not asked for yet")
        let loads = source.loads

        worktrees.table.showsStorage = true
        await settle()

        XCTAssertTrue(storage.isOnScreen)
        XCTAssertEqual(source.loads, loads)
        XCTAssertEqual(walks.count, 0)
        XCTAssertEqual(texts(storage, list), [notScanned])
        workspace.stop()
    }

    func testFinishedScansAreSharedWithTheSpaceScreenBothWays() async throws {
        let walks = Walks()
        let (workspace, _, list) = try makeWorkspace(walks)
        let storage = try await shown(workspace)
        await storage.scanAll()
        XCTAssertEqual(texts(storage, list), [nothingIgnored])
        let count = walks.count
        XCTAssertEqual(count, list.count)

        XCTAssertTrue(workspace.navigate(to: .space))
        XCTAssertNil(workspace.storage)
        let space = try XCTUnwrap(workspace.space)
        await Wait.until("Space shows the table's scans") {
            !space.presentation.sections.isEmpty && space.presentation.sections.allSatisfy { $0.foldersText == nothingIgnored }
        }

        XCTAssertTrue(workspace.navigate(to: .worktrees))
        let back = try XCTUnwrap(workspace.storage)
        await Wait.until("the table shows them again") { self.texts(back, list) == [nothingIgnored] }
        XCTAssertEqual(walks.count, count, "nothing is walked again by itself")
        workspace.stop()
    }

    /// The table's list on the way back from Space is older than a scan made there: the scan waits for the new list.
    func testAScanMadeInSpaceOfACheckoutTheTableHasNotReadYetIsShownWhenItHas() async throws {
        let walks = Walks()
        let (workspace, source, list) = try makeWorkspace(walks)
        source.answer(list.filter { $0.id != "wt_feat01" })
        _ = try await shown(workspace)
        source.answer(list)
        XCTAssertTrue(workspace.navigate(to: .space))
        let space = try XCTUnwrap(workspace.space)
        await Wait.until("Space lists it") { space.presentation.sections.contains { $0.id == "wt_feat01" } }
        await space.scan(worktreeId: "wt_feat01")

        XCTAssertTrue(workspace.navigate(to: .worktrees))
        let back = try XCTUnwrap(workspace.storage)

        await Wait.until("the table shows the scan") { back.section("wt_feat01")?.foldersText == nothingIgnored }
        XCTAssertEqual(walks.count, 1)
        workspace.stop()
    }

    /// The other way: Space paints its older list first, and the table's scan must outlast that.
    func testAScanMadeInTheTableOfACheckoutSpacesOldListDoesNotNameIsShownThere() async throws {
        let walks = Walks()
        let (workspace, source, list) = try makeWorkspace(walks)
        source.answer(list.filter { $0.id != "wt_feat01" })
        _ = try await shown(workspace)
        XCTAssertTrue(workspace.navigate(to: .space))
        let first = try XCTUnwrap(workspace.space)
        await Wait.until("Space has the older list") { first.worktreesSnapshot != nil }
        source.answer(list)
        XCTAssertTrue(workspace.navigate(to: .worktrees))
        let storage = try XCTUnwrap(workspace.storage)
        await Wait.until("the table lists it") { storage.section("wt_feat01") != nil }
        await storage.scan(worktreeId: "wt_feat01")

        XCTAssertTrue(workspace.navigate(to: .space))
        let space = try XCTUnwrap(workspace.space)

        await Wait.until("Space shows the scan") {
            space.presentation.sections.contains { $0.id == "wt_feat01" && $0.foldersText == nothingIgnored }
        }
        XCTAssertEqual(walks.count, 1)
        workspace.stop()
    }

    /// ADR-3: the window drops the model when the Space screen takes over; the table's callbacks must not keep it.
    func testTheStorageModelIsFreedWhenTheSpaceScreenTakesOver() async throws {
        let (workspace, _, _) = try makeWorkspace(Walks())
        weak var model: SpaceStorageModel?
        model = try await shown(workspace)
        await model?.scanAll()
        XCTAssertNotNil(model)

        XCTAssertTrue(workspace.navigate(to: .space))

        await Wait.until("the storage model is freed") { model == nil }
        workspace.stop()
    }

    func testSettingsKeepsARunningScanAndAnotherRepositoryScreenEndsIt() async throws {
        let walks = Walks(holding: 1)
        let (workspace, _, _) = try makeWorkspace(walks)
        let storage = try await shown(workspace)
        let walk = Task { await storage.scan(worktreeId: "wt_feat01") }
        await Wait.until("the walk is running") { walks.count == 1 }

        XCTAssertTrue(workspace.navigate(to: .overview))
        XCTAssertTrue(workspace.storage === storage)
        XCTAssertFalse(storage.isOnScreen)
        XCTAssertTrue(storage.canStop)

        XCTAssertTrue(workspace.navigate(to: .space))
        await walk.value
        XCTAssertNil(workspace.storage)
        XCTAssertFalse(storage.canStop)
        workspace.stop()
    }

    func testTurningStorageOffStopsARunningScan() async throws {
        let walks = Walks(holding: 1)
        let (workspace, _, _) = try makeWorkspace(walks)
        let storage = try await shown(workspace)
        let walk = Task { await storage.scan(worktreeId: "wt_feat01") }
        await Wait.until("the walk is running") { walks.count == 1 }

        workspace.worktrees?.table.showsStorage = false

        await walk.value
        XCTAssertFalse(storage.canStop, "no walk goes on where its Stop button cannot be seen")
        XCTAssertFalse(storage.isOnScreen)
        workspace.stop()
    }

    func testHiddenColumnsAndAHiddenWindowCheckNoRetainedResult() async throws {
        let (workspace, _, _) = try makeWorkspace(Walks())
        let storage = try await shown(workspace)
        await storage.scan(worktreeId: "wt_feat01")
        let reads = OSAllocatedUnfairLock(initialState: 0)
        storage.readStamps = { paths in
            reads.withLock { $0 += 1 }
            return await CheckoutStamp.read(paths)
        }
        let worktrees = try XCTUnwrap(workspace.worktrees)

        workspace.setVisible(false)
        XCTAssertFalse(storage.isOnScreen)
        await worktrees.refresh()
        await storage.checking?.value
        await settle()
        XCTAssertEqual(reads.withLock { $0 }, 0, "hidden window")

        workspace.setVisible(true)
        await Wait.until("checked when shown") { reads.withLock { $0 } > 0 }
        await storage.checking?.value
        worktrees.table.showsStorage = false
        let before = reads.withLock { $0 }
        await worktrees.refresh()
        await storage.checking?.value
        await settle()
        XCTAssertEqual(reads.withLock { $0 }, before, "hidden columns")
        workspace.stop()
    }

    func testACheckoutMadeAgainAtThePathLosesItsResult() async throws {
        let (workspace, _, list) = try makeWorkspace(Walks())
        let storage = try await shown(workspace)
        await storage.scanAll()
        let replaced = try XCTUnwrap(list.first { $0.id == "wt_feat01" })
        try FileManager.default.removeItem(atPath: replaced.path)
        try FileManager.default.createDirectory(atPath: replaced.path + "/.git", withIntermediateDirectories: true)

        await workspace.worktrees?.refresh()

        await Wait.until("its result is dropped") { storage.section(replaced.id)?.foldersText == notScanned }
        for other in list where other.id != replaced.id {
            XCTAssertEqual(storage.section(other.id)?.foldersText, nothingIgnored)
        }
        workspace.stop()
    }

    func testAnotherRepositoryOrARemovedOneKeepsNoScan() async throws {
        let (workspace, _, list) = try makeWorkspace(Walks())
        workspace.repositoriesListed(["made-up-repo", "another-repo"])
        let storage = try await shown(workspace)
        await storage.scanAll()

        let other = try await shown(workspace, "another-repo")
        XCTAssertEqual(other.repoId, "another-repo")
        XCTAssertEqual(texts(other, list), [notScanned], "the same ids in another repository carry nothing over")

        let back = try await shown(workspace)
        XCTAssertEqual(texts(back, list), [notScanned], "only the last repository's results are held")

        workspace.repositoriesListed([])
        XCTAssertNil(workspace.storage)
        workspace.stop()
    }
}
