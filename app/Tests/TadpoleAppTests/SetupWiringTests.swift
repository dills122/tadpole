import XCTest
import TadpoleClient
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
@testable import TadpoleApp

private struct NeverRuns: SetupRunner {
    func run(arguments: [String]) async throws -> SetupRunOutput { throw SetupRunError.programMissing }
}

@MainActor
private final class NoFolders: FolderPicking { func chooseFolders() -> [String] { [] } }

@MainActor
private final class NoClipboard: ClipboardWriting { func write(_ text: String) {} }

@MainActor
private final class CountingUpdater: UpdateChecking {
    var isAvailable: Bool { true }
    private(set) var dailyCheckEnabled = false
    private(set) var checks = 0
    private(set) var daily: [Bool] = []
    func setDailyCheck(_ on: Bool) { daily.append(on); dailyCheckEnabled = on }
    func checkNow() { checks += 1 }
}

/// How the first-run setup sheet joins the window (item #347). The screens themselves are tested in TadpoleSetupTests.
@MainActor
final class SetupWiringTests: XCTestCase {
    func modelWithSetup(need: SetupNeed) -> AppModel {
        let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-setup-\(UInt32.random(in: 0..<999_999))/s.sock")
        let setup = SetupModel(runner: NeverRuns(), picker: NoFolders(), clipboard: NoClipboard(), appPath: nil, need: need)
        return AppModel(client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), setup: setup)
    }

    func testWithNothingWiredTheSetupSheetNeverOffersItself() {
        let model = makeWindowTestModel()
        XCTAssertFalse(model.setup.launchOfferDue)
        XCTAssertFalse(model.windowSetupOpen)
    }

    func testAnAppWithARecordMissingOffersSetupOnceAndTheWindowShowsIt() {
        let model = modelWithSetup(need: .firstTime)
        XCTAssertTrue(model.setup.launchOfferDue)
        XCTAssertTrue(model.setup.takeLaunchOffer())
        XCTAssertTrue(model.windowSetupOpen)
        XCTAssertFalse(model.setup.launchOfferDue, "once per launch")
    }

    func testTheMenuCanOpenItAgainWhateverTheNeed() {
        let model = modelWithSetup(need: .notNeeded)
        XCTAssertFalse(model.windowSetupOpen)
        model.setup.open()
        XCTAssertTrue(model.windowSetupOpen)
    }

    func testTheMenuItemHasNoKeyEquivalent() {
        XCTAssertEqual(AppShortcuts.setUpTitle, "Set Up Tadpole…")
        XCTAssertFalse(AppShortcuts.all.contains { $0.title == AppShortcuts.setUpTitle })
    }

    // MARK: About and the update banner (item #348)

    func aboutModel(need: SetupNeed = .notNeeded, source: AboutSource = .none) -> AppModel {
        let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-about-\(UInt32.random(in: 0..<999_999))/s.sock")
        let setup = SetupModel(runner: NeverRuns(), picker: NoFolders(), clipboard: NoClipboard(), appPath: "/Applications/Tadpole.app", need: need)
        return AppModel(client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), setup: setup, aboutSource: source)
    }

    func testAboutIsClosedAtStartAndTheMenuItemOpensIt() {
        let model = aboutModel()
        XCTAssertFalse(model.windowAboutOpen)
        XCTAssertEqual(AppShortcuts.aboutTitle, "About Tadpole")
        XCTAssertFalse(AppShortcuts.all.contains { $0.title == AppShortcuts.aboutTitle })
        model.about.open()
        XCTAssertTrue(model.windowAboutOpen)
        XCTAssertTrue(model.anySheetOpen, "other sheet menu items wait while About is up")
    }

    // Changed on purpose (FIX-ABOUT-SIMPLE, owner 2026-12-11): About shows the version and build; the installed programs'
    // version and the update controls moved to the Updates section of Settings (`model.updates`).
    func testAboutReadsTheVersionsItWasGivenAndTheUpdateState() {
        let source = AboutSource(appVersion: "0.2.0", build: "470", installedVersion: { "0.1.0" }, opener: NoLinkOpener())
        let model = aboutModel(need: .finishUpdating, source: source)
        model.about.open()
        let p = model.about.presentation
        XCTAssertEqual(p.versionLine, "Version 0.2.0 (470)")
        XCTAssertTrue(p.offersFinishUpdating)
        XCTAssertTrue(model.setup.updatePending, "the banner shows")
        // #526 F11: the recorded version is read when the Updates section is shown, not while it draws.
        XCTAssertNil(model.updates.presentation.installedLine)
        model.updates.refresh()
        XCTAssertEqual(model.updates.presentation.installedLine, AboutStrings.installedLine.filled(["version": "0.1.0"]))
        XCTAssertTrue(model.updates.presentation.offersFinishUpdating)
    }

    func testFinishUpdatingFromAboutClosesAboutThenShowsTheGuide() {
        let model = aboutModel(need: .finishUpdating)
        model.about.open()
        model.about.finishUpdating()
        XCTAssertFalse(model.windowAboutOpen, "one sheet at a time")
        XCTAssertTrue(model.windowFinishGuideOpen)
    }

    /// Settings is not a sheet: its Finish Updating opens the guide directly, and waits like every other request while a
    /// sheet is up.
    func testFinishUpdatingFromSettingsShowsTheGuideAndWaitsForAnOpenSheet() {
        let model = aboutModel(need: .finishUpdating)
        model.setup.open()
        model.updates.finishUpdating()
        XCTAssertFalse(model.windowFinishGuideOpen, "refused while the setup sheet is up (#670)")
        _ = model.setup.close()
        model.updates.finishUpdating()
        XCTAssertTrue(model.windowFinishGuideOpen)
        XCTAssertEqual(model.openSheets, [.finishUpdating])
    }

    /// Check now in Settings reaches the same update client About's Check now reached: the one in the About source.
    func testCheckNowAndTheSwitchInSettingsReachTheWiredUpdateClient() {
        let fake = CountingUpdater()
        let model = aboutModel(source: AboutSource(appVersion: "1", installedVersion: { nil }, opener: NoLinkOpener(), updater: fake))
        XCTAssertFalse(model.updates.dailyCheckOn, "off until the person turns it on")
        XCTAssertEqual(fake.checks, 0, "building the app checks nothing")
        model.updates.checkNow()
        XCTAssertEqual(fake.checks, 1)
        model.updates.setDailyCheck(true)
        XCTAssertEqual(fake.daily, [true])
        XCTAssertFalse(model.anySheetOpen, "Check now opens no sheet of ours (#647: an update started from a sheet hung)")
    }

    func testTheSettingsPageIsGivenTheUpdatesSectionAndTheHelpLinks() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { dir.deleteLastPathComponent() }
        let text = try String(contentsOf: dir.appendingPathComponent("Sources/App/Window/MainSectionContent.swift"), encoding: .utf8)
        XCTAssertTrue(text.contains("updates: model.updates"), "Settings gets the app's update client")
        XCTAssertTrue(text.contains("info: model.about"), "Settings gets Help and information")
    }

    func testNoUpdatePendingMeansNoBannerAndNoFinishButton() {
        let model = aboutModel(need: .notNeeded)
        XCTAssertFalse(model.setup.updatePending)
        XCTAssertFalse(model.about.presentation.offersFinishUpdating)
        XCTAssertFalse(model.updates.presentation.offersFinishUpdating)
    }

    func testNoTestBuildsTheRealAboutSource() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        let name = "AboutSource" + ".live" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).contains(name), "\(url.lastPathComponent) builds the real About source")
        }
    }

    func testNoTestBuildsTheRealUpdateClient() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        // The real client is Sparkle and would ask the real update address; tests use a fake `UpdateChecking`.
        let names = ["SparkleUpdate" + "Checker" + "(", "SPUStandard" + "UpdaterController", "import " + "Sparkle"]
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            let text = try String(contentsOf: url, encoding: .utf8)
            for name in names { XCTAssertFalse(text.contains(name), "\(url.lastPathComponent) uses the real update client (\(name))") }
        }
    }

    func testNoTestBuildsTheRealSetupModel() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        // `live` reads the real home folder; tests build the model with fakes.
        let name = "SetupModel" + ".live" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).contains(name), "\(url.lastPathComponent) builds the real setup model")
        }
    }
}
