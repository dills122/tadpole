import SwiftUI
import XCTest
@testable import TadpoleApp

/// The brand PNGs ship as plain resources (an asset catalog is not compiled by
/// `swift build`). A missing file would silently fall back to a symbol, so check them here.
@MainActor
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

    /// The packaged app keeps the resource bundle in Contents/Resources, where `Bundle.module`
    /// does not look. With only that layout present (a copy of the bundle, no build directory
    /// needed) the lookup must still find the images.
    func testResourceBundleIsFoundInAppResourcesLayout() throws {
        let fm = FileManager.default
        let resources = fm.temporaryDirectory.appendingPathComponent("brand-images-\(UUID().uuidString)")
        defer { try? fm.removeItem(at: resources) }
        try fm.createDirectory(at: resources, withIntermediateDirectories: true)
        let copy = resources.appendingPathComponent("\(BrandImages.resourceBundleName).bundle")
        try fm.copyItem(at: Bundle.module.bundleURL, to: copy)

        let bundle = try XCTUnwrap(BrandImages.appResourceBundle(resourceURL: resources))
        XCTAssertEqual(bundle.bundleURL.standardizedFileURL, copy.standardizedFileURL)
        XCTAssertNotNil(bundle.url(forResource: "brand-mark-light", withExtension: "png"))
        XCTAssertNotNil(bundle.url(forResource: "brand-menubar-template", withExtension: "png"))
    }

    func testResourceBundleLookupIsNilWhenAbsent() throws {
        let empty = FileManager.default.temporaryDirectory.appendingPathComponent("brand-images-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: empty) }
        XCTAssertNil(BrandImages.appResourceBundle(resourceURL: empty))
        XCTAssertNil(BrandImages.appResourceBundle(resourceURL: nil))
    }
}
