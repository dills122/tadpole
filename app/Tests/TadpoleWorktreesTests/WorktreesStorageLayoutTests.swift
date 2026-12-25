import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleWorktrees

/// The storage columns on the real table (#1002), hosted in a window that is never shown.
extension WorktreesTableLayoutTests {
    private static let today = ["Worktree", "Branch", "Size", "Last active", "State", "Coverage"]

    private func storageState(_ rows: [WorktreeTableRow], shown: Bool = true) -> WorktreeTableState {
        let s = state(rows)
        s.offersStorage = true
        s.showsStorage = shown
        return s
    }

    private func table(in host: NSView) throws -> NSTableView {
        try XCTUnwrap(all(NSTableView.self, in: host).first)
    }

    private func settle(_ host: NSView) {
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        host.layoutSubtreeIfNeeded()
    }

    func testOfferedButTurnedOffTheTableDrawsTodaysColumns() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        let h = host(storageState(rows, shown: false), width: 1100)
        XCTAssertEqual(visibleTitles(try table(in: h)), Self.today)
    }

    func testStorageColumnsTakeTheSizeColumnsPlaceInAWideWindow() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        let h = host(storageState(rows), width: 1200)
        XCTAssertEqual(visibleTitles(try table(in: h)),
                       ["Worktree", "Branch", "Private", "Shared", "Reclaimable", "Last active", "State", "Coverage"])
    }

    /// The smallest window leaves 600 pt, and 540 or 530 pt with the sidebar at its widest.
    func testAtTheSmallestWindowStorageKeepsIdentityAndReasonsWithoutAScrollSideways() async throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        for (name, style) in [("overlay", NSScroller.Style.overlay), ("legacy", .legacy)] {
            try await ScrollerStyle.with(style) {
                for pane: CGFloat in [530, 540, 600] {
                    let h = self.host(self.storageState(rows), width: pane + 40)
                    let tableView = try self.table(in: h)
                    let scroll = try XCTUnwrap(tableView.enclosingScrollView)
                    let shown = self.visibleTitles(tableView)
                    XCTAssertLessThanOrEqual(
                        tableView.frame.width, scroll.contentView.bounds.width + 1,
                        "\(name) \(pane) pt: \(shown.joined(separator: ", "))")
                    for title in ["Worktree", "Reclaimable", "State", "Coverage"] {
                        XCTAssertTrue(shown.contains(title), "\(name) \(pane) pt keeps \(title): \(shown)")
                    }
                    XCTAssertEqual(shown.contains("Private"), pane == 600, "\(name) \(pane) pt: \(shown)")
                }
            }
        }
    }

    func testTurningStorageOnKeepsTheTableSelectionSortSearchAndScroll() throws {
        let template = try golden()[1]
        let rows = (0..<60).map { i -> WorktreeTableRow in
            let row = WorktreeTableRow.make(template)
            return WorktreeTableRow(
                id: "wt_\(i)", title: "b-\(i)", folder: "wt-\(i)", detachedNote: nil, branch: "b-\(i)",
                path: "/w/wt-\(i)", shortPath: "/w/wt-\(i)", head: row.head, shortHead: row.shortHead, kind: row.kind,
                protections: row.protections, presence: row.presence, coverage: row.coverage, changes: row.changes,
                cleanup: row.cleanup, merge: row.merge, activity: row.activity, lastActive: row.lastActive,
                space: row.space, details: row.details, inspectorLines: row.inspectorLines, searchText: "b-\(i)")
        }
        let s = storageState(rows, shown: false)
        s.setSort([WorktreeSort(.branch)])
        s.search = "b-"
        s.selection = "wt_30"
        let h = host(s, width: 1100)
        let before = try table(in: h)
        let scroll = try XCTUnwrap(before.enclosingScrollView)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 600))
        scroll.reflectScrolledClipView(scroll.contentView)
        settle(h)
        let offset = scroll.contentView.bounds.origin.y
        XCTAssertGreaterThan(offset, 300)

        s.showsStorage = true
        settle(h)

        let after = try table(in: h)
        XCTAssertTrue(after === before, "the same native table")
        XCTAssertTrue(visibleTitles(after).contains("Reclaimable"))
        XCTAssertEqual(after.enclosingScrollView?.contentView.bounds.origin.y ?? 0, offset, accuracy: 1)
        XCTAssertEqual(s.selection, "wt_30")
        XCTAssertEqual(s.sort, [WorktreeSort(.branch)])
        XCTAssertEqual(s.search, "b-")
        XCTAssertLessThanOrEqual(after.frame.width, scroll.contentView.bounds.width + 1, "no scroll sideways with storage on")

        s.showsStorage = false
        settle(h)

        XCTAssertEqual(visibleTitles(try table(in: h)), Self.today)
        XCTAssertLessThanOrEqual(after.frame.width, scroll.contentView.bounds.width + 1, "nor turned off again")
    }

    /// Asked for in a window already at its smallest, the columns are laid out again, not added beside.
    func testTurningStorageOnAtTheSmallestWindowDoesNotScrollSideways() throws {
        let s = storageState(try golden().map { WorktreeTableRow.make($0) }, shown: false)
        let h = host(s, width: 640)
        s.showsStorage = true
        settle(h)
        let tableView = try table(in: h)
        let scroll = try XCTUnwrap(tableView.enclosingScrollView)
        XCTAssertTrue(visibleTitles(tableView).contains("Reclaimable"), "\(visibleTitles(tableView))")
        XCTAssertLessThanOrEqual(
            tableView.frame.width, scroll.contentView.bounds.width + 1, visibleTitles(tableView).joined(separator: ", "))
    }

    /// AppKit takes a window's minimum size from the zero proposal (#692, #694). Text that wraps with no least width
    /// answers it with a very tall column, which grows the window past what the table needs.
    func testStorageDoesNotRaiseThePagesMinimumHeight() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        func minimum(_ state: WorktreeTableState) -> CGFloat {
            let probe = HostProbe(WorktreesTable(table: state), width: 600)
            defer { probe.close() }
            return probe.measure(width: 600).zeroByZero.height
        }
        XCTAssertLessThan(minimum(storageState(rows)), minimum(state(rows)) + 120)
    }

    func testTheColumnRefitViewIsFreedWithItsTable() async throws {
        weak var anchor: NSView?
        try autoreleasepool {
            let h = host(storageState(try golden().map { WorktreeTableRow.make($0) }), width: 1100)
            anchor = try XCTUnwrap(all(ColumnRefit.Anchor.self, in: h).first)
            held.windows.forEach { $0.contentView = nil }
        }
        held.windows = []
        await Wait.until("the bridge view is freed") { anchor == nil }
    }

    func testTheStorageColumnsHoldTheirLongestWords() throws {
        let template = WorktreeTableRow.make(try golden()[1])
        let main = WorktreeTableRow.make(try XCTUnwrap(golden().first { $0.kind == .main }))
        func row(_ space: SpaceDisplay) -> WorktreeTableRow {
            WorktreeTableRow(
                id: template.id, title: template.title, folder: template.folder, detachedNote: nil, branch: template.branch,
                path: template.path, shortPath: template.shortPath, head: template.head, shortHead: template.shortHead,
                kind: template.kind, protections: template.protections, presence: template.presence,
                coverage: template.coverage, changes: template.changes, cleanup: template.cleanup, merge: template.merge,
                activity: template.activity, lastActive: template.lastActive, space: space, details: template.details,
                inspectorLines: template.inspectorLines, searchText: template.searchText)
        }
        let large = SpaceDisplay.measured(
            privateBytes: 999_900_000, sharedBytes: 999_900_000, reclaimableBytes: 999_900_000, unmeasurableFiles: 0)
        for candidate in [main, row(large), row(.measuring), row(.notMeasured(files: 0))] {
            let cells = WorktreesTable.storageCells(candidate)
            XCTAssertEqual(cells.map(\.0), ["private", "shared", "reclaimable"])
            for (name, cell) in cells {
                let width = NSHostingView(rootView: cell.fixedSize()).fittingSize.width
                XCTAssertGreaterThan(width, 0, name)
                XCTAssertLessThanOrEqual(width, StorageColumns.minimumWidth(name), "\(name) of \(candidate.space)")
            }
        }
    }

    private var markedSlot: WorktreeStorageSlot {
        func mark(_ name: String) -> AnyView { AnyView(Color.clear.frame(width: 8, height: 8).uiReportFrame(name)) }
        return WorktreeStorageSlot(
            toolbar: { mark("storage.toolbar") }, detail: { id in mark("storage.detail.\(id)") }, scanAction: { _ in nil })
    }

    private func frames(_ state: WorktreeTableState) -> [String: CGRect] {
        FrameReader.frames(
            UIFrameReportKey.self, of: WorktreesTable(table: state, storage: markedSlot).padding(20), width: 1100, height: 700)
    }

    func testTheStorageControlsAndDetailShowOnlyWithStorage() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        let plain = state(rows)
        plain.select("wt_feat01")
        let none = frames(plain)
        XCTAssertNil(none["worktrees.storage"])
        XCTAssertNil(none["storage.toolbar"])
        XCTAssertNil(none["storage.detail.wt_feat01"])

        let off = storageState(rows, shown: false)
        off.select("wt_feat01")
        let offered = frames(off)
        XCTAssertNotNil(offered["worktrees.storage"], "the toggle: \(offered.keys.sorted())")
        XCTAssertNil(offered["storage.toolbar"])
        XCTAssertNil(offered["storage.detail.wt_feat01"])

        let on = storageState(rows)
        on.select("wt_feat01")
        let shown = frames(on)
        XCTAssertNotNil(shown["storage.toolbar"], "\(shown.keys.sorted())")
        XCTAssertNotNil(shown["storage.detail.wt_feat01"], "\(shown.keys.sorted())")
    }
}
