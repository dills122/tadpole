import XCTest
@testable import TadpoleSetup

final class SetupReportTests: XCTestCase {
    func testReadsARealDryRun() throws {
        let r = try Fixture.report("dryrun-maximal")
        XCTAssertTrue(r.dryRun)
        XCTAssertEqual(r.outcome, .wouldChange)
        XCTAssertEqual(r.steps.map(\.id), [
            "preflight", "manifest", "binaries", "shim", "path-line", "service-login", "service",
            "enrol", "selftest", "app", "app-login",
        ])
        XCTAssertEqual(r.steps.first?.status, .ok)
        XCTAssertNil(r.doctor)
    }

    func testReadsARefusalWithItsFix() throws {
        let r = try Fixture.report("dryrun-refused")
        XCTAssertEqual(r.outcome, .refused)
        let refused = try XCTUnwrap(r.steps.first { $0.status == .refused })
        XCTAssertEqual(refused.id, "binaries")
        XCTAssertNotNil(refused.fix)
        XCTAssertEqual(r.steps.last?.status, .notChecked)
    }

    func testReadsAFinishedRunWithDoctorAndWhatNow() throws {
        let r = try Fixture.report("run-done")
        XCTAssertEqual(r.outcome, .done)
        XCTAssertTrue(r.changed)
        XCTAssertEqual(r.doctor?.exitCode, 0)
        XCTAssertTrue(r.doctor?.text.contains("Tadpole doctor") ?? false)
        XCTAssertEqual(r.whatNow.count, 6)
    }

    func testAnUnknownStatusOrOutcomeFromANewerProgramDoesNotCrash() {
        let json = #"{"dry_run":false,"outcome":"brand_new","changed":false,"steps":[{"n":1,"id":"future","status":"teleported","detail":"x"}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail("should parse") }
        XCTAssertEqual(r.outcome, .unknown)
        XCTAssertEqual(r.steps.first?.status, .unknown)
    }

    func testAnErrorAnswerBecomesAFailureNotACrash() {
        let json = #"{"error":{"kind":"usage","message":"`setup` takes no arguments.","exit_code":2}}"#
        XCTAssertEqual(SetupReply.parse(stdout: json), .failure(message: "`setup` takes no arguments."))
    }

    func testTextThatIsNotJSONIsUnreadable() {
        XCTAssertEqual(SetupReply.parse(stdout: "usage: tadpole [--json]"), .unreadable)
        XCTAssertEqual(SetupReply.parse(stdout: ""), .unreadable)
    }
}
