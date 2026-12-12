import AppKit
import XCTest
@testable import TadpoleApp

/// swift-audit B3 (WO): the observer's notification blocks must not keep a window alive. The window below is hosted
/// offscreen and never ordered front: nothing appears on any display.
@MainActor
final class WindowObserverLifetimeTests: XCTestCase {
    func testAWindowReleasedWithoutDetachingTheViewIsNotKeptAliveByItsObservers() {
        let lifecycle = WindowLifecycle(activation: FakeActivation())
        lifecycle.noteOpenRequested()
        weak var released: NSWindow?
        autoreleasepool {
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 120, height: 80), styleMask: [.titled], backing: .buffered,
                defer: true)
            window.isReleasedWhenClosed = false
            let view = WindowObserver.TrackingView()
            view.lifecycle = lifecycle
            window.contentView = view  // the view moves to the window: it starts to observe
            released = window
        }
        XCTAssertNil(released, "an observer block still holds the window")
    }

    func testTheNotificationsStillReachTheLifecycleWhileTheWindowLives() {
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake)
        lifecycle.noteOpenRequested()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 120, height: 80), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let view = WindowObserver.TrackingView()
        view.lifecycle = lifecycle
        window.contentView = view
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        NotificationCenter.default.post(name: NSWindow.willCloseNotification, object: window)
        XCTAssertEqual(lifecycle.openWindowCount, 0)
        XCTAssertEqual(fake.events.last, "accessory")
    }
}
