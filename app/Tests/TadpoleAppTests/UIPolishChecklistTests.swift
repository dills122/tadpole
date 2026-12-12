import SwiftUI
import XCTest
import TadpoleCleanup
import TadpoleEnroll
import TadpoleRemove
import TadpoleUI
@testable import TadpoleApp

@MainActor
final class UIPolishChecklistTests: XCTestCase {
    func testFinishedResultsOfferEscapeWithoutLosingReturn() {
        let specs = [
            RepoDialogSheet.spec(phase: .finished(.done("Finished"), coverage: []), confirmation: nil, action: nil, pathIsValid: false),
            RemoveWorktreeSheet.spec(phase: .finished(.done("Finished"))),
            CleanupSheet.spec(phase: .finished(.done("Finished"))),
        ]
        for spec in specs {
            XCTAssertTrue(spec.followsTheRules)
            XCTAssertEqual(spec.buttons.filter(\.answersEscape).map(\.id), ["done"])
            XCTAssertEqual(spec.buttons.filter(\.answersReturn).map(\.id), ["done"])
        }
    }

    func testBrandImagesReuseDecodedResourcesAndKeepRequestedSizes() throws {
        let menu = try XCTUnwrap(BrandImages.menuBarTemplate())
        XCTAssertTrue(menu === BrandImages.menuBarTemplate())
        let light = try XCTUnwrap(BrandImages.mark(for: .light))
        XCTAssertTrue(light === BrandImages.mark(for: .light))
        let dark = try XCTUnwrap(BrandImages.mark(for: .dark))
        XCTAssertTrue(dark === BrandImages.mark(for: .dark))
        let large = try XCTUnwrap(BrandImages.mark(for: .light, points: 48))
        XCTAssertEqual(large.size.width, 48)
        XCTAssertEqual(light.size.width, 24, "a larger lookup must not mutate an existing image")
    }
}
