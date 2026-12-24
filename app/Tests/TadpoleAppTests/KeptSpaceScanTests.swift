import XCTest
import TadpoleClient
@testable import TadpoleSpace
import TadpoleTestSupport
@testable import TadpoleApp

private let nothingIgnored = "Nothing ignored by Git"
private let notScanned = "Ignored folders not scanned"

/// Answers every walk at once, except walk number `held`, which goes on until it is cancelled.
private final class Walks: IgnoredScanner, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var _count = 0
    let held: Int?
    var count: Int { lock.withLock { _count } }
    init(holding held: Int? = nil) { self.held = held }

    func scan(worktreePath: String) async -> IgnoredScan {
        let mine = lock.withLock { () -> Int in
            _count += 1
            return _count
        }
        while mine == held, !Task.isCancelled { await Task.yield() }
        return IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// Issue #974: completed scans stay with their repository across ordinary navigation, and never reach another one.
@MainActor
final class KeptSpaceScanTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")

    override func setUp() async throws {
        let made = FileManager.default.temporaryDirectory.appendingPathComponent("tp-974-\(UUID().uuidString)")
        root = made
        addTeardownBlock { try? FileManager.default.removeItem(at: made) }
    }

    /// The golden list with every checkout made on disk: results are kept only for a checkout that can be identified.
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

    private func makeWorkspace(_ walks: Walks) throws -> WindowWorkspace {
        let worktrees = try checkouts()
        let workspace = WindowWorkspace(
            client: absentClient("tp-974"), cleanupPerformer: ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")]),
            spaceSource: ScriptedSpaceSource(lists: [worktrees]), worktreesSource: ScriptedSpaceSource(lists: [worktrees]))
        workspace.spaceScanner = walks
        return workspace
    }

    private func space(_ workspace: WindowWorkspace) async throws -> SpaceModel {
        let space = try XCTUnwrap(workspace.space)
        await Wait.until("the list is loaded") { space.hasLoaded && !space.isFromLastTime }
        return space
    }

    private func scanned(_ space: SpaceModel) -> Set<String> {
        Set(space.presentation.sections.filter { $0.foldersText == nothingIgnored }.map(\.id))
    }

    /// Opens `repo` on Space and scans every worktree there.
    private func scanAll(_ workspace: WindowWorkspace, _ repo: String) async throws -> Set<String> {
        _ = workspace.navigateToRepository(repo, section: .space)
        let model = try await space(workspace)
        await model.scanAll()
        let done = scanned(model)
        XCTAssertGreaterThan(done.count, 1)
        return done
    }

    func testResultsSurviveATripToAnotherRepositoryScreen() async throws {
        for away in [MainSection.worktrees, .cleanup] {
            let walks = Walks()
            let workspace = try makeWorkspace(walks)
            let done = try await scanAll(workspace, "made-up-repo")
            let count = walks.count

            XCTAssertTrue(workspace.navigate(to: away))
            XCTAssertTrue(workspace.navigate(to: .space))

            let model = try await space(workspace)
            await Wait.until("the kept results are shown") { self.scanned(model) == done }
            XCTAssertEqual(walks.count, count, "nothing is walked again by itself")
            workspace.stop()
        }
    }

    func testResultsSurviveOpeningTheSameRepositoryAgain() async throws {
        let workspace = try makeWorkspace(Walks())
        let done = try await scanAll(workspace, "made-up-repo")

        _ = workspace.navigateToRepository("made-up-repo")
        XCTAssertTrue(workspace.navigate(to: .space))

        let model = try await space(workspace)
        await Wait.until("the kept results are shown") { self.scanned(model) == done }
        workspace.stop()
    }

    /// Both repositories answer the same worktree ids here, so anything carried over would show.
    func testAnotherRepositorySeesNoneOfThemAndTheyAreDropped() async throws {
        let workspace = try makeWorkspace(Walks())
        _ = try await scanAll(workspace, "made-up-repo")

        _ = workspace.navigateToRepository("another-repo", section: .space)
        let other = try await space(workspace)
        XCTAssertEqual(scanned(other), [])

        _ = workspace.navigateToRepository("made-up-repo", section: .space)
        let back = try await space(workspace)
        XCTAssertEqual(scanned(back), [], "only the last repository's results are held")
        workspace.stop()
    }

    func testARemovedRepositoryTakesItsResultsWithIt() async throws {
        let workspace = try makeWorkspace(Walks())
        workspace.repositoriesListed(["made-up-repo"])
        _ = try await scanAll(workspace, "made-up-repo")
        XCTAssertTrue(workspace.navigate(to: .worktrees))

        workspace.repositoriesListed([])
        workspace.repositoriesListed(["made-up-repo"])  // the same id again, enrolled anew
        _ = workspace.navigateToRepository("made-up-repo", section: .space)

        let model = try await space(workspace)
        XCTAssertEqual(scanned(model), [])
        workspace.stop()
    }

    /// A hidden window keeps its Space model; the repository can be removed and enrolled again meanwhile.
    func testAHiddenScreenOfARemovedRepositoryForgetsItsResults() async throws {
        let workspace = try makeWorkspace(Walks())
        workspace.repositoriesListed(["made-up-repo"])
        _ = try await scanAll(workspace, "made-up-repo")
        workspace.setVisible(false)

        workspace.repositoriesListed([])
        workspace.repositoriesListed(["made-up-repo"])
        workspace.setVisible(true)
        XCTAssertTrue(workspace.navigate(to: .worktrees))
        XCTAssertTrue(workspace.navigate(to: .space))

        let model = try await space(workspace)
        XCTAssertEqual(scanned(model), [])
        workspace.stop()
    }

    /// Space stays alive behind Overview and still hears events. It checks no disk until it is shown again.
    func testAScreenBehindAnotherSectionChecksNoDiskUntilShown() async throws {
        let workspace = try makeWorkspace(Walks())
        let done = try await scanAll(workspace, "made-up-repo")
        let model = try XCTUnwrap(workspace.space)
        XCTAssertTrue(workspace.navigate(to: .overview))
        try FileManager.default.removeItem(at: root)

        await model.refresh()
        XCTAssertEqual(scanned(model), done)

        XCTAssertTrue(workspace.navigate(to: .space))
        await Wait.until("checked on return") { self.scanned(model).isEmpty }
        workspace.stop()
    }

    func testAHiddenWindowChecksNoDiskForKeptResults() async throws {
        let workspace = try makeWorkspace(Walks())
        let done = try await scanAll(workspace, "made-up-repo")
        XCTAssertTrue(workspace.navigate(to: .worktrees))
        workspace.setVisible(false)

        XCTAssertTrue(workspace.navigate(to: .space))
        let model = try XCTUnwrap(workspace.space)
        await model.checking?.value  // a check started wrongly would be done by now
        XCTAssertEqual(scanned(model), [])

        workspace.setVisible(true)
        await Wait.until("shown with the window") { self.scanned(model) == done }
        workspace.stop()
    }

    func testStoppingTheWindowDropsThem() async throws {
        let workspace = try makeWorkspace(Walks())
        _ = try await scanAll(workspace, "made-up-repo")

        workspace.stop()
        _ = workspace.navigateToRepository("made-up-repo", section: .space)

        let model = try await space(workspace)
        XCTAssertEqual(scanned(model), [])
        workspace.stop()
    }

    /// Leaving in the middle of "Scan all" still cancels the walk (swift audit B1). What had finished is kept, the
    /// walk that was cut off keeps no numbers, and no further walk starts.
    func testLeavingDuringScanAllKeepsOnlyTheFinishedResults() async throws {
        let walks = Walks(holding: 2)
        let workspace = try makeWorkspace(walks)
        _ = workspace.navigateToRepository("made-up-repo", section: .space)
        let first = try await space(workspace)
        let all = Task { await first.scanAll() }
        await Wait.until("the second walk is running") { walks.count == 2 }
        let finished = scanned(first)
        XCTAssertEqual(finished.count, 1)

        XCTAssertTrue(workspace.navigate(to: .worktrees))
        await all.value
        XCTAssertEqual(walks.count, 2, "no walk starts after the screen is gone")
        XCTAssertTrue(workspace.navigate(to: .space))

        let model = try await space(workspace)
        await Wait.until("the finished result is shown") { self.scanned(model) == finished }
        XCTAssertFalse(model.presentation.canStop, "nothing is left scanning")
        XCTAssertEqual(model.presentation.sections.filter { $0.foldersText == notScanned }.count,
                       model.presentation.sections.filter(\.canScan).count - 1)
        workspace.stop()
    }
}
