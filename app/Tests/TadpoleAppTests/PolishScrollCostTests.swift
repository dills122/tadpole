import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleSpace
import TadpoleWorktrees
import TadpoleCleanup
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
final class PolishScrollCostTests: XCTestCase {
    func testReleaseScrollCostThroughControllerHost() async throws {
        guard ProcessInfo.processInfo.environment["TADPOLE_SCROLL_COST"] == "1" else {
            throw XCTSkip("Opt-in release scroll-cost probe; no window is shown")
        }
        let list: WorktreesListResult = try goldenResult("worktrees.list") { r in
            let rows = r["worktrees"] as! [[String: Any]]
            r["worktrees"] = (0..<200).map { i in
                var row = rows[i % rows.count]
                row["id"] = "made-up-\(i)"; row["path"] = "/made-up/worktree-\(i)"; row["branch"] = "branch-\(i)"
                return row
            }
        }
        let table = WorktreeTableState(store: MemoryWorktreeSortStore())
        table.setRows(list.worktrees.map { WorktreeTableRow.make($0, home: "/made-up") })
        let candidates: CandidatesResult = try goldenResult("cleanup.candidates") { result in
            let originals = result["candidates"] as! [[String: Any]]
            result["candidates"] = (0..<200).map { i in
                var candidate = originals[i % originals.count]
                var row = candidate["worktree"] as! [String: Any]
                row["id"] = "made-up-\(i)"; row["path"] = "/made-up/worktree-\(i)"; row["branch"] = "branch-\(i)"
                candidate["worktree"] = row
                return candidate
            }
        }
        let cleanup = CleanupModel(performer: ScriptedCleanupPerformer(lists: [candidates]), maxPolls: 0)
        await cleanup.refresh()
        let roots: [(String, AnyView)] = [
            ("cleanup", AnyView(ScrollView { CleanupView(model: cleanup, hostsSheet: true) }.frame(minWidth: 860, minHeight: 540))),
            ("worktrees", AnyView(WorktreesTable(table: table).frame(minWidth: 860, minHeight: 540))),
            ("space", AnyView(ScrollView { SpaceContentView(presentation: .make(worktrees: list.worktrees, scans: [:])) }
                .frame(minWidth: 860, minHeight: 540))),
        ]
        for (name, root) in roots {
            let host = PolishHostProbe(root)
            let scrolls = scrollViews(host.controller.view).filter { $0.documentView != nil }
            XCTAssertFalse(scrolls.isEmpty, "\(name) must contain a scroll view")
            var samples: [Double] = []
            for frame in 0..<30 {
                let start = ContinuousClock.now
                for scroll in scrolls {
                    if let document = scroll.documentView {
                        document.scroll(NSPoint(x: 0, y: CGFloat(frame) / 29 * max(0, document.bounds.height - scroll.contentSize.height)))
                    }
                }
                host.controller.view.layoutSubtreeIfNeeded()
                host.controller.view.displayIfNeeded()
                let elapsed = ContinuousClock.now - start
                samples.append(Double(elapsed.components.seconds) * 1_000 + Double(elapsed.components.attoseconds) / 1e15)
            }
            print("POLISH-SCROLL \(name) rows=200 frames=30 mean_ms=\(samples.reduce(0,+)/30) max_ms=\(samples.max() ?? 0)")
            XCTAssertFalse(host.panel.isVisible)
            host.close()
        }
    }

    private func scrollViews(_ view: NSView) -> [NSScrollView] {
        (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap { scrollViews($0) }
    }
}
