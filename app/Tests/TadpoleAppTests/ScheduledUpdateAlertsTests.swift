import XCTest
import TadpoleCore

/// Swift audit C5 (W2): a daily update check's alert is not left behind other apps. Sparkle is never constructed here (it
/// would talk to the real update address); the decisions are `ScheduledUpdateAlerts`, and a source check keeps the Sparkle
/// file from going back to a driver with no delegate.
@MainActor
final class ScheduledUpdateAlertsTests: XCTestCase {
    private func make() -> (ScheduledUpdateAlerts, () -> Int) {
        var forward = 0
        return (ScheduledUpdateAlerts(bringForward: { forward += 1 }), { forward })
    }

    func testAScheduledAlertSparkleShowsBringsTheAppForwardFirst() {
        let (alerts, forward) = make()
        alerts.willShow(sparkleShows: true, userInitiated: false)
        XCTAssertEqual(forward(), 1)
    }

    func testACheckThePersonStartedNeedsNothing() {
        let (alerts, forward) = make()
        alerts.willShow(sparkleShows: true, userInitiated: true)
        XCTAssertEqual(forward(), 0, "the app is in front already")
    }

    func testAnUpdateSomeoneElseShowsDoesNotMoveTheApp() {
        let (alerts, forward) = make()
        alerts.willShow(sparkleShows: false, userInitiated: false)
        XCTAssertEqual(forward(), 0)
    }

    /// Owner decisions 9 and 11 (2026-12-17, #909): a daily check opens nothing by itself; the sidebar footer and the menu bar
    /// dot say an update is waiting (`UpdateStatusModelTests` checks that a found update reaches them). Deliberately changed
    /// from "Sparkle always shows the alert".
    func testGentleRemindersAreDeclaredAndAScheduledUpdateOpensNoWindow() {
        let (alerts, forward) = make()
        XCTAssertTrue(alerts.supportsGentleReminders, "without it Sparkle shows its own alert for a daily check")
        XCTAssertFalse(alerts.sparkleShouldShowScheduledUpdate(inImmediateFocus: true))
        XCTAssertFalse(alerts.sparkleShouldShowScheduledUpdate(inImmediateFocus: false), "the footer and the menu bar dot say so instead")
        alerts.willShow(sparkleShows: false, userInitiated: false)
        XCTAssertEqual(forward(), 0, "nothing comes forward for a daily check")
    }

    /// The Sparkle file builds the standard driver with the delegate, and keeps it alive (Sparkle holds it weakly).
    func testTheSparkleFileGivesTheStandardDriverItsDelegate() throws {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/App/SparkleUpdateChecker.swift")
        let text = try String(contentsOf: url, encoding: .utf8)
        XCTAssertFalse(text.contains("SPUStandardUserDriver(hostBundle: bundle, delegate: nil)"), "no delegate: alerts open behind other apps")
        XCTAssertTrue(text.contains("SPUStandardUserDriver(hostBundle: bundle, delegate: alerts)"))
        XCTAssertTrue(text.contains("keepAlive: [driver, delegate, alerts]"))
        XCTAssertTrue(text.contains("supportsGentleScheduledUpdateReminders"))
    }
}
