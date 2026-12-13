import Foundation
import XCTest
import TadpoleCore

/// swift-audit C1 item A6. Neither inline confirmation is shown today (both screens use a sheet), but the rule "Return
/// never confirms a destructive step, Escape cancels" must hold if one is drawn again. A hosted SwiftUI button exposes
/// no key equivalent to read, so, as `CleanupActionBarTests` does for the toolbar, this reads the view's source.
final class InlineConfirmationKeysTests: XCTestCase {
    private func body(of type: String, in relative: String) throws -> String {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Sources/\(relative)")
        let source = try String(contentsOf: file, encoding: .utf8)
        let start = try XCTUnwrap(source.range(of: "struct \(type): View"), "\(type) moved")
        let rest = source[start.upperBound...]
        let end = rest.range(of: "\n}\n")?.lowerBound ?? rest.endIndex
        return String(rest[..<end])
    }

    func testTheInlineRepositoryConfirmationIsNotTheReturnKeyAndEscapeCancels() throws {
        let view = try body(of: "ActionConfirmationView", in: "Repos/ReposView.swift")
        XCTAssertTrue(view.contains("Button(\"Cancel\", action: onCancel).keyboardShortcut(.cancelAction)"))
        // The Return default is applied only on the non-destructive branch.
        let destructive = try XCTUnwrap(view.range(of: "if confirmation.isDestructive {"))
        let other = try XCTUnwrap(view.range(of: "} else {", range: destructive.upperBound..<view.endIndex))
        XCTAssertFalse(view[destructive.upperBound..<other.lowerBound].contains(".defaultAction"), "Return must not confirm a removal")
        XCTAssertTrue(view[other.upperBound...].contains(".keyboardShortcut(.defaultAction)"), "Start managing, Pause and Resume keep Return")
    }

    func testOnlyRemovingARepositoryIsDestructive() {
        let repo = RepoRef(id: "repo_a", name: "api", path: "/work/api", worktreeCount: 2)
        XCTAssertTrue(ActionConfirmation.make(for: .remove(repo)).isDestructive)
        for action in [RepoAction.enroll(path: "/work/api", picked: false), .pause(repo), .resume(repo)] {
            XCTAssertFalse(ActionConfirmation.make(for: action).isDestructive, "\(action)")
        }
    }

    func testTheInlineCleanupReviewIsNotTheReturnKeyAndEscapeCancels() throws {
        let view = try body(of: "CleanupReviewView", in: "Cleanup/CleanupView.swift")
        XCTAssertFalse(view.contains(".defaultAction"), "Return must not delete a worktree")
        XCTAssertTrue(view.contains("Button(\"Cancel\") { onCancel() }.keyboardShortcut(.cancelAction)"))
    }
}
