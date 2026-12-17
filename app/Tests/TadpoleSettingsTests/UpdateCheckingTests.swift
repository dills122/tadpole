import Foundation
import XCTest
@testable import TadpoleSettings
import TadpoleTestSupport

/// A stand-in for the update client: records every call, makes none of its own. No test reaches the real update address.
@MainActor
final class FakeUpdater: UpdateChecking {
    var isAvailable: Bool
    var dailyCheckEnabled: Bool
    private(set) var checks = 0
    private(set) var dailyCalls: [Bool] = []

    init(isAvailable: Bool = true, dailyCheckEnabled: Bool = false) {
        self.isAvailable = isAvailable
        self.dailyCheckEnabled = dailyCheckEnabled
    }

    func setDailyCheck(_ on: Bool) {
        dailyCalls.append(on)
        dailyCheckEnabled = on
    }

    func checkNow() { checks += 1 }
}

private let sameVersions = AboutInfo(appVersion: "0.1.0-alpha.1", installedVersion: "0.1.0-alpha.1", updatePending: false)

@MainActor
final class UpdateCheckingTests: XCTestCase {
    // Changed on purpose (FIX-ABOUT-SIMPLE, owner 2026-12-11): the update controls moved from the About sheet to the
    // Updates section of Settings, so these tests drive `UpdatesModel`. Every assertion is the one they made of About.
    func make(_ updater: UpdateChecking, info: AboutInfo = sameVersions, installed: (@MainActor () -> String?)? = nil) -> (UpdatesModel, RecordingOpener) {
        let opener = RecordingOpener()
        return (UpdatesModel(info: { info }, installedVersion: installed, opener: opener, updater: updater), opener)
    }

    // MARK: opt-in: nothing happens until the person acts

    func testBuildingAndShowingTheUpdatesSectionChecksNothing() {
        let fake = FakeUpdater()
        let (model, opener) = make(fake)
        _ = model.presentation
        model.refresh()
        _ = model.presentation
        XCTAssertEqual(fake.checks, 0)
        XCTAssertEqual(fake.dailyCalls, [])
        XCTAssertEqual(opener.opened, [])
    }

    func testTheDailyCheckIsOffUntilThePersonTurnsItOn() {
        let (model, _) = make(FakeUpdater())
        XCTAssertFalse(model.dailyCheckOn)
        XCTAssertFalse(model.presentation.dailyCheckOn)
        XCTAssertTrue(model.presentation.updatesInApp, "the switch and Check now are shown")
    }

    func testAChoiceMadeInAnEarlierRunIsShown() {
        let (model, _) = make(FakeUpdater(dailyCheckEnabled: true))
        XCTAssertTrue(model.dailyCheckOn)
        XCTAssertTrue(model.presentation.dailyCheckOn)
    }

    // MARK: Check now

    func testCheckNowAsksTheUpdateClientOnceAndOpensNoBrowser() {
        let fake = FakeUpdater()
        let (model, opener) = make(fake)
        model.checkNow()
        XCTAssertEqual(fake.checks, 1)
        XCTAssertEqual(opener.opened, [], "with the update client the Releases page is not opened")
    }

    func testTheSwitchPassesTheChoiceOnAndRedraws() {
        let fake = FakeUpdater()
        let (model, _) = make(fake)
        model.setDailyCheck(true)
        XCTAssertEqual(fake.dailyCalls, [true])
        XCTAssertTrue(model.dailyCheckOn)
        XCTAssertTrue(model.presentation.dailyCheckOn)
        XCTAssertEqual(fake.checks, 0, "turning the switch on does not check by itself in the model")
        model.setDailyCheck(false)
        XCTAssertEqual(fake.dailyCalls, [true, false])
        XCTAssertFalse(model.dailyCheckOn)
    }

    // MARK: a copy that cannot update itself

    func testWithoutAnUpdateClientTheButtonOpensTheReleasesPage() {
        let (model, opener) = make(NoUpdateChecker())
        let p = model.presentation
        XCTAssertFalse(p.updatesInApp)
        XCTAssertEqual(p.updateNote, AboutStrings.updateUnavailableNote.text)
        XCTAssertTrue(p.updateNote.contains("never checks"))
        model.checkNow()
        XCTAssertEqual(opener.opened, [AboutLinks.releasesURL])
        XCTAssertEqual(AboutLinks.releasesURL.absoluteString, AboutLinks.repositoryURL.absoluteString + "/releases")
    }

    /// #549 F7: "cannot update itself" is true for an unpackaged build AND for a packaged Tadpole.app with no real update
    /// key (every dev or ad hoc bundle). The note must not claim it is "not installed as the Tadpole app".
    func testTheUnavailableNoteClaimsNoReasonThatMayBeFalse() {
        let s = AboutStrings.updateUnavailableNote.text
        XCTAssertTrue(s.contains("cannot update itself"), s)
        XCTAssertFalse(s.contains("not installed"), s)
        XCTAssertTrue(s.contains("makes no network call"), s)
    }

    func testAnUnavailableClientIgnoresTheSwitchAndIsAskedNothing() {
        let fake = FakeUpdater(isAvailable: false)
        let (model, opener) = make(fake)
        model.setDailyCheck(true)
        model.checkNow()
        XCTAssertEqual(fake.dailyCalls, [])
        XCTAssertEqual(fake.checks, 0)
        XCTAssertFalse(model.dailyCheckOn)
        XCTAssertEqual(opener.opened, [AboutLinks.releasesURL])
    }

    // MARK: Finish updating and the installed programs' version

    func testFinishUpdatingIsOfferedOnlyWhenAnUpdateIsPendingAndCallsBack() {
        XCTAssertFalse(make(FakeUpdater()).0.presentation.offersFinishUpdating)
        var asked = 0
        let pending = AboutInfo(appVersion: "2", installedVersion: nil, updatePending: true)
        let (model, opener) = make(FakeUpdater(), info: pending)
        model.onFinishUpdating = { asked += 1 }
        XCTAssertTrue(model.presentation.offersFinishUpdating)
        model.finishUpdating()
        XCTAssertEqual(asked, 1)
        XCTAssertEqual(opener.opened, [])
    }

    /// #526 F11, kept from About: the recorded version is read from a file when the section is shown, never while it draws.
    func testTheInstalledVersionIsReadWhenTheSectionIsShownAndNotWhileItDraws() {
        var reads = 0
        var installed: String? = "1.0.0"
        let (model, _) = make(FakeUpdater(), info: AboutInfo(appVersion: "1.1.0", installedVersion: "never used", updatePending: false),
                              installed: { reads += 1; return installed })
        XCTAssertEqual(reads, 0, "building the model reads no file")
        XCTAssertNil(model.presentation.installedLine, "nothing claimed before the record was read")
        model.refresh()
        XCTAssertEqual(reads, 1)
        _ = model.presentation
        _ = model.presentation
        XCTAssertEqual(reads, 1, "drawing reads nothing")
        XCTAssertEqual(model.presentation.installedLine, AboutStrings.installedLine.filled(["version": "1.0.0"]))
        installed = "1.1.0"
        model.refresh()
        XCTAssertEqual(reads, 2)
        XCTAssertNil(model.presentation.installedLine, "same version as the app: nothing to say")
    }

    func testTheInstalledProgramsLineShowsOnlyWhenItDiffersOrIsWorthKnowing() {
        let on = UpdateState(isAvailable: true, dailyCheckOn: false)
        XCTAssertNil(UpdatesPresentation.make(info: AboutInfo(appVersion: "1.0.0", installedVersion: "1.0.0", updatePending: false), updates: on).installedLine)
        XCTAssertEqual(UpdatesPresentation.make(info: AboutInfo(appVersion: "1.1.0", installedVersion: "1.0.0", updatePending: true), updates: on).installedLine,
                       AboutStrings.installedLine.filled(["version": "1.0.0"]))
        XCTAssertNil(UpdatesPresentation.make(info: AboutInfo(appVersion: "1.1.0", installedVersion: nil, updatePending: false), updates: on).installedLine,
                     "no record, nothing claimed")
    }

    // MARK: words

    func testTheUpdateNoteSaysWhatIsAskedAndThatNothingInstallsByItself() {
        let p = make(FakeUpdater()).0.presentation
        XCTAssertEqual(p.updateNote, AboutStrings.updateNote.text)
        XCTAssertTrue(p.updateNote.contains("never checks"))
        XCTAssertTrue(p.updateNote.contains("tadpole.shrimpworks.dev"))
        XCTAssertTrue(p.updateNote.contains("installs nothing until you choose Install Update"))
    }

    /// The disclosure docs/trust.md promises, fact by fact: what is asked, that the address is visible to the site, what
    /// the request carries, what it does not carry, and where the download comes from.
    func testTheDisclosureKeepsEveryFact() {
        let note = AboutStrings.updateNote.text
        for fact in ["never checks for updates by itself unless you turn the daily check on",
                     "asks tadpole.shrimpworks.dev for the list of versions",
                     "shows your internet address to that site",
                     "the app's name and version and the ordinary headers any web request carries",
                     "no system profile and nothing about your repositories",
                     "installs nothing until you choose Install Update",
                     "downloads from github.com"] {
            XCTAssertTrue(note.contains(fact), "the Updates note lost: \(fact)")
        }
    }

    /// #526 F12: the privacy sentence claims only what was read from Sparkle's source: its own name and version header
    /// plus the ordinary headers any web request carries ([unverified] on a real Mac: no request was captured). It must not
    /// slide back to a broader claim such as "nothing about your Mac".
    func testTheUpdateNoteClaimsOnlyWhatWasCheckedAboutTheRequest() {
        let note = AboutStrings.updateNote.text
        XCTAssertTrue(note.contains("the ordinary headers any web request carries"), note)
        XCTAssertTrue(note.contains("no system profile"), note)
        XCTAssertFalse(note.contains("nothing about your Mac"), note)
    }

    /// #549 F8: after Install Update the image downloads from GitHub, which also sees the internet address. Say so.
    func testTheUpdateNoteNamesTheDownloadHost() throws {
        let text = try String(contentsOf: repoRoot().appendingPathComponent("scripts/lib-sparkle.sh"), encoding: .utf8)
        let line = try XCTUnwrap(text.split(separator: "\n").first { $0.hasPrefix("SPARKLE_DOWNLOAD_BASE=") })
        let url = line.dropFirst("SPARKLE_DOWNLOAD_BASE=".count).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
        let host = try XCTUnwrap(URL(string: url)?.host)
        XCTAssertEqual(host, "github.com")
        XCTAssertTrue(AboutStrings.updateNote.text.contains(host), "the update note does not name \(host)")
        XCTAssertTrue(AboutStrings.checkNowHelp.text.contains(host), "Check now's help does not name \(host)")
    }

    func testTheNamedAddressIsTheOneTheReleaseScriptsBake() throws {
        // scripts/lib-sparkle.sh holds the feed address once; the words shown to the person must name its host.
        let text = try String(contentsOf: repoRoot().appendingPathComponent("scripts/lib-sparkle.sh"), encoding: .utf8)
        let line = try XCTUnwrap(text.split(separator: "\n").first { $0.hasPrefix("SPARKLE_FEED_URL=") })
        let url = line.dropFirst("SPARKLE_FEED_URL=".count).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
        let host = try XCTUnwrap(URL(string: url)?.host)
        for s in [AboutStrings.updateNote, .dailyCheckHelp, .checkNowHelp, .a11yCheckNow] {
            XCTAssertTrue(s.text.contains(host), "\(s) does not name \(host)")
        }
    }

    // MARK: the section in Settings

    /// The Updates section draws the switch, Check now, the note and Finish Updating from this model. An offscreen view has
    /// no accessibility tree, so the controls are read from the source; the render test draws every state.
    func testTheUpdatesSectionWiresEachControlToTheModel() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { dir.deleteLastPathComponent() }
        let text = try String(contentsOf: dir.appendingPathComponent("Sources/Settings/SettingsInfoSections.swift"), encoding: .utf8)
        for needed in ["AboutStrings.updateTitle.text", "Text(p.updateNote)", "AboutStrings.dailyCheck.text",
                       "set: { model.setDailyCheck($0) }", "UpdatePresentation.Words.settingsLine", "UpdatePresentation.Words.consent",
                       "Button(AboutStrings.finishUpdating.text) { model.finishUpdating() }",
                       "model.refresh()", "AboutStrings.helpTitle.text", "Text(presentation.speedLine)", "Text(presentation.licenseLine)",
                       ".accessibilityLabel(link.accessibilityLabel)"] {
            XCTAssertTrue(text.contains(needed), "the Settings sections lost \(needed)")
        }
        // Owner decision 13 (2026-12-17, #909): Check now moved to the sidebar footer and Tadpole ▸ Check for Updates….
        // Deliberately changed from "Settings has a Check now button".
        XCTAssertFalse(text.contains("Button(AboutStrings.checkNow.text)"), "Settings no longer has Check now")
        let settings = try String(contentsOf: dir.appendingPathComponent("Sources/Settings/SettingsScreen.swift"), encoding: .utf8)
        XCTAssertTrue(settings.contains("UpdatesSectionView(model: updates)"), "Settings shows the Updates section")
        XCTAssertTrue(settings.contains("HelpInfoSectionView("), "Settings shows Help and information")
    }

    // MARK: whether the client may start at all

    private let goodKey = Data(repeating: 7, count: 32).base64EncodedString()

    func testAPackagedAppWithAnAddressAndARealKeyMayUpdate() {
        XCTAssertTrue(UpdateConfiguration.isUsable(
            info: ["SUFeedURL": "https://tadpole.shrimpworks.dev/appcast.xml", "SUPublicEDKey": goodKey], isPackagedApp: true))
    }

    func testTheClientDoesNotStartWithoutWhatItNeeds() {
        let feed = "https://tadpole.shrimpworks.dev/appcast.xml"
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUFeedURL": feed, "SUPublicEDKey": goodKey], isPackagedApp: false), "not a packaged app")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: nil, isPackagedApp: true), "no Info.plist")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUPublicEDKey": goodKey], isPackagedApp: true), "no address")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUFeedURL": "http://tadpole.shrimpworks.dev/appcast.xml", "SUPublicEDKey": goodKey], isPackagedApp: true), "not https")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUFeedURL": feed], isPackagedApp: true), "no key")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUFeedURL": feed, "SUPublicEDKey": "PLACEHOLDER-run-scripts-sparkle-keygen-sh"], isPackagedApp: true), "the placeholder key")
        XCTAssertFalse(UpdateConfiguration.isUsable(info: ["SUFeedURL": feed, "SUPublicEDKey": Data(repeating: 1, count: 16).base64EncodedString()], isPackagedApp: true), "a key of the wrong length")
    }
}
