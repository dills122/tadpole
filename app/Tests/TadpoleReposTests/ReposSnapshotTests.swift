import Foundation
import XCTest
import TadpoleClient
import TadpoleCore
@testable import TadpoleRepos

/// Text snapshots of the All repositories presentation, built from the shared golden
/// files (api/golden). Expected output lives in Snapshots/*.txt and is reviewed like code.
/// Re-record with TREEPOOL_RECORD_SNAPSHOTS=1 and read the diff before committing.
final class ReposSnapshotTests: XCTestCase {
    // MARK: Stub data (goldens and small mutations of them)

    static var root: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url
    }

    func golden(_ name: String) throws -> [String: Any] {
        let data = try Data(contentsOf: Self.root.appendingPathComponent("api/golden/\(name)"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])["result"] as! [String: Any]
    }

    func decode<T: Decodable>(_ type: T.Type, _ object: [String: Any]) throws -> T {
        try TadpoleCoding.makeDecoder().decode(T.self, from: JSONSerialization.data(withJSONObject: object))
    }

    func list(_ mutate: (inout [String: Any]) -> Void = { _ in }) throws -> ReposListResult {
        var result = try golden("repos.list.response.json")
        mutate(&result)
        return try decode(ReposListResult.self, result)
    }

    func attention() throws -> [AttentionItem] {
        try decode(StatusResult.self, golden("diagnostics.status.response.json")).attention
    }

    /// Edits `repos[index]` or `volumes[index]` in place.
    static func edit(_ key: String, _ index: Int, _ body: @escaping (inout [String: Any]) -> Void) -> (inout [String: Any]) -> Void {
        { result in
            var items = result[key] as! [[String: Any]]
            body(&items[index])
            result[key] = items
        }
    }

    // MARK: Snapshot plumbing

    func assertSnapshot(_ presentation: ReposPresentation, named name: String, line: UInt = #line) throws {
        let actual = Self.render(presentation)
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

    static func render(_ p: ReposPresentation) -> String {
        var out = ["attention items: \(p.attentionCount)"]
        if p.groups.isEmpty { out.append("(no repositories)") }
        for g in p.groups {
            var vol = "VOLUME \(g.title) | \(g.freeSpace)"
            if let note = g.note { vol += " | \(note)" }
            if g.hasAttention { vol += " | attention" }
            out.append(vol)
            for r in g.rows {
                var head = "  REPO \(r.name) | \(r.managementLabel)"
                if let note = r.availabilityNote { head += " | \(note)" }
                if r.hasAttention { head += " | attention" }
                out.append(head)
                out.append("    path \(r.path)")
                out.append("    \(r.worktreesText)")
                if !r.coverageChips.isEmpty { out.append("    coverage: " + r.coverageChips.joined(separator: ", ")) }
                if !r.cleanupChips.isEmpty { out.append("    cleanup: " + r.cleanupChips.joined(separator: ", ")) }
            }
        }
        return out.joined(separator: "\n") + "\n"
    }

    // MARK: Cases

    func testGoldenListGroupedByVolumeWithAttention() throws {
        let p = ReposPresentation.make(list: try list(), attention: try attention())
        try assertSnapshot(p, named: "golden")
    }

    func testNoAttentionItemsMeansNoIndicators() throws {
        let p = ReposPresentation.make(list: try list(), attention: [])
        XCTAssertEqual(p.attentionCount, 0)
        XCTAssertFalse(p.groups.contains { $0.hasAttention || $0.rows.contains { $0.hasAttention } })
    }

    func testPausedRepoOnlineVolumeAndMovedRepo() throws {
        let l = try list { result in
            Self.edit("repos", 0) { $0["management"] = "paused"; $0["availability"] = "moved" }(&result)
            Self.edit("repos", 1) { $0["volume_id"] = "vol_internal"; $0["availability"] = "available" }(&result)
        }
        try assertSnapshot(ReposPresentation.make(list: l, attention: []), named: "paused_moved_same_volume")
    }

    func testOnlineVolumeWithoutFreeSpaceAndNonAPFS() throws {
        let l = try list { result in
            Self.edit("volumes", 0) { $0["free_bytes"] = NSNull(); $0["apfs"] = false }(&result)
        }
        try assertSnapshot(ReposPresentation.make(list: l, attention: []), named: "free_unknown_not_apfs")
    }

    func testRepoOnAVolumeTheDaemonDidNotListGetsAnUnknownGroup() throws {
        let l = try list { result in
            Self.edit("repos", 1) { $0["volume_id"] = "vol_gone" }(&result)
        }
        try assertSnapshot(ReposPresentation.make(list: l, attention: []), named: "unknown_volume")
    }

    func testEmptyList() throws {
        let l = try list { $0["repos"] = [[String: Any]](); $0["volumes"] = [[String: Any]]() }
        try assertSnapshot(ReposPresentation.make(list: l, attention: []), named: "empty")
    }

    func testByteFormatIsDecimalAndLocaleIndependent() {
        XCTAssertEqual(ByteFormat.string(0), "0 B")
        XCTAssertEqual(ByteFormat.string(999), "999 B")
        XCTAssertEqual(ByteFormat.string(1_500), "1.5 KB")
        XCTAssertEqual(ByteFormat.string(182_400_000_000), "182.4 GB")
        XCTAssertEqual(ByteFormat.string(2_000_000_000_000), "2.0 TB")
        XCTAssertEqual(ByteFormat.string(999_960), "1.0 MB")  // carries, never "1000.0 KB"
        XCTAssertEqual(ByteFormat.string(-5), "0 B")
    }
}
