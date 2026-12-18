import Foundation
import XCTest
import TadpoleCore

/// swift-audit C1 item A6. The inline confirmations are gone (both screens use a sheet), so the rule "Return never
/// confirms a destructive step, Escape cancels" is held by the sheet specs (`DialogSheetSpecTests`,
/// `CleanupSheetSpecTests`). What stays here is which repository action counts as destructive.
final class InlineConfirmationKeysTests: XCTestCase {
    func testOnlyRemovingARepositoryIsDestructive() {
        let repo = RepoRef(id: "repo_a", name: "api", path: "/work/api", worktreeCount: 2)
        XCTAssertTrue(ActionConfirmation.make(for: .remove(repo)).isDestructive)
        for action in [RepoAction.enroll(path: "/work/api", picked: false), .pause(repo), .resume(repo)] {
            XCTAssertFalse(ActionConfirmation.make(for: action).isDestructive, "\(action)")
        }
    }
}
