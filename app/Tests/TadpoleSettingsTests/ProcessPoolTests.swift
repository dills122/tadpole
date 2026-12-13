import Foundation
import XCTest
@testable import TadpoleSettings

/// swift-audit B3 (V): the login-item command is waited for on a thread of its own, not on the cooperative pool. The
/// fake command waits until all of its siblings have started, so the runs end only when more of them are alive at once
/// than the pool has threads. It is a script in a disposable folder; the real `tadpole` and the real login items are
/// never touched.
final class ProcessPoolTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-login-pool-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("started"), withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: dir) }

    func testMoreRunsThanThePoolHasThreadsAllRunAtOnce() async throws {
        let siblings = ProcessInfo.processInfo.activeProcessorCount + 2
        let program = dir.appendingPathComponent("tadpole")
        let started = dir.appendingPathComponent("started").path
        try """
            #!/bin/sh
            touch "\(started)/$$"
            tries=0
            while [ "$(ls "\(started)" | wc -l | tr -d ' ')" -lt \(siblings) ]; do
              tries=$((tries + 1))
              if [ "$tries" -gt 150 ]; then echo alone; exit 1; fi
              sleep 0.1
            done
            echo together
            """.write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)

        let runs = await withTaskGroup(of: CLILoginItem.CommandRun.self) { group in
            for _ in 0..<siblings { group.addTask { await CLILoginItem.run(cli: program.path, arguments: ["app", "install-login"]) } }
            return await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(runs.count, siblings)
        XCTAssertTrue(runs.allSatisfy { if case .exited(0, _) = $0 { true } else { false } }, "\(runs)")
    }

    /// A task cancelled before the command starts does not run it, and the answer is not a success: the toggle must not
    /// read "done" for a command that never ran.
    func testACancelledRunNeverStartsAndIsNotASuccess() async throws {
        let program = dir.appendingPathComponent("tadpole")
        let marker = dir.appendingPathComponent("ran").path
        try "#!/bin/sh\ntouch \"\(marker)\"\n".write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        let path = program.path
        let run = Task { () async -> CLILoginItem.CommandRun in
            while !Task.isCancelled { await Task.yield() }
            return await CLILoginItem.run(cli: path, arguments: ["app", "install-login"])
        }
        run.cancel()
        let result = await run.value
        guard case .couldNotStart = result else { return XCTFail("\(result)") }
        XCTAssertFalse(FileManager.default.fileExists(atPath: marker), "the command must not run")
        XCTAssertNotNil(CLILoginItem.failureMessage(result), "so the toggle reports a failure")
    }
}
