import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleEnroll

/// Issue #599: the coverage block names a program the way the Set up rows above it do ("Claude Code (terminal)"), not
/// by the service's id ("claude_cli"). The Set up names come from `tadpole launchers` (crates/cli/src/launchers/catalog.rs);
/// the table in `LauncherNames` is checked against that file here so the two cannot drift apart.
final class LauncherNamesTests: XCTestCase {
    func testKnownIdsGetTheSetUpRowsNames() {
        XCTAssertEqual(LauncherNames.name(for: "orchestrator"), "Orchestrator")
        XCTAssertEqual(LauncherNames.name(for: "claude_cli"), "Claude Code (terminal)")
        XCTAssertEqual(LauncherNames.name(for: "plain_terminal"), "Terminal")
    }

    func testAnIdTheAppDoesNotKnowIsShownAsTheServiceSentIt() {
        XCTAssertEqual(LauncherNames.name(for: "some_new_program"), "some_new_program")
        XCTAssertEqual(LauncherNames.name(for: ""), "")
    }

    func testEveryProgramOfTheCommandLineCatalogHasTheSameNameHere() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        let source = try String(contentsOf: url.appendingPathComponent("crates/cli/src/launchers/catalog.rs"), encoding: .utf8)
        let pairs = source.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespaces) }
            .reduce(into: [(String, String)]()) { out, line in
                if line.hasPrefix("id: \""), line != "id: \"\"," { out.append((Self.quoted(line), "")) }
                else if line.hasPrefix("display: \""), !out.isEmpty, out[out.count - 1].1.isEmpty {
                    out[out.count - 1].1 = Self.quoted(line)
                }
            }
        XCTAssertGreaterThan(pairs.count, 10, "the catalog was not read")
        for (id, display) in pairs {
            XCTAssertEqual(LauncherNames.name(for: id), display, id)
        }
        XCTAssertEqual(Set(LauncherNames.table.keys), Set(pairs.map(\.0)), "a name here for a program the catalog does not have")
    }

    private static func quoted(_ line: String) -> String {
        let parts = line.components(separatedBy: "\"")
        return parts.count > 1 ? parts[1] : ""
    }

    func testTheCoverageBlockShowsTheNameAndKeepsTheId() throws {
        let s: StatusResult = try golden("diagnostics.status") { r in
            r["launchers"] = [
                ["launcher": "claude_cli", "coverage": ["state": "missed", "reason": NSNull()]],
                ["launcher": "plain_terminal", "coverage": ["state": "pending", "reason": "busy_process"]],
            ]
        }
        let lines = CoverageExplanation.make(status: s).launchers
        XCTAssertEqual(lines.map(\.name), ["Claude Code (terminal)", "Terminal"])
        XCTAssertEqual(lines.map(\.launcher), ["claude_cli", "plain_terminal"], "the id stays the identity of the row")
    }
}
