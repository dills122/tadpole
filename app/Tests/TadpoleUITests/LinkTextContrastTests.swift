import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleUI

/// The words of a quiet line's text action (`UITextColor.link`: the sidebar update footer's "Check for Updates", "Try Again",
/// "What's new") keep 4.5:1 on the window background in every appearance. Accent-coloured text measured 4.02:1 on white in
/// light (issue #600), so the token is the system link colour, resolved in each named appearance and composited in sRGB
/// (`Contrast`). [unverified] on a real Mac: the macOS 26 sidebar is glass over the window, which offscreen drawing does
/// not show.
final class LinkTextContrastTests: XCTestCase {
    func testLinkWordsMeetTheTextFloorInEveryAppearance() {
        for appearance in Contrast.appearances {
            let ratio = Contrast.ratio(text: .linkColor, on: .windowBackgroundColor, in: appearance)
            print("LINK-CONTRAST \(appearance.rawValue) \(String(format: "%.2f", ratio)):1")
            XCTAssertGreaterThanOrEqual(ratio, Contrast.textFloor, appearance.rawValue)
        }
    }

    func testTheTokenIsTheSystemLinkColour() {
        XCTAssertEqual(String(describing: UITextColor.link), String(describing: Color(nsColor: .linkColor)))
    }
}
