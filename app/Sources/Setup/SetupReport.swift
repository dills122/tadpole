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

    let shellPlanVersion: Int?
    let inventory: [ShellCandidate]

    enum CodingKeys: String, CodingKey {
        case shellPlanVersion = "shell_plan_version", inventory = "shell_inventory"
        case dryRun = "dry_run", outcome, changed, steps, doctor, whatNow = "what_now"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        shellPlanVersion = c.contains(.shellPlanVersion) ? (try? c.decode(Int.self, forKey: .shellPlanVersion)) ?? 0 : nil
        inventory = (try? c.decode([ShellCandidate].self, forKey: .inventory)) ?? []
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
    case skipped
    case refused
    case declined
    case done
    case stopped
    case unknown

    /// With no pending work, the helper reports skipped when optional steps were left out.
    var installationReady: Bool { self == .done || self == .nothingToDo || self == .skipped }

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

/// Passive evidence from the initial setup preview. It carries no permission to write.
struct ShellCandidate: Decodable, Equatable, Sendable, Identifiable {
    let shell: String
    let detected: Bool
    let file: String?
    let line: String?
    let action: String
    let blocker: String?
    let reason: String?

    var id: String { shell }
    var canChoose: Bool {
        detected && ["zsh", "bash", "fish"].contains(shell) && file != nil && line != nil &&
        ["create", "append"].contains(action) && blocker == nil
    }

    var detail: String {
        if action == "present" { return "This line is already present. No edit is needed." }
        return blocker ?? reason ?? "Optional"
    }
}
