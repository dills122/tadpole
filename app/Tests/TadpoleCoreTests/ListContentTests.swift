import XCTest
@testable import TadpoleCore

/// The rule Space and Worktrees each carried a copy of, now in one place (swift-arch WP2, step 1: a pure move).
final class ListContentTests: XCTestCase {
    func testEveryCombinationOfTheThreeFacts() {
        // hasLoaded, loadError, isEmpty -> content
        let table: [(Bool, String?, Bool, ListContent)] = [
            (false, nil, false, .loading),
            (false, nil, true, .loading),
            (false, "down", false, .failed("down")),
            (false, "down", true, .failed("down")),
            (true, nil, false, .rows),
            (true, nil, true, .empty),
            (true, "down", false, .rows),
            (true, "down", true, .empty),
        ]
        XCTAssertEqual(table.count, 8)
        for (hasLoaded, error, isEmpty, expected) in table {
            XCTAssertEqual(
                ListContent.classify(hasLoaded: hasLoaded, loadError: error, isEmpty: isEmpty), expected,
                "hasLoaded \(hasLoaded), loadError \(error ?? "nil"), isEmpty \(isEmpty)")
        }
    }

    func testTheRefreshBannerIsOnlyForAListAlreadyOnScreen() {
        XCTAssertFalse(ListContent.showsRefreshBanner(hasLoaded: false, loadError: "down"))
        XCTAssertTrue(ListContent.showsRefreshBanner(hasLoaded: true, loadError: "down"))
        XCTAssertFalse(ListContent.showsRefreshBanner(hasLoaded: true, loadError: nil))
    }
}
