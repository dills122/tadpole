import AppKit
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// Rows for a native table with no SwiftUI around it.
private final class ManyRows: NSObject, NSTableViewDataSource {
    func numberOfRows(in tableView: NSTableView) -> Int { 100 }
}

/// ADR-3.2, 3.4 and 3.5 (swift-arch WP2): a Worktrees model is freed and has let go of its event stream, with
/// `stop()` and without it.
@MainActor
final class WorktreesLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async {
        let events = TrackedStream()
        await assertFreed(
            "WorktreesModel", streams: [events],
            build: {
                let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
                model.observe(events.stream, refreshNow: false)
                return model
            },
            use: { $0.stop() })
    }

    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async {
        let events = TrackedStream()
        await assertFreed(
            "WorktreesModel (no stop)", streams: [events],
            build: {
                let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
                model.observe(events.stream, refreshNow: false)
                return model
            })
    }

    func testStartingAndStoppingTheModelAgainAndAgainDoesNotGrowTheHeap() async {
        await HeapProbe.assertSteady("WorktreesModel start and stop") {
            let events = TrackedStream()
            let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
            model.observe(events.stream, refreshNow: false)
            model.stop()
        }
    }

    /// A native table of its own in `window`, `x` points from the left.
    private func nativeTable(in window: NSWindow, x: CGFloat, rows: ManyRows) -> NSScrollView {
        let frame = CGRect(x: x, y: 0, width: 300, height: 200)
        let scroll = NSScrollView(frame: frame)
        let table = NSTableView(frame: CGRect(origin: .zero, size: frame.size))
        table.addTableColumn(NSTableColumn(identifier: .init("only")))
        table.headerView = nil
        table.dataSource = rows
        scroll.documentView = table
        window.contentView?.addSubview(scroll)
        table.reloadData()
        window.contentView?.layoutSubtreeIfNeeded()
        return scroll
    }

    private func scroll(_ view: NSScrollView, to y: CGFloat) { view.contentView.scroll(to: CGPoint(x: 0, y: y)) }

    private func turns() async { for _ in 0..<50 { await Task.yield() } }

    /// The scroll anchor listens to one native scroll view at a time (ADR-8.1): it lets go when it leaves the window or
    /// is dismantled, takes up the table it lies behind when it comes back, and is freed with its screen.
    func testTheScrollAnchorLetsGoOfATableAndIsFreed() async {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.scrollOrigin = CGPoint(x: 0, y: 300)
        let rows = ManyRows()
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 600, height: 200), styleMask: [.titled], backing: .buffered,
            defer: true)
        window.isReleasedWhenClosed = false
        // Both stay alive for the whole test.
        let first = nativeTable(in: window, x: 0, rows: rows)
        let second = nativeTable(in: window, x: 300, rows: rows)
        func kept() -> CGFloat { state.scrollOrigin?.y ?? 0 }

        await assertFreed(
            "ScrollKeeper.Anchor",
            build: { ScrollKeeper.Anchor(state) },
            use: { anchor in
                anchor.frame = first.frame
                window.contentView?.addSubview(anchor)
                anchor.attachSoon()
                await turns()
                XCTAssertEqual(first.contentView.bounds.minY, 300, accuracy: 1, "restored")
                scroll(first, to: 500)
                XCTAssertEqual(kept(), 500, accuracy: 1, "recorded")

                anchor.removeFromSuperview()
                anchor.frame = second.frame
                window.contentView?.addSubview(anchor)
                anchor.attachSoon()
                await turns()
                XCTAssertEqual(second.contentView.bounds.minY, 500, accuracy: 1, "restored in the table it is behind now")
                scroll(first, to: 100)
                XCTAssertEqual(kept(), 500, accuracy: 1, "the table left behind records nothing")
                scroll(second, to: 700)
                XCTAssertEqual(kept(), 700, accuracy: 1, "recorded from the new table")

                ScrollKeeper.dismantleNSView(anchor, coordinator: ())
                scroll(second, to: 900)
                XCTAssertEqual(kept(), 700, accuracy: 1, "nothing is recorded once it is dismantled")
                anchor.removeFromSuperview()
            })
    }

    /// SwiftUI can dismantle an anchor that is still in the window, with an attach queued and layouts to come.
    func testADismantledScrollAnchorNeverAttaches() async {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.scrollOrigin = CGPoint(x: 0, y: 300)
        let rows = ManyRows()
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled], backing: .buffered,
            defer: true)
        window.isReleasedWhenClosed = false
        let table = nativeTable(in: window, x: 0, rows: rows)
        let start = table.contentView.bounds.minY

        await assertFreed(
            "ScrollKeeper.Anchor, dismantled",
            build: { ScrollKeeper.Anchor(state) },
            use: { anchor in
                anchor.frame = table.frame
                window.contentView?.addSubview(anchor)  // queues an attach
                ScrollKeeper.dismantleNSView(anchor, coordinator: ())
                await turns()
                anchor.needsLayout = true
                anchor.layoutSubtreeIfNeeded()
                anchor.attachSoon()
                await turns()
                XCTAssertEqual(table.contentView.bounds.minY, start, accuracy: 1, "nothing was restored")
                scroll(table, to: 900)
                XCTAssertEqual(state.scrollOrigin?.y ?? 0, 300, accuracy: 1, "nothing is recorded")
                anchor.removeFromSuperview()
            })
    }
}
