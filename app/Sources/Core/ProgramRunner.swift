import Foundation
import os

/// The one way the app starts a child program (ADR-4, swift-arch WP5). It replaces three hand-written `Process`
/// wrappers that differed in timeout, stderr and environment rules.
///
/// - The request must say how long the child may run (`limit`) and what environment it gets. Neither has a default.
/// - Standard output and standard error are read at the same time, so a child that fills one pipe never waits for a
///   reader that is busy with the other. Each is kept up to a limit; the rest is read and thrown away, so the child is
///   never stalled and the app never holds more than the limit.
/// - Timeout and cancellation send SIGTERM to the child's private process group, then after the grace period
///   SIGKILL. The one exception is `.leaveRunning`: Setup's owner-approved "stop waiting, the helper runs on" (#662,
///   ADR-4.3). Then there is no time limit and nothing ever ends the child, because it may be between two writes; the
///   wait lasts until the child ends, and only a cancelled task stops it (the answer is then `.stoppedWaiting`).
/// - Waiting never takes a thread of Swift's cooperative pool (`BlockingWork`).
///
/// Time is injected as `schedule`, like the client's request timer, so a test fires a timeout by hand and no test waits.
public struct ProgramRunner: Sendable {
    /// Arms a one-shot timer: after the duration, call the closure. Returns what cancels it.
    public typealias Schedule = @Sendable (Duration, @escaping @Sendable () -> Void) -> @Sendable () -> Void

    /// The real timer: a work item on a global queue.
    public static let dispatchSchedule: Schedule = { duration, fire in
        let stopped = OSAllocatedUnfairLock(initialState: false)
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + duration.timeInterval) {
            if !stopped.withLock({ $0 }) { fire() }
        }
        return { stopped.withLock { $0 = true } }
    }

    /// How long the child may run, and what happens at the end of that time. Every request chooses one.
    public enum Limit: Sendable, Equatable {
        /// After `after`, end the child: SIGTERM, then SIGKILL `grace` later. A cancelled task ends it the same way.
        case terminate(after: Duration, grace: Duration = .seconds(2))
        /// No time limit, and the app never ends the child (ADR-4.3). The wait lasts until it ends on its own.
        case leaveRunning
    }

    public struct Request: Sendable {
        public var program: URL
        public var arguments: [String]
        /// Exactly what the child gets: nothing is added and nothing is inherited.
        public var environment: [String: String]
        public var workingDirectory: URL?
        public var limit: Limit
        /// How much of each stream is kept. Anything past it is read and dropped.
        public var stdoutLimit: Int
        public var stderrLimit: Int
        /// Standard error goes into the same pipe as standard output, in the order the child wrote it.
        public var mergeErrorIntoOutput: Bool
        /// Called with each line of standard error (without its newline) as it arrives, on a reading thread, also for
        /// lines past `stderrLimit` and for a last line with no newline. The update finish reads its progress events
        /// this way (#909). Not called when standard error is merged into standard output.
        public var stderrLine: (@Sendable (String) -> Void)?

        public init(
            program: URL, arguments: [String] = [], environment: [String: String], limit: Limit,
            workingDirectory: URL? = nil, stdoutLimit: Int = 4 * 1024 * 1024,
            stderrLimit: Int = 256 * 1024, mergeErrorIntoOutput: Bool = false
        ) {
            self.program = program
            self.arguments = arguments
            self.environment = environment
            self.workingDirectory = workingDirectory
            self.limit = limit
            self.stdoutLimit = stdoutLimit
            self.stderrLimit = stderrLimit
            self.mergeErrorIntoOutput = mergeErrorIntoOutput
        }
    }

    public enum Outcome: Sendable, Equatable {
        /// The child ended by itself.
        case exited
        /// The time limit passed and the child was ended (`.terminate`).
        case timedOut
        /// The task was cancelled and the child was ended.
        case cancelled
        /// The app stopped waiting because the task was cancelled (`.leaveRunning`). The child runs on; the other
        /// fields hold nothing.
        case stoppedWaiting
    }

    public struct Output: Sendable, Equatable {
        public var outcome: Outcome
        /// The exit status, or the signal that ended it. 0 when `outcome` is `.stoppedWaiting`.
        public var status: Int32
        public var stdout: Data
        public var stderr: Data
        /// Some of the output was read and dropped because it was over its limit.
        public var stdoutTruncated: Bool
        public var stderrTruncated: Bool
        /// The child ended but a pipe stayed open (a grandchild holds it), so the output may be short.
        public var pipeStillOpen: Bool
        /// False when nothing was started (the task was cancelled before the run): the child never ran.
        public var didStart = true

        public var succeeded: Bool { outcome == .exited && status == 0 }
    }

    public struct StartFailure: Error, Equatable, Sendable {
        /// The system's own words for why. For a log, never for the screen (checklist 5.1).
        public let reason: String
    }

    /// How long the runner waits for the pipes to close once the child has ended.
    static let pipeGraceAfterExit: Duration = .seconds(2)

    let schedule: Schedule

    public init(schedule: @escaping Schedule = ProgramRunner.dispatchSchedule) { self.schedule = schedule }

    // MARK: Async

    /// Runs the program. Cancelling the task ends the child (or, for `.leaveRunning`, stops waiting). Throws
    /// `StartFailure` when the program cannot be started.
    public func run(_ request: Request) async throws -> Output {
        let token = CancelToken()
        return try await withTaskCancellationHandler {
            if request.limit == .leaveRunning {
                return try await runLeavingItRunning(request, token: token)
            }
            return try await BlockingWork.runThrowing { try self.runBlocking(request, token: token) }
        } onCancel: {
            token.cancel()
        }
    }

    /// `.leaveRunning`: the child is started and waited for on a thread of its own, and the caller is answered by
    /// whichever comes first, the child's end or the task's cancel. No timer, and nothing ever ends the child.
    private func runLeavingItRunning(_ request: Request, token: CancelToken) async throws -> Output {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Output, Error>) in
            let once = Once(continuation)
            let stopped = Output(
                outcome: .stoppedWaiting, status: 0, stdout: Data(), stderr: Data(), stdoutTruncated: false,
                stderrTruncated: false, pipeStillOpen: false)
            token.onCancel { once.resume(returning: stopped) }
            DispatchQueue.global(qos: .userInitiated).async {
                let answer = Result { try self.runBlocking(request, token: nil, endsChild: false) }
                once.resume(with: answer)
            }
        }
    }

    // MARK: Blocking

    /// Runs the program on the calling thread and waits for it. For callers that already are on a thread of their own
    /// (a scan on `BlockingWork`); everything else uses `run`.
    public func runBlocking(_ request: Request, token: CancelToken? = nil) throws -> Output {
        try runBlocking(request, token: token, endsChild: request.limit != .leaveRunning)
    }

    private func runBlocking(_ request: Request, token: CancelToken?, endsChild: Bool) throws -> Output {
        let process = Process()
        process.executableURL = request.program
        process.arguments = request.arguments
        process.environment = request.environment
        if let directory = request.workingDirectory { process.currentDirectoryURL = directory }
        process.standardInput = FileHandle.nullDevice
        let outPipe = Pipe()
        let errPipe = request.mergeErrorIntoOutput ? nil : Pipe()
        process.standardOutput = outPipe
        process.standardError = errPipe ?? outPipe

        let control = ChildControl(process)
        // A cancel that came before the child started: nothing is started.
        if token?.isCancelled == true {
            return Output(
                outcome: .cancelled, status: 0, stdout: Data(), stderr: Data(), stdoutTruncated: false,
                stderrTruncated: false, pipeStillOpen: false, didStart: false)
        }
        do { try process.run() } catch { throw StartFailure(reason: String(describing: error)) }
        control.started()
        var cancels: [@Sendable () -> Void] = []
        if endsChild {
            guard case .terminate(let timeout, let grace) = request.limit else { preconditionFailure("limit checked above") }
            let schedule = self.schedule
            let end: @Sendable (Outcome) -> Void = { outcome in
                guard control.terminate(for: outcome) else { return }
                let cancelKill = schedule(grace) { control.kill() }
                control.onFinished(cancelKill)
            }
            cancels.append(schedule(timeout) { end(.timedOut) })
            token?.onCancel { end(.cancelled) }
        }

        let out = Drain(limit: request.stdoutLimit)
        let err = Drain(limit: request.stderrLimit, onLine: request.stderrLine)
        let group = DispatchGroup()
        out.start(outPipe.fileHandleForReading, in: group)
        if let errPipe { err.start(errPipe.fileHandleForReading, in: group) }

        process.waitUntilExit()
        control.finished()
        for cancel in cancels { cancel() }
        // The pipes close with the child, unless a program it started still holds one.
        let pipesClosed = group.wait(timeout: .now() + Self.pipeGraceAfterExit.timeInterval) == .success
        let (outData, outCut) = out.snapshot()
        let (errData, errCut) = err.snapshot()
        return Output(
            outcome: control.outcome ?? .exited, status: process.terminationStatus, stdout: outData, stderr: errData,
            stdoutTruncated: outCut, stderrTruncated: errCut, pipeStillOpen: !pipesClosed)
    }
}

// MARK: - Helpers

extension Duration {
    fileprivate var timeInterval: Double {
        Double(components.seconds) + Double(components.attoseconds) / 1e18
    }
}

/// Carries a task's cancel to the blocking side. Works whichever comes first, the cancel or the code that listens.
public final class CancelToken: Sendable {
    private struct State {
        var cancelled = false
        var listener: (@Sendable () -> Void)?
    }
    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    public init() {}

    var isCancelled: Bool { state.withLock { $0.cancelled } }

    /// Called from the task's cancellation handler.
    public func cancel() {
        let fire: (@Sendable () -> Void)? = state.withLock { state in
            state.cancelled = true
            let listener = state.listener
            state.listener = nil
            return listener
        }
        fire?()
    }

    /// `listener` runs once, now if the task was already cancelled.
    func onCancel(_ listener: @escaping @Sendable () -> Void) {
        let now: Bool = state.withLock {
            if $0.cancelled { return true }
            $0.listener = listener
            return false
        }
        if now { listener() }
    }
}

private typealias Outcome = ProgramRunner.Outcome

/// What the timer and the cancel handler may do to the child, and what the blocking side learns from it. Every read and
/// write of its state, the `Process` included, is inside one lock.
private final class ChildControl: Sendable {
    private struct State {
        let process: Process
        var privateGroup: pid_t?
        var escalated = false
        var isFinished = false
        var ended: Outcome?
        var killTimer: (@Sendable () -> Void)?
    }
    private let state: OSAllocatedUnfairLock<State>

    init(_ process: Process) { state = OSAllocatedUnfairLock(uncheckedState: State(process: process)) }

    var outcome: Outcome? { state.withLock { $0.ended } }

    /// On macOS Process normally starts a private group. Never signal the app's group or an
    /// inherited group. If the child has no group of its own, we can only target the child.
    func started() {
        state.withLock {
            let pid = $0.process.processIdentifier
            if pid > 1, getpgid(pid) == pid, pid != getpgrp() { $0.privateGroup = pid }
        }
    }

    /// SIGTERM, once, and only while the child lives. False when there was nothing to end.
    func terminate(for outcome: Outcome) -> Bool {
        state.withLock {
            guard !$0.isFinished, $0.ended == nil, $0.process.isRunning else { return false }
            $0.ended = outcome
            if let group = $0.privateGroup {
                Darwin.kill(-group, SIGTERM)
            } else {
                $0.process.terminate()
            }
            return true
        }
    }

    func kill() {
        state.withLock {
            guard !$0.isFinished, !$0.escalated else { return }
            $0.escalated = true
            if let group = $0.privateGroup {
                Darwin.kill(-group, SIGKILL)
            } else if $0.process.isRunning {
                Darwin.kill($0.process.processIdentifier, SIGKILL)
            }
        }
    }

    /// Keeps the kill timer so that a child that ended after SIGTERM is not killed later.
    func onFinished(_ cancelKill: @escaping @Sendable () -> Void) {
        let now: Bool = state.withLock {
            if $0.isFinished { return true }
            $0.killTimer = cancelKill
            return false
        }
        if now { cancelKill() }
    }

    func finished() {
        // waitUntilExit reaps just the leader. A worker can ignore TERM and even close its
        // pipes. Keep the grace timer live until the private group disappears or KILL fires.
        // Only this blocking worker polls, and only after an interrupted run with survivors.
        if let group = state.withLock({ $0.ended == nil ? nil : $0.privateGroup }) {
            var reapDeadline: ContinuousClock.Instant?
            while Darwin.kill(-group, 0) == 0 {
                // KILL is asynchronous. Give the OS a bounded chance to reap an orphan even
                // when it closed its pipes before termination.
                if state.withLock({ $0.escalated }) {
                    let deadline = reapDeadline ?? .now + ProgramRunner.pipeGraceAfterExit
                    if ContinuousClock.now >= deadline { break }
                    reapDeadline = deadline
                }
                usleep(10_000)
            }
        }
        let timer: (@Sendable () -> Void)? = state.withLock { state in
            state.isFinished = true
            let timer = state.killTimer
            state.killTimer = nil
            return timer
        }
        timer?()
    }
}

/// Reads one pipe to its end on a thread of its own, keeping at most `limit` bytes. With `onLine`, every complete line
/// is also handed over as it arrives (the line buffer is not bounded by `limit`; a child that writes one endless line is
/// held to 1 MiB per line, the rest of that line is dropped).
private final class Drain: Sendable {
    private struct State {
        var data = Data()
        var truncated = false
    }
    private let limit: Int
    private let onLine: (@Sendable (String) -> Void)?
    private let state = OSAllocatedUnfairLock(initialState: State())
    static let maxLine = 1 << 20

    init(limit: Int, onLine: (@Sendable (String) -> Void)? = nil) {
        self.limit = limit
        self.onLine = onLine
    }

    func start(_ handle: FileHandle, in group: DispatchGroup) {
        group.enter()
        DispatchQueue.global(qos: .utility).async {
            // Only this reading thread touches `line`.
            var line = Data()
            while true {
                let chunk = (try? handle.read(upToCount: 64 * 1024)) ?? Data()
                if chunk.isEmpty { break }
                self.state.withLock {
                    let room = max(0, self.limit - $0.data.count)
                    if chunk.count > room { $0.truncated = true }
                    $0.data.append(chunk.prefix(room))
                }
                if let onLine = self.onLine {
                    var rest = chunk[...]
                    while let newline = rest.firstIndex(of: 0x0A) {
                        line.append(rest[..<newline].prefix(max(0, Self.maxLine - line.count)))
                        onLine(String(decoding: line, as: UTF8.self))
                        line.removeAll(keepingCapacity: true)
                        rest = rest[rest.index(after: newline)...]
                    }
                    line.append(rest.prefix(max(0, Self.maxLine - line.count)))
                }
            }
            if let onLine = self.onLine, !line.isEmpty { onLine(String(decoding: line, as: UTF8.self)) }
            try? handle.close()
            group.leave()
        }
    }

    func snapshot() -> (Data, Bool) { state.withLock { ($0.data, $0.truncated) } }
}

/// Resumes a continuation the first time it is asked, and ignores every later ask.
private final class Once<T: Sendable>: Sendable {
    private let continuation: OSAllocatedUnfairLock<CheckedContinuation<T, Error>?>

    init(_ continuation: CheckedContinuation<T, Error>) { self.continuation = OSAllocatedUnfairLock(initialState: continuation) }

    private func take() -> CheckedContinuation<T, Error>? {
        continuation.withLock { held in
            let taken = held
            held = nil
            return taken
        }
    }
    func resume(returning value: T) { take()?.resume(returning: value) }
    func resume(with result: Result<T, Error>) { take()?.resume(with: result) }
}
