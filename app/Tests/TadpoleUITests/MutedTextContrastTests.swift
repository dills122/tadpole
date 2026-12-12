import AppKit
import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleUI

/// #667: the muted text token keeps 4.5:1 on every row background, in light, dark and both Increase Contrast
/// appearances; the old 55% opacity did not. Colours are resolved in each named appearance and composited in sRGB
/// (`Contrast`), not compared by name. [unverified] the system Increase Contrast setting on a real Mac: resolving the
/// high-contrast appearance names is what is measured here.
final class MutedTextContrastTests: XCTestCase {
    func testMutedWordsMeetTheTextFloorOnEveryRowBackgroundInEveryAppearance() {
        for appearance in Contrast.appearances {
            NSAppearance(named: appearance)!.performAsCurrentDrawingAppearance {
                for (name, background) in Contrast.rowBackgrounds() {
                    let ratio = Contrast.ratio(text: UIMutedText.color, on: background, in: appearance)
                    print("MUTED-CONTRAST \(appearance.rawValue) \(name) \(String(format: "%.2f", ratio)):1")
                    XCTAssertGreaterThanOrEqual(ratio, Contrast.textFloor, "\(appearance.rawValue) on \(name)")
                }
            }
        }
    }

    /// The reason for the token: primary text at the old row opacity is under the floor in light (3.54:1 measured by the
    /// audit, `ui-layout-visual-accessibility.md` F4). Kept as a measurement so a return to opacity is visibly wrong.
    func testTheOldRowOpacityFailsInLight() {
        let faded = Contrast.ratio(text: .labelColor, opacity: 0.55, on: .windowBackgroundColor, in: .aqua)
        print("MUTED-CONTRAST old 55% opacity light \(String(format: "%.2f", faded)):1")
        XCTAssertLessThan(faded, Contrast.textFloor)
    }

    /// Muted is a visible step down from primary in light and dark (otherwise it says nothing). Increase Contrast gets
    /// full primary through `colorSchemeContrast` (`testSelectionAndIncreaseContrastGetPrimary`); offscreen, naming a
    /// high-contrast appearance resolves as plain Aqua or Dark Aqua [measured: `NSAppearance(named:
    /// .accessibilityHighContrastAqua)?.name` is `NSAppearanceNameAqua`], so the system setting is an owner check.
    func testMutedIsAVisibleStepBelowPrimary() {
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let muted = Contrast.ratio(text: UIMutedText.color, on: .windowBackgroundColor, in: appearance)
            let primary = Contrast.ratio(text: .labelColor, on: .windowBackgroundColor, in: appearance)
            print("MUTED-CONTRAST \(appearance.rawValue) muted \(String(format: "%.2f", muted)) primary \(String(format: "%.2f", primary))")
            XCTAssertLessThan(muted, primary - 2, appearance.rawValue)
        }
    }

    /// A selected row in a key window draws white words on the accent colour, and Increase Contrast asks for more:
    /// both get full primary, never the grey.
    func testSelectionAndIncreaseContrastGetPrimary() {
        XCTAssertEqual(UIMutedText.choice(prominence: .standard, contrast: .standard), .muted)
        XCTAssertEqual(UIMutedText.choice(prominence: .increased, contrast: .standard), .primary)
        XCTAssertEqual(UIMutedText.choice(prominence: .standard, contrast: .increased), .primary)
        XCTAssertEqual(UIMutedText.choice(prominence: .increased, contrast: .increased), .primary)
    }

    /// No view fades words with opacity to mean "unavailable": the Worktrees table uses the muted token.
    func testTheWorktreesTableDoesNotFadeRowsWithOpacity() throws {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/Worktrees/WorktreesTableView.swift")
        let text = try String(contentsOf: url, encoding: .utf8)
        XCTAssertFalse(text.contains("opacity(row.isDimmed"), "a missing or offline row is muted with UITextColor.muted, not faded")
        XCTAssertTrue(text.contains("environment(\\.uiRowUnavailable, row.isDimmed)"))
    }
}
