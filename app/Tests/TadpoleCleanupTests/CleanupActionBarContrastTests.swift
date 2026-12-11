import AppKit
import SwiftUI
import XCTest
import TadpoleUI
@testable import TadpoleCleanup

/// WCAG relative luminance, as used by TextContrastSourceTests in UI pass 2/3. Resolve the actual bar colours,
/// composite translucent text over its surface, and check every label in both selection states and appearances.
@MainActor
final class CleanupActionBarContrastTests: XCTestCase {
    private func contrast(_ foreground: Color, on background: Color, dark: Bool) -> Double {
        var environment = EnvironmentValues()
        environment.colorScheme = dark ? .dark : .light
        let f = foreground.resolve(in: environment)
        let b = background.resolve(in: environment)
        func luminance(_ red: Double, _ green: Double, _ blue: Double) -> Double {
            func linear(_ v: Double) -> Double { v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
            return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
        }
        let surface = CleanupActionBarColors.background.resolve(in: environment)
        let backgroundAlpha = Double(b.opacity)
        let red = Double(b.red) * backgroundAlpha + Double(surface.red) * (1 - backgroundAlpha)
        let green = Double(b.green) * backgroundAlpha + Double(surface.green) * (1 - backgroundAlpha)
        let blue = Double(b.blue) * backgroundAlpha + Double(surface.blue) * (1 - backgroundAlpha)
        let a = Double(f.opacity)
        let foregroundLuminance = luminance(
            Double(f.red) * a + red * (1 - a),
            Double(f.green) * a + green * (1 - a),
            Double(f.blue) * a + blue * (1 - a))
        let backgroundLuminance = luminance(red, green, blue)
        return (max(foregroundLuminance, backgroundLuminance) + 0.05) / (min(foregroundLuminance, backgroundLuminance) + 0.05)
    }

    func testEveryBarLabelMeetsTextContrastInLightAndDark() throws {
        // The summary and Clear use the same primary content token checked by TextContrastSourceTests.
        XCTAssertEqual(String(describing: UITextColor.content), String(describing: HierarchicalShapeStyle.primary))
        for dark in [false, true] {
            let appearance = try XCTUnwrap(NSAppearance(named: dark ? .darkAqua : .aqua))
            appearance.performAsCurrentDrawingAppearance {
                for enabled in [false, true] {
                    let pairs: [(String, Color, Color)] = [
                        ("summary", .primary, CleanupActionBarColors.background),
                        ("Clear", .primary, CleanupActionBarColors.background),
                        ("Review removal…", CleanupActionBarColors.reviewText(enabled: enabled, active: true),
                         enabled ? CleanupActionBarColors.reviewTint : Color(nsColor: .controlColor)),
                        ("Review removal… (inactive window)", CleanupActionBarColors.reviewText(enabled: enabled, active: false), Color(nsColor: .controlColor)),
                    ]
                    for (label, text, surface) in pairs {
                        let ratio = contrast(text, on: surface, dark: dark)
                        XCTAssertGreaterThanOrEqual(ratio, 4.5, "\(label), dark=\(dark), enabled=\(enabled): \(ratio):1")
                        print("ACTION-BAR-CONTRAST \(label) dark=\(dark) enabled=\(enabled) \(ratio):1")
                    }
                }
            }
        }
    }
}
