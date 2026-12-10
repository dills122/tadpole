import Foundation
import XCTest
@testable import TadpoleSettings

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

private let info = AboutInfo(appVersion: "0.1.0-alpha.1", installedVersion: "0.1.0-alpha.1", updatePending: false)

@MainActor
final class UpdateCheckingTests: XCTestCase {
    func make(_ updater: UpdateChecking) -> (AboutModel, RecordingOpener) {
        let opener = RecordingOpener()
        return (AboutModel(info: { info }, opener: opener, updater: updater), opener)
    }

    // MARK: opt-in: nothing happens until the person acts

    func testBuildingAndShowingAboutChecksNothing() {
        let fake = FakeUpdater()
        let (model, opener) = make(fake)
        _ = model.presentation
        model.open()
        XCTAssertEqual(fake.checks, 0)
        XCTAssertEqual(fake.dailyCalls, [])
        XCTAssertEqual(opener.opened, [])
    }

    func testTheDailyCheckIsOffUntilThePersonTurnsItOn() {
        let (model, _) = make(FakeUpdater())
        XCTAssertFalse(model.dailyCheckOn)
        XCTAssertFalse(model.presentation.dailyCheckOn)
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

    // MARK: words

    func testTheUpdateNoteSaysWhatIsAskedAndThatNothingInstallsByItself() {
        let p = make(FakeUpdater()).0.presentation
        XCTAssertEqual(p.updateNote, AboutStrings.updateNote.text)
        XCTAssertTrue(p.updateNote.contains("never checks"))
        XCTAssertTrue(p.updateNote.contains("tadpole.shrimpworks.dev"))
        XCTAssertTrue(p.updateNote.contains("installs nothing until you choose Install Update"))
    }

    /// #549 F8: after Install Update the image downloads from GitHub, which also sees the internet address. Say so.
    func testTheUpdateNoteNamesTheDownloadHost() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { dir.deleteLastPathComponent() }
        let text = try String(contentsOf: dir.appendingPathComponent("scripts/lib-sparkle.sh"), encoding: .utf8)
        let line = try XCTUnwrap(text.split(separator: "\n").first { $0.hasPrefix("SPARKLE_DOWNLOAD_BASE=") })
        let url = line.dropFirst("SPARKLE_DOWNLOAD_BASE=".count).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
        let host = try XCTUnwrap(URL(string: url)?.host)
        XCTAssertEqual(host, "github.com")
        XCTAssertTrue(AboutStrings.updateNote.text.contains(host), "the update note does not name \(host)")
        XCTAssertTrue(AboutStrings.checkNowHelp.text.contains(host), "Check now's help does not name \(host)")
    }

    func testTheNamedAddressIsTheOneTheReleaseScriptsBake() throws {
        // scripts/lib-sparkle.sh holds the feed address once; the words shown to the person must name its host.
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { dir.deleteLastPathComponent() }
        let text = try String(contentsOf: dir.appendingPathComponent("scripts/lib-sparkle.sh"), encoding: .utf8)
        let line = try XCTUnwrap(text.split(separator: "\n").first { $0.hasPrefix("SPARKLE_FEED_URL=") })
        let url = line.dropFirst("SPARKLE_FEED_URL=".count).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
        let host = try XCTUnwrap(URL(string: url)?.host)
        for s in [AboutStrings.updateNote, .dailyCheckHelp, .checkNowHelp, .a11yCheckNow] {
            XCTAssertTrue(s.text.contains(host), "\(s) does not name \(host)")
        }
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
