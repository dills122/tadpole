import Darwin
import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleCore

/// swift-arch WP5 (ADR-4.2, 4.3): the one runner for child programs. Every child here is a shell script in a disposable
/// folder; no real program, home or repository is touched. Time is a schedule the test fires by hand, so no test
/// waits on a clock and none sleeps: a test waits for the state it needs (a timer armed, a file written) by yielding.
@MainActor
final class ProgramRunnerTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-run-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try? FileManager.default.removeItem(at: dir) }

    /// Timers the test fires by hand.
    final class ManualSchedule: @unchecked Sendable {
        private let lock = NSLock()
        private var armed: [(duration: Duration, fire: @Sendable () -> Void, cancelled: Bool)] = []  // Protected by `lock`.

        var schedule: ProgramRunner.Schedule {
            { [self] duration, fire in
                let index: Int = lock.withLock {
                    armed.append((duration, fire, false))
                    return armed.count - 1
                }
                return { [self] in lock.withLock { armed[index].cancelled = true } }
            }
        }
        var count: Int { lock.withLock { armed.count } }
        func duration(at i: Int) -> Duration? { lock.withLock { i < armed.count ? armed[i].duration : nil } }
        func isCancelled(at i: Int) -> Bool { lock.withLock { armed[i].cancelled } }
        func fire(at i: Int) {
            let fire = lock.withLock { armed[i].fire }
            fire()
        }
    }

    private func script(_ body: String) throws -> URL {
        let url = dir.appendingPathComponent("child-\(UUID().uuidString.prefix(6)).sh")
        try "#!/bin/sh\n\(body)\n".write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url
    }

    private func request(
        _ program: URL, timeout: Duration = .seconds(30), when: ProgramRunner.WhenTimedOut = .terminate,
        env: [String: String] = ["PATH": "/usr/bin:/bin"], stdoutLimit: Int = 1 << 20, stderrLimit: Int = 1 << 20,
        merge: Bool = false
    ) -> ProgramRunner.Request {
        ProgramRunner.Request(
            program: program, environment: env, timeout: timeout, workingDirectory: dir, whenTimedOut: when,
            stdoutLimit: stdoutLimit, stderrLimit: stderrLimit, mergeErrorIntoOutput: merge)
    }

    private func exists(_ name: String) -> Bool { FileManager.default.fileExists(atPath: dir.appendingPathComponent(name).path) }

    private func isAlive(_ pid: Int32) -> Bool { Darwin.kill(pid, 0) == 0 }

    // MARK: Output

    /// 1 MiB on each stream before the child answers: far past the 64 KiB a pipe holds. Read one after the other, the
    /// child and the reader wait for each other. Read at the same time, the run ends.
    func testAChattyChildOnBothStreamsFinishes() async throws {
        let child = try script(
            #"head -c 1048576 /dev/zero | tr '\0' 'e' 1>&2; head -c 1048576 /dev/zero | tr '\0' 'o'; echo done"#)
        let manual = ManualSchedule()
        let out = try await ProgramRunner(schedule: manual.schedule).run(request(child, stdoutLimit: 4 << 20, stderrLimit: 4 << 20))
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertEqual(out.status, 0)
        XCTAssertEqual(out.stderr.count, 1 << 20)
        XCTAssertEqual(out.stdout.count, (1 << 20) + 5)
        XCTAssertFalse(out.stdoutTruncated || out.stderrTruncated)
    }

    /// Past its limit a stream is read and dropped: the child is not stalled, the app holds only the limit.
    func testOutputOverTheLimitIsDroppedAndFlagged() async throws {
        let child = try script(#"head -c 1048576 /dev/zero | tr '\0' 'o'; head -c 300000 /dev/zero | tr '\0' 'e' 1>&2"#)
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule)
            .run(request(child, stdoutLimit: 1000, stderrLimit: 50))
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertEqual(out.stdout.count, 1000)
        XCTAssertEqual(out.stderr.count, 50)
        XCTAssertTrue(out.stdoutTruncated)
        XCTAssertTrue(out.stderrTruncated)
    }

    func testMergingPutsBothStreamsInOneInTheOrderWritten() async throws {
        let child = try script("echo first; echo second 1>&2; echo third")
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule).run(request(child, merge: true))
        XCTAssertEqual(String(decoding: out.stdout, as: UTF8.self), "first\nsecond\nthird\n")
        XCTAssertTrue(out.stderr.isEmpty)
    }

    func testTheChildGetsExactlyTheEnvironmentItWasGiven() async throws {
        let child = try script(#"echo "mine=$MINE home=${HOME-unset}""#)
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule)
            .run(request(child, env: ["MINE": "yes", "PATH": "/usr/bin:/bin"]))
        XCTAssertEqual(String(decoding: out.stdout, as: UTF8.self), "mine=yes home=unset\n")
    }

    func testAProgramThatCannotStartThrowsAStartFailure() async {
        let runner = ProgramRunner(schedule: ManualSchedule().schedule)
        do {
            _ = try await runner.run(request(dir.appendingPathComponent("nope")))
            XCTFail("should throw")
        } catch {
            XCTAssertTrue(error is ProgramRunner.StartFailure, "\(error)")
        }
    }

    // MARK: Timeout, cancel, kill

    private func runInBackground(_ runner: ProgramRunner, _ request: ProgramRunner.Request) -> Task<ProgramRunner.Output, Error> {
        Task { try await runner.run(request) }
    }

    /// The timer the runner arms is armed only once the child is running, so firing it ends a live child.
    func testTheTimeoutEndsTheChildWithTerminate() async throws {
        let child = try script("exec sleep 30")
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child, timeout: .seconds(7)))
        await Wait.until("the timeout is armed") { manual.count >= 1 }
        XCTAssertEqual(manual.duration(at: 0), .seconds(7))

        manual.fire(at: 0)
        let out = try await run.value
        XCTAssertEqual(out.outcome, .timedOut)
        XCTAssertEqual(out.status, SIGTERM)
        // `fire` returned before the run was awaited, so the kill timer was armed; the child ended, so it was cancelled.
        XCTAssertEqual(manual.count, 2)
        XCTAssertTrue(manual.isCancelled(at: 1), "a child that ended after terminate is not killed later")
    }

    /// A cancelled task ends the child with terminate, and the run still returns after it has been reaped.
    func testCancelEndsTheChildWithTerminate() async throws {
        let child = try script("exec sleep 30")
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child))
        await Wait.until("the timeout is armed") { manual.count >= 1 }

        run.cancel()
        let out = try await run.value
        XCTAssertEqual(out.outcome, .cancelled)
        XCTAssertEqual(out.status, SIGTERM)
    }

    /// A task that was cancelled before the run starts the child never starts it.
    func testACancelBeforeTheStartStartsNothing() async throws {
        let child = try script("touch started")
        let token = CancelToken()
        token.cancel()
        let out = try ProgramRunner(schedule: ManualSchedule().schedule).runBlocking(request(child), token: token)
        XCTAssertEqual(out.outcome, .cancelled)
        XCTAssertFalse(exists("started"))
    }

    /// A child that ignores terminate is killed when the grace timer fires, and not before.
    func testAChildThatIgnoresTerminateIsKilledAfterTheGrace() async throws {
        let child = try script("trap '' TERM\n: > ready\nwhile :; do :; done")
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child))
        await Wait.until("the timeout is armed and the child ignores terminate") { manual.count >= 1 && self.exists("ready") }

        manual.fire(at: 0)  // timeout: SIGTERM, which the child ignores
        await Wait.until("the grace timer is armed") { manual.count >= 2 }
        XCTAssertEqual(manual.duration(at: 1), .seconds(2))
        for _ in 0..<200 { await Task.yield() }  // the child is still there: terminate did nothing
        XCTAssertFalse(run.isCancelled)

        manual.fire(at: 1)  // grace over: SIGKILL
        let out = try await run.value
        XCTAssertEqual(out.outcome, .timedOut)
        XCTAssertEqual(out.status, SIGKILL)
    }

    // MARK: Setup's mode: stop waiting, the helper runs on

    func testStopWaitingLeavesTheChildRunningAfterTheTimeout() async throws {
        let child = try script("echo $$ > pid.tmp && mv pid.tmp pid\nwhile [ ! -e release ]; do :; done")
        let manual = ManualSchedule()
        let run = runInBackground(
            ProgramRunner(schedule: manual.schedule), request(child, timeout: .seconds(300), when: .stopWaiting))
        await Wait.until("the timeout is armed and the child is running") { manual.count >= 1 && self.exists("pid") }
        let pid = try XCTUnwrap(Int32(String(contentsOf: dir.appendingPathComponent("pid"), encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))

        manual.fire(at: 0)
        let out = try await run.value
        XCTAssertEqual(out.outcome, .stoppedWaiting)
        XCTAssertTrue(isAlive(pid), "the helper runs on")
        XCTAssertEqual(manual.count, 1, "no kill timer: nothing ever ends the child")

        FileManager.default.createFile(atPath: dir.appendingPathComponent("release").path, contents: nil)
        await Wait.until("the helper ended by itself") { !self.isAlive(pid) }
    }

    func testStopWaitingAlsoLeavesTheChildRunningWhenTheTaskIsCancelled() async throws {
        let child = try script("echo $$ > pid.tmp && mv pid.tmp pid\nwhile [ ! -e release ]; do :; done")
        let manual = ManualSchedule()
        let run = runInBackground(
            ProgramRunner(schedule: manual.schedule), request(child, timeout: .seconds(300), when: .stopWaiting))
        await Wait.until("the child is running") { manual.count >= 1 && self.exists("pid") }
        let pid = try XCTUnwrap(Int32(String(contentsOf: dir.appendingPathComponent("pid"), encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)))

        run.cancel()
        let out = try await run.value
        XCTAssertEqual(out.outcome, .stoppedWaiting)
        XCTAssertTrue(isAlive(pid))
        FileManager.default.createFile(atPath: dir.appendingPathComponent("release").path, contents: nil)
        await Wait.until("the helper ended by itself") { !self.isAlive(pid) }
    }

    /// In the normal mode a finished child cancels the kill timer it armed for nothing.
    func testAChildThatEndsByItselfLeavesNoTimerRunning() async throws {
        let child = try script("echo hi")
        let manual = ManualSchedule()
        let out = try await ProgramRunner(schedule: manual.schedule).run(request(child))
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertTrue(manual.isCancelled(at: 0), "the timeout timer is cancelled")
    }
}
