import AppKit
import SwiftUI
import XCTest
@testable import TadpoleSettings

/// Draws the About sheet offscreen, light and dark, with and without the owner's placeholders filled in. Set
/// `TADPOLE_ABOUT_RENDER_DIR` to write the pictures out. Looked at by the author; not seen on a real Mac. [unverified]
@MainActor
final class AboutRenderTests: XCTestCase {
    static var outDir: URL? {
        ProcessInfo.processInfo.environment["TADPOLE_ABOUT_RENDER_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    func shoot(_ model: AboutModel, _ name: String, file: StaticString = #filePath, line: UInt = #line) {
        for dark in [false, true] {
            let backdrop = dark ? Color(white: 0.16) : Color(white: 0.93)
            let host = NSHostingView(rootView: AboutSheetView(model: model).background(backdrop).environment(\.colorScheme, dark ? .dark : .light))
            let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            let size = host.fittingSize
            XCTAssertEqual(size.width, 460, accuracy: 1, name, file: file, line: line)
            XCTAssertGreaterThan(size.height, 150, name, file: file, line: line)
            window.setContentSize(size)
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            guard let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(size.width * 2), pixelsHigh: Int(size.height * 2), bitsPerSample: 8,
                samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
            else { return XCTFail("no bitmap", file: file, line: line) }
            rep.size = size
            host.cacheDisplay(in: host.bounds, to: rep)
            if let dir = Self.outDir {
                try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                try? rep.representation(using: .png, properties: [:])?.write(to: dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png"))
            }
        }
    }

    func testEveryStateDraws() {
        let supplied = AboutLinkSet(
            makerName: "Alex Example", makerSite: URL(string: "https://shrimpworks.example/site"),
            makerOrganisation: URL(string: "https://shrimpworks.example/org"))
        shoot(AboutModel(info: { AboutInfo(appVersion: "0.1.0-alpha.1+4d179e4", installedVersion: "0.1.0-alpha.1+4d179e4", updatePending: false) }),
              "about-placeholders-unset")
        shoot(AboutModel(info: { AboutInfo(appVersion: "0.1.0-alpha.2", installedVersion: "0.1.0-alpha.1", updatePending: true) }, links: supplied),
              "about-update-pending-credit-set")
        shoot(AboutModel(info: { AboutInfo(appVersion: nil, installedVersion: nil, updatePending: false) }), "about-unpackaged")
        shoot(AboutModel(info: { AboutInfo(appVersion: "0.1.0-alpha.2", installedVersion: "0.1.0-alpha.2", updatePending: false) },
                         updater: FakeUpdater()), "about-updates-in-app-off")
        shoot(AboutModel(info: { AboutInfo(appVersion: "0.1.0-alpha.2", installedVersion: "0.1.0-alpha.2", updatePending: false) },
                         updater: FakeUpdater(dailyCheckEnabled: true)), "about-updates-in-app-daily-on")
    }
}
