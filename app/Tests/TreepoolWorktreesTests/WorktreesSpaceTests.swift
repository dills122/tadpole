import Foundation
import XCTest
import TreepoolClient
@testable import TreepoolWorktrees
import TreepoolUI

/// Space is shown as "unknown" whenever the daemon has not measured it, never as 0 B.
final class WorktreesSpaceTests: XCTestCase {
    func worktrees(space: [String: Int], unmeasurable: (files: Int, upper: Int) = (0, 0)) throws -> [Worktree] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let data = try Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        var result = try XCTUnwrap(doc["result"] as? [String: Any])
        var list = try XCTUnwrap(result["worktrees"] as? [[String: Any]])
        // D3c (#72) made `unmeasurable` a required part of `space`; none here, so zero files.
        var wire: [String: Any] = space
        wire["unmeasurable"] = ["files": unmeasurable.files, "allocated_upper_bound_bytes": unmeasurable.upper]
        for i in list.indices { list[i]["space"] = wire }
        result["worktrees"] = list
        doc["result"] = result
        let coded = try JSONSerialization.data(withJSONObject: doc)
        return try TreepoolCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: coded).result.worktrees
    }

    func testAllZeroSpaceIsUnknownNeverZeroBytes() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
        ]))
        for row in p.rows {
            XCTAssertEqual(row.spaceText, "space unknown")
            XCTAssertNil(row.reclaimText)
            XCTAssertEqual(row.details.first { $0.label == "space" }?.value, "unknown (not measured yet)")
            XCTAssertFalse(row.details.map(\.value).joined().contains("0 B"))
        }
    }

    func testMeasuredSpaceIsShownAndAZeroBesideNumbersIsKept() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 2_400_000_000, "estimated_reclaimable_bytes": 48_000_000,
        ]))
        let row = try XCTUnwrap(p.rows.first)
        XCTAssertEqual(row.spaceText, "2.4 GB private, 0 B shared")
        XCTAssertEqual(row.reclaimText, "48.0 MB reclaimable")
        XCTAssertEqual(row.details.first { $0.label == "space" }?.value,
                       "shared 0 B, private 2.4 GB, reclaimable 48.0 MB")
    }

    func testUnmeasurableFilesAreCountedNotHiddenAndNotAddedToTheNumbers() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(
            space: ["shared_bytes": 1_000_000, "private_bytes": 2_000_000, "estimated_reclaimable_bytes": 0],
            unmeasurable: (files: 3, upper: 12_000)))
        let row = try XCTUnwrap(p.rows.first)
        XCTAssertEqual(row.spaceText, "2.0 MB private, 1.0 MB shared, 3 files not measured")
        XCTAssertEqual(row.details.first { $0.label == "space" }?.value,
                       "shared 1.0 MB, private 2.0 MB, reclaimable 0 B; 3 files could not be measured "
                       + "(at most 12.0 KB allocated, not counted above)")
    }

    func testAZeroBoundIsLeftOutNeverShownAsUpToZeroBytes() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(
            space: ["shared_bytes": 1_000_000, "private_bytes": 2_000_000, "estimated_reclaimable_bytes": 0],
            unmeasurable: (files: 1, upper: 0)))
        let detail = try XCTUnwrap(p.rows.first?.details.first { $0.label == "space" }?.value)
        XCTAssertTrue(detail.hasSuffix("; 1 file could not be measured"), detail)
        XCTAssertFalse(detail.contains("0 B allocated"))
    }

    func testOnlyUnmeasurableFilesIsNotMeasuredNeverZero() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(
            space: ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0],
            unmeasurable: (files: 1, upper: 4096)))
        let row = try XCTUnwrap(p.rows.first)
        XCTAssertEqual(row.spaceText, "space not measured (1 file)")
        let detail = try XCTUnwrap(row.details.first { $0.label == "space" }?.value)
        XCTAssertTrue(detail.hasPrefix("not measured: 1 file could not be measured"))
        XCTAssertFalse(row.spaceText.contains("0 B"))
    }

    func testGoldenListShowsTheDaemonsSpaceFields() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let data = try Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))
        let list = try TreepoolCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: data).result.worktrees
        let p = WorktreesPresentation.make(worktrees: list)
        XCTAssertEqual(p.rows.map(\.spaceText).first, "2.4 GB private, 0 B shared")
        XCTAssertTrue(p.rows.map(\.spaceText).contains("48.0 MB private, 2.1 GB shared"))
    }

    // MARK: One size line per row (UI-POLISH-1)

    func testASizeIsNeverShownTwiceInARow() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 127_000, "private_bytes": 3_600_000_000, "estimated_reclaimable_bytes": 3_600_000_000,
        ], unmeasurable: (297, 1_000_000)))
        let line = try XCTUnwrap(p.rows.first).sizeText
        XCTAssertEqual(line, "3.6 GB reclaimable, 127.0 KB shared, 297 files not measured")
        XCTAssertEqual(line.components(separatedBy: "3.6 GB").count - 1, 1, "the same number once: \(line)")
    }

    func testADifferingPrivateAmountIsNamedBesideTheReclaimableOne() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 2_000_000_000, "estimated_reclaimable_bytes": 1_500_000_000,
        ]))
        XCTAssertEqual(try XCTUnwrap(p.rows.first).sizeText, "1.5 GB reclaimable, 2.0 GB private, 0 B shared")
    }

    func testNothingReclaimableKeepsTheExistingSpaceWords() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 2_400_000_000, "estimated_reclaimable_bytes": 0,
        ]))
        let row = try XCTUnwrap(p.rows.first)
        XCTAssertEqual(row.sizeText, row.spaceText)
        XCTAssertEqual(row.sizeText, "2.4 GB private, 0 B shared")
    }

    func testAnUnmeasuredWorktreeStillSaysSoAndNeverShowsZeroBytes() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
        ], unmeasurable: (3, 0)))
        XCTAssertEqual(try XCTUnwrap(p.rows.first).sizeText, "space not measured (3 files)")
    }

    func testRowsCarryTheDaemonsValuesForTheStatusChips() throws {
        let p = WorktreesPresentation.make(worktrees: try worktrees(space: [
            "shared_bytes": 0, "private_bytes": 1, "estimated_reclaimable_bytes": 1,
        ]))
        let row = try XCTUnwrap(p.rows.first)
        XCTAssertEqual(row.isMissed, row.coverageState == .missed)
        XCTAssertEqual(row.coverageText.isEmpty, false, "the words are unchanged")
    }

    /// Review of #275: an explicit label on the row button hid its chips from VoiceOver.
    func testSpokenValueReadsTheStateWordsAndSizeBeforeExpandedOrCollapsed() {
        let value = WorktreeRowView.spokenValue(
            statuses: [StatusMapping.coverage(.missed), StatusMapping.localChanges(.changes), StatusMapping.cleanup(.readyToRemove)],
            sizeText: "3.6 GB reclaimable, 127.0 KB shared", expanded: false)
        XCTAssertEqual(value, "Not covered, Has changes, Ready to remove, 3.6 GB reclaimable, 127.0 KB shared, Collapsed")
        XCTAssertTrue(WorktreeRowView.spokenValue(statuses: [], sizeText: "x", expanded: true).hasSuffix("Expanded"))
    }

    func testSpokenValueIncludesTheKindAndTheLockedState() {
        let value = WorktreeRowView.spokenValue(
            kind: "primary", isProtected: true, statuses: [StatusMapping.localChanges(.clean)], sizeText: "2.4 GB private", expanded: false)
        XCTAssertEqual(value, "primary, Protected, Clean, 2.4 GB private, Collapsed")
    }
}
