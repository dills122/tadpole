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

    /// The scroll anchor listens to the native scroll view. It restores, then records, and is freed with its screen.
    func testTheScrollAnchorRestoresRecordsAndIsFreed() async {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        state.scrollOrigin = CGPoint(x: 0, y: 300)
        let rows = ManyRows()
        let frame = CGRect(x: 0, y: 0, width: 300, height: 200)
        let window = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let scroll = NSScrollView(frame: frame)
        let table = NSTableView(frame: frame)
        table.addTableColumn(NSTableColumn(identifier: .init("only")))
        table.headerView = nil
        table.dataSource = rows
        scroll.documentView = table
        window.contentView?.addSubview(scroll)
        table.reloadData()
        window.contentView?.layoutSubtreeIfNeeded()

        await assertFreed(
            "ScrollKeeper.Anchor",
            build: { ScrollKeeper.Anchor(state) },
            use: { anchor in
                anchor.frame = frame
                window.contentView?.addSubview(anchor)
                anchor.attachSoon()
                for _ in 0..<50 { await Task.yield() }
                XCTAssertEqual(scroll.contentView.bounds.minY, 300, accuracy: 1, "restored")
                scroll.contentView.scroll(to: CGPoint(x: 0, y: 500))
                XCTAssertEqual(state.scrollOrigin?.y ?? 0, 500, accuracy: 1, "recorded")
                anchor.removeFromSuperview()
                scroll.contentView.scroll(to: .zero)
                XCTAssertEqual(state.scrollOrigin?.y ?? 0, 500, accuracy: 1, "nothing is recorded once it is gone")
            })
    }
}
