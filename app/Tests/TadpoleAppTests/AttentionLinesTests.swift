import AppKit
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

    // MARK: L1 and L3 of the UI verification ladder (issue #694): the page hosted the AppKit way

    private func page(_ n: Int) -> some View {
        let lines = (0..<n).map { line($0, actions: [.showWorktrees(repoId: "r\($0)"), .openLaunchers]) }
        return ProbePage { AttentionLinesList(lines: lines, perform: { _ in }) }
    }

    /// L1: whatever AppKit proposes, the page answers a finite size that does not grow with the number of lines.
    func testThePageAnswersEveryProposalWithoutGrowingWithTheLines() {
        var answers: [Int: HostedRoot.Sizes] = [:]
        for n in [1, 200] {
            let root = HostedRoot(page(n), width: 890, height: 640)
            XCTAssertTrue(root.isOffscreen)
            let sizes = root.sizes(finite: CGSize(width: 890, height: 640))
            root.close()
            XCTAssertTrue(sizes.allFinite, "\(n) lines: \(sizes)")
            XCTAssertEqual(sizes.finite.height, 640, accuracy: 0.5, "\(n) lines: the page fills a finite proposal")
            answers[n] = sizes
        }
        XCTAssertEqual(answers[200]?.zero, answers[1]?.zero, "a zero-height proposal answers the same whatever the lines")
        XCTAssertEqual(answers[200]?.unspecified, answers[1]?.unspecified)
    }

    /// L3: drawn offscreen in light and dark, not blank, the lower half used. With `TADPOLE_LONG_LIST_PNG_DIR` set the
    /// pictures are written there for a person to look at; nothing is compared with a golden picture.
    func testThePageDrawsInLightAndDark() throws {
        let dir = ProcessInfo.processInfo.environment["TADPOLE_LONG_LIST_PNG_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
        if let dir { try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true) }
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let probe = ScrollCostProbe(page(12))
            defer { probe.close() }
            XCTAssertTrue(probe.isOffscreen)
            let name = "attention-\(appearance == .aqua ? "light" : "dark")"
            let rep = try XCTUnwrap(probe.image(appearance: appearance), name)
            let share = ScrollCostProbe.contentShare(rep)
            XCTAssertGreaterThan(share.whole, 0.003, "\(name) is blank (\(share))")
            XCTAssertGreaterThan(share.lowerHalf, 0.002, "\(name): nothing in its lower half (\(share))")
            if let dir { try rep.representation(using: .png, properties: [:])?.write(to: dir.appendingPathComponent("\(name).png")) }
        }
    }
}
