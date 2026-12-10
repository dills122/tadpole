import Foundation
import XCTest
@testable import TadpoleSettings

final class RecordingOpener: LinkOpening, @unchecked Sendable {
    // Guarded by `lock`: tests read `opened` after the model call returns.
    private let lock = NSLock()
    private var urls: [URL] = []
    var opened: [URL] { lock.lock(); defer { lock.unlock() }; return urls }
    func open(_ url: URL) { lock.lock(); urls.append(url); lock.unlock() }
}

private let everyLinkSet = AboutLinkSet(
    makerName: "Alex Example", makerSite: URL(string: "https://shrimpworks.example/site"),
    makerOrganisation: URL(string: "https://shrimpworks.example/org"))

@MainActor
final class AboutTests: XCTestCase {
    func make(_ info: AboutInfo = AboutInfo(appVersion: "0.1.0-alpha.1+4d179e4", installedVersion: "0.1.0-alpha.1", updatePending: false),
              links: AboutLinkSet = .current) -> (AboutModel, RecordingOpener) {
        let opener = RecordingOpener()
        return (AboutModel(info: { info }, links: links, opener: opener), opener)
    }

    // MARK: what it shows

    func testShowsTheVersionTheLicenseAndTheRepositoryLink() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "0.1.0-alpha.1+4d179e4", installedVersion: nil, updatePending: false), links: .current)
        XCTAssertEqual(p.versionLine, "Version 0.1.0-alpha.1+4d179e4")
        XCTAssertEqual(p.licenseLine, AboutStrings.licenseLine.text)
        XCTAssertTrue(p.licenseLine.contains("Apache License 2.0"))
        XCTAssertEqual(p.links.map(\.id), ["repository", "license"])
        XCTAssertEqual(p.links.first { $0.id == "repository" }?.url, AboutLinks.repositoryURL)
    }

    func testAnAppThatIsNotPackagedSaysSoInsteadOfInventingAVersion() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: nil, installedVersion: nil, updatePending: false), links: .current)
        XCTAssertEqual(p.versionLine, AboutStrings.versionUnknown.text)
    }

    func testTheInstalledProgramsLineShowsOnlyWhenItDiffersOrIsWorthKnowing() {
        let same = AboutPresentation.make(info: AboutInfo(appVersion: "1.0.0", installedVersion: "1.0.0", updatePending: false), links: .current)
        XCTAssertNil(same.installedLine)
        let differs = AboutPresentation.make(info: AboutInfo(appVersion: "1.1.0", installedVersion: "1.0.0", updatePending: true), links: .current)
        XCTAssertEqual(differs.installedLine, AboutStrings.installedLine.filled(["version": "1.0.0"]))
        let none = AboutPresentation.make(info: AboutInfo(appVersion: "1.1.0", installedVersion: nil, updatePending: false), links: .current)
        XCTAssertNil(none.installedLine, "no record, nothing claimed")
    }

    func testFinishUpdatingIsOfferedOnlyWhenAnUpdateIsPending() {
        XCTAssertFalse(AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: "1", updatePending: false), links: .current).offersFinishUpdating)
        XCTAssertTrue(AboutPresentation.make(info: AboutInfo(appVersion: "2", installedVersion: "1", updatePending: true), links: .current).offersFinishUpdating)
    }

    // Changed on purpose (updates, slice 1): the note is the one for an app that has the update client (daily check off), the
    // state this test is about. The claim is unchanged: it never checks by itself. The no-client wording is in UpdateCheckingTests.
    func testCheckForUpdatesSaysTheAppDoesNotCheckByItself() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: .current,
                                       updates: UpdateState(isAvailable: true, dailyCheckOn: false))
        XCTAssertEqual(p.updateNote, AboutStrings.updateNote.text)
        XCTAssertTrue(AboutStrings.updateNote.text.contains("never checks"))
    }

    // MARK: the credit and its placeholders

    func testWithNothingSuppliedTheCreditNamesTheOrganisationAndShowsNoLinks() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: .current)
        XCTAssertEqual(p.creditLine, "Made by Shrimpworks")
        XCTAssertEqual(p.links.map(\.id), ["repository", "license"], "a link shows only when its address is set")
    }

    func testEveryPlaceholderIsListedAndTheShippedSetHasNoneFilledIn() {
        XCTAssertEqual(AboutLinks.placeholders, ["makerName", "makerSite", "makerOrganisation"])
        XCTAssertEqual(AboutLinkSet.current.unset, ["makerName", "makerSite", "makerOrganisation"])
    }

    func testSuppliedValuesAppearAndOnlyThose() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: everyLinkSet)
        XCTAssertEqual(p.creditLine, "Made by Alex Example at Shrimpworks")
        XCTAssertEqual(p.links.map(\.id), ["repository", "license", "makerSite", "makerOrganisation"])
        let onlySite = AboutLinkSet(makerName: nil, makerSite: URL(string: "https://shrimpworks.example/site"), makerOrganisation: nil)
        let q = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: onlySite)
        XCTAssertEqual(q.links.map(\.id), ["repository", "license", "makerSite"])
        XCTAssertEqual(q.creditLine, "Made by Shrimpworks")
    }

    func testEveryLinkHasWordsAndAnAccessibilityLabelNamingWhereItGoes() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: everyLinkSet)
        for l in p.links {
            XCTAssertFalse(l.title.isEmpty, l.id)
            XCTAssertTrue(l.accessibilityLabel.contains("browser"), "\(l.id) says it opens the browser")
        }
    }

    // MARK: no network, nothing before a click

    func testOpeningAboutOpensNoAddress() {
        let (m, opener) = make()
        m.open()
        XCTAssertTrue(m.isOpen)
        XCTAssertEqual(opener.opened, [])
    }

    // Changed on purpose (updates, slice 1): the button is now "Check now" and `checkNow()`. With no update client in the
    // copy (`make()` wires none) it still opens the Releases page and nothing else; the assertions are unchanged.
    func testCheckNowWithoutAnUpdateClientOpensTheReleasesPageAndNothingElse() {
        let (m, opener) = make()
        m.open()
        m.checkNow()
        XCTAssertEqual(opener.opened, [AboutLinks.releasesURL])
        XCTAssertEqual(AboutLinks.releasesURL.absoluteString, AboutLinks.repositoryURL.absoluteString + "/releases")
    }

    func testALinkOpensOnlyAnAddressThePageListed() {
        let (m, opener) = make(links: everyLinkSet)
        m.openLink(id: "makerSite")
        XCTAssertEqual(opener.opened, [URL(string: "https://shrimpworks.example/site")!])
        m.openLink(id: "nonsense")
        XCTAssertEqual(opener.opened.count, 1)
    }

    func testNoAppSourceUsesTheNetwork() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { dir.deleteLastPathComponent() }
        let sources = dir.appendingPathComponent("Sources")
        let banned = ["URLSession", "URLRequest", "NWConnection", "NSURLConnection", "CFNetwork"]
        for case let url as URL in FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            for word in banned { XCTAssertFalse(text.contains(word), "\(url.lastPathComponent) uses \(word)") }
        }
    }

    // MARK: sheet rules and words

    func testTheSheetFollowsTheRulesAndNothingInItIsDestructive() {
        let (m, _) = make()
        XCTAssertTrue(m.spec.followsTheRules)
        XCTAssertFalse(m.spec.buttons.contains { $0.kind == .destructive })
        XCTAssertEqual(m.spec.buttons.filter(\.answersEscape).count, 1)
    }

    func testCloseClosesAndNeverReopensByItself() {
        let (m, _) = make()
        m.open()
        m.close()
        XCTAssertFalse(m.isOpen)
    }

    func testNoSentenceUsesJargon() {
        for s in AboutStrings.allCases {
            for word in ["JSON", "CLI", "nil", "Optional(", "protected", "error"] { XCTAssertFalse(s.text.contains(word), "\(s) uses \(word)") }
        }
        XCTAssertEqual(Set(AboutStrings.allCases.map(\.text)).count, AboutStrings.allCases.count)
    }

    func testTheFinishUpdatingButtonCallsBackAndOpensNothing() {
        let opener = RecordingOpener()
        var asked = 0
        let m = AboutModel(info: { AboutInfo(appVersion: "2", installedVersion: "1", updatePending: true) }, links: .current, opener: opener,
                           onFinishUpdating: { asked += 1 })
        m.finishUpdating()
        XCTAssertEqual(asked, 1)
        XCTAssertEqual(opener.opened, [])
    }
}
