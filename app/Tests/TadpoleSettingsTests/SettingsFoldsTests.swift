import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleSettings

/// Settings with its rarely-changed sections folded (owner decision 2026-12-15, variant B): what each folded line says,
/// which lines carry a marker, the rule that every section starts folded unless it needs a look, and that nothing is
/// remembered. The golden settings, status and repositories: idle after 30 days with 1 override, / at 182.4 GB free with
/// a 20 GB minimum, /Volumes/Work offline, "renderer" paused.
@MainActor
final class SettingsFoldsTests: XCTestCase {
    func present(
        shim: ShimState = .installed(dir: "/opt/tadpole/shimbin"), serviceDown: Bool = false, login: LoginItemState = .on,
        settings: (inout [String: Any]) -> Void = { _ in }, status: (inout [String: Any]) -> Void = { _ in }
    ) throws -> SettingsPresentation {
        let s: SettingsGetResult = try golden("settings.get", edit: settings)
        let st: StatusResult = try golden("diagnostics.status", edit: status)
        let repos = try (golden("repos.list") as ReposListResult).repos
        return .make(app: s.app, overrides: s.repoOverrides, status: st, repos: repos, shim: shim, serviceDown: serviceDown, login: login)
    }

    static let below: (inout [String: Any]) -> Void = { r in
        var v = r["volumes"] as! [[String: Any]]
        v[0]["free_bytes"] = 5_000_000_000
        r["volumes"] = v
    }

    // MARK: What a folded line says

    func testEachFoldedLineSaysItsCurrentValue() throws {
        let p = try present()
        XCTAssertEqual(p.summary(.lowSpace), "/: 182.4 GB free · /Volumes/Work: offline")
        XCTAssertEqual(p.summary(.paused), "1: renderer")
        XCTAssertEqual(p.summary(.cleanup), "1 repository uses its own number")
        XCTAssertEqual(p.summary(.shim), "Installed in /opt/tadpole/shimbin")
        XCTAssertNil(p.summary(.updateNote))
        XCTAssertEqual(p.summary(.help), "License, report a problem, links")
        for section in SettingsSection.allCases { XCTAssertFalse(section.title.isEmpty) }
    }

    func testFoldedLinesSayNoneOrNothingWhenThereIsNothing() throws {
        let p = try present(settings: { $0["repo_overrides"] = [] }, status: { $0["volumes"] = [] })
        XCTAssertEqual(p.summary(.lowSpace), "No volume reported yet")
        XCTAssertNil(p.summary(.cleanup), "every repository uses the number above")
        XCTAssertEqual(try present(status: { _ in }).pausedSummary, "1: renderer")
    }

    func testTheFoldedSentencesAreTheOldOnesWordForWord() throws {
        let p = try present()
        XCTAssertEqual(
            p.inactivityText,
            "A worktree with no activity for 30 days counts as idle. 1 repository uses its own number. "
                + "Idle alone never makes a worktree ready to remove.")
        XCTAssertTrue(p.inactivityText.hasSuffix(SettingsPresentation.idleNeverRemoves), "the line kept in sight is the old one")
        XCTAssertEqual(p.overridesLine, "1 repository uses its own number.")
        let none = try present(settings: { $0["repo_overrides"] = [] })
        XCTAssertEqual(none.inactivityText, "A worktree with no activity for 30 days counts as idle. Idle alone never makes a worktree ready to remove.")
    }

    func testStartAtLoginHasOneShortLineAndTheFullSentenceStays() throws {
        let on = try present(login: .on).startup
        XCTAssertEqual(on.shortText, "Opens when you log in.")
        XCTAssertEqual(on.text, "Tadpole opens when you log in. Turn this off to remove the login item.")
        XCTAssertEqual(try present(login: .off).startup.shortText, "Does not open when you log in.")
        let unavailable = try present(login: .unavailable("Start at login is not available here.")).startup
        XCTAssertEqual(unavailable.shortText, unavailable.text, "a reason is never shortened")
    }

    // MARK: Markers (safety)

    func testAVolumeBelowItsMinimumMarksTheFoldedLine() throws {
        XCTAssertNil(try present().marker(.lowSpace))
        let p = try present(status: Self.below)
        XCTAssertEqual(p.marker(.lowSpace), "Below minimum")
        XCTAssertTrue(p.needsLook(.lowSpace))
    }

    func testAShimThatIsNotFirstOrMissingMarksItsLine() throws {
        XCTAssertNil(try present(shim: .first(dir: "/s")).marker(.shim))
        XCTAssertNil(try present(shim: .installed(dir: "/s")).marker(.shim))
        XCTAssertEqual(try present(shim: .notFirst(shimDir: "/s", firstGit: "/usr/bin/git")).marker(.shim), "Not first on this app's PATH")
        XCTAssertEqual(try present(shim: .notFound(firstGit: nil)).marker(.shim), "Not installed")
        for section: SettingsSection in [.paused, .cleanup, .updateNote, .help] {
            XCTAssertNil(try present(status: Self.below).marker(section), "\(section) never needs a look")
        }
    }

    /// Review of #873: a saved "decline new worktrees" has no effect yet (#371); its sentence is inside the fold, so the
    /// folded line is marked even when no volume is below its minimum.
    func testASavedDeclineThatHasNoEffectYetMarksTheFoldedLine() throws {
        let decline = try present(settings: { r in
            var app = r["app"] as! [String: Any]
            var low = app["low_space"] as! [String: Any]
            low["mode"] = "decline"
            app["low_space"] = low
            r["app"] = app
        })
        XCTAssertEqual(decline.marker(.lowSpace), "Saved choice has no effect yet")
        XCTAssertTrue(decline.lowSpaceText.contains("has no effect yet"), "the sentence the marker points at")
        XCTAssertTrue(decline.needsLook(.lowSpace))
        XCTAssertNil(try present().marker(.lowSpace), "warn only: nothing to mark")
    }

    /// Review of #873: a long value (many paused repositories) stays inside the column: it is cut short instead of
    /// running past the right edge (cut in the middle, like any list of names).
    func testALongFoldedValueStaysInsideTheColumn() {
        let long = (1...20).map { "a-rather-long-repository-name-\($0)" }.joined(separator: ", ")
        for marker: String? in [nil, "Below minimum"] {
            let fold = SettingsFold(.paused, summary: "20: " + long, marker: marker, isExpanded: .constant(false)) { EmptyView() }
            let fitted = NSHostingController(rootView: fold).sizeThatFits(in: CGSize(width: 400, height: 10_000))
            XCTAssertLessThanOrEqual(fitted.width, 400.5, "marker \(marker ?? "none")")
            XCTAssertLessThan(fitted.height, 60, "one line, not a wall of names")
        }
    }

    // MARK: Fold rule

    func testEverySectionStartsFoldedAndOneThatNeedsALookOpensItself() {
        var folds = SettingsFolds()
        for section in SettingsSection.allCases { XCTAssertFalse(folds.isOpen(section, needsLook: false), "\(section)") }
        XCTAssertTrue(folds.isOpen(.lowSpace, needsLook: true), "needs a look: open")
        folds.set(.lowSpace, open: false)
        XCTAssertFalse(folds.isOpen(.lowSpace, needsLook: true), "the person folded it: it stays folded")
        folds.set(.paused, open: true)
        XCTAssertTrue(folds.isOpen(.paused, needsLook: false))
        folds.reset()
        XCTAssertFalse(folds.isOpen(.paused, needsLook: false), "opened again: nothing remembered")
        XCTAssertTrue(folds.isOpen(.lowSpace, needsLook: true), "and a warning opens itself again")
    }

    func testTheModelOpensWhatNeedsALookAndFoldsOnRequest() async throws {
        let m = SettingsModel(
            performer: try FakePerformer(), status: try .seededFromGolden(edit: Self.below), shim: shimOK)
        await m.refresh()
        XCTAssertTrue(m.isOpen(.lowSpace), "a volume below its minimum: open")
        XCTAssertFalse(m.isOpen(.paused))
        m.setOpen(.paused, true)
        m.setOpen(.lowSpace, false)
        XCTAssertTrue(m.isOpen(.paused))
        XCTAssertFalse(m.isOpen(.lowSpace))
        m.foldSections()
        XCTAssertFalse(m.isOpen(.paused))
        XCTAssertTrue(m.isOpen(.lowSpace))
    }

    // MARK: Layout

    private func height<V: View>(_ view: V, width: CGFloat = 609) -> CGFloat {
        let host = NSHostingView(rootView: view.frame(width: width))
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        return host.fittingSize.height
    }

    func testFoldedTheFormIsShortAndEachSectionOpensOnItsOwn() throws {
        let p = try present()
        var open: Set<SettingsSection> = []
        func form() -> SettingsContentView {
            SettingsContentView(presentation: p, isOpen: { open.contains($0) }, setOpen: { _, _ in })
        }
        let folded = height(form())
        for section: SettingsSection in [.lowSpace, .paused, .cleanup, .shim] {
            open = [section]
            XCTAssertGreaterThan(height(form()), folded + 10, "\(section) adds its content when open")
        }
        open = [.lowSpace, .paused, .cleanup, .shim]
        let all = height(form())
        XCTAssertLessThan(folded, all * 0.7, "folded \(folded), all open \(all)")
    }

    func testTheEverydayControlsAreNeverFolded() throws {
        let p = try present()
        let everyday = height(SettingsEverydayView(presentation: p, saved: nil, isSaving: false, onStartAtLogin: { _ in },
                                                   onInactivityDays: { _ in }))
        XCTAssertGreaterThan(everyday, 60, "start at login and the idle days, each with its line")
        let down = try present(serviceDown: true)
        XCTAssertGreaterThan(
            height(SettingsEverydayView(presentation: down, saved: nil, isSaving: false, onStartAtLogin: { _ in }, onInactivityDays: { _ in })),
            everyday + 20, "the service being down is said above them, never folded")
    }

    func testTheFormDrawsLightAndDarkAtTheDefaultAndTheMinimumWidth() throws {
        let p = try present(status: Self.below)
        for width: CGFloat in [849, 609] {
            for dark in [false, true] {
                let view = SettingsContentView(presentation: p, isOpen: { p.needsLook($0) }, setOpen: { _, _ in })
                    .frame(width: width).environment(\.colorScheme, dark ? .dark : .light)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 1
                XCTAssertNotNil(renderer.cgImage, "\(width) \(dark)")
            }
        }
    }
}
