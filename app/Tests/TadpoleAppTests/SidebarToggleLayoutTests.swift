import AppKit
import SwiftUI
import XCTest
@testable import TadpoleApp

/// The main window's sidebar shows and hides without moving anything else (FIX-SIDEBAR-ANIM, #675, #677).
///
/// The owner saw the reopen slide jump and a button flash to the right of Refresh and + while it ran. Offscreen, the
/// sidebar's split view item with its default collapse behaviour resized the whole split view when the sidebar came
/// back: an 860 pt window grew by the sidebar's width, and the toolbar's trailing items moved past the old edge
/// [measured offscreen]. The same split-view growth during the animation squeezes the toolbar on a real screen (Apple
/// forum thread 857874) [external, unverified here]. These tests host the real `MainWindowView` with its toolbar in a
/// window that is never shown, then hide and show the sidebar. AppKit's animation does not tick without a display, so
/// they check the end states and a hand-stepped slide, never timing.
@MainActor
final class SidebarToggleLayoutTests: XCTestCase {
    private final class Hosted {
        let window: NSWindow
        let controller: NSHostingController<MainWindowView>

        init(_ model: AppModel, width: CGFloat) {
            controller = NSHostingController(rootView: MainWindowView(model: model))
            // The app's `Window` scene bridges the SwiftUI toolbar into the window; a bare hosting controller does it
            // only when asked.
            controller.sceneBridgingOptions = [.toolbars, .title]
            window = NSWindow(
                contentRect: CGRect(x: 0, y: 0, width: width, height: MainWindowMetrics.defaultHeight),
                styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentViewController = controller
            window.setContentSize(CGSize(width: width, height: MainWindowMetrics.defaultHeight))
            settle()
        }

        func settle() {
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
            window.contentView?.superview?.layoutSubtreeIfNeeded()
        }

        private func views(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(views) }
        private var all: [NSView] { window.contentView?.superview.map(views) ?? [] }

        var splitView: NSSplitView? { all.lazy.compactMap { $0 as? NSSplitView }.first }
        var sidebarItem: NSSplitViewItem? {
            (splitView?.delegate as? NSSplitViewController)?.splitViewItems.first { $0.behavior == .sidebar }
        }

        /// The right edge of the right-most toolbar item, in window coordinates.
        var toolbarTrailingEdge: CGFloat {
            all.filter { String(describing: type(of: $0)) == "NSToolbarItemViewer" && !$0.isHiddenOrHasHiddenAncestor }
                .map { $0.convert($0.bounds, to: nil).maxX }.max() ?? 0
        }

        /// The toolbar's "more items" (») button is on screen: some item did not fit.
        var toolbarOverflowShows: Bool {
            all.contains {
                String(describing: type(of: $0)) == "NSToolbarClippedItemsIndicatorViewer"
                    && !$0.isHiddenOrHasHiddenAncestor && $0.alphaValue > 0
            }
        }

        var visibleToolbarItems: [String] { window.toolbar?.visibleItems?.map { $0.itemIdentifier.rawValue } ?? [] }
        var sidebarToggles: Int {
            window.toolbar?.items.filter { $0.itemIdentifier.rawValue.localizedCaseInsensitiveContains("sidebar") }.count ?? 0
        }

        func close() { window.contentViewController = nil }
    }

    private func host(width: CGFloat) async -> (AppModel, Hosted) {
        let model = makeWindowTestModel(emptyRepos: false)
        await model.open(section: .overview)
        return (model, Hosted(model, width: width))
    }

    /// The width of the window, the split view and where the toolbar ends, after each step.
    private func assertNothingMoved(_ h: Hosted, width: CGFloat, _ step: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(h.window.frame.width, width, "\(step): the window changed width", file: file, line: line)
        XCTAssertEqual(h.splitView?.frame.width, width, "\(step): the split view is not the window's width", file: file, line: line)
        XCTAssertLessThanOrEqual(h.toolbarTrailingEdge, width, "\(step): a toolbar item sits past the window's edge", file: file, line: line)
        XCTAssertFalse(h.toolbarOverflowShows, "\(step): the toolbar shows its » button", file: file, line: line)
    }

    /// The window's own sidebar button collapses the sidebar's split view item; the window keeps its width either way,
    /// at the minimum and the default size.
    func testShowingTheSidebarAgainKeepsTheWindowAndToolbarWhereTheyWere() async {
        for width in [MainWindowMetrics.minWidth, 960, MainWindowMetrics.defaultWidth] {
            let (model, h) = await host(width: width)
            guard let item = h.sidebarItem else { return XCTFail("\(width): no sidebar split view item") }
            assertNothingMoved(h, width: width, "\(width) start")
            item.isCollapsed = true
            h.settle()
            assertNothingMoved(h, width: width, "\(width) hidden")
            item.isCollapsed = false
            h.settle()
            assertNothingMoved(h, width: width, "\(width) shown again")
            h.close()
            await model.stop()
        }
    }

    /// The View menu's Show/Hide Sidebar goes through the model; the split view follows it without resizing.
    func testTheMenuTogglePathKeepsTheWindowWidth() async {
        let width = MainWindowMetrics.minWidth
        let (model, h) = await host(width: width)
        model.sidebar.toggle()
        h.settle()
        XCTAssertEqual(h.sidebarItem?.isCollapsed, true)
        assertNothingMoved(h, width: width, "menu hide")
        model.sidebar.toggle()
        h.settle()
        XCTAssertEqual(h.sidebarItem?.isCollapsed, false)
        assertNothingMoved(h, width: width, "menu show")
        h.close()
        await model.stop()
    }

    /// A slide stepped by hand, 15 frames each way, like the animation: the window never changes width and the room
    /// left beside the sidebar only grows while it closes and only shrinks while it opens (no jump back).
    func testASteppedSlideMovesTheDetailOneWay() async {
        let width = MainWindowMetrics.minWidth
        let (model, h) = await host(width: width)
        guard let split = h.splitView, let sidebar = split.arrangedSubviews.first else { return XCTFail("no split view") }
        let start = sidebar.frame.width
        func room() -> CGFloat { split.frame.width - (sidebar.isHidden ? 0 : sidebar.frame.width) }
        var rooms: [CGFloat] = [room()]
        for i in 1...15 {
            split.setPosition(start - CGFloat(i) * start / 15, ofDividerAt: 0)
            h.settle()
            assertNothingMoved(h, width: width, "closing frame \(i)")
            rooms.append(room())
        }
        XCTAssertEqual(rooms, rooms.sorted(), "the detail's room shrank while the sidebar closed: \(rooms)")
        rooms = [room()]
        for i in 1...15 {
            split.setPosition(CGFloat(i) * start / 15, ofDividerAt: 0)
            h.settle()
            assertNothingMoved(h, width: width, "opening frame \(i)")
            rooms.append(room())
        }
        XCTAssertEqual(rooms, rooms.sorted(by: >), "the detail's room grew while the sidebar opened: \(rooms)")
        h.close()
        await model.stop()
    }

    /// One sidebar button, the system's, in both states, and the toolbar shows the same items before and after: our
    /// toolbar adds no toggle of its own and nothing appears only while the sidebar is hidden.
    func testTheToolbarHasOneSidebarButtonAndTheSameItemsInBothStates() async {
        let (model, h) = await host(width: MainWindowMetrics.defaultWidth)
        guard let item = h.sidebarItem else { return XCTFail("no sidebar split view item") }
        let before = h.visibleToolbarItems
        XCTAssertEqual(h.sidebarToggles, 1, "toolbar items: \(h.window.toolbar?.items.map { $0.itemIdentifier.rawValue } ?? [])")
        item.isCollapsed = true
        h.settle()
        XCTAssertEqual(h.sidebarToggles, 1)
        XCTAssertEqual(h.visibleToolbarItems, before, "an item appeared or went away with the sidebar hidden")
        item.isCollapsed = false
        h.settle()
        XCTAssertEqual(h.visibleToolbarItems, before)
        h.close()
        await model.stop()
    }
}
