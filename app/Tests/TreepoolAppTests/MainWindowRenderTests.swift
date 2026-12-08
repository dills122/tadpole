import AppKit
import SwiftUI
import XCTest
@testable import TreepoolApp

/// Draws the window shell offscreen at the default and the minimum size in both appearances.
/// A smoke test that the shell lays out and paints; it compares no screenshot, because the
/// look has not been seen on a screen. [unverified] Offscreen capture does not paint the sidebar's
/// vibrancy or the toolbar (looked at in a dumped image, 2026-12-08), so these checks cover the
/// layout and the detail pane; the sidebar rows are checked from `MainSection.sidebar` and by
/// the owner's click-check.
@MainActor
final class MainWindowRenderTests: XCTestCase {
    private func render(_ model: AppModel, size: CGSize, dark: Bool, _ what: String) -> NSBitmapImageRep? {
        let host = NSHostingView(rootView: MainWindowView(model: model))
        // In a window that is never shown: a sidebar list does not draw without one.
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled, .resizable],
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        window.setContentSize(size)
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else {
            XCTFail("\(what): no bitmap")
            return nil
        }
        host.cacheDisplay(in: host.bounds, to: rep)
        return rep
    }

    /// How many different colours a sparse grid of the picture holds; a blank view holds one.
    private func colours(_ rep: NSBitmapImageRep) -> Int {
        var seen = Set<UInt32>()
        for x in stride(from: 0, to: rep.pixelsWide, by: 5) {
            for y in stride(from: 0, to: rep.pixelsHigh, by: 5) {
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                let q = { (v: CGFloat) in UInt32(max(0, min(255, v * 255)) / 4) }
                seen.insert(q(c.redComponent) << 16 | q(c.greenComponent) << 8 | q(c.blueComponent))
            }
        }
        return seen.count
    }

    func testTheShellDrawsAtDefaultAndMinimumSizeInLightAndDark() async {
        let model = makeWindowTestModel()
        for size in [CGSize(width: 1100, height: 680), CGSize(width: 860, height: 540)] {
            for dark in [false, true] {
                for section in [MainSection.overview, .launcherCoverage, .settings] {
                    await model.open(section: section)
                    let what = "\(section) \(Int(size.width))x\(Int(size.height)) \(dark ? "dark" : "light")"
                    guard let rep = render(model, size: size, dark: dark, what) else { continue }
                    XCTAssertEqual(rep.size.width, size.width, what)
                    XCTAssertGreaterThan(colours(rep), 8, "\(what) painted nothing")
                }
            }
        }
        await model.stop()
    }

    func testTheShellNeverAsksForLessThanTheMinimumWindow() {
        let model = makeWindowTestModel()
        let fitting = NSHostingView(rootView: MainWindowView(model: model)).fittingSize
        XCTAssertGreaterThanOrEqual(fitting.width, MainWindowMetrics.minWidth)
        XCTAssertGreaterThanOrEqual(fitting.height, MainWindowMetrics.minHeight)
    }

    func testTheWindowAndSidebarSizesAreTheDesignValues() {
        XCTAssertEqual(MainWindowMetrics.defaultWidth, 1100)
        XCTAssertEqual(MainWindowMetrics.defaultHeight, 680)
        XCTAssertEqual(MainWindowMetrics.minWidth, 860)
        XCTAssertEqual(MainWindowMetrics.minHeight, 540)
        XCTAssertEqual(MainWindowMetrics.sidebarMin, 180)
        XCTAssertEqual(MainWindowMetrics.sidebarIdeal, 210)
        XCTAssertEqual(MainWindowMetrics.sidebarMax, 280)
        XCTAssertEqual(MainWindowMetrics.windowID, "main")
    }
}
