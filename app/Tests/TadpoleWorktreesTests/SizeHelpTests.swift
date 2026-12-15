import XCTest
import TadpoleClient
import TadpoleCore
@testable import TadpoleWorktrees

/// #744 D21: the Worktrees size cell's hover says when some files were left out of a measured size.
final class SizeHelpTests: XCTestCase {
    func space(files: Int) throws -> WorktreeSpace {
        let json: [String: Any] = ["shared_bytes": 100, "private_bytes": 8_200, "estimated_reclaimable_bytes": 0,
                                   "unmeasurable": ["files": files, "allocated_upper_bound_bytes": 0]]
        return try TadpoleCoding.makeDecoder().decode(WorktreeSpace.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testAMeasuredSizeWithFilesLeftOutSaysSo() throws {
        let partial = SpaceDisplay.make(try space(files: 2))
        XCTAssertEqual(partial.cellText, "8.2 KB")
        XCTAssertTrue(partial.help.hasPrefix(PlainWords.measuredHelp), partial.help)
        XCTAssertTrue(partial.help.hasSuffix("so the real size may be larger."))
        XCTAssertTrue(partial.help.contains("2 files could not be measured"), partial.help)
    }

    func testAFullyMeasuredSizeIsSilentAboutIt() throws {
        XCTAssertEqual(SpaceDisplay.make(try space(files: 0)).help, PlainWords.measuredHelp)
    }
}
