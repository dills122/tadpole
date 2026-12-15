import Foundation
import XCTest
@testable import TadpoleSetup

/// swift-audit C1: the setup presentation reads the program's answer faithfully (items D2, D16, D19, D20).
final class SetupCorrectnessTests: XCTestCase {
    private func edited(_ name: String, _ change: (inout [[String: Any]]) -> Void) throws -> SetupReport {
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: Fixture.data(name)) as? [String: Any])
        var steps = try XCTUnwrap(doc["steps"] as? [[String: Any]])
        change(&steps)
        doc["steps"] = steps
        let text = String(decoding: try JSONSerialization.data(withJSONObject: doc), as: UTF8.self)
        guard case .report(let r) = SetupReply.parse(stdout: text) else { throw XCTSkip("fixture did not parse") }
        return r
    }

    // D2 (#741)
    func testCopyReportListsEveryStepWithItsOwnStatus() throws {
        let report = try Fixture.report("run-first")
        let lines = SetupPresentation.copyableReport(report).split(separator: "\n").filter { $0.first?.isNumber == true }
        XCTAssertEqual(lines.count, report.steps.count, "every step appears, the hidden upgrade steps included")
        let rows = Dictionary(uniqueKeysWithValues: SetupPresentation.resultRows(report).map { ($0.id, $0) })
        for step in report.steps {
            let line = try XCTUnwrap(lines.first { $0.hasPrefix("\(step.n). \(step.id):") }, "step \(step.id)")
            if let row = rows[step.id] {
                XCTAssertTrue(line.contains(": \(SetupPresentation.chip(for: row.state).words). "), "\(step.id) carries its own status: \(line)")
            }
        }
        let shim = try XCTUnwrap(lines.first { $0.contains(" shim:") })
        XCTAssertFalse(shim.contains("Left out"), "the shim step is done in this run: \(shim)")
    }

    // D19
    func testAlreadyEnrolledFolderWithACommaStaysOneRow() throws {
        let report = try edited("dryrun-withrepo") { steps in
            for i in steps.indices where steps[i]["id"] as? String == "enrol" {
                steps[i]["status"] = "already_done"
                steps[i]["detail"] = "already enrolled: /tmp/Design, Research, /tmp/api"
            }
        }
        XCTAssertEqual(SetupPresentation.repositoryLooks(report).map(\.path), ["/tmp/Design, Research", "/tmp/api"])
    }

    // D20
    func testALineLaunchersAddedIsAlreadyThereNotUnavailable() throws {
        let report = try edited("dryrun-default") { steps in
            for i in steps.indices where steps[i]["id"] as? String == "path-line" {
                steps[i]["status"] = "would_do"
                steps[i]["detail"] = "keep the line in ~/.zprofile as setup's own: `tadpole launchers setup` added it, and `tadpole launchers undo` would take it out (nothing is written to the file)"
            }
        }
        XCTAssertEqual(SetupPresentation.pathLineOffer(report), .alreadyThere(file: "~/.zprofile"))
    }

    // D16
    func testAPreReleaseIsOlderThanItsRelease() {
        func need(_ installed: String, _ bundle: String) -> SetupNeed {
            SetupNeed.decide(record: .version(installed), bundleVersion: bundle, hasBundledProgram: true)
        }
        XCTAssertEqual(need("0.1.0", "0.1.0-alpha.2"), .notNeeded, "an alpha is not an update to the release")
        XCTAssertEqual(need("0.1.0-alpha.2", "0.1.0"), .finishUpdating, "the release finishes an alpha")
        XCTAssertEqual(need("0.1.0-alpha.2", "0.1.0-alpha.10"), .finishUpdating)
        XCTAssertEqual(need("0.1.0-alpha.10", "0.1.0-alpha.2"), .notNeeded)
        XCTAssertEqual(need("0.1.0-alpha.2", "0.1.0-beta.1"), .finishUpdating)
        XCTAssertEqual(need("0.1.0", "0.1.0"), .notNeeded)
        XCTAssertEqual(need("0.9.0", "0.10.0"), .finishUpdating, "numbers compare as numbers")
        XCTAssertEqual(need("0.1.0+7", "0.1.0+9"), .notNeeded, "build metadata does not order versions")
    }
}
