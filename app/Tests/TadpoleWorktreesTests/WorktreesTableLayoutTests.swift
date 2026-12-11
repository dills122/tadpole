import AppKit
import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleWorktrees

/// UI-4 layout checks on the real table: at the default window's content width every default column
/// fits without a sideways scroll, the table scrolls inside itself, and 200 rows draw. Frames, not
/// pictures; the sidebar and toolbar do not paint offscreen and are not here.
@MainActor
final class WorktreesTableLayoutTests: XCTestCase {
    func golden() throws -> [Worktree] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))).result.worktrees
    }

    func state(_ rows: [WorktreeTableRow]) -> WorktreeTableState {
        let s = WorktreeTableState(store: MemoryWorktreeSortStore())
        s.setRows(rows)
        return s
    }

    final class Held { var windows: [NSWindow] = [] }
    let held = Held()

    func host(_ state: WorktreeTableState, width: CGFloat, height: CGFloat = 520) -> NSHostingView<AnyView> {
        let view = AnyView(WorktreesTable(table: state).padding(20).frame(width: width, height: height))
        let host = NSHostingView(rootView: view)
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        held.windows.append(window)
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        host.layoutSubtreeIfNeeded()
        return host
    }

    func all<V: NSView>(_ type: V.Type, in view: NSView) -> [V] {
        ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { all(type, in: $0) }
    }

    override func tearDown() async throws {
        for w in held.windows { w.contentView = nil; w.orderOut(nil) }
        held.windows = []
    }

    func testTheDefaultColumnsFitTheDefaultWindowsContentWithoutAScrollSideways() throws {
        // 1100 pt window, 210 pt sidebar, 20 pt insets either side: 840 pt for the table and its padding.
        let h = host(state(try golden().map { WorktreeTableRow.make($0) }), width: 840 + 40)
        let tableView = try XCTUnwrap(all(NSTableView.self, in: h).first)
        let scroll = try XCTUnwrap(tableView.enclosingScrollView)
        XCTAssertGreaterThan(tableView.numberOfColumns, 5)
        XCTAssertLessThanOrEqual(tableView.frame.width, scroll.contentView.bounds.width + 1,
                                 "columns \(tableView.frame.width) pt wider than the pane \(scroll.contentView.bounds.width)")
    }

    /// Issue #602: at the smallest window (860 pt) the State and Coverage columns were past the right edge. 860 pt,
    /// less the sidebar's 210, the 20 pt insets either side and the divider, leaves 600 pt for the table.
    func testTheDefaultColumnsFitTheSmallestWindowsContentWithoutAScrollSideways() throws {
        let h = host(state(try golden().map { WorktreeTableRow.make($0) }), width: 600 + 40)
        let tableView = try XCTUnwrap(all(NSTableView.self, in: h).first)
        let scroll = try XCTUnwrap(tableView.enclosingScrollView)
        XCTAssertEqual(tableView.tableColumns.map(\.title),
                       ["Worktree", "Branch", "Size", "Last active", "State", "Coverage"],
                       "all columns stay in the same native table")
        XCTAssertEqual(tableView.tableColumns.filter { !$0.isHidden }.map(\.title),
                       ["Worktree", "Size", "Last active", "State", "Coverage"],
                       "the Branch column gives way, State and Coverage stay (issue #602)")
        XCTAssertLessThanOrEqual(tableView.frame.width, scroll.contentView.bounds.width + 1,
                                 "columns \(tableView.frame.width) pt wider than the pane \(scroll.contentView.bounds.width): "
                                 + tableView.tableColumns.map { "\($0.title) \($0.width) (min \($0.minWidth))" }.joined(separator: ", ")
                                 + ", spacing \(tableView.intercellSpacing.width)")
        for column in tableView.tableColumns {
            XCTAssertGreaterThanOrEqual(column.width, column.minWidth, column.title)
        }
    }

    func testTheBranchColumnIsKeptFromTheDefaultWindowDownToTheWidthItsColumnsNeed() {
        XCTAssertTrue(WorktreesTable.showsBranchColumn(paneWidth: 840), "default window")
        XCTAssertTrue(WorktreesTable.showsBranchColumn(paneWidth: WorktreesTable.fullColumnsMinWidth))
        XCTAssertFalse(WorktreesTable.showsBranchColumn(paneWidth: WorktreesTable.fullColumnsMinWidth - 1))
        XCTAssertFalse(WorktreesTable.showsBranchColumn(paneWidth: 600), "smallest window")
    }

    func testTheTableIsOneScrollAreaOfItsOwnAndItsHeaderNamesEveryColumn() throws {
        let h = host(state(try golden().map { WorktreeTableRow.make($0) }), width: 880)
        let tableView = try XCTUnwrap(all(NSTableView.self, in: h).first)
        let titles = tableView.tableColumns.map(\.title)
        XCTAssertEqual(titles, ["Worktree", "Branch", "Size", "Last active", "State", "Coverage"])
        XCTAssertNotNil(tableView.enclosingScrollView)
    }

    func testTwoHundredRowsDrawAndScrollInsideTheTable() throws {
        let rows = try (0..<200).map { i -> WorktreeTableRow in
            var w = try golden()[1]
            w = try TadpoleCoding.makeDecoder().decode(Worktree.self, from: {
                let enc = JSONEncoder()
                enc.keyEncodingStrategy = .convertToSnakeCase
                var obj = try JSONSerialization.jsonObject(with: enc.encode(w)) as! [String: Any]
                obj["id"] = "wt_\(i)"
                obj["branch"] = "feature/a-fairly-long-branch-name-for-row-\(i)"
                return try JSONSerialization.data(withJSONObject: obj)
            }())
            return WorktreeTableRow.make(w)
        }
        let s = state(rows)
        XCTAssertEqual(s.visible.count, 200)
        let h = host(s, width: 880, height: 520)
        let tableView = try XCTUnwrap(all(NSTableView.self, in: h).first)
        let scroll = try XCTUnwrap(tableView.enclosingScrollView)
        XCTAssertGreaterThan(tableView.frame.height, scroll.contentView.bounds.height * 3, "200 rows are far taller than the pane")
        XCTAssertLessThanOrEqual(h.fittingSize.height, 520 + 1, "the table scrolls instead of growing the window")
    }

    func testTheSearchAndChipsAboveTheTableAreAlwaysThereWithRows() throws {
        let s = state(try golden().map { WorktreeTableRow.make($0) })
        let h = host(s, width: 880)
        func fields(_ v: NSView) -> [NSTextField] { ((v as? NSTextField).map { [$0] } ?? []) + v.subviews.flatMap(fields) }
        XCTAssertTrue(fields(h).contains { $0.isEditable }, "a search field")
        XCTAssertEqual(WorktreeTableQuery.Chip.allCases.count, 3)
    }

    func testTheEmptyAndMainOnlyStatesDraw() throws {
        let main = try golden().filter { $0.kind == .main }.map { WorktreeTableRow.make($0) }
        XCTAssertEqual(main.count, 1)
        let h = host(state(main), width: 880, height: 400)
        XCTAssertGreaterThan(h.fittingSize.width, 0)
        XCTAssertTrue(state(main).hasOnlyTheMainCheckout)
        _ = host(state([]), width: 880, height: 200)
    }

    // MARK: The inspector sits beside the table (#480)

    /// The table's scroll view, in the host's coordinates.
    func tableFrame(_ h: NSHostingView<AnyView>) throws -> CGRect {
        let tableView = try XCTUnwrap(all(NSTableView.self, in: h).first)
        let scroll = try XCTUnwrap(tableView.enclosingScrollView)
        return scroll.convert(scroll.bounds, to: h)
    }

    func testOpeningTheInspectorNarrowsTheTableAndNeverCoversIt() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        let width: CGFloat = 1000
        let closed = state(rows)
        closed.select(closed.rows[0].id)
        closed.showsInspector = false
        let before = try tableFrame(host(closed, width: width))

        let open = state(rows)
        open.select(open.rows[0].id)
        XCTAssertTrue(open.inspectorVisible)
        let after = try tableFrame(host(open, width: width))

        XCTAssertLessThan(after.width, before.width - 200, "the table gave the panel its room")
        // The host has 20 pt of padding; the panel is `inspectorWidth` wide at its right edge, with a gap.
        let panelLeft = width - 20 - WorktreesTable.inspectorWidth
        XCTAssertLessThanOrEqual(after.maxX, panelLeft - 1, "the table ends before the panel starts")
    }

    func testWithNothingSelectedThereIsNoPanelAndTheTableUsesTheWholeWidth() throws {
        let rows = try golden().map { WorktreeTableRow.make($0) }
        let s = state(rows)
        s.showsInspector = true
        XCTAssertFalse(s.inspectorVisible)
        let f = try tableFrame(host(s, width: 1000))
        XCTAssertGreaterThan(f.maxX, 1000 - 20 - 5, "the table reaches the content's right edge")
    }
}
