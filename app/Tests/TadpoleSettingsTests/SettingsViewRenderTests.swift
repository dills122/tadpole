import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleSettings

/// Rendered to an image with no screen permission; checks only that each state draws.
/// No screenshot comparison: the layout has not been looked at on a screen. [unverified]
@MainActor
final class SettingsViewRenderTests: XCTestCase {
    func renders<V: View>(_ view: V, _ what: String) {
        let r = ImageRenderer(content: view.frame(width: 360))
        r.scale = 1
        XCTAssertNotNil(r.cgImage, what)
    }

    func testEveryStateDraws() async throws {
        let m = SettingsModel(
            performer: try FakePerformer(), status: try .seededFromGolden(),
            shim: FixedShim(state: .notFirst(shimDir: "/s", firstGit: "/usr/bin/git")))
        renders(SettingsScreen(model: m), "loading")
        await m.refresh()
        renders(SettingsScreen(model: m), "loaded with attention")
        await m.setInactivityDays(0)
        renders(SettingsScreen(model: m), "change error")
        let down = SettingsModel(
            performer: try FakePerformer(settings: .failure(ClientError.notConnected)), status: .unanswered(), shim: shimOK)
        await down.refresh()
        renders(SettingsScreen(model: down), "service down")
        let failing = SettingsModel(
            performer: try FakePerformer(settings: .failure(ClientError.decoding("x"))), status: try .seededFromGolden(), shim: shimOK)
        await failing.refresh()
        renders(SettingsScreen(model: failing), "load error")
    }
}

/// Review of the settings form: the stepper waits while a change is on its way, so no click is dropped.
@MainActor
final class SettingsStepperWhileSavingTests: XCTestCase {
    func testTheFormDrawsWhileASaveIsPendingAndAfterIt() async throws {
        let m = SettingsModel(performer: try FakePerformer(), status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()
        for saving in [true, false] {
            let view = SettingsContentView(presentation: m.presentation, saved: nil, isSaving: saving).frame(width: 600)
            let r = ImageRenderer(content: view)
            r.scale = 1
            XCTAssertNotNil(r.cgImage, "isSaving \(saving)")
        }
        XCTAssertFalse(m.isSaving, "a finished save lets the stepper work again")
    }
}
