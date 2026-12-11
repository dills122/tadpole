import AppKit
import SwiftUI
import XCTest
import TadpoleUI
@testable import TadpoleSettings

/// Draws the About sheet and the Settings Updates and Help sections offscreen, light and dark. Set `TADPOLE_ABOUT_RENDER_DIR`
/// to write the pictures out. Headless only: nothing is shown on a display. Looked at by the author; not seen on a real Mac.
/// [unverified]
@MainActor
final class AboutRenderTests: XCTestCase {
    static var outDir: URL? {
        ProcessInfo.processInfo.environment["TADPOLE_ABOUT_RENDER_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    /// The main window's smallest height (`MainWindowMetrics.minHeight`, 540) less the 40 pt margin a sheet keeps
    /// (`UISheet.maxHeight`): About must fit in it without scrolling.
    static let budget = UISheet<EmptyView>.maxHeight

    static let backdrop: (Bool) -> Color = { $0 ? Color(white: 0.16) : Color(white: 0.93) }

    struct Shot {
        let size: CGSize
        let rep: NSBitmapImageRep
    }

    /// Hosts `view` in a window of `windowSize` (as a sheet's parent would be), lets it take its own fitting size, and
    /// draws it.
    func host<V: View>(_ view: V, dark: Bool, windowSize: CGSize? = nil, name: String,
                       file: StaticString = #filePath, line: UInt = #line) -> Shot? {
        let host = NSHostingView(rootView: view.background(Self.backdrop(dark)).environment(\.colorScheme, dark ? .dark : .light))
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: windowSize ?? .zero), styleMask: [.titled], backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        let size = host.fittingSize
        window.setContentSize(size)
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(size.width), pixelsHigh: Int(size.height), bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        else { XCTFail("no bitmap", file: file, line: line); return nil }
        rep.size = size
        host.cacheDisplay(in: host.bounds, to: rep)
        if let dir = Self.outDir {
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try? rep.representation(using: .png, properties: [:])?.write(to: dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png"))
        }
        return Shot(size: size, rep: rep)
    }

    func about(_ info: AboutInfo) -> AboutModel { AboutModel(info: { info }) }

    // MARK: About

    /// Every state: a fixed small width, a height well inside the sheet budget (so nothing scrolls), the same size in a
    /// window of the minimum size and in a large one, light and dark.
    func testAboutFitsWithoutScrollingInEveryStateAndWindowSize() throws {
        let states: [(String, AboutInfo)] = [
            ("about-shipped", AboutInfo(appVersion: "0.1.0-alpha.2", build: "466", installedVersion: nil, updatePending: false)),
            ("about-long-version", AboutInfo(appVersion: "0.1.0-alpha.2+4d179e4", build: "123456", installedVersion: nil, updatePending: false)),
            ("about-update-pending", AboutInfo(appVersion: "0.1.0-alpha.3", build: "470", installedVersion: "0.1.0-alpha.2", updatePending: true)),
            ("about-unpackaged", AboutInfo(appVersion: nil, installedVersion: nil, updatePending: false)),
        ]
        // The smallest main window (860 x 540), a short one, and large ones: each is proposed to the sheet as its room.
        let rooms = [CGSize(width: 860, height: 540), CGSize(width: 700, height: 420), CGSize(width: 1200, height: 800), CGSize(width: 1600, height: 1000)]
        for (name, info) in states {
            for dark in [false, true] {
                let shot = try XCTUnwrap(host(AboutSheetView(model: about(info)), dark: dark, name: name))
                XCTAssertEqual(shot.size.width, AboutSheetView.width, accuracy: 0.5, name)
                XCTAssertGreaterThan(shot.size.height, 150, "\(name): something drew")
                XCTAssertLessThanOrEqual(shot.size.height, Self.budget - 100, "\(name): About is small and never scrolls")
                for room in rooms {
                    let controller = NSHostingController(rootView: AboutSheetView(model: about(info)).environment(\.colorScheme, dark ? .dark : .light))
                    let fitted = controller.sizeThatFits(in: room)
                    XCTAssertEqual(fitted.width, shot.size.width, accuracy: 0.5, "\(name) in \(room): a fixed width")
                    XCTAssertEqual(fitted.height, shot.size.height, accuracy: 0.5, "\(name) in \(room): a fixed height, all of it shown")
                }
            }
        }
    }

    func testAboutIsNarrowerThanTheSmallestWindow() {
        XCTAssertLessThanOrEqual(AboutSheetView.width, 400)
        XCTAssertGreaterThanOrEqual(AboutSheetView.width, 280)
    }

    /// The app's icon is drawn, large and centred at the top: the pixels there are not the plain backdrop.
    func testTheIconIsDrawnAtTheTopCentre() throws {
        let icon = try XCTUnwrap(AboutSheetView.appIcon())
        XCTAssertGreaterThan(icon.size.width, 0)
        for dark in [false, true] {
            let shot = try XCTUnwrap(host(AboutSheetView(model: about(AboutInfo(appVersion: "1", installedVersion: nil, updatePending: false))),
                                          dark: dark, name: "about-icon"))
            let side = Int(AboutSheetView.iconSide)
            let midX = Int(shot.size.width) / 2
            let top = Int(UISpacing.windowInset)
            var differing = 0
            var total = 0
            let back = try XCTUnwrap(shot.rep.colorAt(x: 2, y: 2)?.usingColorSpace(.deviceRGB))
            for y in stride(from: top + side / 8, to: top + side - side / 8, by: 2) {
                for x in stride(from: midX - side / 3, to: midX + side / 3, by: 2) {
                    total += 1
                    guard let c = shot.rep.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) else { continue }
                    let d = abs(c.redComponent - back.redComponent) + abs(c.greenComponent - back.greenComponent) + abs(c.blueComponent - back.blueComponent)
                    if d > 0.08 { differing += 1 }
                }
            }
            XCTAssertGreaterThan(Double(differing) / Double(max(total, 1)), 0.3, "the icon area is mostly backdrop (dark: \(dark))")
            // Nothing but backdrop beside the icon, near the leading edge: the icon is centred, not leading.
            let edge = try XCTUnwrap(shot.rep.colorAt(x: 6, y: top + side / 2)?.usingColorSpace(.deviceRGB))
            XCTAssertEqual(edge.redComponent, back.redComponent, accuracy: 0.02)
        }
    }

    // MARK: Settings: Updates and Help and information

    func testTheSettingsSectionsDrawEveryState() throws {
        let pending = AboutInfo(appVersion: "0.1.0-alpha.3", installedVersion: nil, updatePending: true)
        let same = AboutInfo(appVersion: "0.1.0-alpha.2", installedVersion: nil, updatePending: false)
        let states: [(String, UpdatesModel)] = [
            ("updates-in-app-off", UpdatesModel(info: { same }, updater: FakeUpdater())),
            ("updates-in-app-daily-on", UpdatesModel(info: { same }, updater: FakeUpdater(dailyCheckEnabled: true))),
            ("updates-unavailable", UpdatesModel(info: { same })),
            ("updates-pending", UpdatesModel(info: { pending }, installedVersion: { "0.1.0-alpha.2" }, updater: FakeUpdater())),
        ]
        let help = HelpInfoPresentation.make(links: .current)
        for (name, model) in states {
            model.refresh()
            for dark in [false, true] {
                let view = VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                    UpdatesSectionView(model: model)
                    HelpInfoSectionView(presentation: help, open: { _ in })
                }
                .padding(UISpacing.windowInset)
                .frame(width: 560)
                let shot = try XCTUnwrap(host(view, dark: dark, name: name))
                XCTAssertGreaterThan(shot.size.height, 200, name)
            }
        }
    }
}
