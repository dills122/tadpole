import Foundation
import XCTest
import TreepoolClient
@testable import TreepoolWorktrees

/// Space is shown as "unknown" whenever the daemon has not measured it, never as 0 B.
final class WorktreesSpaceTests: XCTestCase {
    func worktrees(space: [String: Int]) throws -> [Worktree] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let data = try Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        var result = try XCTUnwrap(doc["result"] as? [String: Any])
        var list = try XCTUnwrap(result["worktrees"] as? [[String: Any]])
        // D3c (#72) made `unmeasurable` a required part of `space`; none here, so zero files.
        var wire: [String: Any] = space
        wire["unmeasurable"] = ["files": 0, "allocated_upper_bound_bytes": 0]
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

    func testGoldenListShowsTheDaemonsSpaceFields() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let data = try Data(contentsOf: url.appendingPathComponent("api/golden/worktrees.list.response.json"))
        let list = try TreepoolCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: data).result.worktrees
        let p = WorktreesPresentation.make(worktrees: list)
        XCTAssertEqual(p.rows.map(\.spaceText).first, "2.4 GB private, 0 B shared")
        XCTAssertTrue(p.rows.map(\.spaceText).contains("48.0 MB private, 2.1 GB shared"))
    }
}
