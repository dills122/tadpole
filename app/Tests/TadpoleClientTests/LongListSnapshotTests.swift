import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleCleanup
@testable import TadpoleRepos
@testable import TadpoleSpace

/// L3 of the UI verification ladder (issue #694) for the standard long list (issue #697): every migrated list drawn
/// offscreen through the AppKit host path (a hosting controller in a window that is never shown), in light and dark,
/// with overlay and legacy (always shown) scrollers, and checked by machine for a blank picture. With
/// `TADPOLE_LONG_LIST_PNG_DIR` set, the pictures are written there for a person to look at; nothing is compared with
/// a golden picture (fonts differ across OS builds). What only a real Mac shows (the drawn checkbox against the system
/// one, Increase Contrast, focus rings in a key window, hover, momentum) is the owner's eye check.
@MainActor
final class LongListSnapshotTests: XCTestCase {
    static var outDir: URL? {
        ProcessInfo.processInfo.environment["TADPOLE_LONG_LIST_PNG_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    func cleanupCandidates(_ n: Int) throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            let base = r["candidates"] as! [[String: Any]]
            r["candidates"] = (0..<n).map { i -> [String: Any] in
                var c = base[i % 3 == 2 ? 1 : 0]
                var w = c["worktree"] as! [String: Any]
                w["id"] = "wt_\(i)"
                w["branch"] = "feature/b-\(i)"
                w["path"] = "/Users/dev/code/acme-worktrees/wt-\(i)"
                c["worktree"] = w
                return c
            }
        }
    }

    final class Performer: CleanupPerformer, @unchecked Sendable {
        let result: CandidatesResult
        init(_ result: CandidatesResult) { self.result = result }
        func candidates(repoId: String?) async throws -> CandidatesResult { result }
        func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult { throw ClientError.notConnected }
    }

    struct Shot {
        let name: String
        let view: AnyView
        /// Keyboard commands sent before the picture (focus ring, opened details).
        var keys: [UIListCursor.Command] = []
        var scrollTo: CGFloat = 0
        var width: CGFloat = 890
        var height: CGFloat = 640
    }

    func shots() async throws -> [Shot] {
        let cleanup = CleanupModel(performer: Performer(try cleanupCandidates(200)))
        await cleanup.refresh()
        cleanup.toggle("wt_0")
        cleanup.toggle("wt_3")
        let repos: ReposListResult = try golden("repos.list") { r in
            let base = r["repos"] as! [[String: Any]]
            r["repos"] = (0..<200).map { i -> [String: Any] in
                var repo = base[i % base.count]
                repo["id"] = "repo_\(i)"
                repo["display_name"] = "project-\(i)"
                repo["primary_path"] = "/Users/dev/code/project-\(i)"
                return repo
            }
        }
        let space: WorktreesListResult = try golden("worktrees.list") { r in
            let template = (r["worktrees"] as! [[String: Any]])[0]
            r["worktrees"] = (0..<200).map { i -> [String: Any] in
                var w = template
                w["id"] = "wt_\(i)"
                w["branch"] = "b\(i)"
                w["kind"] = "linked"
                w["protections"] = [String]()
                w["space"] = [
                    "private_bytes": 1_000_000 * (200 - i), "shared_bytes": 2_000, "estimated_reclaimable_bytes": 900_000,
                    "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0],
                ] as [String: Any]
                return w
            }
        }
        let review = CleanupReview(
            willRemove: (0..<200).map { .init(id: "wt_\($0)", text: "/Users/dev/code/acme-worktrees/wt-\($0)") },
            wontRemove: [.init(id: "x", text: "/Users/dev/code/acme-worktrees/busy: skipped. A program is using it.")],
            headline: "Nothing has been deleted yet. Removing 200 worktrees:",
            estimateText: "About 9.6 GB could be freed for this selection (an estimate).")
        return [
            Shot(name: "cleanup-top", view: AnyView(ProbePage { CleanupView(model: cleanup, hostsSheet: true) }),
                 keys: [.move(1), .expand]),
            Shot(name: "cleanup-scrolled", view: AnyView(ProbePage { CleanupView(model: cleanup, hostsSheet: true) }),
                 scrollTo: 2_400),
            Shot(name: "overview", view: AnyView(ProbePage {
                ReposListView(presentation: .make(list: repos, attention: []), onSelect: { _ in }, onRowAction: { _, _ in })
            }), keys: [.move(1)]),
            Shot(name: "space", view: AnyView(ProbePage {
                SpaceContentView(presentation: .make(worktrees: space.worktrees, scans: [:]))
            }), keys: [.move(1), .expand]),
            Shot(name: "review-sheet", view: AnyView(
                UISheet(CleanupSheet.spec(phase: .reviewing(review)), perform: { _ in }) { CleanupReviewBody(review: review) }),
                 width: 520, height: 500),
        ]
    }

    func testEveryLongListDrawsInLightAndDarkWithBothScrollerStyles() async throws {
        if let dir = Self.outDir { try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true) }
        for shot in try await shots() {
            for scroller in [NSScroller.Style.overlay, .legacy] {
                for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                    let keys = UIListProbe()
                    let probe = ScrollCostProbe(shot.view.environment(\.uiListProbe, keys), width: shot.width, height: shot.height)
                    defer { probe.close() }
                    XCTAssertTrue(probe.isOffscreen)
                    probe.useScrollers(scroller)
                    for k in shot.keys {
                        keys.send(k)
                        probe.settle()
                    }
                    if shot.scrollTo > 0 { probe.frame(to: shot.scrollTo) }
                    let name = "\(shot.name)-\(appearance == .aqua ? "light" : "dark")-\(scroller == .legacy ? "legacy" : "overlay")"
                    let rep = try XCTUnwrap(probe.image(appearance: appearance), name)
                    XCTAssertGreaterThan(probe.host.bounds.height, 300, "\(name): not collapsed")
                    let share = ScrollCostProbe.contentShare(rep)
                    XCTAssertGreaterThan(share.whole, 0.003, "\(name) is blank (\(share))")
                    XCTAssertGreaterThan(share.lowerHalf, 0.002, "\(name): nothing in its lower half (\(share))")
                    if let dir = Self.outDir {
                        try rep.representation(using: .png, properties: [:])?.write(to: dir.appendingPathComponent("\(name).png"))
                    }
                }
            }
        }
    }
}
