import Darwin
import Foundation
import XCTest
import TadpoleCore
@testable import TadpoleSetup

/// swift-arch WP5 review: a run the app stopped waiting for is never read as a finished one. Setup's helper is left
/// running (ADR-4.3) and the model hears "could not start", not an empty success. The "program" is a script in a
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

    func testAStoppedWaitIsNotASuccessAndTheHelperRunsOn() async throws {
        let program = dir.appendingPathComponent("tadpole")
        try "#!/bin/sh\necho $$ > pid.tmp && mv pid.tmp pid\nwhile [ ! -e release ]; do :; done\necho '{}'\n"
            .write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        let manual = ManualSchedule()
        let runner = ProcessSetupRunner(
            program: program, home: dir.path, workingDirectory: dir, runner: ProgramRunner(schedule: manual.schedule),
            longestWait: .seconds(1))
        let run = Task { try await runner.run(arguments: ["--json"]) }
        let pidFile = dir.appendingPathComponent("pid")
        while manual.count < 1 || !FileManager.default.fileExists(atPath: pidFile.path) { await Task.yield() }
        let pid = try XCTUnwrap(Int32(String(contentsOf: pidFile, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))

        manual.fire(at: 0)
        do {
            let out = try await run.value
            XCTFail("an unfinished run must not return an answer: \(out)")
        } catch {
            XCTAssertEqual(error as? SetupRunError, .couldNotStart)
        }
        XCTAssertEqual(Darwin.kill(pid, 0), 0, "the helper runs on")

        FileManager.default.createFile(atPath: dir.appendingPathComponent("release").path, contents: nil)
        while Darwin.kill(pid, 0) == 0 { await Task.yield() }
    }
}
