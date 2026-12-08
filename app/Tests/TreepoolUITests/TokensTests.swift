import AppKit
import SwiftUI
import XCTest
@testable import TreepoolUI

final class TokensTests: XCTestCase {
    func testSpacingIsOnTheFourPointGrid() {
        XCTAssertEqual(UISpacing.scale, [4, 8, 12, 16, 20, 24])
        for v in UISpacing.scale { XCTAssertEqual(v.truncatingRemainder(dividingBy: 4), 0) }
        XCTAssertEqual(UISpacing.windowInset, 20)
        XCTAssertEqual(UISpacing.popoverInset, 16)
        XCTAssertEqual(UISpacing.betweenSections, 20)
        XCTAssertEqual(UISpacing.betweenRows, 8)
        XCTAssertEqual(UIShape.cardRadius, 10)
        XCTAssertEqual(UIShape.chipHeight, 20)
        XCTAssertEqual(UIShape.chipHorizontalPadding, 8)
        for v in [UISpacing.windowInset, UISpacing.popoverInset, UISpacing.betweenSections, UISpacing.betweenRows,
                  UIShape.chipHorizontalPadding] {
            XCTAssertTrue(UISpacing.scale.contains(v), "\(v) is a grid step")
        }
    }

    func testHitTargets() {
        XCTAssertEqual(UIShape.minimumHitTarget, 20)
        XCTAssertEqual(UIShape.defaultHitTarget, 28)
    }

    func testEveryRoleUsesTheStyleOfSection43() {
        XCTAssertEqual(UIType.Role.title.textStyle, .title2)
        XCTAssertEqual(UIType.Role.headline.textStyle, .headline)
        XCTAssertEqual(UIType.Role.body.textStyle, .body)
        XCTAssertEqual(UIType.Role.callout.textStyle, .callout)
        XCTAssertEqual(UIType.Role.subheadline.textStyle, .subheadline)
        XCTAssertEqual(UIType.Role.path.textStyle, .callout)
        XCTAssertEqual(UIType.Role.path.design, .monospaced)
        XCTAssertEqual(UIType.Role.allCases.count, 6)
    }

    /// Section 4.3 says the sizes are the HIG macOS table "and that SwiftUI's styles produce those
    /// sizes is [inferred]", to be checked here. The numbers this prints are the [measured] ones.
    func testResolvedSizesOfEachTextStyleAreRecorded() {
        var lines: [String] = []
        for role in UIType.Role.allCases {
            let ns = NSFont.preferredFont(forTextStyle: role.nsTextStyle)
            lines.append("\(role): \(ns.fontName) \(ns.pointSize) pt (documented \(role.documentedSize))")
            XCTAssertEqual(ns.pointSize, role.documentedSize, "\(role) resolved size on this macOS")
        }
        print("RESOLVED TEXT STYLES on \(ProcessInfo.processInfo.operatingSystemVersionString):\n" + lines.joined(separator: "\n"))
    }

    /// `NSFont.preferredFont` is what AppKit says. This asks SwiftUI itself: a `Text` set in each
    /// style is laid out in a hosting view and its line height is compared with the line height of an
    /// `NSFont` at the documented size, so a SwiftUI style that resolved differently shows up here.
    @MainActor
    func testSwiftUIStylesLayOutAtTheDocumentedSizes() {
        for role in UIType.Role.allCases {
            let hosted = NSHostingView(rootView: Text("Agy").font(UIType.font(role)).fixedSize())
            let h = hosted.fittingSize.height
            let reference = NSFont.systemFont(ofSize: role.documentedSize)
            let line = ceil(reference.ascender - reference.descender + reference.leading)
            XCTAssertEqual(h, line, accuracy: 2, "\(role): SwiftUI line height \(h) vs \(line) at \(role.documentedSize) pt")
        }
    }

    func testSubheadlineIsTheFloor() {
        let sizes = UIType.Role.allCases.map(\.documentedSize)
        XCTAssertEqual(sizes.min(), 11)
        XCTAssertEqual(UIType.floorSize, 11)
    }

    /// 4.3: `.caption` and `.caption2` are not used for content.
    func testNoCaptionStylesInTheUISources() throws {
        let dir = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/UI")
        let files = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "swift" }
        XCTAssertFalse(files.isEmpty)
        for f in files {
            let text = try String(contentsOf: f, encoding: .utf8)
            for line in text.split(separator: "\n") where !line.trimmingCharacters(in: .whitespaces).hasPrefix("//") {
                XCTAssertFalse(line.contains(".caption"), "\(f.lastPathComponent): \(line)")
                XCTAssertFalse(line.contains(".footnote"), "\(f.lastPathComponent): \(line)")
            }
        }
    }
}
