import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// The staged storage surface of the table (#1002): its switch, words, width policy and what it asks of the model.
@MainActor
final class WorktreesStorageTests: XCTestCase {
    func golden() throws -> [Worktree] {
        let list: WorktreesListResult = try TadpoleTestSupport.golden("worktrees.list")
        return list.worktrees
    }

    /// Checkouts with no branch, all at one commit, one per path.
    private func detached(_ paths: [String]) throws -> [Worktree] {
        let list: WorktreesListResult = try TadpoleTestSupport.golden("worktrees.list") { result in
            let template = (result["worktrees"] as! [[String: Any]])[4]
            result["worktrees"] = paths.enumerated().map { i, path -> [String: Any] in
                var w = template
                w["id"] = "wt_\(i)"
                w["path"] = path
                return w
            }
        }
        return list.worktrees
    }

    private func model(_ source: FakeWorktreesSource) -> WorktreesModel {
        WorktreesModel(repoId: "repo_a1b2c3", source: source, sortStore: MemoryWorktreeSortStore())
    }

    func testTheSwitchIsOffUnlessItIsSet() throws {
        let suite = "tp-1002-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        XCTAssertFalse(WorktreesStorage.isStaged(in: defaults))
        defaults.set(true, forKey: "tadpole.worktrees.storage")
        XCTAssertTrue(WorktreesStorage.isStaged(in: defaults))
    }

    func testStorageShowsOnlyWhenItIsOfferedAndAskedFor() {
        let table = WorktreeTableState(store: MemoryWorktreeSortStore())
        var toggles = 0
        table.didToggleStorage = { toggles += 1 }
        table.showsStorage = true
        XCTAssertFalse(table.storageIsShown, "nothing offers it")
        table.offersStorage = true
        XCTAssertTrue(table.storageIsShown)
        table.showsStorage = false
        XCTAssertFalse(table.storageIsShown)
        XCTAssertEqual(toggles, 2, "the composer hears each change of the person's choice")
    }

    func testAnUnmeasuredWorktreeIsNeverZeroInAStorageColumn() throws {
        let zero = #"{"shared_bytes":0,"private_bytes":0,"estimated_reclaimable_bytes":0,"unmeasurable":{"files":0,"allocated_upper_bound_bytes":0}}"#
        let space = try TadpoleCoding.makeDecoder().decode(WorktreeSpace.self, from: Data(zero.utf8))
        for (display, word) in [(SpaceDisplay.make(space), "Measuring…"), (SpaceDisplay.make(space, gaveUp: true), "Unknown")] {
            XCTAssertEqual(display.cellText, word)
            XCTAssertEqual(display.sharedText, word)
        }
        var rows = try golden().filter { $0.kind != .main }.map { WorktreeTableRow.make($0) }
        rows = rows.filter { $0.space.privateBytes != nil }
        XCTAssertFalse(rows.isEmpty)
        for row in rows { XCTAssertEqual(row.reclaimableCellText, row.space.reclaimableText) }
    }

    func testAMeasuredWorktreeShowsTheServicesNumbers() throws {
        let row = WorktreeTableRow.make(try XCTUnwrap(golden().first { $0.id == "wt_feat01" }))
        XCTAssertEqual(row.space.cellText, "48.0 MB")
        XCTAssertEqual(row.space.sharedText, "2.1 GB")
        XCTAssertEqual(row.reclaimableCellText, "48.0 MB")
    }

    /// Issue #604: a figure beside the main checkout would read as space that can be freed.
    func testTheMainCheckoutIsNotRemovableWhateverItsNumbers() throws {
        let main = WorktreeTableRow.make(try XCTUnwrap(golden().first { $0.kind == .main }))
        XCTAssertEqual(main.reclaimableCellText, "Not removable")
    }

    /// `wt_feat01`, with that many files the service could not measure.
    private func row(unmeasured files: Int) throws -> WorktreeTableRow {
        let list: WorktreesListResult = try TadpoleTestSupport.golden("worktrees.list") { result in
            result["worktrees"] = (result["worktrees"] as! [[String: Any]]).map { entry -> [String: Any] in
                var w = entry
                var space = w["space"] as! [String: Any]
                space["unmeasurable"] = ["files": files, "allocated_upper_bound_bytes": 0]
                w["space"] = space
                return w
            }
        }
        return WorktreeTableRow.make(try XCTUnwrap(list.worktrees.first { $0.id == "wt_feat01" }))
    }

    private let sharedWords =
        "Disk space this worktree shares with other worktrees. Removing it does not free files another one still uses."
    private let reclaimableWords =
        "The service's estimate of the space removing this worktree would free. Files other worktrees still share are not counted."

    func testEachStorageColumnSaysWhatItsOwnNumberIs() throws {
        for files in [0, 2] {
            let row = try row(unmeasured: files)
            let caveat = PlainWords.unmeasuredFilesSentence(files)
            XCTAssertEqual(WorktreesTable.privateStorage(row).help, PlainWords.measuredHelp + caveat)
            XCTAssertEqual(WorktreesTable.sharedStorage(row).help, sharedWords + caveat)
            XCTAssertEqual(WorktreesTable.reclaimableStorage(row).help, reclaimableWords + caveat)
        }
    }

    func testAStorageColumnWithNoNumberSaysWhyAndTheMainCheckoutSaysItStays() throws {
        let zero: WorktreesListResult = try TadpoleTestSupport.golden("worktrees.list") { result in
            result["worktrees"] = (result["worktrees"] as! [[String: Any]]).map { entry -> [String: Any] in
                var w = entry
                w["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                              "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
                return w
            }
        }
        let row = WorktreeTableRow.make(try XCTUnwrap(zero.worktrees.first { $0.id == "wt_feat01" }))
        for cell in [WorktreesTable.privateStorage(row), WorktreesTable.sharedStorage(row), WorktreesTable.reclaimableStorage(row)] {
            XCTAssertEqual(cell.help, "The Tadpole service is measuring this worktree.", cell.column)
        }
        let main = WorktreeTableRow.make(try XCTUnwrap(golden().first { $0.kind == .main }))
        XCTAssertEqual(
            WorktreesTable.reclaimableStorage(main).help, "This is the main checkout. Tadpole never removes it.")
    }

    func testOptionalColumnsComeBackInOrderOfUseAsThePaneWidens() {
        let order = ["reclaimable", "private", "lastActive", "shared", "branch"]
        XCTAssertEqual(StorageColumns.visible(paneWidth: 300), [], "identity and reasons alone")
        for (width, count) in [(CGFloat(525), 1), (540, 1), (600, 2), (700, 3), (800, 4), (900, 5), (1200, 5)] {
            XCTAssertEqual(StorageColumns.visible(paneWidth: width), Set(order.prefix(count)), "\(width) pt")
        }
    }

    func testAColumnDoesNotFlickerAtItsThreshold() {
        let at = StorageColumns.thresholds[1]
        XCTAssertEqual(StorageColumns.count(paneWidth: at, was: 1), 1)
        XCTAssertEqual(StorageColumns.count(paneWidth: at, was: 2), 2)
        XCTAssertEqual(StorageColumns.count(paneWidth: at + 8, was: 1), 2)
        XCTAssertEqual(StorageColumns.count(paneWidth: at - 8, was: 2), 1)
    }

    /// Issue #986: two checkouts at one commit in folders of one name must not be titled alike.
    func testDetachedCheckoutsAtOneCommitAreToldApartByFolderWhenStorageIsOffered() async throws {
        let list = try detached(["/w/a/repo", "/w/b/repo"])
        let source = FakeWorktreesSource([.success(list)])
        let plain = model(source)
        await plain.refresh()
        XCTAssertEqual(plain.table.rows.map(\.title), ["repo", "repo"], "today's table is as it was")

        let offered = model(source)
        offered.table.offersStorage = true
        await offered.refresh()
        XCTAssertEqual(offered.table.rows.map(\.title), ["a/repo", "b/repo"])
        XCTAssertEqual(offered.table.rows.map(\.folder), ["a/repo", "b/repo"])
        XCTAssertNotEqual(offered.table.rows[0].spokenName, offered.table.rows[1].spokenName)

        await offered.refresh()
        XCTAssertEqual(offered.table.rows.map(\.title), ["a/repo", "b/repo"], "a row kept from the last list is named the same")
    }

    func testASortByAStorageOnlyColumnIsNotKeptForTheNextLaunch() {
        let store = MemoryWorktreeSortStore()
        let table = WorktreeTableState(store: store)
        table.setSort([WorktreeSort(.space, ascending: false)])
        table.setSort([WorktreeSort(.shared), WorktreeSort(.space, ascending: false)])
        XCTAssertEqual(table.sort.first?.column, .shared, "kept while the app runs")
        XCTAssertEqual(store.load(), [WorktreeSort(.space, ascending: false)])
        table.sortBy(.reclaimable)
        XCTAssertEqual(store.load(), [WorktreeSort(.space, ascending: false)],
                       "turning storage off again leaves no sort on a column that is not there")
    }

    func testTheListHandedOnIsOnlyTheServicesAnswerLessWhatItRemoved() async throws {
        let list = try golden()
        let model = model(FakeWorktreesSource([.success(list)]))
        XCTAssertNil(model.listed, "nothing has been answered")
        await model.refresh()
        XCTAssertEqual(model.listed?.worktrees.map(\.id), list.map(\.id))
        model.removeRows(confirmed: ["wt_feat01"])
        XCTAssertEqual(model.listed?.worktrees.map(\.id), list.map(\.id).filter { $0 != "wt_feat01" })
    }
}
