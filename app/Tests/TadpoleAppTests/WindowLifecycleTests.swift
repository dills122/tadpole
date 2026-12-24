import AppKit
import XCTest
@testable import TadpoleApp

/// The Dock icon and the window's life (docs/design/app-ui.md 4.11, owner decision section 6 item 1):
/// `.regular` while a Tadpole window is open, `.accessory` again when the last one closes.
@MainActor
final class FakeActivation: ActivationControlling {
    private(set) var events: [String] = []
    func setRegular() { events.append("regular") }
    func setAccessory() { events.append("accessory") }
    func activate() { events.append("activate") }
    func record(_ e: String) { events.append(e) }
}

@MainActor
final class WindowLifecycleTests: XCTestCase {
    private func make(grace: Duration = .seconds(2), now: @escaping @MainActor () -> ContinuousClock.Instant = { .now })
        -> (WindowLifecycle, FakeActivation) {
        let fake = FakeActivation()
        return (WindowLifecycle(activation: fake, launchGrace: grace, now: now), fake)
    }

    func testTheWindowLogSaysWhatHappenedInFixedWords() {
        XCTAssertEqual(WindowLogEntry.counted(open: 1).text, "counted a window, open 1")
        XCTAssertEqual(WindowLogEntry.closed(wasCounted: false, open: 0).text, "closed an uncounted window, open 0")
        XCTAssertEqual(WindowLogEntry.policy(regular: false, accepted: false).text, "activation policy accessory refused")
    }

    func testPresentingSwitchesToRegularThenOpensThenActivates() async {
        let (lifecycle, fake) = make()
        await lifecycle.present(delay: .zero) { fake.record("open") }
        XCTAssertEqual(fake.events, ["regular", "open", "activate"])
    }

    // MARK: swift-audit B3 (O): a window shown by the fallback present is counted when it closes

    func testAWindowOnlyThePresentCallShowedStillEndsTheDockIconWhenItCloses() async {
        let fake = FakeActivation()
        var visible: [Bool] = []
        let lifecycle = WindowLifecycle(activation: fake, visibilityChanged: { visible.append($0) })
        await lifecycle.present(delay: .zero) {}
        XCTAssertEqual(visible, [true])
        // AppKit told nobody this window appeared (the fallback case), but it does tell when it closes.
        lifecycle.windowClosed(NSWindow())
        XCTAssertEqual(visible, [true, false])
        XCTAssertEqual(fake.events.last, "accessory")
    }

    func testACloseOfAnUnknownWindowIsStillIgnoredWhileACountedOneIsOpen() async {
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake)
        await lifecycle.present(delay: .zero) {}
        let counted = NSWindow()
        XCTAssertTrue(lifecycle.windowAppeared(counted))
        lifecycle.windowClosed(NSWindow())
        XCTAssertFalse(fake.events.contains("accessory"), "the counted window is still open")
        lifecycle.windowClosed(counted)
        XCTAssertEqual(fake.events.last, "accessory")
    }

    func testACloseWithNoPresentAndNoCountedWindowChangesNothing() {
        let (lifecycle, fake) = make()
        lifecycle.windowClosed(NSWindow())
        XCTAssertEqual(fake.events, [])
    }

    func testTheLastWindowClosingRestoresAccessory() {
        let (lifecycle, fake) = make()
        let a = NSWindow(), b = NSWindow()
        lifecycle.noteOpenRequested()
        XCTAssertTrue(lifecycle.windowAppeared(a))
        XCTAssertTrue(lifecycle.windowAppeared(b))
        XCTAssertEqual(lifecycle.openWindowCount, 2)
        lifecycle.windowClosed(a)
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        XCTAssertFalse(fake.events.contains("accessory"), "one Tadpole window is still open")
        lifecycle.windowClosed(b)
        XCTAssertEqual(fake.events.last, "accessory")
        XCTAssertEqual(lifecycle.openWindowCount, 0)
    }

    func testTheSameWindowOpenedAndClosedTwiceSwitchesTheDockIconBothTimes() {
        let (lifecycle, fake) = make()
        let w = NSWindow()
        lifecycle.noteOpenRequested()
        for _ in 0..<2 {
            XCTAssertTrue(lifecycle.windowAppeared(w))
            XCTAssertTrue(lifecycle.windowAppeared(w), "becoming key again is harmless")
            lifecycle.windowClosed(w)
        }
        XCTAssertEqual(fake.events, ["regular", "accessory", "regular", "accessory"])
    }

    func testAppearingKeepsTheDockIconWhileOpen() {
        let (lifecycle, fake) = make()
        lifecycle.noteOpenRequested()
        _ = lifecycle.windowAppeared(NSWindow())
        XCTAssertEqual(fake.events, ["regular"])
    }

    func testClosingAWindowThatNeverRegisteredChangesNothing() {
        let (lifecycle, fake) = make()
        lifecycle.windowClosed(NSWindow())
        XCTAssertEqual(fake.events, [])
    }

    func testAWindowTheSystemOpensAtLaunchWithoutARequestIsSuppressed() {
        // macOS 14 presents a Window scene at launch; the first-launch rule says only when no
        // repository is enrolled, so an unrequested window in the launch grace is closed.
        let (lifecycle, fake) = make()
        let w = NSWindow()
        XCTAssertFalse(lifecycle.windowAppeared(w))
        XCTAssertEqual(lifecycle.openWindowCount, 0)
        XCTAssertEqual(fake.events, [], "no Dock icon for a window that is closed at once")
        lifecycle.windowClosed(w)
        XCTAssertEqual(fake.events, [])
    }

    func testARequestedWindowIsNeverSuppressed() async {
        let (lifecycle, fake) = make()
        await lifecycle.present(delay: .zero) {}
        XCTAssertTrue(lifecycle.windowAppeared(NSWindow()))
        XCTAssertEqual(fake.events.first, "regular")
    }

    func testAWindowAfterTheLaunchGraceIsAllowed() {
        // A person reopening it from the Window menu long after launch.
        var clock = ContinuousClock.now
        let (lifecycle, _) = make(grace: .seconds(2), now: { clock })
        clock = clock.advanced(by: .seconds(3))
        XCTAssertTrue(lifecycle.windowAppeared(NSWindow()))
    }

    func testPopoverDismissalOnlyTargetsTheMenuBarPanel() {
        let panel = NSPanel()
        let normal = NSWindow()
        XCTAssertTrue(PopoverDismisser.shouldDismiss(panel, isTadpoleWindow: false))
        XCTAssertFalse(PopoverDismisser.shouldDismiss(panel, isTadpoleWindow: true), "never the main window")
        XCTAssertFalse(PopoverDismisser.shouldDismiss(normal, isTadpoleWindow: false), "not a panel")
        XCTAssertFalse(PopoverDismisser.shouldDismiss(nil, isTadpoleWindow: false))
    }

    func testShowSetsTheSectionBeforeTheWindowOpens() async {
        let (lifecycle, fake) = make()
        let model = makeWindowTestModel()
        await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: .attention, popover: nil, delay: .zero) {
            // The window must already know where to land when it appears.
            fake.record("open at \(model.section.rawValue)")
        }
        XCTAssertEqual(fake.events, ["regular", "open at attention", "activate"])
        await model.stop()
    }

    func testShowWithoutASectionKeepsTheCurrentOne() async {
        let (lifecycle, fake) = make()
        let model = makeWindowTestModel()
        await model.open(section: .launcherCoverage)
        await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: nil, popover: nil, delay: .zero) { fake.record("open") }
        XCTAssertEqual(model.section, .launcherCoverage)
        await model.stop()
    }
}
