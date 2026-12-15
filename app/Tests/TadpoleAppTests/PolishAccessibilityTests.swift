import XCTest
import TadpoleClient
import TadpoleSpace
import TadpoleUI
@testable import TadpoleSettings

final class PolishAccessibilityTests: XCTestCase {
    func testDisclosureAndSortStateHaveWords() {
        XCTAssertEqual(AccessibilityWords.disclosure(false), "Collapsed")
        XCTAssertEqual(AccessibilityWords.disclosure(true), "Expanded")
        XCTAssertEqual(AccessibilityWords.sortDirection(selected: false, ascending: true), "Not sorted")
        XCTAssertEqual(AccessibilityWords.sortDirection(selected: true, ascending: true), "Ascending")
        XCTAssertEqual(AccessibilityWords.sortDirection(selected: true, ascending: false), "Descending")
    }

    func testVolumeActionsNameTheirOwnDisk() {
        for name in ["Built-in disk", "Second disk"] {
            let row = SettingsPresentation.VolumeRow(id: name, name: name, freeText: "20 GB free", minimumGB: 10, minimumFieldText: "10",
                                                      minimumText: "Minimum 10 GB", isBelowMinimum: false)
            XCTAssertEqual(row.setMinimumLabel, "Set minimum free space for \(name)")
            XCTAssertEqual(row.clearMinimumLabel, "Clear minimum for \(name)")
        }
    }

    func testSpaceAmountsKeepTheirColumnAndWorktreeContext() throws {
        let list: WorktreesListResult = try goldenResult("worktrees.list")
        let sections = SpacePresentation.make(worktrees: list.worktrees, scans: [:]).sections
        XCTAssertFalse(sections.isEmpty)
        for section in sections {
            XCTAssertEqual(section.privateLabel, "\(section.title), Private: \(section.privateText)")
            XCTAssertEqual(section.sharedLabel, "\(section.title), Shared: \(section.sharedText)")
            XCTAssertEqual(section.reclaimableLabel, "\(section.title), Reclaimable: \(section.reclaimableText)")
        }
    }
}
