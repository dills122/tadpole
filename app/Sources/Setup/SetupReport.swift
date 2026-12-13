import Foundation

/// What `tadpole --json setup` printed. Decoded leniently: a status or outcome a newer program adds reads as
/// `.unknown`, never a crash.
public struct SetupReport: Decodable, Equatable, Sendable {
    public let dryRun: Bool
    public let outcome: SetupOutcome
    public let changed: Bool
    public let steps: [SetupReportStep]
    /// Present after a run that went through.
    public let doctor: SetupDoctor?
    /// The program's own "what now" lines, kept for the copied report.
    public let whatNow: [String]

    enum CodingKeys: String, CodingKey {
        case dryRun = "dry_run", outcome, changed, steps, doctor, whatNow = "what_now"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        dryRun = try c.decode(Bool.self, forKey: .dryRun)
        outcome = (try? c.decode(SetupOutcome.self, forKey: .outcome)) ?? .unknown
        changed = (try? c.decode(Bool.self, forKey: .changed)) ?? false
        steps = try c.decode([SetupReportStep].self, forKey: .steps)
        doctor = try? c.decodeIfPresent(SetupDoctor.self, forKey: .doctor)
        whatNow = (try? c.decodeIfPresent([String].self, forKey: .whatNow)) ?? []
    }

    public func step(_ id: String) -> SetupReportStep? { steps.first { $0.id == id } }
}

public enum SetupOutcome: String, Decodable, Equatable, Sendable {
    case wouldChange = "would_change"
    case nothingToDo = "nothing_to_do"
    case refused
    case declined
    case done
    case stopped
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = SetupOutcome(rawValue: raw) ?? .unknown
    }
}

public enum SetupStepStatus: String, Decodable, Equatable, Sendable {
    case ok
    case alreadyDone = "already_done"
    case wouldDo = "would_do"
    case done
    case refused
    case failed
    case notChecked = "not_checked"
    case skipped
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = SetupStepStatus(rawValue: raw) ?? .unknown
    }
}

public struct SetupReportStep: Decodable, Equatable, Sendable {
    public let n: Int
    public let id: String
    public let status: SetupStepStatus
    public let detail: String
    public let fix: String?
    let data: StepData?

    struct StepData: Decodable, Equatable, Sendable {
        struct Repository: Decodable, Equatable, Sendable {
            let root: String
            let enrolled: Bool?
        }

        let repos: [Repository]?

        // Other steps have their own payloads. Unknown data must not make a report unreadable.
        private enum CodingKeys: CodingKey { case repos }
        init(from decoder: Decoder) {
            let fields = try? decoder.container(keyedBy: CodingKeys.self)
            repos = try? fields?.decode([Repository].self, forKey: .repos)
        }
    }
}

public struct SetupDoctor: Decodable, Equatable, Sendable {
    public let exitCode: Int
    public let text: String
    enum CodingKeys: String, CodingKey { case exitCode = "exit_code", text }
}

/// What reading the program's standard output gave.
public enum SetupReply: Equatable, Sendable {
    case report(SetupReport)
    /// The program answered with `{"error": {...}}`; the message is its own plain sentence.
    case failure(message: String)
    /// Not JSON, or not a shape this app knows. The text is deliberately not kept: it never reaches the screen.
    case unreadable

    public static func parse(stdout: String) -> SetupReply {
        guard let data = stdout.data(using: .utf8), !data.isEmpty else { return .unreadable }
        if let report = try? JSONDecoder().decode(SetupReport.self, from: data) { return .report(report) }
        struct Failure: Decodable {
            struct Body: Decodable { let message: String }
            let error: Body
        }
        if let failure = try? JSONDecoder().decode(Failure.self, from: data) { return .failure(message: failure.error.message) }
        return .unreadable
    }
}
