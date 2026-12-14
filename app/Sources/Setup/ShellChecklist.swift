import Foundation
import Observation

/// The helper owns discovery, file identities, safety checks and writes. The app can
/// narrow its proposal, then confirm exactly one fresh preview of that selection.
struct ShellFile: Decodable, Equatable, Sendable, Identifiable {
    let shell: String
    let file: String
    let line: String
    let action: String
    let target: String?
    let isSymlink: Bool
    let scope: String
    let origin: String
    let setup: Bool
    let launchers: [String]
    let blocker: String?

    var id: String { file }
    var selectable: Bool {
        ["bash", "fish", "zsh"].contains(shell) && !file.isEmpty && !line.isEmpty &&
        target?.isEmpty == false && !isSymlink && blocker == nil &&
        ["none", "external", "legacy", "tadpole"].contains(origin) &&
        ["append", "create", "reuse", "keep", "remove"].contains(action)
    }

    var label: String {
        let verb: String
        switch action {
        case "append": verb = "Add the line"
        case "create": verb = "Create the file and add the line"
        case "reuse": verb = "Use the existing line"
        case "keep": verb = "Drop the dependency and keep the line"
        case "remove": verb = "Remove the owned line"
        case "unchanged": verb = "Already recorded"
        case "unavailable": verb = "No executable found"
        default: verb = "Review manually"
        }
        return "\(shell) · \(verb)"
    }

    var ownership: String {
        var facts: [String] = []
        switch origin {
        case "external": facts.append("Added outside Tadpole. The line stays.")
        case "legacy": facts.append("Earlier ownership is uncertain. The line stays.")
        case "tadpole": facts.append("Tadpole added this line.")
        default: break
        }
        if setup { facts.append("Setup needs this line.") }
        if !launchers.isEmpty { facts.append("Used by " + launchers.joined(separator: ", ") + ".") }
        if isSymlink { facts.append("Confirm the linked target in Terminal.") }
        if let blocker { facts.append(blocker) }
        return facts.joined(separator: " ")
    }
}

struct ShellReply: Decodable, Sendable {
    struct Plan: Decodable, Sendable {
        let fingerprint: String
        let rows: [ShellFile]
        let relaunch: String
    }

    struct ResultRow: Decodable, Sendable {
        let file: String
        let status: String
    }

    struct Evidence: Decodable, Sendable {
        let shell: String
        let reason: String?
    }

    let shellPlanVersion: Int?
    let shellInventory: [Evidence]?
    let dryRun: Bool
    let outcome: String
    let shellPlan: Plan?
    let results: [ResultRow]?
    let reason: String?
    let blocker: String?
}

@MainActor
@Observable
final class ShellChecklist {
    enum Phase { case loading, choosing, reviewing, applying, finished }

    @ObservationIgnored private let runner: SetupRunner
    @ObservationIgnored private let command: [String]
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var approval: [String]?
    private(set) var phase = Phase.loading
    private(set) var rows: [ShellFile] = []
    private(set) var selected: Set<String> = []
    private(set) var message = ""
    private(set) var recommendations: [String: String] = [:]
    let undo: Bool
    let explanation: String

    init(runner: SetupRunner, launcher: String? = nil, undo: Bool = false) {
        self.runner = runner
        self.undo = undo
        if let launcher {
            command = ["launchers", undo ? "undo" : "setup", launcher]
            explanation = undo
                ? "Undo only the selected dependencies. Shared lines and lines needed by Setup stay."
                : "Record a dependency for this program. Undo releases it later. You choose when to relaunch."
        } else {
            command = ["setup"]
            explanation = "Setup keeps these lines until uninstall. Only exact lines Tadpole added can be removed."
        }
    }

    func cancel() {
        guard phase != .applying else { return }
        generation += 1
        approval = nil
        phase = .finished
    }

    func select(_ row: ShellFile, enabled: Bool) {
        guard phase == .choosing, row.selectable, rows.contains(row) else { return }
        if enabled { selected.insert(row.id) } else { selected.remove(row.id) }
    }

    func load(review: Bool = false) async {
        guard phase != .applying else { return }
        let chosen = rows.filter { selected.contains($0.id) }
        if review, phase != .choosing || chosen.isEmpty { return }
        generation += 1
        let mine = generation
        approval = nil
        phase = .loading
        message = ""
        let flags = review ? chosen.flatMap { ["--shell", $0.shell] } : ["--shells", "all"]
        let args = command + flags + ["--json"]
        let reply = await read(args + ["--shell-plan", "--dry-run"])
        guard generation == mine else { return }
        selected = []
        rows = []
        guard let reply, reply.shellPlanVersion == 1, reply.dryRun, reply.outcome == "preview",
              let plan = reply.shellPlan, Set(plan.rows.map(\.id)).count == plan.rows.count,
              plan.fingerprint.utf8.count == 64, plan.fingerprint.allSatisfy(\.isHexDigit),
              !review || plan.rows == chosen else {
            message = reply?.blocker ?? "The shell plan changed or could not be read. Review the files again."
            phase = .finished
            return
        }
        rows = plan.rows
        recommendations = [:]
        for item in reply.shellInventory ?? [] { recommendations[item.shell] = item.reason }
        message = rows.isEmpty ? "There are no shell files to change." : plan.relaunch
        if review {
            approval = args + ["--apply-shell-plan", plan.fingerprint]
            phase = .reviewing
        } else {
            phase = .choosing
        }
    }

    func apply() async {
        guard phase == .reviewing, let arguments = approval else { return }
        approval = nil
        phase = .applying
        let reply = await read(arguments)
        let results = reply?.results ?? []
        var lines = results.map { "\($0.file) — \($0.status)" }
        if let reason = reply?.reason ?? reply?.blocker { lines.append(reason) }
        if reply?.dryRun != false || reply?.outcome != "done" ||
            results.map(\.file) != rows.map(\.file) || !results.allSatisfy({ $0.status == "done" }) {
            lines.append("Check the files before trying again. Some changes may already be saved.")
        } else if !message.isEmpty {
            lines.append(message)
        }
        message = lines.joined(separator: "\n")
        rows = []
        phase = .finished
    }

    private func read(_ arguments: [String]) async -> ShellReply? {
        guard let output = try? await runner.run(arguments: arguments) else { return nil }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return try? decoder.decode(ShellReply.self, from: Data(output.stdout.utf8))
    }
}
