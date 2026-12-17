import Foundation
import TadpoleCore

// The command-line contract of the automatic update finish (#909), read exactly as `docs/design/finish-updating.md`
// section 13 defines it. This is the one place the app reads it; every key is optional or additive there, so a newer
// helper with more keys still decodes.

/// The `update` object of `tadpole --json setup` (section 13.1): what an update would do, worked out read-only.
public struct UpdateCheck: Decodable, Equatable, Sendable {
    public let pending: Bool
    public let from: String?
    public let to: String
    /// `upgrade`, `downgrade`, `same_version`, or nil when not pending.
    public let direction: String?
    public let interrupted: Bool
    public let held: Bool

    public init(pending: Bool, from: String?, to: String, direction: String?, interrupted: Bool, held: Bool) {
        self.pending = pending
        self.from = from
        self.to = to
        self.direction = direction
        self.interrupted = interrupted
        self.held = held
    }
}

/// The `finish` object of `tadpole --json setup --upgrade-only` (section 13.3). The app reads `result`, never the exit code.
public struct FinishResult: Decodable, Equatable, Sendable {
    public enum Result: String, Decodable, Sendable {
        case done
        case upToDate = "up_to_date"
        case refusedRetryable = "refused_retryable"
        case refusedNeedsDecision = "refused_needs_decision"
        case failedBeforeReplace = "failed_before_replace"
        case failedAfterReplace = "failed_after_replace"
    }

    public let result: Result
    public let needsAttentionKind: String?
    public let retryReason: String?
    public let serviceRestarted: Bool
    public let reason: String?
    public let from: String?
    public let to: String

    enum CodingKeys: String, CodingKey {
        case result, reason, from, to
        case needsAttentionKind = "needs_attention_kind"
        case retryReason = "retry_reason"
        case serviceRestarted = "service_restarted"
    }

    public init(
        result: Result, needsAttentionKind: String? = nil, retryReason: String? = nil, serviceRestarted: Bool = false,
        reason: String? = nil, from: String? = nil, to: String
    ) {
        self.result = result
        self.needsAttentionKind = needsAttentionKind
        self.retryReason = retryReason
        self.serviceRestarted = serviceRestarted
        self.reason = reason
        self.from = from
        self.to = to
    }
}

/// One progress line of `--events` on standard error (section 13.4).
public enum FinishEvent: Equatable, Sendable {
    /// `of` steps will run.
    case plan(of: Int)
    /// Step `n` of `of` (counted among the steps that run) changed state: `started`, `done`, `failed` or `skipped`.
    case step(n: Int, of: Int, id: String, state: String)
    /// Setup waits for something (`service_stop`).
    case waiting(String)

    private struct Line: Decodable {
        let event: String
        let of: Int?
        let n: Int?
        let id: String?
        let state: String?
        let waitingFor: String?
        enum CodingKeys: String, CodingKey {
            case event, of, n, id, state
            case waitingFor = "for"
        }
    }

    /// The event on one line, or nil for anything else (an unknown event, a line that is not JSON).
    public static func parse(_ line: String) -> FinishEvent? {
        guard let l = try? JSONDecoder().decode(Line.self, from: Data(line.utf8)) else { return nil }
        switch l.event {
        case "plan": return l.of.map { .plan(of: $0) }
        case "step":
            guard let n = l.n, let of = l.of, let id = l.id, let state = l.state else { return nil }
            return .step(n: n, of: of, id: id, state: state)
        case "waiting": return .waiting(l.waitingFor ?? "")
        default: return nil
        }
    }
}

/// The final JSON document of a setup run, as far as the finish needs it. Every field is optional: a run that stopped
/// early prints fewer keys.
public struct SetupReplyDocument: Decodable, Sendable {
    public let outcome: String?
    public let update: UpdateCheck?
    public let finish: FinishResult?
    /// `--rollback`: the version it went back to, and whether the hold was written.
    public let version: String?
    public let held: Bool?
    /// `--rollback` and `--retire-rollback`: why it refused or stopped.
    public let reason: String?
    public let steps: [Step]?

    public struct Step: Decodable, Sendable {
        public let id: String
        public let status: String
        public let detail: String?
        public let fix: String?
    }

    /// Reads the last JSON document in `stdout` (setup prints one). Nil when there is none.
    public static func parse(_ stdout: String) -> SetupReplyDocument? {
        let trimmed = stdout.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return try? JSONDecoder().decode(SetupReplyDocument.self, from: Data(trimmed.utf8))
    }

    /// The plain sentences of the first step that failed or was refused, or the top-level reason.
    public var firstProblem: String? {
        if let step = steps?.first(where: { $0.status == "failed" || $0.status == "refused" }) {
            return [step.detail, step.fix].compactMap { $0 }.joined(separator: " ")
        }
        return reason
    }
}

/// The exact argument lists the app sends (one place, so the app and the rehearsal cannot drift). Each is run as the
/// bundle's own `Contents/Helpers/tadpole`, never through a shell.
public enum FinishCommand {
    /// The read-only look at launch.
    public static func look(app: String) -> [String] { ["--json", "setup", "--dry-run", "--app", app] }

    /// The finish itself (section 13.2), with `--release-hold` after Update now and `--git` after the person picked one.
    public static func finish(app: String, releaseHold: Bool = false, git: String? = nil) -> [String] {
        var args = ["--json", "setup", "--yes", "--keep-app", "--upgrade-only", "--events", "--app", app]
        if releaseHold { args.append("--release-hold") }
        if let git { args += ["--git", git] }
        return args
    }

    /// "Replace" on the changed-outside page: a full setup run (it adds no shell line or login item without their own
    /// flags), which replaces the programs Tadpole placed.
    public static func replace(app: String) -> [String] { ["--json", "setup", "--yes", "--keep-app", "--events", "--app", app] }

    /// "Go back to {old}" (section 13.6).
    public static let goBack = ["--json", "setup", "--rollback", "--keep-app", "--yes"]

    /// "Retire the old copy" on the kept-version page (its own consent, #871 option C).
    public static let retireOldCopy = ["--json", "setup", "--retire-rollback", "--yes"]
}

/// What a finish run printed.
public struct FinishRunOutput: Equatable, Sendable {
    public let exitCode: Int32
    public let stdout: String
    public let stderr: String

    public init(exitCode: Int32, stdout: String, stderr: String) {
        self.exitCode = exitCode
        self.stdout = stdout
        self.stderr = stderr
    }
}

public enum FinishRunError: Error, Equatable, Sendable {
    /// The helper is not there or is not a program.
    case programMissing
}

/// Runs the bundle's helper and hands each line of standard error over as it comes. The real one starts a program;
/// tests use a fake.
public protocol FinishProgramRunning: Sendable {
    func run(arguments: [String], onStderrLine: @escaping @Sendable (String) -> Void) async throws -> FinishRunOutput
}

/// Starts `<bundle>/Contents/Helpers/tadpole` with an argument list (no shell), a fixed environment and an empty
/// temporary working folder, and never ends it (`.leaveRunning`): stopping it between "service stopped" and "service
/// started" is the worst moment, and the engine bounds its own waits. NO TEST may point it at a real bundle or home.
public struct ProcessFinishRunner: FinishProgramRunning {
    let program: URL
    let environment: [String: String]
    let runner: ProgramRunner
    let temporaryRoot: URL

    public init(
        bundle: URL, home: String = NSHomeDirectory(), temporaryRoot: URL = FileManager.default.temporaryDirectory,
        runner: ProgramRunner = ProgramRunner(), inherited: [String: String] = ProcessInfo.processInfo.environment
    ) {
        program = bundle.appendingPathComponent("Contents/Helpers/tadpole")
        self.runner = runner
        self.temporaryRoot = temporaryRoot
        // The same restricted environment as Setup's runner: HOME, a fixed PATH, and the shell signals setup reads.
        var environment = ["HOME": home, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
        for key in ["SHELL", "ZDOTDIR", "XDG_CONFIG_HOME"] { environment[key] = inherited[key] }
        self.environment = environment
    }

    public func run(arguments: [String], onStderrLine: @escaping @Sendable (String) -> Void) async throws -> FinishRunOutput {
        guard FileManager.default.isExecutableFile(atPath: program.path) else { throw FinishRunError.programMissing }
        // An empty folder of its own: setup reads the folder it starts in, and it must never be a repository.
        let folder = temporaryRoot.appendingPathComponent("tadpole-finish-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        var request = ProgramRunner.Request(
            program: program, arguments: arguments, environment: environment, limit: .leaveRunning,
            workingDirectory: folder, stdoutLimit: 8 * 1024 * 1024, stderrLimit: 1024 * 1024)
        request.stderrLine = onStderrLine
        let output: ProgramRunner.Output
        do {
            let runner = self.runner
            output = try await Task { try await runner.run(request) }.value
        } catch is ProgramRunner.StartFailure {
            throw FinishRunError.programMissing
        }
        return FinishRunOutput(
            exitCode: output.status, stdout: String(decoding: output.stdout, as: UTF8.self),
            stderr: String(decoding: output.stderr, as: UTF8.self))
    }
}
