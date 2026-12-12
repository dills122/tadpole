import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleApp
@testable import TadpoleSettings

/// The Attention page's lines. Swift-audit A7 (each button says which line it is for, to VoiceOver and Voice Control)
/// and AL (the lines are built as they scroll in, not all at once).
@MainActor
final class AttentionLinesTests: XCTestCase {
    private func line(_ i: Int, actions: [AttentionAction]) -> AttentionLine {
        AttentionLine(
            id: "line\(i)", source: .daemon(.missedCoverage), title: "\(i) worktrees in repo-\(i) were made without Tadpole",
            detail: "Detail of line \(i) that is long enough to be a sentence the page wraps over more than one line.",
            actions: actions)
    }

    /// A7: three lines each had "Show worktrees" and "Launchers"; VoiceOver heard the same two buttons three times.
    func testEachButtonNamesTheLineItActsOn() {
        let a = line(1, actions: [.showWorktrees(repoId: "repo_1"), .openLaunchers])
        let b = line(2, actions: [.showWorktrees(repoId: "repo_2"), .openLaunchers])
        let labels = [a, b].flatMap { l in l.actions.map { AttentionLinesList.spoken($0, on: l) } }
        XCTAssertEqual(Set(labels).count, labels.count, "no two buttons read the same: \(labels)")
        for label in labels {
            XCTAssertTrue(label.contains("worktrees in repo-"), label)
        }
        XCTAssertTrue(AttentionLinesList.spoken(.openCleanup, on: a).hasPrefix("Open Cleanup"), "the visible words come first (Voice Control)")
    }

    private func builtViews(_ n: Int) -> Int {
        let lines = (0..<n).map { line($0, actions: [.showWorktrees(repoId: "r\($0)"), .openLaunchers]) }
        let probe = ScrollCostProbe(ProbePage { AttentionLinesList(lines: lines, perform: { _ in }) })
        defer { probe.close() }
        return probe.builtViews
    }

    /// AL: the page built every line's views (53 AppKit views at 12 lines, 429 at 200). Built lazily, the count is that of
    /// the lines on screen, whatever the number of lines.
    func testTheLinesAreBuiltAsTheyScrollInNotAllAtOnce() {
        let few = builtViews(20)
        let many = builtViews(200)
        XCTAssertLessThanOrEqual(many, few + 10, "200 lines built \(many) AppKit views, 20 lines \(few)")
    }
}
