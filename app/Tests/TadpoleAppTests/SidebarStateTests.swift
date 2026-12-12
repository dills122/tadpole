import SwiftUI
import XCTest
@testable import TadpoleApp

/// #379: the View menu's Show Sidebar / Hide Sidebar item is built from this state, so the title and the
/// window's column stay in step.
@MainActor
final class SidebarStateTests: XCTestCase {
    func testTheSidebarStartsShownAndTheMenuOffersToHideIt() {
        let s = SidebarState()
        XCTAssertTrue(s.isVisible)
        XCTAssertEqual(s.menuTitle, "Hide Sidebar")
        XCTAssertEqual(s.columnVisibility, .all)
    }

    func testToggleHidesThenShowsAndTheTitleFollows() {
        let s = SidebarState()
        s.toggle()
        XCTAssertFalse(s.isVisible)
        XCTAssertEqual(s.menuTitle, "Show Sidebar")
        XCTAssertEqual(s.columnVisibility, .detailOnly)
        s.toggle()
        XCTAssertTrue(s.isVisible)
        XCTAssertEqual(s.menuTitle, "Hide Sidebar")
    }

    func testDraggingTheSidebarShutUpdatesTheState() {
        let s = SidebarState()
        s.columnVisibility = .detailOnly
        XCTAssertFalse(s.isVisible)
        s.columnVisibility = .all
        XCTAssertTrue(s.isVisible)
    }

    func testTheMainWindowOwnsOneSharedState() {
        let model = makeWindowTestModel()
        model.sidebar.toggle()
        XCTAssertFalse(model.sidebar.isVisible)
    }
    func testSidebarAnimationRespectsReducedMotion() {
        XCTAssertNil(SidebarState.animation(reduceMotion: true))
        XCTAssertNotNil(SidebarState.animation(reduceMotion: false))
    }

}
