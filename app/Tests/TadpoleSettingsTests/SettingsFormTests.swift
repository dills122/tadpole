import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleSettings

/// A login item that records what it was asked and changes nothing on the machine.
final class FakeLoginItem: LoginItemControl, @unchecked Sendable {
    private let lock = NSLock()
    private var _state: LoginItemState
    private var _calls: [Bool] = []
    var error: Error?
    init(_ state: LoginItemState) { _state = state }
    var calls: [Bool] { lock.withLock { _calls } }
    func state() -> LoginItemState { lock.withLock { _state } }
    func setEnabled(_ on: Bool) async throws {
        lock.withLock { _calls.append(on) }
        if let error { throw error }
        lock.withLock { _state = on ? .on : .off }
    }
}

/// UI-9 (docs/design/app-ui.md 4.6.9): the form, the "Saved" mark, Resume rows and Start Tadpole at login.
@MainActor
final class SettingsFormTests: XCTestCase {
    func make(_ p: FakePerformer? = nil, login: FakeLoginItem = FakeLoginItem(.off)) throws -> (SettingsModel, FakePerformer, FakeLoginItem) {
        let perf = try p ?? FakePerformer()
        return (SettingsModel(performer: perf, status: try .seededFromGolden(), shim: shimOK, login: login), perf, login)
    }

    // MARK: No number of our own

    func testBeforeAnythingLoadedThereIsNoIdleDaysNumberInsteadOfAMadeUpOne() throws {
        XCTAssertNil(SettingsPresentation.empty.inactivityDays)
        let p = SettingsPresentation.make(app: nil, overrides: [], status: nil, repos: [], shim: .first(dir: "/s"), serviceDown: false)
        XCTAssertNil(p.inactivityDays, "when the service did not answer, no default is shown as if it were the setting")
        XCTAssertEqual(p.inactivityText, "")
    }

    func testTheIdleDaysShownAreTheServicesWhateverTheyAre() async throws {
        let p = try FakePerformer(settings: .success(golden("settings.get") { r in
            var a = r["app"] as! [String: Any]
            a["inactivity_days"] = 14
            r["app"] = a
        }))
        let (m, _, _) = try make(p)
        await m.refresh()
        XCTAssertEqual(m.presentation.inactivityDays, 14)
        XCTAssertTrue(m.presentation.inactivityText.contains("14 days"))
    }

    // MARK: Saved

    func testASuccessfulChangeIsMarkedSavedAndTheNextOneClearsTheMark() async throws {
        let (m, _, _) = try make()
        await m.refresh()
        XCTAssertNil(m.saved)
        await m.setInactivityDays(45)
        XCTAssertEqual(m.saved, .inactivityDays)
        await m.setLowSpaceMode(.decline)
        XCTAssertEqual(m.saved, .lowSpaceMode)
    }

    func testARefusedChangeIsNotMarkedSaved() async throws {
        let (m, _, _) = try make()
        await m.refresh()
        await m.setInactivityDays(45)
        await m.setInactivityDays(0)
        XCTAssertNil(m.saved)
        XCTAssertNotNil(m.changeError)
    }

    // MARK: Paused repositories

    func testPausedRepositoriesAreRowsWithAnIdForResume() async throws {
        let (m, _, _) = try make()
        await m.refresh()
        XCTAssertEqual(m.presentation.pausedRows.map(\.name), ["renderer"])
        XCTAssertEqual(m.presentation.pausedRows.map(\.id), ["repo_d4e5f6"])
        XCTAssertEqual(m.presentation.pausedRepos, ["renderer"], "the names list is unchanged")
    }

    // MARK: Start Tadpole at login

    func testTheToggleShowsTheCurrentStateInPlainWords() async throws {
        let off = try make(login: FakeLoginItem(.off)).0
        await off.refresh()
        XCTAssertFalse(off.presentation.startup.isOn)
        XCTAssertTrue(off.presentation.startup.canChange)
        XCTAssertEqual(off.presentation.startup.text, "Tadpole does not open when you log in. Turn this on to add a login item; it takes effect at your next login.")
        let on = try make(login: FakeLoginItem(.on)).0
        await on.refresh()
        XCTAssertTrue(on.presentation.startup.isOn)
        XCTAssertEqual(on.presentation.startup.text, "Tadpole opens when you log in. Turn this off to remove the login item.")
    }

    func testAnUnavailableLoginItemSaysWhyAndCannotBeChanged() async throws {
        let (m, _, login) = try make(login: FakeLoginItem(.unavailable("There is no Tadpole.app, so there is nothing to open at login.")))
        await m.refresh()
        XCTAssertFalse(m.presentation.startup.canChange)
        XCTAssertEqual(m.presentation.startup.text, "There is no Tadpole.app, so there is nothing to open at login.")
        await m.setStartAtLogin(true)
        XCTAssertEqual(login.calls, [], "nothing is asked of a login item that cannot be changed")
    }

    func testTurningItOnAsksOnceAndShowsWhatIsNowTrue() async throws {
        let (m, _, login) = try make()
        await m.refresh()
        await m.setStartAtLogin(true)
        XCTAssertEqual(login.calls, [true])
        XCTAssertTrue(m.presentation.startup.isOn)
        XCTAssertEqual(m.saved, .startAtLogin)
        XCTAssertNil(m.loginError)
        await m.setStartAtLogin(false)
        XCTAssertEqual(login.calls, [true, false])
        XCTAssertFalse(m.presentation.startup.isOn)
    }

    func testAFailedChangeKeepsTheOldStateAndSaysWhy() async throws {
        let login = FakeLoginItem(.off)
        login.error = LoginItemError("The tadpole command was not found. Nothing was changed.")
        let (m, _, _) = try make(login: login)
        await m.refresh()
        await m.setStartAtLogin(true)
        XCTAssertFalse(m.presentation.startup.isOn)
        XCTAssertEqual(m.loginError, "The tadpole command was not found. Nothing was changed.")
        XCTAssertNil(m.saved)
    }

    func testAnUnexpectedLoginErrorIsWordedPlainlyNotAsRawText() async throws {
        struct Odd: Error, CustomStringConvertible { var description: String { "Odd(code: 7, domain: x)" } }
        let login = FakeLoginItem(.off)
        login.error = Odd()
        let (m, _, _) = try make(login: login)
        await m.refresh()
        await m.setStartAtLogin(true)
        XCTAssertEqual(m.loginError, "Start at login could not be changed. Check the switch before trying again.")
    }

    // Issue #526 F9: `uninstall-login` boots the agent out before it deletes the file, so a failed run
    // may have changed something. Only a command that never started can say nothing was changed, and
    // it says so in a fixed sentence, never the raw system error. (Static: no test builds the real item.)
    func testAFailedLoginCommandDoesNotClaimNothingChangedAndShowsNoRawError() {
        XCTAssertNil(CLILoginItem.failureMessage(.exited(0, "")))
        let exited = CLILoginItem.failureMessage(.exited(1, "Could not delete the login item file.\nmore detail"))
        XCTAssertEqual(exited, "Could not delete the login item file. Check the switch before trying again.")
        let silent = CLILoginItem.failureMessage(.exited(1, ""))
        XCTAssertEqual(silent, "The tadpole command failed. Check the switch before trying again.")
        for message in [exited, silent] {
            XCTAssertFalse(message?.contains("Nothing was changed") ?? true)
        }
        let raw = "Error Domain=NSCocoaErrorDomain Code=4 \"The file doesn’t exist.\""
        XCTAssertEqual(
            CLILoginItem.failureMessage(.couldNotStart(raw)),
            "The tadpole command could not be started, so nothing was changed.")
    }

    func testTheLoginSettingIsNotSentToTheServiceBecauseTheServiceOnlyStoresIt() async throws {
        let (m, p, _) = try make()
        await m.refresh()
        await m.setStartAtLogin(true)
        XCTAssertTrue(p.patches.isEmpty)
    }

    // MARK: The real login item (pure parts only; the real one is never run by a test)

    func testTheAgentFileAndTheCommandAreTheOnesTheCLIUses() {
        XCTAssertEqual(
            CLILoginItem.plistPath(home: "/Users/a"), "/Users/a/Library/LaunchAgents/io.github.dills122.tadpole.app.plist")
        XCTAssertEqual(CLILoginItem.cliPath(home: "/Users/a"), "/Users/a/.tadpole/bin/tadpole")
        XCTAssertEqual(CLILoginItem.arguments(enabling: true), ["app", "install-login"])
        XCTAssertEqual(CLILoginItem.arguments(enabling: false), ["app", "uninstall-login"])
    }

    func testTheStateIsReadFromTheAgentFileInAFolderTheTestMade() throws {
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-login-\(UUID().uuidString)")
        let agents = home.appendingPathComponent("Library/LaunchAgents")
        try FileManager.default.createDirectory(at: agents, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: home) }
        XCTAssertEqual(CLILoginItem.state(home: home.path, bundleExists: true), .off)
        XCTAssertEqual(CLILoginItem.state(home: home.path, bundleExists: false),
                       .unavailable("There is no Tadpole.app in ~/.tadpole, so there is nothing to open at login. Build it with scripts/make-app-bundle.sh first."))
        FileManager.default.createFile(atPath: CLILoginItem.plistPath(home: home.path), contents: Data("x".utf8))
        XCTAssertEqual(CLILoginItem.state(home: home.path, bundleExists: false), .on, "an installed agent can always be turned off")
    }

    func testTheRecordedAppPathIsUsedAndTheOldPlaceStillWorksWithoutOne() throws {
        // #341: the app can live in Applications; setup records where.
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-login-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: home.appendingPathComponent(".tadpole"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: home) }
        // No record: the source-build place, and the old message.
        XCTAssertNil(CLILoginItem.recordedAppPath(home: home.path))
        XCTAssertEqual(CLILoginItem.bundlePath(home: home.path), "\(home.path)/.tadpole/Tadpole.app")
        // A record without an app path changes nothing.
        let manifest = home.appendingPathComponent(".tadpole/install.json")
        try Data(#"{"schema":1,"app_path":null}"#.utf8).write(to: manifest)
        XCTAssertEqual(CLILoginItem.bundlePath(home: home.path), "\(home.path)/.tadpole/Tadpole.app")
        // A recorded path wins, and the message names it.
        try Data(#"{"schema":1,"app_path":"/Applications/Tadpole.app"}"#.utf8).write(to: manifest)
        XCTAssertEqual(CLILoginItem.recordedAppPath(home: home.path), "/Applications/Tadpole.app")
        XCTAssertEqual(CLILoginItem.bundlePath(home: home.path), "/Applications/Tadpole.app")
        XCTAssertEqual(CLILoginItem.state(home: home.path, bundleExists: true), .off)
        guard case .unavailable(let why) = CLILoginItem.state(home: home.path, bundleExists: false) else {
            return XCTFail("expected unavailable")
        }
        XCTAssertTrue(why.contains("/Applications/Tadpole.app"), why)
        XCTAssertTrue(why.contains("tadpole setup --app"), why)
        // Unreadable JSON is no record.
        try Data("{ nope".utf8).write(to: manifest)
        XCTAssertNil(CLILoginItem.recordedAppPath(home: home.path))
    }

    func testNoTestConstructsTheRealLoginItem() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        let name = "CLILoginItem" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).contains(name), "\(url.lastPathComponent) builds the real login item")
        }
    }
}
