import Foundation
import XCTest
@testable import TadpoleSettings
import TadpoleTestSupport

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

private func info(_ version: String? = "1", build: String? = nil, installed: String? = nil, pending: Bool = false) -> AboutInfo {
    AboutInfo(appVersion: version, build: build, installedVersion: installed, updatePending: pending)
}

@MainActor
final class AboutTests: XCTestCase {
    func make(_ info: AboutInfo = AboutInfo(appVersion: "0.1.0-alpha.1+4d179e4", installedVersion: "0.1.0-alpha.1", updatePending: false),
              links: AboutLinkSet = .current) -> (AboutModel, RecordingOpener) {
        let opener = RecordingOpener()
        return (AboutModel(info: { info }, links: links, opener: opener), opener)
    }

    // MARK: Settings and Help actions

    func testLoginItemsOpensOnlyOnTheExplicitActionAndIsNotABrowserLink() {
        let (model, opener) = make()
        let button = LoginItemsButton(info: model)
        _ = button.body
        model.openLink(id: "loginItems")
        XCTAssertTrue(opener.opened.isEmpty)
        button.open()
        XCTAssertEqual(opener.opened.map(\.absoluteString), ["x-apple.systempreferences:com.apple.LoginItems-Settings.extension"])
    }

    func testHelpButtonsUseTheFourSettingsLinksAndTheirBrowserLabels() {
        let (model, opener) = make()
        let buttons = HelpLinkButtons(links: model.helpInfo.links, open: model.openLink)
        XCTAssertEqual(buttons.links.map(\.id), ["issues", "license", "makerSite", "makerOrganisation"])
        XCTAssertTrue(opener.opened.isEmpty)
        for link in buttons.links {
            XCTAssertTrue(link.accessibilityLabel.hasPrefix(link.title))
            XCTAssertTrue(link.accessibilityLabel.contains("browser"))
            buttons.open(link.id)
        }
        XCTAssertEqual(opener.opened, model.helpInfo.links.map(\.url))
    }

    // MARK: what About shows (owner, 2026-12-11: icon, name, version and build, one or two links, nothing else)

    func testAboutShowsTheNameTheVersionWithItsBuildAndExactlyTwoLinks() {
        let p = AboutPresentation.make(info: info("0.1.0-alpha.2", build: "466"), links: .current)
        XCTAssertEqual(p.name, "Tadpole")
        XCTAssertEqual(p.versionLine, "Version 0.1.0-alpha.2 (466)")
        XCTAssertEqual(p.links.map(\.id), ["repository", "website"])
        XCTAssertEqual(p.links.map(\.url), [AboutLinks.repositoryURL, AboutLinks.websiteURL])
        XCTAssertEqual(AboutLinks.websiteURL.absoluteString, "https://tadpole.shrimpworks.dev")
        XCTAssertEqual(AboutLinks.repositoryURL.absoluteString, "https://github.com/dills122/tadpole")
    }

    func testAVersionWithNoBuildNumberShowsTheVersionAlone() {
        XCTAssertEqual(AboutPresentation.make(info: info("0.1.0-alpha.1+4d179e4"), links: .current).versionLine, "Version 0.1.0-alpha.1+4d179e4")
        XCTAssertEqual(AboutPresentation.make(info: info("1.0", build: ""), links: .current).versionLine, "Version 1.0")
    }

    func testAnAppThatIsNotPackagedSaysSoInsteadOfInventingAVersion() {
        let p = AboutPresentation.make(info: info(nil, build: "466"), links: .current)
        XCTAssertEqual(p.versionLine, AboutStrings.versionUnknown.text)
        XCTAssertFalse(p.versionLine.contains("466"), "no build number without a version")
    }

    /// The owner asked for no paragraphs: every line About draws is one short line, not a sentence of explanation.
    func testEveryLineAboutDrawsIsShortAndNoneIsAParagraph() {
        for state in [info("0.1.0-alpha.2", build: "466"), info(nil), info("2", installed: "1", pending: true)] {
            let p = AboutPresentation.make(info: state, links: .current)
            var lines = [p.name, p.versionLine, p.creditLine, AboutStrings.buttonClose.text] + p.links.map(\.title)
            if p.offersFinishUpdating { lines.append(AboutStrings.finishUpdating.text) }
            for line in lines {
                XCTAssertLessThanOrEqual(line.count, 50, line)
                XCTAssertFalse(line.contains(". "), "\(line) is more than one sentence")
            }
        }
    }

    /// What moved out of About (speed, license, the issue and maker links, Updates) is not drawn there any more, and the
    /// sheet does not scroll. An offscreen view has no accessibility tree, so this is read from the source.
    func testTheAboutViewDrawsNoParagraphNoUpdatesAndNoScrollArea() throws {
        let text = try source("Sources/Settings/AboutViews.swift")
        for gone in ["speedLine", "licenseLine", "updateNote", "updateTitle", "dailyCheck", "checkNow", "installedLine",
                     "helpInfo", "UISection", "ScrollView", "UISheet", "BoundedColumn", "BoundedScroll"] {
            XCTAssertFalse(text.contains(gone), "About still draws or uses \(gone)")
        }
        XCTAssertTrue(text.contains(".accessibilityLabel(link.accessibilityLabel)"), "each link is read with where it goes")
        XCTAssertTrue(text.contains(".keyboardShortcut(.cancelAction)"), "Escape closes About")
    }

    func testFinishUpdatingIsOfferedOnlyWhenAnUpdateIsPending() {
        XCTAssertFalse(AboutPresentation.make(info: info("1", installed: "1"), links: .current).offersFinishUpdating)
        XCTAssertTrue(AboutPresentation.make(info: info("2", installed: "1", pending: true), links: .current).offersFinishUpdating)
    }

    func testTheOtherFactsAreReadWhenDrawnSoAPendingUpdateShowsAtOnce() {
        var pending = false
        let model = AboutModel(info: { AboutInfo(appVersion: "1.1.0", installedVersion: nil, updatePending: pending) })
        model.open()
        XCTAssertFalse(model.presentation.offersFinishUpdating)
        pending = true
        XCTAssertTrue(model.presentation.offersFinishUpdating, "known while About is open")
    }

    // MARK: the facts that left About still exist, under Help and information in Settings

    func testHelpAndInformationKeepsTheSpeedLineTheLicenseAndReportAProblem() {
        let h = HelpInfoPresentation.make(links: .current)
        XCTAssertEqual(h.speedLine, AboutStrings.speedLine.text)
        XCTAssertTrue(h.speedLine.contains("longer than with plain Git"), h.speedLine)
        XCTAssertTrue(h.speedLine.contains("about three times as long in a repository of many small files"), h.speedLine)
        XCTAssertEqual(h.licenseLine, AboutStrings.licenseLine.text)
        XCTAssertTrue(h.licenseLine.contains("Apache License 2.0"))
        XCTAssertEqual(h.links.map(\.id), ["issues", "license", "makerSite", "makerOrganisation"])
        XCTAssertEqual(h.links.first { $0.id == "issues" }?.url, AboutLinks.issuesURL)
        XCTAssertEqual(h.links.first { $0.id == "license" }?.url, AboutLinks.licenseURL)
        XCTAssertEqual(AboutLinks.issuesURL.absoluteString, "https://github.com/dills122/tadpole/issues")
    }

    // MARK: the credit and its placeholders

    /// Owner answer 2026-12-10: the maker is Dylan Steele, credited under Shrimpworks. The owner confirmed the form
    /// (`AboutLinks.creditForm`, 2026-12-10); it puts both names in the line, which About keeps as its small footer line.
    func testTheShippedCreditNamesTheMakerAndShrimpworks() {
        let p = AboutPresentation.make(info: info(), links: .current)
        XCTAssertEqual(AboutLinkSet.current.makerName, "Dylan Steele")
        XCTAssertEqual(AboutLinks.organisationName, "Shrimpworks")
        XCTAssertEqual(p.creditLine, "Made by Dylan Steele at Shrimpworks")
    }

    /// The form is ONE constant: each choice changes only the line, and the owner changes only that constant.
    func testTheCreditFormIsOneChoiceAndEachFormReadsAsTheOwnerAsked() {
        XCTAssertEqual(AboutLinks.creditForm, .personAtOrganisation, "the form the owner confirmed, 2026-12-10")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: "Dylan Steele", organisation: "Shrimpworks"),
                       "Made by Dylan Steele at Shrimpworks")
        XCTAssertEqual(AboutCreditForm.organisationOnly.line(name: "Dylan Steele", organisation: "Shrimpworks"), "Made by Shrimpworks")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: nil, organisation: "Shrimpworks"), "Made by Shrimpworks")
        XCTAssertEqual(AboutCreditForm.personAtOrganisation.line(name: "", organisation: "Shrimpworks"), "Made by Shrimpworks")
    }

    /// The owner's final answer (2026-12-10, Q20): the maker's site is https://dsteele.dev and the Shrimpworks page is
    /// https://shwimp.studio. Nothing else is guessed. They are listed under Help and information now (2026-12-11).
    func testTheShippedMakerAddressesAreExactlyWhatTheOwnerGave() {
        XCTAssertEqual(AboutLinkSet.current.makerSite?.absoluteString, "https://dsteele.dev")
        XCTAssertEqual(AboutLinkSet.current.makerOrganisation?.absoluteString, "https://shwimp.studio")
        XCTAssertEqual(AboutLinkSet.current.unset, [])
        XCTAssertEqual(AboutLinks.placeholders, [])
    }

    /// No dead or placeholder link: every link the app ships (About's two and Help and information's four) is https, on a
    /// host the owner or the repository named, with no placeholder text; the model opens exactly those addresses.
    func testNoDeadOrPlaceholderLinkShowsInTheShippedSet() {
        let (m, opener) = make()
        let all = m.presentation.links + m.helpInfo.links
        XCTAssertEqual(all.map(\.id), ["repository", "website", "issues", "license", "makerSite", "makerOrganisation"])
        let hosts = ["repository": "github.com", "website": "tadpole.shrimpworks.dev", "issues": "github.com", "license": "github.com",
                     "makerSite": "dsteele.dev", "makerOrganisation": "shwimp.studio"]
        for l in all {
            XCTAssertEqual(l.url.scheme, "https", l.id)
            XCTAssertEqual(l.url.host, hosts[l.id], l.id)
            XCTAssertNil(l.url.user, l.id)
            XCTAssertNil(l.url.query, l.id)
            XCTAssertNil(l.url.fragment, l.id)
            let text = l.url.absoluteString.lowercased()
            for word in ["example", "placeholder", "todo", "tbd", "localhost", "<", "{", " "] { XCTAssertFalse(text.contains(word), "\(l.id): \(text)") }
        }
        for l in all { m.openLink(id: l.id) }
        XCTAssertEqual(opener.opened, all.map(\.url))
        XCTAssertEqual(opener.opened.count, 6)
    }

    /// A maker link shows only when its address is set: with the addresses removed, nothing is drawn for them.
    func testALinkIsDrawnOnlyWhenItsAddressIsSet() {
        let none = AboutLinkSet(makerName: "Dylan Steele", makerSite: nil, makerOrganisation: nil)
        XCTAssertEqual(HelpInfoPresentation.make(links: none).links.map(\.id), ["issues", "license"])
        XCTAssertEqual(AboutPresentation.make(info: info(), links: none).links.map(\.id), ["repository", "website"])
        XCTAssertEqual(none.unset, ["makerSite", "makerOrganisation"])
        let (m, opener) = make(links: none)
        m.openLink(id: "makerSite")
        m.openLink(id: "makerOrganisation")
        XCTAssertEqual(opener.opened, [])
        XCTAssertEqual(AboutLinkSet(makerName: nil, makerSite: nil, makerOrganisation: nil).unset, ["makerName", "makerSite", "makerOrganisation"])
    }

    func testSuppliedValuesAppearAndOnlyThose() {
        XCTAssertEqual(AboutPresentation.make(info: info(), links: everyLinkSet).creditLine, "Made by Alex Example at Shrimpworks")
        XCTAssertEqual(HelpInfoPresentation.make(links: everyLinkSet).links.map(\.id), ["issues", "license", "makerSite", "makerOrganisation"])
        let onlySite = AboutLinkSet(makerName: nil, makerSite: URL(string: "https://shrimpworks.example/site"), makerOrganisation: nil)
        XCTAssertEqual(HelpInfoPresentation.make(links: onlySite).links.map(\.id), ["issues", "license", "makerSite"])
        XCTAssertEqual(AboutPresentation.make(info: info(), links: onlySite).creditLine, "Made by Shrimpworks")
    }

    func testEveryLinkHasWordsAndAnAccessibilityLabelNamingWhereItGoes() {
        let (m, _) = make(links: everyLinkSet)
        for l in m.presentation.links + m.helpInfo.links {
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

    func testALinkOpensOnlyAnAddressTheAppListed() {
        let (m, opener) = make(links: everyLinkSet)
        m.openLink(id: "makerSite")
        XCTAssertEqual(opener.opened, [URL(string: "https://shrimpworks.example/site")!])
        m.openLink(id: "website")
        XCTAssertEqual(opener.opened.last, AboutLinks.websiteURL)
        m.openLink(id: "nonsense")
        XCTAssertEqual(opener.opened.count, 2)
    }

    func testNoAppSourceUsesTheNetwork() throws {
        let sources = appSourceURL()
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
        m.perform("close")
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
        let m = AboutModel(info: { info("2", installed: "1", pending: true) }, links: .current, opener: opener, onFinishUpdating: { asked += 1 })
        m.finishUpdating()
        XCTAssertEqual(asked, 1)
        XCTAssertEqual(opener.opened, [])
    }

    // MARK: helpers

    func source(_ path: String) throws -> String {
        try String(contentsOf: appDirectory().appendingPathComponent(path), encoding: .utf8)
    }
}
