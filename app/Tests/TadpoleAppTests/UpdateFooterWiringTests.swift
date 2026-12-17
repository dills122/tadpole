import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import TadpoleTestSupport
@testable import TadpoleApp

/// The update client the window tests use: no Sparkle, no network.
@MainActor
private final class OfflineUpdater: UpdateChecking {
    var isAvailable = true
    var dailyCheckEnabled = false
    var lastCheckDate: Date?
    private(set) var checks = 0
    func setDailyCheck(_ on: Bool) {}
    func checkNow() { checks += 1 }
}

/// The update footer in the app (owner decisions 9 to 13, 2026-12-17, #909): Sparkle's events reach the one status model, the
/// menu bar icon gets its dot and its spoken words, and the window draws the footer at both window sizes.
@MainActor
final class UpdateFooterWiringTests: XCTestCase {
    private func model(updater: OfflineUpdater = OfflineUpdater(), finishing: UpdateFinishing = NoUpdateFinishing(),
                       events: UpdateEventRelay = UpdateEventRelay()) -> AppModel {
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-upd-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let about = AboutSource(appVersion: "0.1.0-alpha.4", installedVersion: { nil }, opener: NoLinkOpener(), updater: updater,
                                events: events, finishing: finishing)
        return AppModel(client: client, registrar: NoLaunchd(), aboutSource: about)
    }

    func testSparklesEventsReachTheAppsOneStatusModel() async {
        let events = UpdateEventRelay()
        let m = model(events: events)
        XCTAssertEqual(m.updateStatus.state, .upToDate(version: "0.1.0-alpha.4", lastChecked: nil), "Check for Updates until a check ran")
        events.send(.found(version: "0.1.0-alpha.5", stage: .notDownloaded))
        XCTAssertEqual(m.updateStatus.state, .available(version: "0.1.0-alpha.5"))
        XCTAssertTrue(m.updateStatus.presentation.menuBarDot)
        await m.stop()
    }

    func testAHeldRelaunchIsNamedFromTheQuitGuard() async {
        let guardian = WorkGuard()
        let events = UpdateEventRelay()
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-upd-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let about = AboutSource(appVersion: "4", installedVersion: { nil }, opener: NoLinkOpener(), updater: OfflineUpdater(), events: events)
        let m = AppModel(client: client, registrar: NoLaunchd(), aboutSource: about, workGuard: guardian)
        events.send(.found(version: "5", stage: .downloaded))
        XCTAssertEqual(m.updateStatus.state, .readyToRelaunch(version: "5", heldBy: nil))
        guardian.update = .heldForWork
        XCTAssertEqual(m.updateStatus.state, .readyToRelaunch(version: "5", heldBy: UpdateStatusModel.heldByWork))
        XCTAssertEqual(m.updateStatus.presentation.help, "Updates after the current work finishes")
        await m.stop()
    }

    func testTheMenuBarSaysTheUpdateFirst() {
        XCTAssertEqual(MenuBarStatus.value(connection: .idle, attention: 0, busy: false, update: "Update available"),
                       "Update available; service is not connected")
        XCTAssertEqual(MenuBarStatus.value(connection: .idle, attention: 0, busy: false), "Service is not connected", "unchanged without one")
    }

    func testTheDottedIconIsTheSameSizeAndStillATemplate() throws {
        let plain = try XCTUnwrap(BrandImages.menuBarTemplate())
        let dotted = try XCTUnwrap(BrandImages.menuBarTemplateWithDot())
        XCTAssertEqual(dotted.size, plain.size, "the icon does not change size")
        XCTAssertTrue(dotted.isTemplate, "the system still tints it for light, dark and highlighted menu bars")
        XCTAssertEqual(dotted.accessibilityDescription, "Tadpole, update available")
    }

    /// The window lays out and draws with the footer in each look (quiet, accent card, amber card, red card), at the default
    /// and the minimum size, light and dark. A smoke test: offscreen capture does not paint the sidebar (see
    /// `MainWindowRenderTests`), so the footer's pictures come from `UpdateFooterRenderTests`. [unverified on a real Mac]
    func testTheWindowDrawsTheFooterInEachLook() async throws {
        let finishing = ScriptedUpdateFinishing()
        let events = UpdateEventRelay()
        let m = model(finishing: finishing, events: events)
        let looks: [(String, () -> Void)] = [
            ("S1", { }),
            ("S4", { events.send(.found(version: "0.1.0-alpha.5", stage: .notDownloaded)) }),
            ("S10", { finishing.phase = .needsAttention(UpdateAttention(kind: .changedOutsideTadpole)) }),
            ("S12", { finishing.phase = .failedStuck(reason: "The new service didn't answer.", old: "0.1.0-alpha.4") }),
        ]
        for (name, apply) in looks {
            apply()
            for size in [CGSize(width: 1100, height: 680), CGSize(width: 860, height: 540)] {
                for dark in [false, true] {
                    let host = NSHostingView(rootView: MainWindowView(model: m))
                    let window = NSWindow(contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled, .resizable],
                                          backing: .buffered, defer: false)
                    window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                    window.contentView = host
                    window.setContentSize(size)
                    host.frame = CGRect(origin: .zero, size: size)
                    host.layoutSubtreeIfNeeded()
                    window.displayIfNeeded()
                    let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                    host.cacheDisplay(in: host.bounds, to: rep)
                    XCTAssertEqual(rep.size.width, size.width, "\(name) \(size) \(dark)")
                }
            }
        }
        await m.stop()
    }
}
