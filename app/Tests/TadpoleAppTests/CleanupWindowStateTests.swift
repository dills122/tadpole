import AppKit
import SwiftUI
import TadpoleClient
import TadpoleCleanup
import TadpoleTestSupport
import XCTest
@testable import TadpoleApp

/// The window's own composition of Cleanup: its page and bar, hosted and never shown, over the real `AppModel`. What the
/// bar offers is read from what was drawn. The page's events and replies have their own state machine in
/// `TadpoleCleanupTests`; navigation locks and late previews are in `MainWindowNavigationTests`.
@MainActor
final class CleanupWindowStateTests: XCTestCase {
    override func setUp() async throws { HostedControl.buildTree(true) }
    override func tearDown() async throws { HostedControl.buildTree(false) }

    /// Answers every read with the golden list, its first row pickable or not as the test last said.
    @MainActor private final class PolicyPerformer: CleanupPerformer {
        var allows = true
        private(set) var dryRuns = 0

        func candidates(repoId: String?) async throws -> CandidatesResult {
            try golden("cleanup.candidates") { r in
                var rows = r["candidates"] as! [[String: Any]]
                rows[0]["selectable"] = allows
                r["candidates"] = rows
            }
        }

        func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
            XCTAssertTrue(dryRun, "this journey never confirms")
            dryRuns += 1
            return try golden("cleanup.remove") { r in
                r["dry_run"] = true
                r["skipped"] = []
                r["failed"] = []
            }
        }
    }

    func testTheWindowsBarFollowsTheConnectionAPolicyChangeAndAnotherSheet() async throws {
        let performer = PolicyPerformer()
        let model = makeWindowTestModel(cleanup: performer)
        await model.openRepository("repo_a", section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        let page = ScrollCostProbe(MainSectionContent(model: model), width: 900, height: 900)
        XCTAssertTrue(page.isOffscreen)

        func settle() async {
            for _ in 0..<4 { await Task { @MainActor in }.value }
            page.settle(0.05)
        }
        func control(_ name: String) throws -> HostedControl {
            try XCTUnwrap(HostedControl.all(under: page.host).first { $0.name == name }, "no control named \(name)")
        }
        func says(_ words: String) -> Bool { HostedControl.all(under: page.host).contains { $0.says(words) } }
        func press(_ name: String) async throws {
            // Drawn first: pressing a control from before the last answer would do nothing and prove nothing.
            await settle()
            try control(name).press()
            await settle()
        }
        /// Review and Clear as drawn; pressing a disabled Review asks for no preview.
        func assertBar(review: Bool, clear: Bool, _ step: String, file: StaticString = #filePath, line: UInt = #line) async throws {
            await settle()
            XCTAssertEqual(try control("Review removal…").isEnabled, review, "\(step): Review", file: file, line: line)
            XCTAssertEqual(try control("Clear").isEnabled, clear, "\(step): Clear", file: file, line: line)
            guard !review else { return }
            let asked = performer.dryRuns
            try await press("Review removal…")
            XCTAssertEqual(performer.dryRuns, asked, "\(step): a disabled Review asked for a preview", file: file, line: line)
        }

        await settle()
        try await assertBar(review: false, clear: false, "nothing ticked")
        try await press("Select fix-login")
        XCTAssertTrue(says("1 selected"))
        try await assertBar(review: true, clear: true, "one row ticked")

        model.workspace.setConnected(false)
        try await assertBar(review: false, clear: true, "the service is lost")
        model.workspace.setConnected(true)
        try await assertBar(review: false, clear: true, "reconnected, and no list has answered since")
        await cleanup.refresh()
        try await assertBar(review: true, clear: true, "a current list again")

        performer.allows = false
        await cleanup.refresh()
        try await assertBar(review: false, clear: false, "a policy now refuses the row")
        XCTAssertTrue(says("Nothing selected"))
        XCTAssertEqual(try control("Select fix-login").value, "unchecked")
        XCTAssertFalse(try control("Select fix-login").isEnabled)

        performer.allows = true
        await cleanup.refresh()
        try await press("Select fix-login")
        XCTAssertTrue(says("1 selected"), "ticked before the other sheet, or the next two checks prove nothing")
        model.startEnroll()
        XCTAssertTrue(model.repoDialog.isOpen)
        try await assertBar(review: false, clear: false, "another sheet is up")
        model.repoDialog.cancel()
        try await assertBar(review: true, clear: true, "that sheet closed")

        try await press("Review removal…")
        XCTAssertEqual(performer.dryRuns, 1, "the positive control: an enabled Review asks once")
        page.close()
        await model.stop()
    }
}
