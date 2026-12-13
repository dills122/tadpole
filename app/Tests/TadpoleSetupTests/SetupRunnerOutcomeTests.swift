import Foundation
import XCTest
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleSetup

/// swift-arch WP5 review: Setup's helper is never given up on (ADR-4.3): no time limit, no end by the app, and the real answer
/// comes back whenever it is ready. The "program" is a script in a
/// disposable folder, a manual schedule records any timer.
final class SetupRunnerOutcomeTests: XCTestCase {
    final class ManualSchedule: @unchecked Sendable {
        private let lock = NSLock()
        private var fires: [@Sendable () -> Void] = []  // Protected by `lock`.
        var schedule: ProgramRunner.Schedule {
            { [self] _, fire in
                lock.withLock { fires.append(fire) }
                return {}
            }
        }
        var count: Int { lock.withLock { fires.count } }
    }

    /// The runner gives up on nothing: no timer is armed, and a helper that is still working when the app's own
    /// "stop waiting" has come and gone still delivers its real answer, so the result is never a false
    /// "nothing was changed" (the owner-approved behaviour of #662 stays in the model).
    @MainActor
    func testTheWaitHasNoTimeLimitAndTheRealAnswerArrives() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-setup-out-\(UUID())")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let fixture = try ProgramFixture(in: dir)
        defer { fixture.checkForLeaks() }
        let program = try fixture.script(fixture.hold + "\necho '{\"done\":true}'\nexit 2")
        let manual = ManualSchedule()
        let runner = ProcessSetupRunner(
            program: program, home: dir.path, workingDirectory: dir, runner: ProgramRunner(schedule: manual.schedule))
        let run = Task { try await runner.run(arguments: ["--json"]) }
        await Wait.until("the Setup helper is running") { fixture.ready }
        XCTAssertEqual(manual.count, 0, "no timer: the runner never gives up on the helper")

        run.cancel()  // a cancelled caller is not a reason to stop waiting for Setup's helper either
        try fixture.release()
        let out = try await run.value
        XCTAssertEqual(out.exitCode, 2)
        XCTAssertEqual(out.stdout.trimmingCharacters(in: .whitespacesAndNewlines), #"{"done":true}"#)
    }
}
