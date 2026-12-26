import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleSettings

/// #975: what Settings says when the login item cannot be turned on. Static parts only: no login item is built or changed.
final class LoginItemGuidanceTests: XCTestCase {
    private var home: URL!

    override func setUpWithError() throws {
        home = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-guidance-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: home.appendingPathComponent(".tadpole"), withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: home) }

    private func reason(runningFromApp: Bool) throws -> String {
        let state = CLILoginItem.state(home: home.path, bundleExists: false, runningFromApp: runningFromApp)
        guard case .unavailable(let why) = state else {
            XCTFail("expected unavailable, got \(state)")
            return ""
        }
        return why
    }

    private func recordApp(at appPath: String) throws {
        try Data(#"{"schema":1,"app_path":"\#(appPath)"}"#.utf8).write(to: home.appendingPathComponent(".tadpole/install.json"))
    }

    func testASignedOrBuiltBundleIsAnAppAndABareProgramIsNot() {
        XCTAssertTrue(CLILoginItem.isAppBundle(URL(fileURLWithPath: "/Applications/Tadpole.app")))
        XCTAssertTrue(CLILoginItem.isAppBundle(URL(fileURLWithPath: "/tmp/dist/Tadpole.app", isDirectory: true)))
        XCTAssertFalse(CLILoginItem.isAppBundle(URL(fileURLWithPath: "/src/app/.build/debug", isDirectory: true)))
    }

    func testTheAppInAFreshHomeIsToldToRunSetUpNotABuildScript() throws {
        XCTAssertEqual(
            try reason(runningFromApp: true),
            "Start at login is not ready: Tadpole setup has not recorded where the app is. "
                + "Choose File > Set Up Tadpole… and finish setup, then come back to Settings.")
    }

    func testADevelopmentRunIsToldToOpenThePackagedApp() throws {
        XCTAssertEqual(
            try reason(runningFromApp: false),
            "Start at login opens Tadpole.app, and this copy of Tadpole is not running from one. Open Tadpole.app and turn it on there.")
    }

    func testAMissingRecordedAppNamesThePlaceAndAStepInTheApp() throws {
        try recordApp(at: "/Applications/Gone/Tadpole.app")
        for running in [true, false] {
            let why = try reason(runningFromApp: running)
            XCTAssertTrue(why.hasPrefix("There is no Tadpole.app at /Applications/Gone/Tadpole.app, the place Tadpole setup recorded"), why)
            XCTAssertTrue(why.contains("Set Up Tadpole…"), why)
            XCTAssertFalse(why.contains("`"), "no terminal command: \(why)")
        }
    }

    /// A message about a missing program may say where it looked, and nothing that needs that program.
    func testAMissingProgramIsNotNamedAsItsOwnFix() {
        for running in [true, false] {
            let said = CLILoginItem.missingProgramMessage(runningFromApp: running)
            XCTAssertEqual(said.components(separatedBy: "tadpole/bin/tadpole").count, 2, "named once, as not found: \(said)")
            XCTAssertFalse(said.contains("`"), "no command to run: \(said)")
            XCTAssertTrue(said.contains("File > Set Up Tadpole…"), said)
        }
        XCTAssertTrue(CLILoginItem.missingProgramMessage(runningFromApp: false).contains("Open Tadpole.app"))
    }

    func testAnAppThatIsThereCanBeTurnedOnHoweverTadpoleRuns() {
        for running in [true, false] {
            XCTAssertEqual(CLILoginItem.state(home: home.path, bundleExists: true, runningFromApp: running), .off)
        }
    }
}

/// #976: "none paused" is said only after the service has said so.
@MainActor
final class SettingsPausedKnowledgeTests: XCTestCase {
    private func model(_ performer: FakePerformer) throws -> SettingsModel {
        SettingsModel(performer: performer, status: .unanswered(), shim: shimOK)
    }

    private func assertNotKnown(_ presentation: SettingsPresentation, _ summary: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(presentation.pausedSummary, summary, file: file, line: line)
        XCTAssertFalse(presentation.pausedText.contains("No repository is paused"), presentation.pausedText, file: file, line: line)
        XCTAssertTrue(presentation.pausedRows.isEmpty, file: file, line: line)
    }

    func testBeforeTheFirstReadThePausedListIsLoadingNotEmpty() {
        assertNotKnown(.empty, "Loading")
    }

    func testAServiceThatIsAwayLeavesThePausedListNotKnown() async throws {
        let m = try model(try FakePerformer(settings: .failure(ClientError.notConnected)))
        await m.refresh()
        assertNotKnown(m.presentation, "Not known")
        XCTAssertEqual(m.presentation.pausedText, "Which repositories are paused is not known until the Tadpole service answers.")
    }

    func testAnyOtherFailedReadLeavesItNotKnownToo() async throws {
        let m = try model(try FakePerformer(repos: .failure(ClientError.decoding("x"))))
        await m.refresh()
        assertNotKnown(m.presentation, "Not known")
    }

    func testRecoveryShowsThePausedRepositoryAndALaterOutageKeepsIt() async throws {
        let p = try FakePerformer(settings: .failure(ClientError.notConnected))
        let m = try model(p)
        await m.refresh()
        p.settingsResult = .success(try golden("settings.get"))
        await m.refresh()
        XCTAssertEqual(m.presentation.pausedSummary, "1: renderer")
        p.settingsResult = .failure(ClientError.notConnected)
        await m.refresh()
        XCTAssertEqual(m.presentation.pausedSummary, "1: renderer", "the last answer stays, under the service-down banner")
    }

    func testAnAnswerWithNothingPausedIsConfirmedEmpty() async throws {
        let m = try model(try FakePerformer(repos: .success([])))
        await m.refresh()
        XCTAssertEqual(m.presentation.pausedSummary, "None")
        XCTAssertEqual(m.presentation.pausedText, "No repository is paused.")
    }
}

/// #977: an error about a change the service may have made goes away once a read shows it was made.
@MainActor
final class SettingsStaleErrorTests: XCTestCase {
    private func loaded(login: LoginItemControl = UnavailableLoginItem()) async throws -> (SettingsModel, StoredSettingsPerformer) {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK, login: login)
        await m.refresh()
        return (m, p)
    }

    func testATimedOutChangeThatAFreshReadShowsIsNoLongerAnError() async throws {
        for error: ClientError in [.timeout, .connectionLost, .decoding("x"), .replyTooLarge] {
            let (m, p) = try await loaded()
            p.fail(nextSet: error, applies: true)
            await m.setInactivityDays(45)
            XCTAssertNotNil(m.changeError, "\(error): said while nothing confirms it")
            await m.refresh()
            XCTAssertNil(m.changeError, "\(error)")
            XCTAssertEqual(m.saved, .inactivityDays, "\(error)")
            XCTAssertEqual(m.presentation.inactivityDays, 45, "\(error)")
        }
    }

    func testATimedOutMinimumAndModeAreConfirmedTheSameWay() async throws {
        let (m, p) = try await loaded()
        p.fail(nextSet: .timeout, applies: true)
        await m.setMinimum(volumeId: "vol_external", gigabytes: 70)
        await m.refresh()
        XCTAssertNil(m.changeError)
        XCTAssertEqual(m.saved, .minimum(volumeId: "vol_external"))
        p.fail(nextSet: .timeout, applies: true)
        await m.setLowSpaceMode(.decline)
        await m.refresh()
        XCTAssertNil(m.changeError)
        XCTAssertEqual(m.saved, .lowSpaceMode)
    }

    func testAChangeThatWasNotMadeKeepsItsErrorUntilTheServiceShowsIt() async throws {
        let (m, p) = try await loaded()
        p.fail(nextSet: .timeout, applies: false)
        await m.setInactivityDays(45)
        let said = m.changeError
        await m.refresh()
        XCTAssertEqual(m.changeError, said, "the read shows the old value: the error is true")
        XCTAssertNil(m.saved)
        p.changeOutsideTheApp(days: 45)  // the service finishes it late
        await m.refresh()
        XCTAssertNil(m.changeError)
    }

    func testAReadThatLandedWhileTheSaveWasStillWaitingConfirmsIt() async throws {
        let (m, p) = try await loaded()
        let gate = Gate()
        p.hold(nextSet: gate)
        p.fail(nextSet: .timeout, applies: true)
        let save = Task { await m.setInactivityDays(45) }
        await gate.reached()
        await m.refresh()  // the settings-changed event's read
        gate.open()
        await save.value
        XCTAssertNil(m.changeError)
        XCTAssertEqual(m.saved, .inactivityDays)
    }

    func testAReadAskedBeforeTheChangeDoesNotConfirmIt() async throws {
        let (m, p) = try await loaded()
        p.changeOutsideTheApp(days: 45)
        let gate = Gate()
        p.hold(nextRepos: gate)
        let calls = p.settingsCalls
        let older = Task { await m.refresh() }
        await Wait.until("the older read has the settings") { p.settingsCalls == calls + 1 }
        await gate.reached()
        p.changeOutsideTheApp(days: 30)
        p.fail(nextSet: .timeout, applies: false)
        await m.setInactivityDays(45)
        gate.open()
        await older.value
        XCTAssertNotNil(m.changeError, "that 45 was read before the change was asked for")
        await m.refresh()
        XCTAssertNotNil(m.changeError)
    }

    /// The service reads a volume listed twice by its last entry (`Policy::from_setting`), so the page does too.
    func testAVolumeListedTwiceIsReadByItsLastEntry() async throws {
        func listed(_ gigabytes: [Int]) throws -> Result<SettingsGetResult, Error> {
            .success(try golden("settings.get") { r in
                var app = r["app"] as! [String: Any]
                var low = app["low_space"] as! [String: Any]
                low["volume_minimums"] = gigabytes.map {
                    ["volume_id": "vol_internal", "minimum_free_bytes": $0 * SettingsPresentation.bytesPerGB] as [String: Any]
                }
                app["low_space"] = low
                r["app"] = app
            })
        }
        for (entries, effective) in [([70, 20], 20), ([20, 70], 70)] {
            let p = try FakePerformer(set: .failure(ClientError.timeout))
            let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
            await m.refresh()
            await m.setMinimum(volumeId: "vol_internal", gigabytes: 70)
            p.settingsResult = try listed(entries)
            await m.refresh()
            XCTAssertEqual(m.presentation.volumes.first { $0.id == "vol_internal" }?.minimumGB, effective, "\(entries)")
            XCTAssertEqual(m.changeError == nil, effective == 70, "\(entries)")
            XCTAssertEqual(m.saved, effective == 70 ? .minimum(volumeId: "vol_internal") : nil, "\(entries)")
        }
    }

    func testARefusalStaysEvenWhenTheValueLaterMatches() async throws {
        let (m, p) = try await loaded()
        p.fail(nextSet: .notConnected, applies: false)
        await m.setInactivityDays(45)
        p.changeOutsideTheApp(days: 45)
        await m.refresh()
        XCTAssertNotNil(m.changeError, "never sent: not this change")
    }

    func testARetryReplacesWhatIsWaitingToBeConfirmed() async throws {
        let (m, p) = try await loaded()
        p.fail(nextSet: .timeout, applies: false)
        await m.setInactivityDays(45)
        await m.setInactivityDays(45)  // the retry is answered
        XCTAssertNil(m.changeError)
        p.fail(nextSet: .timeout, applies: false)
        await m.setInactivityDays(50)
        await m.setInactivityDays(0)  // refused here, without asking
        let said = m.changeError
        p.changeOutsideTheApp(days: 50)
        await m.refresh()
        XCTAssertEqual(m.changeError, said, "a later message is not cleared by an earlier change")
    }

    func testAFailedLoginCommandIsForgottenOnceTheLoginItemShowsTheChange() async throws {
        let login = FakeLoginItem(.off)
        login.error = LoginItemError("The tadpole command failed. Check the switch before trying again.")
        let (m, _) = try await loaded(login: login)
        await m.setStartAtLogin(true)
        await m.refresh()
        XCTAssertNotNil(m.loginError, "still off: the error is true")
        login.becomes(.on)
        await m.refresh()
        XCTAssertNil(m.loginError)
    }
}

/// #978: an unusable minimum is explained where it is typed, kept, and never saved.
@MainActor
final class SettingsMinimumInputTests: XCTestCase {
    private let largest = Int.max / SettingsPresentation.bytesPerGB
    private let wholeNumber = "Enter a whole number of GB, 1 or more."

    func testTextThatCannotBeSavedSaysWhy() {
        for text in ["abc", "1.5", "1,5", "0", "-5", " 0 "] {
            XCTAssertEqual(SettingsContentView.minimumProblem(text, savedText: "20"), wholeNumber, text)
            XCTAssertFalse(SettingsContentView.canSetMinimum(text, saved: 20, isSaving: false), text)
        }
        for text in [String(largest + 1), "99999999999999999999"] {
            XCTAssertEqual(SettingsContentView.minimumProblem(text, savedText: "20"), "That number is too large.", text)
            XCTAssertFalse(SettingsContentView.canSetMinimum(text, saved: 20, isSaving: false), text)
        }
    }

    func testTheValidBoundariesCanBeSaved() {
        for text in ["1", String(largest), " 45 "] {
            XCTAssertNil(SettingsContentView.minimumProblem(text, savedText: "20"), text)
            XCTAssertTrue(SettingsContentView.canSetMinimum(text, saved: 20, isSaving: false), text)
        }
    }

    func testAnUntouchedOrEmptyFieldSaysNothing() {
        XCTAssertNil(SettingsContentView.minimumProblem("1.6", savedText: "1.6"), "saved from the command line")
        XCTAssertNil(SettingsContentView.minimumProblem("", savedText: "20"))
        XCTAssertNil(SettingsContentView.minimumProblem("", savedText: nil))
    }

    func testTheReasonIsDrawnUnderTheField() throws {
        let s: SettingsGetResult = try golden("settings.get")
        let status: StatusResult = try golden("diagnostics.status")
        let p = SettingsPresentation.make(app: s.app, overrides: [], status: status, repos: [], shim: .first(dir: "/s"), serviceDown: false)
        func height(_ typed: [String: String]) -> CGFloat {
            let view = SettingsFoldedSections(
                presentation: p, saved: nil, isSaving: false, isOpen: { $0 == .lowSpace }, setOpen: { _, _ in },
                onResume: { _ in }, onMinimum: { _, _ in }, minimumText: typed)
            return NSHostingController(rootView: view.frame(width: 600)).sizeThatFits(in: CGSize(width: 600, height: 10_000)).height
        }
        XCTAssertGreaterThan(height(["vol_internal": "abc"]), height(["vol_internal": "45"]) + 8)
    }
}
