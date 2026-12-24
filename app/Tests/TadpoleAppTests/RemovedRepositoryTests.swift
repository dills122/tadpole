import XCTest
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleSettings
import TadpoleSpace
import TadpoleTestSupport
import TadpoleWorktrees
@testable import TadpoleApp

/// The repositories of the golden list, minus what the test has removed or the service fails to answer.
private final class EditableRepos: ReposSource, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var _removed: Set<String> = []
    private var _fails = false
    private var _hold: Gate?
    private var _loads = 0
    var loads: Int { lock.withLock { _loads } }
    /// The next read waits here, and answers what was removed when it was asked.
    var hold: Gate? {
        get { lock.withLock { _hold } }
        set { lock.withLock { _hold = newValue } }
    }
    var removed: Set<String> {
        get { lock.withLock { _removed } }
        set { lock.withLock { _removed = newValue } }
    }
    var fails: Bool {
        get { lock.withLock { _fails } }
        set { lock.withLock { _fails = newValue } }
    }

    func load() async throws -> ReposListResult {
        lock.withLock { _loads += 1 }
        if fails { throw ClientError.notConnected }
        let gone = removed
        let held = lock.withLock { () -> Gate? in
            defer { _hold = nil }
            return _hold
        }
        await held?.pass()
        return try golden("repos.list") { r in
            r["repos"] = (r["repos"] as? [[String: Any]] ?? []).filter { !gone.contains($0["id"] as? String ?? "") }
        }
    }
}

/// Answers the golden worktrees and counts the reads; `gate`, when set, holds every answer.
private final class CountingWorktrees: WorktreesSource, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var _reads = 0
    let gate: Gate?
    var reads: Int { lock.withLock { _reads } }
    init(gate: Gate? = nil) { self.gate = gate }

    func load(repoId: String) async throws -> [Worktree] {
        lock.withLock { _reads += 1 }
        await gate?.pass()
        let list: WorktreesListResult = try golden("worktrees.list")
        return list.worktrees
    }
}

/// Issue #972: a repository removed through the service must not stay on screen. The repository list is how the app
/// learns of it.
@MainActor
final class RemovedRepositoryTests: XCTestCase {
    private let first = "repo_a1b2c3"
    private let second = "repo_d4e5f6"
    private let repoSections: [MainSection] = [.worktrees, .space, .cleanup]

    private func makeModel(
        repos: EditableRepos, worktrees: WorktreesSource = CountingWorktrees(), space: WorktreesSource = CountingWorktrees(),
        cleanup: CleanupPerformer? = nil
    ) -> AppModel {
        AppModel(
            client: absentClient("tp-972"), registrar: NoLaunchd(), reposSource: repos,
            cleanupPerformer: cleanup ?? GatedCleanupPerformer(), spaceSource: space, worktreesSource: worktrees)
    }

    private func assertChooser(
        _ model: AppModel, _ section: MainSection, file: StaticString = #filePath, line: UInt = #line
    ) {
        XCTAssertEqual(model.section, section, file: file, line: line)
        XCTAssertNil(model.workspace.worktrees, "\(section): the dead selection is cleared", file: file, line: line)
        XCTAssertNil(model.workspace.space, "\(section)", file: file, line: line)
        XCTAssertNil(model.workspace.cleanup, "\(section)", file: file, line: line)
        XCTAssertTrue(model.workspace.showsRepositoryList, "\(section): the chooser shows", file: file, line: line)
    }

    func testRemovingTheOpenRepositoryShowsTheChooserOnEveryRepositoryScreen() async {
        for section in repoSections {
            let repos = EditableRepos()
            let model = makeModel(repos: repos)
            await model.repos.refresh()
            await model.openRepository(first, section: section)

            repos.removed = [first]
            await model.repos.refresh()

            assertChooser(model, section)
            await model.stop()
        }
    }

    func testRemovingTheLastRepositoryShowsTheEmptyChooser() async {
        for section in repoSections {
            let repos = EditableRepos()
            repos.removed = [second]
            let model = makeModel(repos: repos)
            await model.repos.refresh()
            await model.openRepository(first, section: section)

            repos.removed = [first, second]
            await model.repos.refresh()

            assertChooser(model, section)
            XCTAssertTrue(model.repos.presentation.isEmpty)
            await model.stop()
        }
    }

    func testTheRepositoryHeldBehindOverviewIsDroppedToo() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        await model.openRepository(first)
        await model.open(section: .overview)

        repos.removed = [first]
        await model.repos.refresh()

        XCTAssertNil(model.workspace.worktrees)
        XCTAssertEqual(model.section, .overview)
        await model.stop()
    }

    func testRemovingAnotherRepositoryChangesNothing() async throws {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        await model.openRepository(first, section: .space)
        let space = try XCTUnwrap(model.workspace.space)

        repos.removed = [second]
        await model.repos.refresh()

        XCTAssertTrue(model.workspace.space === space)
        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        await model.stop()
    }

    func testAFailedListReadClosesNothing() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        await model.openRepository(first)

        repos.fails = true
        await model.repos.refresh()

        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        await model.stop()
    }

    /// Only "was listed and is not any more" means removed: a repository enrolled a moment ago can be opened from an
    /// attention line before the list has read it.
    func testARepositoryTheListNeverHadIsNotTakenForRemoved() async {
        let repos = EditableRepos()
        repos.removed = [first]
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        await model.openRepository(first)
        await model.repos.refresh()

        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        await model.stop()
    }

    func testARepositoryKnownToBeRemovedOpensOnTheChooser() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        repos.removed = [first]
        await model.repos.refresh()

        await model.openRepository(first, section: .space)  // a stale deep link
        await Wait.until("the fresh list closes it") { model.workspace.worktrees == nil }

        assertChooser(model, .space)
        await model.stop()
    }

    private func isListed(_ model: AppModel, _ id: String) -> Bool {
        model.repos.presentation.groups.flatMap(\.rows).contains { $0.id == id }
    }

    /// The same path enrolled again gets the same id, and Attention can offer it before the list has read it.
    func testALinkToAReEnrolledRepositoryKeepsItsScreenAndItsFilter() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        repos.removed = [first]
        await model.repos.refresh()

        repos.removed = []
        model.perform(.showWorktrees(repoId: first))
        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        XCTAssertEqual(model.workspace.worktrees?.table.chips, [.notCovered])

        await Wait.until("the fresh list has it") { self.isListed(model, self.first) }
        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        XCTAssertEqual(model.workspace.worktrees?.table.chips, [.notCovered])

        repos.removed = [first]  // removed again: it closes again
        await model.repos.refresh()
        XCTAssertNil(model.workspace.worktrees)
        await model.stop()
    }

    func testAReadOlderThanTheLinkDoesNotCloseIt() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        repos.removed = [first]
        await model.repos.refresh()
        let gate = Gate()
        repos.hold = gate
        let older = Task { await model.repos.refresh() }
        await gate.reached()

        repos.removed = []
        model.perform(.showWorktrees(repoId: first))
        gate.open()
        await older.value
        for _ in 0..<200 { await Task.yield() }

        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        XCTAssertEqual(model.workspace.worktrees?.table.chips, [.notCovered])
        await model.stop()
    }

    /// The read on the way can be the first to miss the id: the app has not seen the removal when the link opens.
    func testAReadThatWouldFirstReportTheRemovalDoesNotCloseANewLink() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        let gate = Gate()
        repos.hold = gate
        repos.removed = [first]
        let older = Task { await model.repos.refresh() }
        await gate.reached()

        repos.removed = []  // enrolled again
        model.perform(.showWorktrees(repoId: first))
        gate.open()
        await older.value
        for _ in 0..<200 { await Task.yield() }

        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        XCTAssertEqual(model.workspace.worktrees?.table.chips, [.notCovered])
        await model.stop()
    }

    func testOpeningARepositoryWithNoReadPendingReadsNoList() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()

        await model.openRepository(first)
        for _ in 0..<200 { await Task.yield() }

        XCTAssertEqual(repos.loads, 1)
        await model.stop()
    }

    func testALinkStaysWhileTheListCannotBeRead() async {
        let repos = EditableRepos()
        let model = makeModel(repos: repos)
        await model.repos.refresh()
        repos.removed = [first]
        await model.repos.refresh()

        repos.fails = true
        model.perform(.showWorktrees(repoId: first))
        await Wait.until("the read failed") { model.repos.loadError != nil }

        XCTAssertEqual(model.workspace.worktrees?.repoId, first)
        await model.stop()
    }

    func testAReplyThatArrivesAfterTheRemovalChangesNothing() async throws {
        let repos = EditableRepos()
        let gate = Gate()
        let model = makeModel(repos: repos, space: CountingWorktrees(gate: gate))
        await model.repos.refresh()
        _ = model.navigateToRepository(first, section: .space)
        let discarded = try XCTUnwrap(model.workspace.space)
        await gate.reached()

        repos.removed = [first]
        await model.repos.refresh()
        gate.open()
        await discarded.refresh()  // a late ask of the discarded model is refused as well
        for _ in 0..<200 { await Task.yield() }

        assertChooser(model, .space)
        XCTAssertFalse(discarded.hasLoaded, "the discarded screen takes no late answer")
        await model.stop()
    }

    func testAFinishedCleanupResultStaysUntilDismissedAndThenTheScreenCloses() async throws {
        let repos = EditableRepos()
        let performer = GatedCleanupPerformer()
        performer.release()
        let model = makeModel(repos: repos, cleanup: performer)
        await model.repos.refresh()
        await model.openRepository(first, section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        let locked = model.workspace.neededModels

        repos.removed = [first]
        await model.repos.refresh()

        XCTAssertTrue(model.workspace.cleanup === cleanup, "the outcome of a confirmed removal stays reachable")
        XCTAssertEqual(model.workspace.neededModels, locked)

        await cleanup.dismissOutcome()
        XCTAssertNotEqual(model.workspace.neededModels, locked, "the content view is told to run again")
        model.navigate(to: model.section)  // what the content view does then

        assertChooser(model, .cleanup)
        await model.stop()
    }

    /// A hidden window is left as it is (no view work, no reads) and drops the screen when it is shown, before it reads.
    func testAHiddenWindowDropsTheRemovedRepositoryWhenItIsShownWithoutReadingIt() async throws {
        let repos = EditableRepos()
        let worktrees = CountingWorktrees()
        let model = makeModel(repos: repos, worktrees: worktrees)
        await model.repos.refresh()
        await model.openRepository(first)
        await Wait.until("the table is loaded") { model.workspace.worktrees?.lastUpdated != nil }
        model.windowVisibilityChanged(false)
        let hidden = model.workspace.neededModels
        let reads = worktrees.reads

        repos.removed = [first]
        await model.repos.refresh()
        XCTAssertEqual(model.workspace.neededModels, hidden, "nothing wakes the hidden window's content")

        model.windowVisibilityChanged(true)
        for _ in 0..<200 { await Task.yield() }

        XCTAssertNil(model.workspace.worktrees)
        XCTAssertEqual(worktrees.reads, reads, "the removed repository is not read again")
        await model.stop()
    }
}
