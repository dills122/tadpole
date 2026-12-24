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
