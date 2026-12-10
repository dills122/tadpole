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
        XCTAssertEqual(p.links.map(\.id), ["repository", "issues", "license"])
        XCTAssertEqual(p.links.first { $0.id == "repository" }?.url, AboutLinks.repositoryURL)
        XCTAssertEqual(p.links.first { $0.id == "issues" }?.url, AboutLinks.issuesURL)
        XCTAssertEqual(AboutLinks.issuesURL.absoluteString, "https://github.com/dills122/tadpole/issues")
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

    /// #526 F12: the privacy sentence claims only what was read from Sparkle's source: its own name and version header
    /// plus the ordinary headers any web request carries ([unverified] on a real Mac: no request was captured). It must not
    /// slide back to a broader claim such as "nothing about your Mac".
    func testTheUpdateNoteClaimsOnlyWhatWasCheckedAboutTheRequest() {
        let note = AboutStrings.updateNote.text
        XCTAssertTrue(note.contains("the ordinary headers any web request carries"), note)
        XCTAssertTrue(note.contains("no system profile"), note)
        XCTAssertFalse(note.contains("nothing about your Mac"), note)
    }

    // MARK: the installed version is read when About opens (#526 F11), never while it draws

    func testTheInstalledVersionIsReadWhenAboutOpensAndNotWhileItDraws() {
        var reads = 0
        var installed: String? = "1.0.0"
        let model = AboutModel(
            info: { AboutInfo(appVersion: "1.1.0", installedVersion: "never used", updatePending: false) },
            installedVersion: { reads += 1; return installed })
        XCTAssertEqual(reads, 0, "building the model reads no file")
        model.open()
        XCTAssertEqual(reads, 1)
        _ = model.presentation
        _ = model.presentation
        _ = model.presentation
        XCTAssertEqual(reads, 1, "drawing reads nothing")
        XCTAssertEqual(model.presentation.installedLine, AboutStrings.installedLine.filled(["version": "1.0.0"]))
        // A setup finished while About was closed: the next open sees it.
        model.close()
        installed = "1.1.0"
        model.open()
        XCTAssertEqual(reads, 2)
        XCTAssertNil(model.presentation.installedLine, "same version as the app: nothing to say")
    }

    func testTheOtherFactsAreStillReadWhenDrawnSoAPendingUpdateShowsAtOnce() {
        var pending = false
        let model = AboutModel(
            info: { AboutInfo(appVersion: "1.1.0", installedVersion: nil, updatePending: pending) },
            installedVersion: { "1.0.0" })
        model.open()
        XCTAssertFalse(model.presentation.offersFinishUpdating)
        pending = true
        XCTAssertTrue(model.presentation.offersFinishUpdating, "known while About is open")
    }

    // MARK: the credit and its placeholders

    /// Owner answer 2026-12-10: the maker is Dylan Steele, credited under Shrimpworks. The form of the line is not chosen yet
    /// (`AboutLinks.creditForm`); the shipped form puts both names in it.
    func testTheShippedCreditNamesTheMakerAndShrimpworks() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: .current)
        XCTAssertEqual(AboutLinkSet.current.makerName, "Dylan Steele")
        XCTAssertEqual(AboutLinks.organisationName, "Shrimpworks")
        XCTAssertEqual(p.creditLine, "Made by Dylan Steele at Shrimpworks")
    }

    /// The form is ONE constant: each choice changes only the line, and the owner changes only that constant.
    func testTheCreditFormIsOneChoiceAndEachFormReadsAsTheOwnerAsked() {
        XCTAssertEqual(AboutLinks.creditForm, .personAtOrganisation, "the form the owner has not yet confirmed")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: "Dylan Steele", organisation: "Shrimpworks"),
                       "Made by Dylan Steele at Shrimpworks")
        XCTAssertEqual(AboutCreditForm.organisationOnly.line(name: "Dylan Steele", organisation: "Shrimpworks"), "Made by Shrimpworks")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: nil, organisation: "Shrimpworks"), "Made by Shrimpworks")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: "", organisation: "Shrimpworks"), "Made by Shrimpworks")
    }

    /// No dead or placeholder link: the two addresses the owner has not supplied are unset, so About lists only the
    /// repository, issues and license links, every one of them a real https address on github.com/dills122/tadpole.
    func testNoDeadOrPlaceholderLinkShowsWhileTheTwoAddressesAreUnset() {
        XCTAssertNil(AboutLinkSet.current.makerSite)
        XCTAssertNil(AboutLinkSet.current.makerOrganisation)
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: .current)
        XCTAssertEqual(p.links.map(\.id), ["repository", "issues", "license"])
        for l in p.links {
            XCTAssertEqual(l.url.scheme, "https", l.id)
            XCTAssertEqual(l.url.host, "github.com", l.id)
            XCTAssertTrue(l.url.absoluteString.hasPrefix("https://github.com/dills122/tadpole"), l.id)
            let text = l.url.absoluteString.lowercased()
            for word in ["example", "placeholder", "todo", "tbd", "localhost", "<", "{"] { XCTAssertFalse(text.contains(word), "\(l.id): \(text)") }
        }
        // The link set the app ships has no maker link, and the model opens nothing for the ids of those two.
        let (m, opener) = make()
        m.openLink(id: "makerSite")
        m.openLink(id: "makerOrganisation")
        XCTAssertEqual(opener.opened, [])
    }

    func testEveryPlaceholderIsListedAndOnlyTheTwoAddressesAreStillUnset() {
        XCTAssertEqual(AboutLinks.placeholders, ["makerSite", "makerOrganisation"])
        XCTAssertEqual(AboutLinkSet.current.unset, ["makerSite", "makerOrganisation"])
        XCTAssertEqual(AboutLinkSet(makerName: nil, makerSite: nil, makerOrganisation: nil).unset, ["makerName", "makerSite", "makerOrganisation"])
    }

    func testSuppliedValuesAppearAndOnlyThose() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: everyLinkSet)
        XCTAssertEqual(p.creditLine, "Made by Alex Example at Shrimpworks")
        XCTAssertEqual(p.links.map(\.id), ["repository", "issues", "license", "makerSite", "makerOrganisation"])
        let onlySite = AboutLinkSet(makerName: nil, makerSite: URL(string: "https://shrimpworks.example/site"), makerOrganisation: nil)
        let q = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: onlySite)
        XCTAssertEqual(q.links.map(\.id), ["repository", "issues", "license", "makerSite"])
        XCTAssertEqual(q.creditLine, "Made by Shrimpworks")
    }

    func testEveryLinkHasWordsAndAnAccessibilityLabelNamingWhereItGoes() {
        let p = AboutPresentation.make(info: AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false), links: everyLinkSet)
        for l in p.links {
            XCTAssertFalse(l.title.isEmpty, l.id)
            XCTAssertTrue(l.accessibilityLabel.contains("browser"), "\(l.id) says it opens the browser")
        }
    }

    /// The sheet is capped at 500 pt and scrolls (UI pass 3); the long Updates text would push the links below the fold.
    /// An offscreen view has no accessibility tree, so VoiceOver reading order is [unverified] and is read from the source.
    func testTheLinksAreDrawnBeforeTheUpdatesText() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { dir.deleteLastPathComponent() }
        let text = try String(contentsOf: dir.appendingPathComponent("Sources/Settings/AboutViews.swift"), encoding: .utf8)
        let links = try XCTUnwrap(text.range(of: "AboutStrings.linksTitle.text"))
        let updates = try XCTUnwrap(text.range(of: "AboutStrings.updateTitle.text"))
        XCTAssertLessThan(links.lowerBound, updates.lowerBound)
        XCTAssertTrue(text.contains(".accessibilityLabel(link.accessibilityLabel)"), "each link is read with where it goes")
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
