import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleUI

/// Swift audit C4 (A14): the unit beside a number field ("GB", "days") tells a person what the number means. It is words,
/// so it keeps the 4.5:1 text floor in light and dark (docs/design/app-ui.md 4.9); the hint colour measured 3.79:1 in light.
/// Measured from the drawn picture in a never-shown panel, the unit region only.
@MainActor
final class NumberFieldUnitContrastTests: XCTestCase {
    func unitContrast(_ appearance: NSAppearance.Name) throws -> Double {
        let field = UINumberField("Minimum free GB", text: .constant(""), placeholder: "", unit: "GB")
            .padding(8)
            .background(Color(nsColor: .windowBackgroundColor))
        let probe = HostProbe(field, width: 200, appearance: appearance)
        defer { probe.close() }
        probe.resize(CGSize(width: 200, height: 44))
        let rep = try XCTUnwrap(probe.snapshot())
        // The text box is 72 pt wide after 8 pt of padding and 8 pt of gap: the unit starts at 88 pt (2x in the picture).
        let unit = try XCTUnwrap(rep.cgImage?.cropping(to: CGRect(x: 180, y: 0, width: rep.pixelsWide - 180, height: rep.pixelsHigh)))
        return Contrast.strongest(in: NSBitmapImageRep(cgImage: unit))
    }

    func testTheUnitMeetsTheTextFloorInLightAndDark() throws {
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let ratio = try unitContrast(appearance)
            print("UNIT-CONTRAST \(appearance.rawValue) \(String(format: "%.2f", ratio)):1")
            XCTAssertGreaterThanOrEqual(ratio, Contrast.textFloor, appearance.rawValue)
        }
    }
}
