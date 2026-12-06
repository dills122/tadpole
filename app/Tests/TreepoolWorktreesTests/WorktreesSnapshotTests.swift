import Foundation
import XCTest
import TreepoolClient
@testable import TreepoolWorktrees

/// Text snapshots of the repository worktree list, built from api/golden/worktrees.list.response.json
/// and small mutations of it. Expected output lives in Snapshots/*.txt, authored from the
/// first-release spec before the implementation existed.
/// Re-record with TREEPOOL_RECORD_SNAPSHOTS=1 and read the diff before committing.
final class WorktreesSnapshotTests: XCTestCase {
    static var root: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url
    }

    func goldenWorktrees() throws -> [[String: Any]] {
        let data = try Data(contentsOf: Self.root.appendingPathComponent("api/golden/worktrees.list.response.json"))
        let doc = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        return try XCTUnwrap((doc["result"] as? [String: Any])?["worktrees"] as? [[String: Any]])
    }

    func decode(_ raw: [[String: Any]]) throws -> [Worktree] {
        try TreepoolCoding.makeDecoder().decode(
            [Worktree].self, from: JSONSerialization.data(withJSONObject: raw))
    }

    func assertSnapshot(_ p: WorktreesPresentation, named name: String, line: UInt = #line) throws {
        let actual = Self.render(p)
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("Snapshots/\(name).txt")
        if ProcessInfo.processInfo.environment["TREEPOOL_RECORD_SNAPSHOTS"] == "1" {
            try actual.write(to: url, atomically: true, encoding: .utf8)
            return
        }
        guard let expected = try? String(contentsOf: url, encoding: .utf8) else {
            return XCTFail("missing snapshot \(name).txt; record with TREEPOOL_RECORD_SNAPSHOTS=1", line: line)
        }
        XCTAssertEqual(actual, expected, "snapshot \(name) differs", line: line)
    }

    static func render(_ p: WorktreesPresentation) -> String {
        var out = ["worktrees: \(p.rows.count)"]
        if p.rows.isEmpty { out.append("(no worktrees)") }
        for r in p.rows {
            var head = [r.title, r.kindLabel, r.coverageText, r.changesText, r.cleanupText]
            if let reclaim = r.reclaimText { head.append(reclaim) }
            if let presence = r.presenceNote { head.append(presence) }
            out.append("ROW " + head.joined(separator: " | "))
            for d in r.details { out.append("  \(d.label): \(d.value)") }
        }
        return out.joined(separator: "\n") + "\n"
    }

    // MARK: Cases

    func testGoldenListHasMainDetachedUnmanagedAndPendingEntries() throws {
        let p = WorktreesPresentation.make(worktrees: try decode(try goldenWorktrees()))
        XCTAssertEqual(p.rows.map(\.title), ["main", "fix-login", "agent-7", "spike-cache", "detached at 5b1d1a7"])
        XCTAssertEqual(p.rows[0].kindLabel, "primary")
        XCTAssertTrue(p.rows[0].coverageText == "unmanaged")
        XCTAssertTrue(p.rows[2].coverageText.hasPrefix("pending"))
        try assertSnapshot(p, named: "golden")
    }

    func testPresenceUnknownCoverageAndChangeVariants() throws {
        var raw = Array(try goldenWorktrees().prefix(4))
        raw[0]["coverage"] = ["state": "unknown", "reason": NSNull()]
        raw[0]["presence"] = "unknown"
        raw[1]["coverage"] = ["state": "pending", "reason": "awaiting_settle"]
        raw[1]["presence"] = "missing"
        raw[2]["presence"] = "volume_offline"
        raw[2]["local_changes"] = ["state": "unknown"]
        raw[3]["local_changes"] = ["state": "changes"]
        try assertSnapshot(WorktreesPresentation.make(worktrees: try decode(raw)), named: "notes")
    }

    func testEmptyList() throws {
        try assertSnapshot(WorktreesPresentation.make(worktrees: []), named: "empty")
    }

    func testTheMissedEntryIsFlaggedAndTheProtectedOnesAre() throws {
        let p = WorktreesPresentation.make(worktrees: try decode(try goldenWorktrees()))
        XCTAssertEqual(p.rows.filter(\.isMissed).map(\.title), ["detached at 5b1d1a7"])
        XCTAssertEqual(p.rows.filter(\.isProtected).map(\.title), ["main", "spike-cache"])
    }

    func testTimestampFormatIsFixedUTCAndFallsBackToTheRawText() {
        XCTAssertEqual(TimestampFormat.string("2026-12-05T14:30:00Z"), "2026-12-05 14:30 UTC")
        XCTAssertEqual(TimestampFormat.string("2026-12-05T09:30:00-05:00"), "2026-12-05 14:30 UTC")
        XCTAssertEqual(TimestampFormat.string("not a time"), "not a time")
    }
}
