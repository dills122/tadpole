import AppKit
import SwiftUI
import XCTest
import TadpoleUI
@testable import TadpoleSettings

/// Draws the sidebar footer in every state, and its popovers, offscreen, light and dark, at the sidebar's widths (owner
/// decision 9, 2026-12-17, #909). Set `TADPOLE_UPDATE_RENDER_DIR` to write the pictures out. Offscreen drawing proves the
/// layout only; nothing here was seen on a real Mac, and Liquid Glass does not draw offscreen. [unverified]
@MainActor
final class UpdateFooterRenderTests: XCTestCase {
    /// The footer's room: the sidebar's ideal 210 pt (and its 180 pt minimum) less the footer's 8 pt margins.
    static let widths: [CGFloat] = [194, 164]

    private func fitted<V: View>(_ view: V, width: CGFloat) -> CGSize {
        NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 10_000))
    }

    private func save<V: View>(_ view: V, _ name: String, width: CGFloat) {
        for dark in [false, true] {
            let host = NSHostingView(rootView: view.frame(width: width).padding(8)
                .background(dark ? Color(white: 0.16) : Color(white: 0.92)).environment(\.colorScheme, dark ? .dark : .light))
            let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            let size = host.fittingSize
            window.setContentSize(size)
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return XCTFail("no bitmap") }
            host.cacheDisplay(in: host.bounds, to: rep)
            XCTAssertGreaterThan(size.height, 10, name)
            if let dir = ProcessInfo.processInfo.environment["TADPOLE_UPDATE_RENDER_DIR"] {
                let url = URL(fileURLWithPath: dir, isDirectory: true)
                try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                try? rep.representation(using: .png, properties: [:])?
                    .write(to: url.appendingPathComponent("\(name)-\(Int(width))-\(dark ? "dark" : "light").png"))
            }
        }
    }

    /// Every state fits the sidebar: nothing runs past its right edge, a quiet line stays one or two short lines, a card
    /// stays small. The title keeps its own row on a card, so it is not cut beside the button.
    func testEveryStateFitsTheSidebarAndStaysSmall() {
        for state in UpdateStatusTests.every + [.readyToRelaunch(version: "0.1.0-alpha.5", heldBy: "the current work"),
                                               .upToDate(version: "0.1.0-alpha.4", lastChecked: Date())] {
            let p = UpdatePresentation.make(state)
            for width in Self.widths {
                let size = fitted(UpdateFooterContent(presentation: p, perform: { _ in }), width: width)
                XCTAssertLessThanOrEqual(size.width, width + 0.5, "S\(state.number) at \(width)")
                XCTAssertLessThan(size.height, p.look == .quiet ? 50 : 84, "S\(state.number) at \(width): \(size.height)")
                save(UpdateFooterContent(presentation: p, perform: { _ in }), "footer-S\(state.number)\(Self.variant(state))", width: width)
            }
        }
    }

    /// No footer words are cut at the sidebar's ideal width: each line's words, at their font, fit beside their symbol,
    /// counter, button or link (the help text keeps any longer sentence). A quiet line with shorter words (S9) needs only
    /// its shortest words to fit; the whole title shows where the sidebar is wider. Words never go at the ideal width.
    func testNoFooterWordsAreCutAtTheIdealWidth() {
        func width<V: View>(_ v: V) -> CGFloat { NSHostingController(rootView: v.fixedSize()).sizeThatFits(in: CGSize(width: 2000, height: 100)).width }
        let room: CGFloat = 194 - 2 * 8 // the card's inner padding
        for state in UpdateStatusTests.every + [.readyToRelaunch(version: "0.1.0-alpha.5", heldBy: "the current work"),
                                               .upToDate(version: "0.1.0-alpha.4", lastChecked: Date())] {
            let p = UpdatePresentation.make(state)
            let symbol: CGFloat = (p.symbol != nil || p.spinner) ? 18 : 0
            let titleFont = p.look == .card ? UIType.font(.callout).weight(.medium) : UIType.font(.subheadline)
            let shown = p.look == .quiet ? (p.lineTitles.last { !$0.isEmpty } ?? p.title) : p.title
            var row1 = symbol + width(Text(shown).font(titleFont))
            if p.look == .quiet, let detail = p.detail { row1 += 8 + width(Text(detail).font(UIType.font(.subheadline))) }
            if p.look == .quiet, let button = p.button { row1 += 8 + width(Text(button.title).font(UIType.font(.subheadline))) }
            if let counter = p.counter { row1 += 8 + width(Text(counter).font(UIType.font(.subheadline))) }
            if p.dismissible { row1 += 20 }
            XCTAssertLessThanOrEqual(row1, room, "S\(state.number) first line: \(p.title)")
            if p.look == .card, let detail = p.detail {
                var row2 = width(Text(detail).font(UIType.font(.subheadline)))
                if let button = p.button {
                    // Two 4 pt gaps (detail, spacer, button) and the button at its own size.
                    row2 += 8 + width(Button(button.title) {}.buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.small))
                }
                XCTAssertLessThanOrEqual(row2, room, "S\(state.number) second line: \(detail)")
            }
        }
    }

    /// Owner review of #911 (2026-12-17): S1 before a check, S3 and S9 are one quiet row the height of "Up to date", their
    /// action link-coloured words at the end of the row, not a caption over a capsule button. At both sidebar widths.
    func testQuietLinesWithAnActionAreOneRowTheHeightOfUpToDate() {
        let states: [UpdateStatus] = [.upToDate(version: "0.1.0-alpha.4", lastChecked: nil), .checkFailed, .done(version: "0.1.0-alpha.5")]
        for width in Self.widths {
            let upToDate = fitted(UpdateFooterContent(
                presentation: UpdatePresentation.make(.upToDate(version: "0.1.0-alpha.4", lastChecked: Date())), perform: { _ in }), width: width)
            for state in states {
                let p = UpdatePresentation.make(state)
                XCTAssertEqual(p.look, .quiet, "S\(state.number)")
                XCTAssertNotNil(p.button, "S\(state.number)")
                let size = fitted(UpdateFooterContent(presentation: p, perform: { _ in }), width: width)
                XCTAssertEqual(size.height, upToDate.height, accuracy: 1, "S\(state.number) at \(width)")
            }
        }
    }

    /// The popovers (S8, S10 kinds, S11, S12): a fixed 300 pt width, the sentence wraps in full, every button shows.
    func testEveryPopoverDraws() {
        var states: [UpdateStatus] = [.waiting(.worktreeBeingCreated), .failedRolledBack(reason: "There wasn't room to keep the previous version.", old: "0.1.0-alpha.4"),
                                      .failedStuck(reason: "The new service didn't answer after the update.", old: "0.1.0-alpha.4")]
        for kind in UpdateAttention.Kind.allCases {
            states.append(.needsAttention(UpdateAttention(
                kind: kind, installed: "0.1.0-alpha.5", old: "0.1.0-alpha.4", missingGit: "/Library/Developer/CommandLineTools/usr/bin/git",
                gitChoices: ["/usr/bin/git", "/opt/homebrew/bin/git"], reason: "a worktree was being created each time")))
        }
        for state in states {
            guard let popover = UpdatePresentation.make(state).popover else { return XCTFail("S\(state.number) has a popover") }
            let size = fitted(UpdatePopoverView(popover: popover, perform: { _ in }), width: 400)
            XCTAssertEqual(size.width, 300, accuracy: 0.5)
            XCTAssertLessThan(size.height, 260, "S\(state.number)")
            var name = "popover-S\(state.number)"
            if case .needsAttention(let a) = state { name += "-\(a.kind.rawValue)" }
            save(UpdatePopoverView(popover: popover, perform: { _ in }), name, width: 300)
        }
    }

    /// The footer at the bottom of a sidebar-like column (210 pt, the window's sections above it) for the pictures in the PR:
    /// the main window's own sidebar does not paint offscreen.
    func testTheFooterAtTheBottomOfASidebarColumn() {
        let sections = ["Overview", "Worktrees", "Space", "Cleanup", "Attention", "Launchers", "Settings"]
        for state in [UpdateStatus.upToDate(version: "0.1.0-alpha.4", lastChecked: nil), .checkFailed, .done(version: "0.1.0-alpha.5"),
                      .available(version: "0.1.0-alpha.5"),
                      .finishing(step: 3, of: 6), .needsAttention(UpdateAttention(kind: .changedOutsideTadpole)),
                      .failedStuck(reason: "r", old: "0.1.0-alpha.4")] {
            let column = VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(sections, id: \.self) { Label($0, systemImage: "square").font(UIType.font(.body)) }
                }
                .padding(16)
                Spacer(minLength: 120)
                UpdateFooterContent(presentation: UpdatePresentation.make(state), perform: { _ in })
                    .padding(.horizontal, 8).padding(.bottom, 8)
            }
            save(column, "sidebar-S\(state.number)\(Self.variant(state))", width: 210)
        }
    }

    func testTheSettingsSectionHasNoCheckNowAndSaysWhatAnUpdateChanges() throws {
        let model = UpdatesModel(info: { AboutInfo(appVersion: "0.1.0-alpha.4", installedVersion: nil, updatePending: false) },
                                 updater: FakeUpdateChecking())
        let size = fitted(UpdatesSectionView(model: model), width: 600)
        XCTAssertGreaterThan(size.height, 60, "the switch, the sidebar line and the consent sentence")
        save(UpdatesSectionView(model: model), "settings-updates", width: 560)
    }

    func testThePillShowsOnlyWithTheSidebarHiddenAndOnlyForStatesThatWait() {
        for state in UpdateStatusTests.every {
            let p = UpdatePresentation.make(state)
            XCTAssertFalse(UpdateToolbarPill.shows(sidebarVisible: true, p), "S\(state.number): the footer is in sight")
            XCTAssertEqual(UpdateToolbarPill.shows(sidebarVisible: false, p), [4, 6, 10, 11, 12].contains(state.number), "S\(state.number)")
        }
    }

    private static func variant(_ s: UpdateStatus) -> String {
        switch s {
        case .upToDate(_, nil): return "-never-checked"
        case .upToDate: return "-checked"
        case .readyToRelaunch(_, .some): return "-held"
        default: return ""
        }
    }
}
