import XCTest
@testable import TreepoolEnroll

final class RemovalGuideTests: XCTestCase {
    func testThreeKindsAndExactlyOneDeletesFiles() {
        XCTAssertEqual(RemovalGuide.all.map(\.kind), [.disable, .removeFromApp, .removeWorktree])
        XCTAssertEqual(RemovalGuide.all.filter(\.deletesFiles).map(\.kind), [.removeWorktree])
    }

    func testTheWordsAgreeWithTheFlag() {
        for c in RemovalGuide.all where !c.deletesFiles {
            XCTAssertTrue(c.files.hasPrefix("No file"), c.title)
        }
        let rw = RemovalGuide.choice(.removeWorktree)
        XCTAssertTrue(rw.files.contains("deleted"))
        XCTAssertTrue(rw.files.contains("never committed are lost"))
        XCTAssertTrue(rw.undo.hasPrefix("Cannot be undone"))
        XCTAssertTrue(RemovalGuide.choice(.removeFromApp).undo.contains("Enroll"))
        XCTAssertTrue(RemovalGuide.choice(.disable).undo.contains("Resume"))
    }

    func testAlternativesExcludeTheOneShown() {
        XCTAssertEqual(RemovalGuide.alternatives(to: .disable).map(\.kind), [.removeFromApp, .removeWorktree])
        XCTAssertFalse(RemovalGuide.alternatives(to: .removeWorktree).contains { $0.kind == .removeWorktree })
    }
}
