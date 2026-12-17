import Darwin
import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleCore

/// swift-arch WP5 (ADR-4.2, 4.3): the one runner for child programs. Every child here is a shell script in a disposable
/// folder; no real program, home or repository is touched. Time is a schedule the test fires by hand, so no test
/// waits on a clock and none sleeps: a test waits for the state it needs (a timer armed, a file written) by yielding.
final class ProgramRunnerTests: XCTestCase {
    var dir: URL!
    var fixture: ProgramFixture!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-run-\(UUID().uuidString.prefix(8))")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        fixture = try ProgramFixture(in: dir)
    }

    override func tearDownWithError() throws {
        fixture?.checkForLeaks()
        try FileManager.default.removeItem(at: dir)
    }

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
            let fire = lock.withLock { i < armed.count ? armed[i].fire : nil }
            guard let fire else { return XCTFail("missing timer") }
            fire()
        }
    }

    private func request(
        _ program: URL, limit: ProgramRunner.Limit = .terminate(after: .seconds(30)),
        env: [String: String] = ["PATH": "/usr/bin:/bin"], stdoutLimit: Int = 1 << 20, stderrLimit: Int = 1 << 20,
        merge: Bool = false
    ) -> ProgramRunner.Request {
        ProgramRunner.Request(
            program: program, environment: env, limit: limit, workingDirectory: dir,
            stdoutLimit: stdoutLimit, stderrLimit: stderrLimit, mergeErrorIntoOutput: merge)
    }

    private func exists(_ name: String) -> Bool { FileManager.default.fileExists(atPath: dir.appendingPathComponent(name).path) }

    private func isAlive(_ pid: Int32) -> Bool { Darwin.kill(pid, 0) == 0 }

    // MARK: Output

    /// 1 MiB on each stream before the child answers: far past the 64 KiB a pipe holds. Read one after the other, the
    /// child and the reader wait for each other. Read at the same time, the run ends.
    func testAChattyChildOnBothStreamsFinishes() async throws {
        let child = try fixture.script(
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
        let child = try fixture.script(#"head -c 1048576 /dev/zero | tr '\0' 'o'; head -c 300000 /dev/zero | tr '\0' 'e' 1>&2"#)
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule)
            .run(request(child, stdoutLimit: 1000, stderrLimit: 50))
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertEqual(out.stdout.count, 1000)
        XCTAssertEqual(out.stderr.count, 50)
        XCTAssertTrue(out.stdoutTruncated)
        XCTAssertTrue(out.stderrTruncated)
    }

    /// #909: the update finish reads its progress events as they come, one line of standard error at a time. Every
    /// line is handed over, also past the kept limit and a last line without a newline, and the kept bytes are unchanged.
    func testEachLineOfStandardErrorIsHandedOverAsItArrives() async throws {
        let child = try fixture.script(#"printf 'one\ntwo\n' 1>&2; echo out; printf 'three' 1>&2"#)
        let lines = LineLog()
        var req = request(child, stderrLimit: 5)
        req.stderrLine = { lines.append($0) }
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule).run(req)
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertEqual(lines.all, ["one", "two", "three"])
        XCTAssertEqual(String(decoding: out.stderr, as: UTF8.self), "one\nt")
        XCTAssertTrue(out.stderrTruncated)
        XCTAssertEqual(String(decoding: out.stdout, as: UTF8.self), "out\n")
    }

    final class LineLog: @unchecked Sendable {
        private let lock = NSLock()
        private var lines: [String] = []  // Protected by `lock`.
        func append(_ line: String) { lock.withLock { lines.append(line) } }
        var all: [String] { lock.withLock { lines } }
    }

    func testMergingPutsBothStreamsInOneInTheOrderWritten() async throws {
        let child = try fixture.script("echo first; echo second 1>&2; echo third")
        let out = try await ProgramRunner(schedule: ManualSchedule().schedule).run(request(child, merge: true))
        XCTAssertEqual(String(decoding: out.stdout, as: UTF8.self), "first\nsecond\nthird\n")
        XCTAssertTrue(out.stderr.isEmpty)
    }

    func testTheChildGetsExactlyTheEnvironmentItWasGiven() async throws {
        let child = try fixture.script(#"echo "mine=$MINE home=${HOME-unset}""#)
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
    @MainActor
    func testTheTimeoutEndsTheChildWithTerminate() async throws {
        let child = try fixture.script(fixture.hold)
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child, limit: .terminate(after: .seconds(7))))
        await Wait.until("the timeout is armed") { manual.count >= 1 && self.fixture.ready }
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
    @MainActor
    func testCancelEndsTheChildWithTerminate() async throws {
        let child = try fixture.script(fixture.hold)
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child))
        await Wait.until("the timeout is armed") { manual.count >= 1 && self.fixture.ready }

        run.cancel()
        let out = try await run.value
        XCTAssertEqual(out.outcome, .cancelled)
        XCTAssertEqual(out.status, SIGTERM)
    }

    /// A task that was cancelled before the run starts the child never starts it.
    func testACancelBeforeTheStartStartsNothing() async throws {
        let child = try fixture.script("touch started")
        let token = CancelToken()
        token.cancel()
        let out = try ProgramRunner(schedule: ManualSchedule().schedule).runBlocking(request(child), token: token)
        XCTAssertEqual(out.outcome, .cancelled)
        XCTAssertFalse(exists("started"))
    }

    /// A child that ignores terminate is killed when the grace timer fires, and not before.
    @MainActor
    func testAChildThatIgnoresTerminateIsKilledAfterTheGrace() async throws {
        let child = try fixture.script("trap '' TERM\n" + fixture.hold)
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child))
        await Wait.until("the timeout is armed and the child ignores terminate") { manual.count >= 1 && self.fixture.ready }

        manual.fire(at: 0)  // timeout: SIGTERM, which the child ignores
        await Wait.until("the grace timer is armed") { manual.count >= 2 }
        XCTAssertEqual(manual.duration(at: 1), .seconds(2))
        XCTAssertTrue(isAlive(try XCTUnwrap(fixture.pid)), "TERM was ignored")

        manual.fire(at: 1)  // grace over: SIGKILL
        let out = try await run.value
        XCTAssertEqual(out.outcome, .timedOut)
        XCTAssertEqual(out.status, SIGKILL)
    }

    @MainActor
    func testTimeoutReapsTheWholeProcessGroup() async throws {
        try await exerciseProcessGroup(cancel: false)
    }

    @MainActor
    func testCancellationReapsTheWholeProcessGroup() async throws {
        try await exerciseProcessGroup(cancel: true)
    }

    /// The shell dies on TERM, but its worker ignores it and holds both pipes. The grace timer must
    /// still reach the worker after the shell has gone. Only the test's private group may be signalled.
    @MainActor
    private func exerciseProcessGroup(cancel: Bool) async throws {
        let child = try fixture.script("""
            (trap '' TERM
            \(fixture.hold)
            ) &
            wait
            """)
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child))
        await Wait.until("the worker ignores TERM") { manual.count > 0 && self.fixture.ready }
        let leader = try XCTUnwrap(fixture.pid)
        guard leader > 1, getpgid(leader) == leader, leader != getpgrp() else {
            run.cancel()
            return XCTFail("expected a private process group")
        }

        if cancel { run.cancel() } else { manual.fire(at: 0) }
        await Wait.until("the shell has exited and grace is armed") { !self.isAlive(leader) && manual.count == 2 }
        guard manual.count == 2 else { return }
        XCTAssertTrue(isAlive(-leader), "the worker gets its grace period")
        manual.fire(at: 1)
        let out = try await run.value
        XCTAssertEqual(out.outcome, cancel ? .cancelled : .timedOut)
        XCTAssertFalse(out.pipeStillOpen)
        XCTAssertFalse(isAlive(-leader), "a descendant survived the run")
    }

    // MARK: Setup's mode: no limit, the helper runs on

    /// `.leaveRunning` arms no timer at all: the wait lasts until the child ends, and the real answer comes back.
    @MainActor
    func testLeaveRunningHasNoTimerAndReturnsTheRealAnswer() async throws {
        let child = try fixture.script(fixture.hold + "\necho finished\nexit 3")
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child, limit: .leaveRunning))
        await Wait.until("the child is running") { self.fixture.ready }
        XCTAssertEqual(manual.count, 0, "no timer: nothing can give up the wait or end the child")

        try fixture.release()
        let out = try await run.value
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertEqual(out.status, 3)
        XCTAssertEqual(String(decoding: out.stdout, as: UTF8.self), "finished\n")
    }

    @MainActor
    func testLeaveRunningStopsWaitingWhenTheTaskIsCancelledAndTheChildRunsOn() async throws {
        let child = try fixture.script(fixture.hold)
        let manual = ManualSchedule()
        let run = runInBackground(ProgramRunner(schedule: manual.schedule), request(child, limit: .leaveRunning))
        await Wait.until("the child is running") { self.fixture.ready }
        let pid = try XCTUnwrap(fixture.pid)

        run.cancel()
        let out = try await run.value
        XCTAssertEqual(out.outcome, .stoppedWaiting)
        XCTAssertTrue(isAlive(pid))
        try fixture.release()
        await Wait.until("the helper ended by itself") { !self.isAlive(pid) }
    }

    /// In the normal mode a finished child cancels the kill timer it armed for nothing.
    func testAChildThatEndsByItselfLeavesNoTimerRunning() async throws {
        let child = try fixture.script("echo hi")
        let manual = ManualSchedule()
        let out = try await ProgramRunner(schedule: manual.schedule).run(request(child))
        XCTAssertEqual(out.outcome, .exited)
        XCTAssertTrue(manual.isCancelled(at: 0), "the timeout timer is cancelled")
    }
}
