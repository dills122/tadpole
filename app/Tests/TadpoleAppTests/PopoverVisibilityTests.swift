import AppKit
import XCTest
import TadpoleTestSupport
@testable import TadpoleApp

/// Issue #929: the probe that tells `AppModel` when the menu bar popover is on screen. It reports each change once, says
/// closed for a panel that is not on screen, and is freed with its view (checklist 6.6). Nothing here shows a window: the
/// one used is never ordered in.
@MainActor
final class PopoverVisibilityTests: XCTestCase {
    final class Reports {
        var values: [Bool] = []
    }

    private func hiddenWindow() -> NSWindow {
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.borderless], backing: .buffered,
            defer: true)
        window.isReleasedWhenClosed = false
        return window
    }

    func testAPanelThatIsNotOnScreenIsReportedClosedOnce() async {
        let reports = Reports()
        let probe = PopoverVisibilityReader.Probe { reports.values.append($0) }
        let window = hiddenWindow()
        window.contentView?.addSubview(probe)
        await Wait.until("the first report") { !reports.values.isEmpty }
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reports.values, [false], "a hidden panel is closed, and the same state is reported once")
        probe.removeFromSuperview()
    }

    func testEachChangeIsReportedOnce() async {
        let reports = Reports()
        let probe = PopoverVisibilityReader.Probe { reports.values.append($0) }
        probe.report(true)
        probe.report(true)
        probe.report(false)
        probe.report(false)
        probe.report(true)
        await Wait.until("three reports") { reports.values.count == 3 }
        for _ in 0..<50 { await Task.yield() }
        XCTAssertEqual(reports.values, [true, false, true])
    }

    func testTheProbeIsFreedWithItsView() async {
        let window = hiddenWindow()
        await assertFreed(
            "PopoverVisibilityReader.Probe",
            build: {
                let probe = PopoverVisibilityReader.Probe { _ in }
                window.contentView?.addSubview(probe)
                return probe
            },
            use: { probe in
                probe.removeFromSuperview()
                await Task.yield()
            })
    }
}
