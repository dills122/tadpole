import XCTest
@testable import TadpoleCore

/// Checkouts with no branch at one commit are told apart by their folders (#973, #986).
final class DetachedFoldersTests: XCTestCase {
    func testOnlyAsManyFoldersAsTellThemApart() {
        let endings = DetachedFolders.endings([
            (id: "1", commit: "abc", path: "/w/a/repo"),
            (id: "2", commit: "abc", path: "/w/b/repo"),
            (id: "3", commit: "def", path: "/w/c/repo"),
        ])
        XCTAssertEqual(endings, ["1": "a/repo", "2": "b/repo", "3": "repo"], "another commit already tells the third apart")
    }

    func testAWholePathThatStillEndsAnotherIsShownFromTheRoot() {
        let endings = DetachedFolders.endings([
            (id: "1", commit: "abc", path: "/x/repo"),
            (id: "2", commit: "abc", path: "/w/x/repo"),
        ])
        XCTAssertEqual(endings, ["1": "/x/repo", "2": "w/x/repo"])
    }
}
