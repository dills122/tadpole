import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// Offscreen only: no application launch, window ordering, daemon or persisted preferences.
@MainActor
final class WorktreesTableContinuityTests: XCTestCase {
    private func state() throws -> WorktreeTableState {
        let response = try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: goldenURL("worktrees.list.response.json")))
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        let template = try XCTUnwrap(
            JSONSerialization.jsonObject(with: encoder.encode(response.result.worktrees[1])) as? [String: Any])
        let rows = try (0..<200).map { index in
            var object = template
            object["id"] = "wt_\(index)"
            object["branch"] = "feature/example-\(index)"
            return WorktreeTableRow.make(try TadpoleCoding.makeDecoder().decode(
                Worktree.self, from: JSONSerialization.data(withJSONObject: object)))
        }
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.setRows(rows)
        return state
    }

    private func all<V: NSView>(_ type: V.Type, in view: NSView) -> [V] {
        ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { all(type, in: $0) }
    }

    /// Drain SwiftUI's scheduled updates without sleeping or asserting on elapsed time.
    private func layout(_ host: NSView) async {
        for _ in 0..<30 {
            host.layoutSubtreeIfNeeded()
            await Task.yield()
        }
        host.layoutSubtreeIfNeeded()
    }

    private func host(_ state: WorktreeTableState) -> NSHostingView<WorktreesTable> {
        let host = NSHostingView(rootView: WorktreesTable(table: state))
        host.frame = CGRect(x: 0, y: 0, width: 840, height: 520)
        return host
    }

    private func assertContinuity(
        _ host: NSView, original: NSTableView, scrollY: CGFloat, selectedRow: Int,
        state: WorktreeTableState, selectedID: String, file: StaticString = #filePath, line: UInt = #line
    ) throws {
        let current = try XCTUnwrap(all(NSTableView.self, in: host).first, file: file, line: line)
        XCTAssertTrue(current === original, "Resizing must retain the native table", file: file, line: line)
        let scroll = try XCTUnwrap(current.enclosingScrollView, file: file, line: line)
        XCTAssertEqual(scroll.contentView.bounds.minY, scrollY, accuracy: 1, file: file, line: line)
        XCTAssertEqual(current.selectedRow, selectedRow, file: file, line: line)
        XCTAssertEqual(state.selection, selectedID, file: file, line: line)
        XCTAssertTrue(current.rows(in: scroll.documentVisibleRect).contains(selectedRow), file: file, line: line)
    }

    /// #1016: another repository can be opened while the table is on screen, and SwiftUI keeps the views. Where the
    /// new one is scrolled to is its own.
    func testTheScrollPositionGoesWithTheTableShown() async throws {
        let first = try state(), second = try state()
        let host = host(first)
        let window = NSWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.contentView = nil }
        await layout(host)
        let table = try XCTUnwrap(all(NSTableView.self, in: host).first)
        table.scrollRowToVisible(100)
        await layout(host)
        let kept = try XCTUnwrap(first.scrollOrigin)

        host.rootView = WorktreesTable(table: second)
        await layout(host)
        let shown = try XCTUnwrap(all(NSTableView.self, in: host).first)
        shown.scrollRowToVisible(180)
        await layout(host)

        XCTAssertEqual(first.scrollOrigin, kept)
        XCTAssertEqual(second.scrollOrigin, try XCTUnwrap(shown.enclosingScrollView).contentView.bounds.origin)
    }

    func testResizingAcrossTheOldBreakpointRetainsTableScrollAndSelection() async throws {
        try await ScrollerStyle.with(.overlay) { try await resizeAcrossTheOldBreakpoint(legacyScrollers: false) }
    }

    /// The smallest window's 600 pt pane must fit the visible columns beside a legacy scroller too: the macOS CI
    /// runner found 594 pt of columns in 583 pt of room.
    func testResizingWithLegacyScrollersKeepsTheVisibleColumnsInsideThePane() async throws {
        try await ScrollerStyle.with(.legacy) { try await resizeAcrossTheOldBreakpoint(legacyScrollers: true) }
    }

    private func resizeAcrossTheOldBreakpoint(legacyScrollers: Bool) async throws {
        let state = try state()
        let selectedRow = 139
        let selectedID = state.visible[selectedRow].id
        state.select(selectedID)
        state.showsInspector = false
        let host = host(state)
        await layout(host)
        let original = try XCTUnwrap(all(NSTableView.self, in: host).first)
        original.selectRowIndexes(IndexSet(integer: selectedRow), byExtendingSelection: false)
        original.scrollRowToVisible(selectedRow)
        await layout(host)
        let scrollY = try XCTUnwrap(original.enclosingScrollView).contentView.bounds.minY
        XCTAssertGreaterThan(scrollY, 1000, "Exercise a deeply scrolled table, not its first screen")
        try assertContinuity(host, original: original, scrollY: scrollY, selectedRow: selectedRow,
                             state: state, selectedID: selectedID)

        for width: CGFloat in [543, 860, 600, 840] {
            host.setFrameSize(NSSize(width: width, height: 520))
            await layout(host)
            try assertContinuity(host, original: original, scrollY: scrollY, selectedRow: selectedRow,
                                 state: state, selectedID: selectedID)
            let branch = try XCTUnwrap(original.tableColumns.first { $0.title == "Branch" })
            XCTAssertEqual(branch.isHidden, width < 720, "Branch visibility changes without removing the column")
            if width >= 600 {
                let scroll = try XCTUnwrap(original.enclosingScrollView)
                // The legacy case must really lose the scroller's width, or it proves nothing.
                XCTAssertEqual(scroll.contentView.bounds.width < scroll.frame.width - 10, legacyScrollers,
                               "clip \(scroll.contentView.bounds.width) in scroll view \(scroll.frame.width)")
                XCTAssertLessThanOrEqual(original.frame.width, scroll.contentView.bounds.width + 1,
                                         "The visible columns must still fit after narrowing from a wide pane: "
                                         + original.tableColumns.filter { !$0.isHidden }
                                             .map { "\($0.title) \($0.width) (min \($0.minWidth))" }
                                             .joined(separator: ", "))
            }
        }
    }

    func testFirstSelectionAndInspectorAndSidebarWidthChangesRetainTheScrolledRow() async throws {
        let state = try state()
        let selectedRow = 139
        let selectedID = state.visible[selectedRow].id
        let host = host(state)
        await layout(host)
        let original = try XCTUnwrap(all(NSTableView.self, in: host).first)
        original.scrollRowToVisible(selectedRow)
        await layout(host)
        let scrollY = try XCTUnwrap(original.enclosingScrollView).contentView.bounds.minY
        XCTAssertGreaterThan(scrollY, 1000)

        // The native selection notification drives the real SwiftUI binding, as a row click does.
        original.selectRowIndexes(IndexSet(integer: selectedRow), byExtendingSelection: false)
        await layout(host)
        XCTAssertEqual(state.selection, selectedID)
        XCTAssertTrue(state.inspectorVisible, "The first row selection opens the inspector")
        try assertContinuity(host, original: original, scrollY: scrollY, selectedRow: selectedRow,
                             state: state, selectedID: selectedID)

        // Sidebar hide/show changes available width by 210 pt while the inspector stays open.
        for width: CGFloat in [1050, 840, 1050, 840] {
            host.setFrameSize(NSSize(width: width, height: 520))
            await layout(host)
            try assertContinuity(host, original: original, scrollY: scrollY, selectedRow: selectedRow,
                                 state: state, selectedID: selectedID)
            let branch = try XCTUnwrap(original.tableColumns.first { $0.title == "Branch" })
            XCTAssertEqual(branch.isHidden, width == 840)
        }
        for visible in [false, true, false, true] {
            state.showsInspector = visible
            await layout(host)
            try assertContinuity(host, original: original, scrollY: scrollY, selectedRow: selectedRow,
                                 state: state, selectedID: selectedID)
            let branch = try XCTUnwrap(original.tableColumns.first { $0.title == "Branch" })
            XCTAssertEqual(branch.isHidden, visible)
        }
    }
}
