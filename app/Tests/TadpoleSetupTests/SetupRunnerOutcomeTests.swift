import Foundation
import XCTest
import TadpoleCore
@testable import TadpoleSetup

/// swift-arch WP5 review: Setup's helper is never given up on (ADR-4.3): no time limit, no end by the app, and the real answer
/// comes back whenever it is ready. The "program" is a script in a
/// disposable folder, the timer is fired by hand.
final class SetupRunnerOutcomeTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-setup-out-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }
    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: dir) }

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
        func fire(at i: Int) { let f = lock.withLock { fires[i] }; f() }
    }

    /// The runner gives up on nothing: no timer is armed, and a helper that is still working when the app's own
    /// "stop waiting" has come and gone still delivers its real answer, so the result is never a false
    /// "nothing was changed" (the owner-approved behaviour of #662 stays in the model).
    func testTheWaitHasNoTimeLimitAndTheRealAnswerArrives() async throws {
        let program = dir.appendingPathComponent("tadpole")
        try "#!/bin/sh\necho $$ > pid.tmp && mv pid.tmp pid\nwhile [ ! -e release ]; do :; done\necho '{\"done\":true}'\nexit 2\n"
            .write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        let manual = ManualSchedule()
        let runner = ProcessSetupRunner(
            program: program, home: dir.path, workingDirectory: dir, runner: ProgramRunner(schedule: manual.schedule))
        let run = Task { try await runner.run(arguments: ["--json"]) }
        let pidFile = dir.appendingPathComponent("pid")
        while !FileManager.default.fileExists(atPath: pidFile.path) { await Task.yield() }
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(manual.count, 0, "no timer: the runner never gives up on the helper")

        run.cancel()  // a cancelled caller is not a reason to stop waiting for Setup's helper either
        for _ in 0..<200 { await Task.yield() }
        FileManager.default.createFile(atPath: dir.appendingPathComponent("release").path, contents: nil)
        let out = try await run.value
        XCTAssertEqual(out.exitCode, 2)
        XCTAssertEqual(out.stdout.trimmingCharacters(in: .whitespacesAndNewlines), #"{"done":true}"#)
    }
}
