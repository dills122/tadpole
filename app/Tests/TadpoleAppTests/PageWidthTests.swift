import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleApp

/// FIX-PAGE-WIDTH (owner request 2026-12-11): every main-window screen uses the full width of its pane, with the same
/// padding on the left and the right, like the Worktrees table. Before the fix the text screens stopped at a 720 pt
/// column (and the Settings form at 640) and left an empty strip on the right.
///
/// Frames are read from the real `MainWindowView` hosted in an `NSWindow` that is never shown (nothing is drawn on the
/// display). "Painted" is the right-most pixel column of the pane that differs from the pane's background, read from an
/// offscreen bitmap: it catches a cap inside a screen that the column frame alone would not see. [measured offscreen]
@MainActor
final class PageWidthTests: XCTestCase {
    static let widths: [CGFloat] = [860, 1100, 1400, 1800]
    private let inset = UISpacing.windowInset

    struct Measured {
        let pane: CGRect
        let column: CGRect
        /// Right-most painted x inside the pane, or nil when nothing differs from the background.
        let paintedMaxX: CGFloat?
        var leading: CGFloat { column.minX - pane.minX }
        var trailing: CGFloat { pane.maxX - column.maxX }
    }

    @MainActor private final class Hosted {
        let host: NSHostingView<AnyView>
        let window: NSWindow
        init(_ view: some View, width: CGFloat, height: CGFloat) {
            host = NSHostingView(rootView: AnyView(view))
            window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled, .resizable],
                              backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: .aqua)
            window.contentView = host
            window.setContentSize(CGSize(width: width, height: height))
            host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        }

        func settle() {
            for _ in 0..<4 {
                host.layoutSubtreeIfNeeded()
                RunLoop.current.run(until: Date().addingTimeInterval(0.03))
            }
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
        }

        /// Right-most x (points, host coordinates) in `rect` whose pixel differs from the colour at `background`.
        func paintedMaxX(in rect: CGRect, background: CGPoint) -> CGFloat? {
            guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return nil }
            host.cacheDisplay(in: host.bounds, to: rep)
            let scale = CGFloat(rep.pixelsWide) / host.bounds.width
            func px(_ x: CGFloat, _ y: CGFloat) -> (Int, Int, Int)? {
                // The capture has no window background (alpha 0 where nothing is drawn), and a card is black at a
                // few per cent: composite over white so both compare as drawn.
                guard let c = rep.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB) else { return nil }
                let over = { (v: CGFloat) in Int((v * c.alphaComponent + (1 - c.alphaComponent)) * 255) }
                return (over(c.redComponent), over(c.greenComponent), over(c.blueComponent))
            }
            guard let bg = px(background.x, background.y) else { return nil }
            let minX = Int(rect.minX), maxX = Int(rect.maxX) - 1
            var x = maxX
            while x >= minX {
                var y = rect.minY
                while y < rect.maxY {
                    if let p = px(CGFloat(x), y), abs(p.0 - bg.0) + abs(p.1 - bg.1) + abs(p.2 - bg.2) > 12 { return CGFloat(x) + 1 }
                    y += 1
                }
                x -= 1
            }
            return nil
        }
    }

    /// Lays the window out at `width` on the model's current section and measures the page.
    private func measure(_ model: AppModel, width: CGFloat, height: CGFloat = 680, _ what: String,
                         file: StaticString = #filePath, line: UInt = #line) throws -> Measured {
        let probe = PageLayoutProbe()
        let hosted = Hosted(MainWindowView(model: model).environment(\.pageLayoutProbe, probe), width: width, height: height)
        hosted.settle()
        let pane = try XCTUnwrap(probe.pane, "\(what): the page reported no pane", file: file, line: line)
        let column = try XCTUnwrap(probe.column, "\(what): the page reported no column", file: file, line: line)
        // Scan the screen's body (under the title and the notices, such as the full-width "service is not running"
        // banner) where it is visible, from the leading padding to the pane's edge. The background is read in the
        // trailing padding, where nothing is drawn.
        let body = probe.body ?? column
        let top = max(body.minY, pane.minY + inset)
        let bottom = min(body.maxY, pane.maxY - 1)
        // The capture starts at the pane's top: the toolbar's band above it is not drawn offscreen.
        let scan = CGRect(x: pane.minX + inset, y: top - pane.minY, width: pane.width - inset - 1, height: max(1, bottom - top))
        let painted = hosted.paintedMaxX(in: scan, background: CGPoint(x: pane.maxX - 4, y: inset + 2))
        hosted.window.contentView = nil
        return Measured(pane: pane, column: column, paintedMaxX: painted)
    }

    /// `scroller`: the width of the legacy vertical scroller the page is shown beside, 0 for overlay scrollers. The
    /// scroller sits outside the column's padding, so the trailing space is then exactly the padding plus the scroller:
    /// nothing else is accepted, so a page that stops short of the edge still fails.
    private func assertFullWidth(_ m: Measured, window width: CGFloat, _ what: String, painted: Bool, scroller: CGFloat = 0,
                                 file: StaticString = #filePath, line: UInt = #line) {
        let report = "\(what) at \(Int(width)): pane x \(m.pane.minX)...\(m.pane.maxX) column x \(m.column.minX)...\(m.column.maxX)"
            + " painted to \(m.paintedMaxX.map { "\($0)" } ?? "-")"
        print("PAGE-WIDTH \(report)")
        // The pane is the window less the sidebar: nothing narrows the page itself.
        XCTAssertGreaterThan(m.pane.width, width - MainWindowMetrics.sidebarMax - 2, report, file: file, line: line)
        XCTAssertEqual(m.leading, inset, accuracy: 1, "leading padding: \(report)", file: file, line: line)
        let trailing = inset + scroller
        XCTAssertEqual(m.trailing, trailing, accuracy: 1, "trailing padding (scroller \(scroller)): \(report)", file: file, line: line)
        XCTAssertEqual(m.column.width, m.pane.width - m.leading - trailing, accuracy: 1, "column width: \(report)", file: file, line: line)
        if painted {
            // Something on the screen (a card, a divider, a right-aligned button) reaches the column's right edge,
            // and nothing is drawn in the trailing padding.
            let maxX = m.paintedMaxX ?? 0
            XCTAssertGreaterThan(maxX, m.column.maxX - 24, "empty strip on the right: \(report)", file: file, line: line)
            XCTAssertLessThanOrEqual(maxX, m.column.maxX + 1, "drawn into the trailing padding: \(report)", file: file, line: line)
        }
    }

    private func spaceSource() throws -> ScriptedSpaceSource {
        let result: WorktreesListResult = try golden("worktrees.list")
        return ScriptedSpaceSource(lists: [result.worktrees])
    }

    // MARK: - Screens without a repository

    func testOverviewUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel(emptyRepos: false)
        await model.repos.refresh()
        await model.open(section: .overview)
        for width in Self.widths {
            assertFullWidth(try measure(model, width: width, "Overview"), window: width, "Overview", painted: true)
        }
        await model.stop()
    }

    func testLaunchersUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel()
        await model.open(section: .launcherCoverage)
        for width in Self.widths {
            // With no service the section holds only sentences; its rows with their buttons are measured below.
            assertFullWidth(try measure(model, width: width, "Launchers"), window: width, "Launchers", painted: false)
        }
        await model.stop()
    }

    /// The Settings page is taller than the window, so it scrolls and a legacy scroller is shown. Under overlay scrollers the column fills the pane to
    /// its padding; under legacy ones (a Mac with only a mouse, the macOS CI runner, #688) the scroller sits beside it.
    /// Both are run, forced in-process, so the result does not depend on the host's scroll bar setting.
    func testSettingsUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel()
        await model.open(section: .settings)
        // Folded (owner decision 2026-12-15) the page fits the window; with every section open it is taller again, so
        // the legacy scroller still has to sit beside the column.
        let settings = try XCTUnwrap(model.workspace.settings)
        for section in SettingsSection.allCases { settings.setOpen(section, true) }
        for (style, scroller) in [(NSScroller.Style.overlay, CGFloat(0)), (.legacy, ScrollerStyle.legacyWidth)] {
            try await ScrollerStyle.with(style) {
                for width in Self.widths {
                    // With no service the form does not load; the column is still measured. The form itself is below.
                    assertFullWidth(try measure(model, width: width, "Settings"), window: width, "Settings \(style == .legacy ? "legacy" : "overlay")",
                                    painted: false, scroller: scroller)
                }
            }
        }
        await model.stop()
    }

    func testAttentionUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel()
        await model.open(section: .attention)
        for width in Self.widths {
            assertFullWidth(try measure(model, width: width, "Attention"), window: width, "Attention", painted: false)
        }
        await model.stop()
    }

    func testARepositoryChooserUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel(emptyRepos: false)
        await model.repos.refresh()
        await model.open(section: .space)
        XCTAssertNil(model.workspace.space, "no repository is open, so the chooser shows")
        for width in Self.widths {
            assertFullWidth(try measure(model, width: width, "Space chooser"), window: width, "Space chooser", painted: true)
        }
        await model.stop()
    }

    // MARK: - A repository's screens

    func testSpaceUsesTheFullWidthAtEveryWindowWidth() async throws {
        let model = makeWindowTestModel(emptyRepos: false, space: try spaceSource())
        await model.repos.refresh()
        await model.openRepository("repo_a", section: .space)
        await model.workspace.space?.refresh()
        XCTAssertNotNil(model.workspace.space)
        for width in Self.widths {
            assertFullWidth(try measure(model, width: width, "Space"), window: width, "Space", painted: true)
        }
        await model.stop()
    }

    func testCleanupUsesTheFullWidthAtEveryWindowWidth() async throws {
        let performer = ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")])
        let model = makeWindowTestModel(emptyRepos: false, cleanup: performer)
        await model.repos.refresh()
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertNotNil(model.workspace.cleanup)
        for width in Self.widths {
            assertFullWidth(try measure(model, width: width, "Cleanup"), window: width, "Cleanup", painted: true)
        }
        await model.stop()
    }

    /// The Worktrees table already filled its pane before this change; it must stay exactly so.
    func testTheWorktreesTableScreenIsUnchanged() async throws {
        let model = makeWindowTestModel(emptyRepos: false)
        await model.repos.refresh()
        await model.openRepository("repo_a")
        XCTAssertEqual(model.section, .worktrees)
        for width in Self.widths {
            let m = try measure(model, width: width, "Worktrees")
            assertFullWidth(m, window: width, "Worktrees", painted: false)
        }
        await model.stop()
    }

    // MARK: - Inside a screen

    /// Hosts `view` in a column as wide as the page's at each window width, and checks that what it draws reaches
    /// the column's right edge: the view sets no narrower width of its own.
    private func assertFillsColumn(_ view: some View, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        for width in Self.widths {
            let column = width - MainWindowMetrics.sidebarIdeal - 2 * inset
            let height: CGFloat = 900
            let hosted = Hosted(
                view.frame(width: column, alignment: .topLeading).padding(inset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading),
                width: column + 2 * inset, height: height)
            hosted.settle()
            let painted = hosted.paintedMaxX(
                in: CGRect(x: inset, y: inset, width: column + inset - 1, height: height - 2 * inset), background: CGPoint(x: 2, y: 2))
            hosted.window.contentView = nil
            let reached = (painted ?? 0) - inset
            print("PAGE-WIDTH \(what) at \(Int(width)): column \(column) painted to \(reached)")
            XCTAssertGreaterThan(reached, column - 24, "\(what) stops short of its column at \(Int(width))", file: file, line: line)
            XCTAssertLessThanOrEqual(reached, column + 1, "\(what) draws past its column at \(Int(width))", file: file, line: line)
        }
    }

    /// The Settings form has no width of its own: its dividers reach the column's right edge at every width.
    func testTheSettingsFormFillsItsColumn() {
        let presentation = SettingsPresentation.make(
            app: nil, overrides: [], status: nil, repos: [], shim: .first(dir: "/s"), serviceDown: false)
        assertFillsColumn(SettingsContentView(presentation: presentation), "Settings form")
    }

    /// The Launchers rows put Set Up and Undo at the column's right edge at every width.
    func testTheLaunchersRowsFillTheirColumn() async {
        let model = LaunchersModel(runner: FixtureRunner(fixture: "launchers-list"))
        await model.refresh()
        assertFillsColumn(LaunchersSectionView(model: model), "Launchers rows")
    }
}

/// Answers every run with one of the Setup tests' fixtures (`app/Tests/TadpoleSetupTests/Fixtures`).
private struct FixtureRunner: SetupRunner {
    let fixture: String

    func run(arguments: [String]) async throws -> SetupRunOutput {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("TadpoleSetupTests/Fixtures/\(fixture).json")
        return SetupRunOutput(exitCode: 0, stdout: try String(contentsOf: url, encoding: .utf8), stderr: "")
    }
}
