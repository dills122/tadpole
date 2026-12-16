import AppKit
import SwiftUI
import XCTest
import TadpoleUI
@testable import TadpoleSetup

/// Draws the Launchers section and its sheet offscreen, light and dark. Set `TADPOLE_SETUP_RENDER_DIR` to write the
/// pictures out. Offscreen drawing proves the layout in a controlled case only: nothing here has been seen on a real
/// Mac. [unverified]
@MainActor
final class LaunchersViewRenderTests: XCTestCase {
    private func shoot<V: View>(_ view: V, _ name: String, width: CGFloat?, file: StaticString = #filePath, line: UInt = #line) {
        for dark in [false, true] {
            let backdrop = dark ? Color(white: 0.16) : Color(white: 0.93)
            let host = NSHostingView(rootView: view.frame(width: width).background(backdrop)
                .environment(\.colorScheme, dark ? .dark : .light))
            let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            let size = host.fittingSize
            XCTAssertGreaterThan(size.height, 60, name, file: file, line: line)
            XCTAssertLessThanOrEqual(size.height, 2000, name, file: file, line: line)
            window.setContentSize(size)
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
                return XCTFail("no bitmap", file: file, line: line)
            }
            host.cacheDisplay(in: host.bounds, to: rep)
            if let dir = ProcessInfo.processInfo.environment["TADPOLE_SETUP_RENDER_DIR"] {
                let url = URL(fileURLWithPath: dir, isDirectory: true)
                try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                try? rep.representation(using: .png, properties: [:])?
                    .write(to: url.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png"))
            }
        }
    }

    private func output(_ fixture: String) -> Result<SetupRunOutput, SetupRunError> {
        .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text(fixture), stderr: ""))
    }

    func testShellChecklistDrawsWithoutOrderingAWindow() async throws {
        let preview = ShellChecklistTests.preview()
        let model = ShellChecklist(runner: FakeRunner([.success(preview), .success(preview)]))
        await model.load()
        shoot(ShellChecklistView(model: model), "shell-options", width: 452)
        model.select(try XCTUnwrap(model.rows.first), enabled: true)
        await model.load(review: true)
        shoot(ShellChecklistView(model: model), "shell-review", width: 452)
    }

    func testTheSectionDraws() async {
        let model = LaunchersModel(runner: FakeRunner([output("launchers-list")]))
        await model.refresh()
        shoot(LaunchersSectionView(model: model), "launchers-section", width: 720)
        // The page's column at the default window (1100 pt) and at the 860 pt minimum, with what the service saw.
        let seen = LauncherPagePresentationTests.seen
        shoot(LaunchersSectionView(model: model, seen: seen), "launchers-page-1100", width: 849)
        shoot(LaunchersSectionView(model: model, seen: seen), "launchers-page-860", width: 609)
        model.setDetails("orchestrator", open: true)
        model.setDetails(LauncherPagePresentation.othersDisclosure, open: true)
        shoot(LaunchersSectionView(model: model, seen: seen), "launchers-page-open", width: 849)
    }

    private func height<V: View>(_ view: V, width: CGFloat) -> CGFloat {
        let host = NSHostingView(rootView: view.frame(width: width))
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        return host.fittingSize.height
    }

    /// Folded is the default and opening a row's Details grows the page by that row's sentences only; folding again
    /// gives the folded page back (nothing is remembered).
    func testDetailsStayFoldedUntilOpenedAndFoldBack() async {
        let model = LaunchersModel(runner: FakeRunner([output("launchers-list")]))
        await model.refresh()
        let seen = LauncherPagePresentationTests.seen
        let folded = height(LaunchersSectionView(model: model, seen: seen), width: 609)
        model.setDetails("orchestrator", open: true)
        let open = height(LaunchersSectionView(model: model, seen: seen), width: 609)
        XCTAssertGreaterThan(open, folded + 20, "the Details of one row add its sentences and its Undo button")
        model.setDetails(LauncherPagePresentation.othersDisclosure, open: true)
        let both = height(LaunchersSectionView(model: model, seen: seen), width: 609)
        XCTAssertGreaterThan(both, open + 20, "Other programs opens on its own")
        model.foldDetails()
        XCTAssertEqual(height(LaunchersSectionView(model: model, seen: seen), width: 609), folded, accuracy: 0.5)
    }

    /// The folded page is much shorter than the two lists it replaces (one sentence per program, not three).
    func testTheFoldedPageIsShorterThanEveryRowOpen() async {
        let model = LaunchersModel(runner: FakeRunner([output("launchers-list")]))
        await model.refresh()
        let seen = LauncherPagePresentationTests.seen
        let folded = height(LaunchersSectionView(model: model, seen: seen), width: 849)
        for row in model.page(seen: seen)?.rows ?? [] { model.setDetails(row.id, open: true) }
        model.setDetails(LauncherPagePresentation.othersDisclosure, open: true)
        let open = height(LaunchersSectionView(model: model, seen: seen), width: 849)
        XCTAssertLessThan(folded, open * 0.8, "folded \(folded) open \(open)")
    }

    func testEachSheetPhaseDraws() async {
        let model = LaunchersModel(runner: FakeRunner([
            output("launchers-list"), output("launchers-setup-dryrun"), output("launchers-setup-done"), output("launchers-list"),
        ]))
        await model.refresh()
        await model.begin(.setUp, id: "plain_terminal")
        shoot(LauncherSheetView(model: model), "launchers-sheet-preview", width: nil)
        await model.confirm()
        shoot(LauncherSheetView(model: model), "launchers-sheet-result", width: nil)
        model.close()
        let undo = LaunchersModel(runner: FakeRunner([output("launchers-undo-dryrun")]))
        await undo.begin(.undo, id: "plain_terminal")
        shoot(LauncherSheetView(model: undo), "launchers-sheet-undo", width: nil)
        let refused = LaunchersModel(runner: FakeRunner([output("launchers-setup-refused")]))
        await refused.begin(.setUp, id: "cursor")
        shoot(LauncherSheetView(model: refused), "launchers-sheet-refused", width: nil)
    }
}
