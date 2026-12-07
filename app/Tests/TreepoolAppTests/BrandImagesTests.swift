import SwiftUI
import XCTest
@testable import TreepoolApp

/// The brand PNGs ship as plain resources (an asset catalog is not compiled by
/// `swift build`). A missing file would silently fall back to a symbol, so check them here.
final class BrandImagesTests: XCTestCase {
    func testMenuBarTemplateLoadsAsTemplate() throws {
        let image = try XCTUnwrap(BrandImages.menuBarTemplate())
        XCTAssertTrue(image.isTemplate)
        XCTAssertEqual(image.size.width, 18)
        XCTAssertEqual(image.size.height, 18)
    }

    func testMarkLoadsForBothAppearances() throws {
        let light = try XCTUnwrap(BrandImages.mark(for: .light))
        let dark = try XCTUnwrap(BrandImages.mark(for: .dark))
        XCTAssertFalse(light.isTemplate)
        XCTAssertEqual(light.size.width, 24)
        XCTAssertEqual(dark.size.height, 24)
        XCTAssertNotEqual(light.tiffRepresentation, dark.tiffRepresentation)
    }
}
