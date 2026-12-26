import Foundation
import TadpoleUI

/// How one step stands, in the words the screens use.
public enum SetupRowState: String, CaseIterable, Equatable, Sendable {
    case willDo, running, checked, done, alreadyDone, skipped, failed, refused, notRun
}

/// One step as the screens draw it: its plain description, how to undo it, and where it stands.
public struct SetupRow: Equatable, Identifiable, Sendable {
    public let id: String
    public let title: String
    public let summary: String
    public let undo: String
    public let state: SetupRowState
    /// A concrete fact from the setup program (what it found, or what went wrong). Nil when the description says it all.
    public let note: String?
    /// What to do about a failure or refusal, in the setup program's own words.
    public let fix: String?
    /// The person decides this one (a question is asked on a later screen).
    public let isOptional: Bool
}

/// What the result screen says about the whole run.
/// What a finished run leaves to do in the shell files, which are changed only after their own review.
public enum ShellOutcome: Equatable, Sendable {
    /// Nothing to say: the line is there, or this helper adds it in the run itself.
    case ready
    /// Files were ticked and wait for that review. `lineElsewhere`: a shell that is not waiting already has the line,
    /// so Terminal is not necessarily on plain Git.
    case pending(lineElsewhere: Bool)
    /// None was ticked, and none was found with the line.
    case unchanged
}

public struct SetupSummary: Equatable, Sendable {
    public let title: String
    public let body: String
    public let needsAttention: Bool
    public let whatNow: [String]
    public let doctorNote: String?
    public let doctorText: String?
    public var shell: ShellOutcome = .ready
}

/// The PATH line step, as the question about it needs it.
public enum PathLineOffer: Equatable, Sendable {
    /// Setup would add `line` to `file` if asked.
    case offer(file: String, line: String)
    case alreadyThere(file: String)
    /// The shell file is a link. The command line edits a linked file only in a terminal, after showing where the link
    /// points and asking, so the app offers no switch; the line can still be copied.
    case linked(file: String, line: String)
    /// Setup edits no file; `line` is the one to add by hand, when the program gave it.
    case unavailable(line: String?)

    public var line: String? {
        switch self {
        case .offer(_, let line), .linked(_, let line): return line
        case .unavailable(let line): return line
        case .alreadyThere: return nil
        }
    }
}

/// What setup found in one repository, as short lines.
public struct RepositoryLook: Equatable, Sendable {
    public let path: String
    public let lines: [String]
}

/// Pure: the same report gives the same words, so a test can read them without drawing anything.
public enum SetupPresentation {
    static let optionalSteps: Set<String> = ["path-line", "service-login", "service", "enrol", "selftest", "app-login"]

    private static func words(_ id: String) -> (title: SetupStrings, does: SetupStrings, undo: SetupStrings) {
        switch id {
        case "preflight": return (.stepPreflightTitle, .stepPreflightDoes, .stepPreflightUndo)
        case "manifest": return (.stepManifestTitle, .stepManifestDoes, .stepManifestUndo)
        case "binaries": return (.stepBinariesTitle, .stepBinariesDoes, .stepBinariesUndo)
        case "shim": return (.stepShimTitle, .stepShimDoes, .stepShimUndo)
        case "path-line": return (.stepPathLineTitle, .stepPathLineDoes, .stepPathLineUndo)
        case "service-login": return (.stepServiceLoginTitle, .stepServiceLoginDoes, .stepServiceLoginUndo)
        case "service": return (.stepServiceTitle, .stepServiceDoes, .stepServiceUndo)
        case "enrol": return (.stepEnrolTitle, .stepEnrolDoes, .stepEnrolUndo)
        case "selftest": return (.stepSelfTestTitle, .stepSelfTestDoes, .stepSelfTestUndo)
        case "app": return (.stepAppTitle, .stepAppDoes, .stepAppUndo)
        case "app-login": return (.stepAppLoginTitle, .stepAppLoginDoes, .stepAppLoginUndo)
        case "upgrade-prep": return (.stepUpgradePrepTitle, .stepUpgradePrepDoes, .stepUpgradePrepUndo)
        case "upgrade-verify": return (.stepUpgradeVerifyTitle, .stepUpgradeVerifyDoes, .stepUpgradeVerifyUndo)
        default: return (.unknownStepTitle, .unknownStepDoes, .unknownStepUndo)
        }
    }

    // MARK: Rows

    private enum Phase { case plan, running, result }

    private static func state(_ status: SetupStepStatus, _ phase: Phase) -> SetupRowState {
        switch status {
        case .ok: return .checked
        case .alreadyDone: return .alreadyDone
        case .wouldDo: return phase == .plan ? .willDo : (phase == .running ? .running : .notRun)
        case .done: return .done
        case .refused: return .refused
        case .failed: return .failed
        case .skipped: return .skipped
        case .notChecked, .unknown: return .notRun
        }
    }

    private static func rows(_ report: SetupReport, _ phase: Phase) -> [SetupRow] {
        // The two upgrade steps say "not an upgrade" on a first install: nothing to show.
        report.steps.filter { !($0.id.hasPrefix("upgrade-") && $0.status == .ok) }.map { step in
            let w = words(step.id)
            let known = w.title != .unknownStepTitle
            let st = state(step.status, phase)
            // A fact is shown when the description cannot say it: what the Mac check found, and what went wrong.
            let showsDetail = !known || st == .failed || st == .refused || (step.id == "preflight" && st == .checked)
            return SetupRow(
                id: step.id, title: w.title.text, summary: w.does.text, undo: w.undo.text, state: st,
                note: showsDetail ? step.detail : nil, fix: step.fix, isOptional: optionalSteps.contains(step.id))
        }
    }

    /// The plan (a dry run): what each step would do.
    public static func planRows(_ report: SetupReport) -> [SetupRow] { rows(report, .plan) }
    /// While the run is under way: the steps that will run show as working.
    public static func runningRows(from report: SetupReport) -> [SetupRow] { rows(report, .running) }
    /// After a run.
    public static func resultRows(_ report: SetupReport) -> [SetupRow] { rows(report, .result) }

    /// Is an update waiting to be finished? The command line decides, by comparing the programs it would place with the
    /// installed ones: its `upgrade-prep` step would act (or is refused for a reason of the moment).
    public static func upgradePending(_ report: SetupReport) -> Bool {
        guard let status = report.step("upgrade-prep")?.status else { return false }
        return status == .wouldDo || status == .refused
    }

    // MARK: Chips

    /// Words and a symbol for every state; colour never stands alone, and red is for failures only.
    public static func chip(for state: SetupRowState) -> StatusDescriptor {
        switch state {
        case .willDo: return StatusDescriptor(SetupStrings.stateWillDo.text, symbol: "circle", tone: .neutral)
        case .running: return StatusDescriptor(SetupStrings.stateWorking.text, symbol: "arrow.triangle.2.circlepath", tone: .accent)
        case .checked: return StatusDescriptor(SetupStrings.stateChecked.text, symbol: "checkmark", tone: .good)
        case .done: return StatusDescriptor(SetupStrings.stateDone.text, symbol: "checkmark.circle.fill", tone: .good)
        case .alreadyDone: return StatusDescriptor(SetupStrings.stateAlreadyDone.text, symbol: "checkmark.circle", tone: .good)
        case .skipped: return StatusDescriptor(SetupStrings.stateLeftOut.text, symbol: "minus.circle", tone: .neutral)
        case .failed: return StatusDescriptor(SetupStrings.stateFailed.text, symbol: "xmark.octagon.fill", tone: .critical, style: .chip)
        case .refused: return StatusDescriptor(SetupStrings.stateRefused.text, symbol: "hand.raised.fill", tone: .critical, style: .chip)
        case .notRun: return StatusDescriptor(SetupStrings.stateNotRun.text, symbol: "circle.dashed", tone: .neutral)
        }
    }

    // MARK: Result

    public static func summary(
        _ report: SetupReport, pathLineAdded: Bool, usesLegacyShell: Bool = true, shell: ShellOutcome = .ready
    ) -> SetupSummary {
        var title: String, body: String
        switch report.outcome {
        case .done: (title, body) = (SetupStrings.resultDoneTitle.text, SetupStrings.resultDoneBody.text)
        case .nothingToDo: (title, body) = (SetupStrings.resultNothingTitle.text, SetupStrings.resultDoneBody.text)
        case .skipped: (title, body) = (SetupStrings.resultSkippedTitle.text, SetupStrings.resultSkippedBody.text)
        case .refused: (title, body) = (SetupStrings.resultRefusedTitle.text, SetupStrings.resultRefusedBody.text)
        default: (title, body) = (SetupStrings.resultStoppedTitle.text, SetupStrings.resultStoppedBody.text)
        }
        let finished = report.outcome.installationReady
        let shell = finished ? shell : .ready
        switch shell {
        case .ready: break
        case .pending(let lineElsewhere):
            title = SetupStrings.resultOneStepTitle.text
            body = SetupStrings.resultOneStepBody.text
            if !lineElsewhere { body += " " + SetupStrings.resultOneStepPlainGit.text }
        case .unchanged: (title, body) = (SetupStrings.resultShellsUnchangedTitle.text, SetupStrings.resultShellsUnchangedBody.text)
        }
        var whatNow: [String] = []
        if finished {
            if usesLegacyShell {
                whatNow.append(pathLineAdded ? SetupStrings.whatNowNewTerminal.text : SetupStrings.whatNowNoLine.text)
            }
            // Not promised while Terminal may still run plain Git.
            if shell == .ready || shell == .pending(lineElsewhere: true) { whatNow.append(SetupStrings.whatNowTryIt.text) }
            whatNow += [SetupStrings.whatNowMenuBar.text, SetupStrings.whatNowPause.text]
        }
        // The health check ran inside the app, whose PATH is not the Terminal's, so a line it raises about the PATH or the
        // Git helper may be about the app. It is shown with that said; it never turns a good run into a bad one.
        let doctorNeeds = (report.doctor?.exitCode ?? 0) != 0
        return SetupSummary(
            title: title, body: body, needsAttention: !finished, whatNow: whatNow,
            doctorNote: report.doctor.map { _ in doctorNeeds ? SetupStrings.doctorNeedsLook.text : SetupStrings.doctorOk.text },
            doctorText: report.doctor?.text, shell: shell)
    }

    /// Everything a person could paste into a message: each step and where it stands, the health check, what now.
    public static func copyableReport(_ report: SetupReport) -> String {
        var lines = ["Tadpole setup report"]
        // Every step, each with its own status: the screen hides the quiet upgrade steps, the report does not.
        for step in report.steps {
            lines.append("\(step.n). \(step.id): \(chip(for: state(step.status, .result)).words). \(step.detail)")
            if let fix = step.fix { lines.append("   How to fix: \(fix)") }
        }
        if let doctor = report.doctor { lines += ["", "Health check:", doctor.text] }
        if !report.whatNow.isEmpty {
            lines += ["", "What now:"] + report.whatNow.enumerated().map { "  \($0.offset + 1). \($0.element)" }
        }
        return lines.joined(separator: "\n")
    }

    // MARK: Reading the program's own sentences

    /// The PATH line step: the file and the exact line, read from the plan. The program words these as
    /// "add one line to <file>: <line>" (would do) or "... this one line to <file>: <line>  To add it" (left out).
    public static func pathLineOffer(_ report: SetupReport) -> PathLineOffer {
        guard let step = report.step("path-line") else { return .unavailable(line: nil) }
        let d = step.detail
        switch step.status {
        case .wouldDo:
            if let rest = d.after("add one line to "), let (file, line) = rest.splitFileAndLine() { return .offer(file: file, line: line) }
            if let rest = d.after("note the line already in ") { return .alreadyThere(file: rest.before(" in the record")) }
            // The line is there because `tadpole launchers setup` put it there; setup takes it as its own.
            if let rest = d.after("keep the line in ") { return .alreadyThere(file: rest.before(" as setup's own")) }
        case .skipped:
            if let rest = d.after("add this one line to "), let (file, line) = rest.splitFileAndLine() {
                let bare = line.before("  To add it")
                return d.contains("the file is a link") ? .linked(file: file, line: bare) : .offer(file: file, line: bare)
            }
            if let rest = d.after("yourself: ") { return .unavailable(line: rest) }
        case .alreadyDone:
            if let rest = d.after("the line is in ") { return .alreadyThere(file: rest) }
        default: break
        }
        return .unavailable(line: nil)
    }

    /// What setup found in each repository, from the plan's "enrol" step.
    public static func repositoryLooks(_ report: SetupReport) -> [RepositoryLook] {
        guard let step = report.step("enrol") else { return [] }
        switch step.status {
        case .wouldDo:
            var looks: [RepositoryLook] = []
            var path: String?, lines: [String] = []
            func flush() { if let p = path { looks.append(RepositoryLook(path: p, lines: lines)) }; path = nil; lines = [] }
            for raw in step.detail.split(separator: "\n", omittingEmptySubsequences: true).dropFirst() {
                let text = String(raw)
                let indent = text.prefix { $0 == " " }.count
                if indent <= 2 {
                    flush()
                    path = String(text.dropFirst(indent))
                } else if let colon = text.firstIndex(of: ":") {
                    let key = text[..<colon].trimmingCharacters(in: .whitespaces)
                    let value = text[text.index(after: colon)...].trimmingCharacters(in: .whitespaces)
                    lines.append("\(key): \(value)")
                }
            }
            flush()
            // The CLI only prints detail blocks for pending repositories. Match by exact root,
            // never by position: data.repos also includes those already enrolled.
            guard let repos = step.data?.repos else { return looks }
            return repos.filter { $0.enrolled != true }.map { repo in
                let lines = looks.first { $0.path == repo.root }?.lines ?? []
                return RepositoryLook(path: repo.root, lines: lines)
            }
        case .alreadyDone:
            guard let rest = step.detail.after("already enrolled: ") else { return [] }
            return rest.repositoryPaths().map { RepositoryLook(path: $0, lines: ["already enrolled"]) }
        default:
            return []
        }
    }
}

private extension String {
    /// The text after the first `marker`, or nil when it is not there.
    func after(_ marker: String) -> String? { range(of: marker).map { String(self[$0.upperBound...]) } }
    /// The text before the first `marker` (all of it when absent).
    func before(_ marker: String) -> String { range(of: marker).map { String(self[..<$0.lowerBound]) } ?? self }
    /// The program joins absolute paths with ", ". A piece that does not start with "/" is the rest of a folder name that
    /// holds a comma and a space, so it stays with the piece before it.
    func repositoryPaths() -> [String] {
        var paths: [String] = []
        for piece in components(separatedBy: ", ") {
            if piece.hasPrefix("/") || paths.isEmpty { paths.append(piece) } else { paths[paths.count - 1] += ", " + piece }
        }
        return paths
    }
    /// "<file>: <line>" split at the first colon-and-space.
    func splitFileAndLine() -> (String, String)? {
        guard let r = range(of: ": ") else { return nil }
        return (String(self[..<r.lowerBound]), String(self[r.upperBound...]))
    }
}
