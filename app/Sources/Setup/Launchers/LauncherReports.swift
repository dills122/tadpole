import Foundation

// What `tadpole launchers list --all --json`, `launchers setup … --json` and `launchers undo … --json` print
// (crates/cli/src/launchers/report.rs and wire.rs). Decoded leniently: a state, status or outcome a newer program adds
// reads as `.unknown`, a key it adds is ignored, never a crash.

/// One program in `launchers list`.
public struct LauncherItem: Decodable, Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let supported: Bool
    public let installed: Bool
    /// `app`, `command`, `app_and_command`, `inside_app`, `built_in`, or nil when not installed.
    public let installedAs: String?
    public let running: Bool
    public let state: LauncherState
    /// The command line's own words for the state ("Set up. Relaunch needed").
    public let stateText: String
    public let relaunchRequired: Bool
    /// What `launchers setup` recorded for this program; nil when it set nothing up.
    public let wired: LauncherWired?
    /// The service's answer; nil when the service did not answer.
    public let seenWithin7Days: Bool?
    /// Which of its processes that run Git find Tadpole's Git first (#766); nil from an older program or where no
    /// process set applies.
    public let processReach: LauncherProcessReach?
    /// It reads as set up, Tadpole has not seen it make a worktree, and missed worktrees exist (#766). Says nothing
    /// about which program made them.
    public let missesWithoutObservedCreation: Bool

    enum CodingKeys: String, CodingKey {
        case id, name, supported, installed, running, state, wired
        case installedAs = "installed_as", stateText = "state_text", relaunchRequired = "relaunch_required"
        case seenWithin7Days = "seen_within_7_days", processReach = "process_reach"
        case missesWithoutObservedCreation = "misses_without_observed_creation"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        supported = (try? c.decode(Bool.self, forKey: .supported)) ?? false
        installed = (try? c.decode(Bool.self, forKey: .installed)) ?? false
        installedAs = try? c.decodeIfPresent(String.self, forKey: .installedAs)
        running = (try? c.decode(Bool.self, forKey: .running)) ?? false
        state = (try? c.decode(LauncherState.self, forKey: .state)) ?? .unknown
        stateText = (try? c.decode(String.self, forKey: .stateText)) ?? ""
        relaunchRequired = (try? c.decode(Bool.self, forKey: .relaunchRequired)) ?? false
        wired = try? c.decodeIfPresent(LauncherWired.self, forKey: .wired)
        seenWithin7Days = try? c.decodeIfPresent(Bool.self, forKey: .seenWithin7Days)
        processReach = try? c.decodeIfPresent(LauncherProcessReach.self, forKey: .processReach)
        missesWithoutObservedCreation = (try? c.decode(Bool.self, forKey: .missesWithoutObservedCreation)) ?? false
    }
}

/// `process_reach` in `launchers list`: counts over one program's processes that run Git.
public struct LauncherProcessReach: Decodable, Equatable, Sendable {
    /// `all`, `mixed`, `none`, `unreadable` or `unseen`; another word from a newer program is kept as it is.
    public let reach: String
    public let readable: Int
    public let shimFirst: Int

    enum CodingKeys: String, CodingKey {
        case reach, readable
        case shimFirst = "shim_first"
    }

    public var isMixed: Bool { reach == "mixed" }
}

/// The five states of docs/design/launcher-setup.md 3.2, plus the two the command line adds.
public enum LauncherState: String, Decodable, Equatable, Sendable {
    case notInstalled = "not_installed"
    case usedThroughApp = "used_through_app"
    case notSetUp = "not_set_up"
    case relaunchNeeded = "relaunch_needed"
    case waitingForFirstWorktree = "waiting_for_first_worktree"
    case working
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = LauncherState(rawValue: raw) ?? .unknown
    }
}

public struct LauncherWired: Decodable, Equatable, Sendable {
    public let mechanism: String
    /// The shell file, with the home folder as `~`.
    public let file: String
}

/// `launchers list --all --json`.
public struct LauncherList: Decodable, Equatable, Sendable {
    public let serviceRunning: Bool
    public let launchers: [LauncherItem]
    public let foundNotSupported: [LauncherItem]

    let shellPlanVersion: Int?

    enum CodingKeys: String, CodingKey {
        case shellPlanVersion = "shell_plan_version"
        case serviceRunning = "service_running", launchers, foundNotSupported = "found_not_supported"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        shellPlanVersion = c.contains(.shellPlanVersion) ? (try? c.decode(Int.self, forKey: .shellPlanVersion)) ?? 0 : nil
        serviceRunning = (try? c.decode(Bool.self, forKey: .serviceRunning)) ?? false
        launchers = try c.decode([LauncherItem].self, forKey: .launchers)
        foundNotSupported = (try? c.decode([LauncherItem].self, forKey: .foundNotSupported)) ?? []
    }
}

/// What `launchers setup` or `launchers undo` printed, dry run or real.
public struct LauncherChange: Decodable, Equatable, Sendable {
    public let dryRun: Bool
    public let outcome: LauncherOutcome
    public let changed: Bool
    public let steps: [LauncherChangeStep]
    /// Plain sentences: what it needs, what does not change, what to do after, what stays.
    public let notes: [String]
    public let line: LauncherLine?
    /// The closing sentence ("Nothing was changed.", "Terminal is set up.").
    public let tail: String
    /// Set when the outcome is `refused`.
    public let reason: String?
    public let fix: String?
    /// The programs' display names, in the order of the ids.
    public let names: [String]
    /// The line would be added through a link: only a question in Terminal may allow that.
    public let needsTerminal: Bool

    enum CodingKeys: String, CodingKey {
        case dryRun = "dry_run", outcome, changed, steps, notes, line, tail, reason, fix, names
        case needsTerminal = "needs_terminal"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        dryRun = try c.decode(Bool.self, forKey: .dryRun)
        outcome = (try? c.decode(LauncherOutcome.self, forKey: .outcome)) ?? .unknown
        changed = (try? c.decode(Bool.self, forKey: .changed)) ?? false
        steps = try c.decode([LauncherChangeStep].self, forKey: .steps)
        notes = (try? c.decode([String].self, forKey: .notes)) ?? []
        line = try? c.decodeIfPresent(LauncherLine.self, forKey: .line)
        tail = (try? c.decode(String.self, forKey: .tail)) ?? ""
        reason = try? c.decodeIfPresent(String.self, forKey: .reason)
        fix = try? c.decodeIfPresent(String.self, forKey: .fix)
        names = (try? c.decode([String].self, forKey: .names)) ?? []
        needsTerminal = (try? c.decode(Bool.self, forKey: .needsTerminal)) ?? false
    }
}

public enum LauncherOutcome: String, Decodable, Equatable, Sendable {
    case wouldChange = "would_change"
    case nothingToDo = "nothing_to_do"
    case refused, declined, done, stopped, skipped, unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = LauncherOutcome(rawValue: raw) ?? .unknown
    }
}

public struct LauncherChangeStep: Decodable, Equatable, Sendable, Identifiable {
    public let n: Int
    public let id: String
    public let status: LauncherStepStatus
    public let detail: String
}

public enum LauncherStepStatus: String, Decodable, Equatable, Sendable {
    case wouldDo = "would_do"
    case alreadyDone = "already_done"
    case done, skipped, failed, stays, unknown

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = LauncherStepStatus(rawValue: raw) ?? .unknown
    }
}

/// The shell file (as `~/...`) and the exact line.
public struct LauncherLine: Decodable, Equatable, Sendable {
    public let file: String
    public let text: String
}

/// What reading the program's standard output gave.
public enum LauncherReply<Value: Decodable & Equatable & Sendable>: Equatable, Sendable {
    case value(Value)
    /// The program answered `{"error": {...}}`; the message is its own plain sentence.
    case failure(message: String)
    /// Not JSON, or not a shape this app knows. The text is not kept: it never reaches the screen.
    case unreadable

    public static func parse(stdout: String) -> LauncherReply<Value> {
        guard let data = stdout.data(using: .utf8), !data.isEmpty else { return .unreadable }
        if let value = try? JSONDecoder().decode(Value.self, from: data) { return .value(value) }
        if let failure = try? JSONDecoder().decode(LauncherFailure.self, from: data) {
            // The command line's usage hint is for a terminal, not this screen.
            let message = failure.error.message.components(separatedBy: "\nRun `tadpole --help`").first ?? ""
            return .failure(message: message)
        }
        return .unreadable
    }
}

/// `{"error": {"message": ...}}`, what the program prints with `--json` when it stops before doing anything.
private struct LauncherFailure: Decodable {
    struct Body: Decodable { let message: String }
    let error: Body
}
