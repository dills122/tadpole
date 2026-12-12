import Foundation
import XCTest
@testable import TadpoleSetup

/// swift-audit B3 (V): a child process is waited for on a thread of its own, not on a thread of Swift's small
/// cooperative pool. Each fake program below waits until every one of its siblings has started, so the runs only finish
/// when more of them are alive at once than the pool has threads.
final class SetupRunnerPoolTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-setup-pool-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("started"), withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: dir) }

    func testMoreRunsThanThePoolHasThreadsAllRunAtOnce() async throws {
        let siblings = ProcessInfo.processInfo.activeProcessorCount + 2
        let program = dir.appendingPathComponent("tadpole")
        let body = """
            #!/bin/sh
            started="$1"; wanted="$2"
            touch "$started/$$"
            tries=0
            while [ "$(ls "$started" | wc -l | tr -d ' ')" -lt "$wanted" ]; do
              tries=$((tries + 1))
              if [ "$tries" -gt 150 ]; then echo alone; exit 1; fi
              sleep 0.1
            done
            echo together
            """
        try body.write(to: program, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        let runner = ProcessSetupRunner(program: program, home: dir.path, workingDirectory: dir)
        let started = dir.appendingPathComponent("started").path

        let outputs = try await withThrowingTaskGroup(of: SetupRunOutput.self) { group in
            for _ in 0..<siblings { group.addTask { try await runner.run(arguments: [started, String(siblings)]) } }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(outputs.count, siblings)
        XCTAssertTrue(outputs.allSatisfy { $0.exitCode == 0 && $0.stdout.contains("together") }, "\(outputs.map(\.stdout))")
    }
}
