import Foundation
import TadpoleUI

/// What the Tadpole service has seen one program do, already in words. The app builds it from the coverage explanation
/// (`TadpoleEnroll`) and passes it in, so this feature does not depend on that one (PackageGraphTests).
public struct LauncherSeen: Equatable, Sendable {
    /// The service's id, the same id `launchers list` uses ("claude_cli").
    public let id: String
    public let name: String
    /// "Seen using Tadpole", "Not seen in 7 days", ...
    public let label: String
    public let detail: String
    /// Only `managed` is covered (the wording rule of `CoverageExplanation`).
    public let isCovered: Bool

    public init(id: String, name: String, label: String, detail: String, isCovered: Bool) {
        self.id = id
        self.name = name
        self.label = label
        self.detail = detail
        self.isCovered = isCovered
    }
}

/// One program on the Launchers page (owner decision 2026-12-15, variant A of the design review): its name, its state,
/// what the service saw, one short line and at most one button. Every other sentence, and every other button, is in
/// `details`, shown under the row's "Details" disclosure, word for word.
public struct LauncherPageRow: Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    /// The state in words (`launchers list`): a chip when the program needs a step, plain text when it does not.
    public let status: StatusDescriptor
    /// What the service saw, when it reported this program: a chip when it is not covered.
    public let seen: StatusDescriptor?
    /// The one sentence shown under the name. A safety sentence (the relaunch warning, "assume it bypasses Tadpole")
    /// is always this line, never folded.
    public let line: String
    /// Every other sentence about the program, in order, as written elsewhere.
    public let details: [String]
    /// How many of `details` are warnings; the folded "Details" line says so ("Details · 1 note").
    public let notes: Int
    /// The next step, the only button on the row.
    public let primary: LauncherAction?
    /// The row's other buttons (Undo…, Review shells… for a program that needs no step), inside its details.
    public let detailActions: [LauncherAction]

    public var hasDetails: Bool { !details.isEmpty || !detailActions.isEmpty }

    /// What VoiceOver reads for the folded "Details": the program, and how many warnings are inside ("Details for
    /// Orchestrator, 1 note"), so a row with a folded warning never sounds like a healthy one.
    public var detailsAccessibilityLabel: String {
        let label = LauncherStrings.labelDetails.filled(["name": name])
        switch notes {
        case 0: return label
        case 1: return "\(label), \(LauncherStrings.oneNote.text)"
        default: return "\(label), \(LauncherStrings.notes.filled(["count": "\(notes)"]))"
        }
    }

    /// "Details", "Details · 1 note" or "Details · 2 notes".
    public var detailsTitle: String {
        switch notes {
        case 0: return LauncherStrings.details.text
        case 1: return LauncherStrings.detailsOneNote.text
        default: return LauncherStrings.detailsNotes.filled(["count": "\(notes)"])
        }
    }
}

/// A program Tadpole cannot set up from this page: not installed, inside another app, or not supported yet. Folded
/// under "Other programs" (owner answer L5: hidden unless asked for). A set up Tadpole recorded keeps its note and its
/// Undo… here, so it can still be undone after the program is removed (checklist 2.6).
public struct LauncherOtherLine: Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let text: String
    /// The record of a set up ("Set up by Tadpole with one line in ~/.zprofile."), word for word.
    public let details: [String]
    /// Undo… when Tadpole recorded a set up for it; nothing else can be done from here.
    public let actions: [LauncherAction]
    /// The service said it is not covered: the folded "Other programs" line carries a marker.
    public let warns: Bool
}

/// The Launchers page's one list: a pure function of `launchers list --all --json` and of what the service saw.
/// Each program is one row; a program is never listed twice.
public struct LauncherPagePresentation: Equatable, Sendable {
    public let rows: [LauncherPageRow]
    public let others: [LauncherOtherLine]
    /// "The Tadpole service is not running…": always shown, never folded.
    public let serviceLine: String?

    /// The disclosure id of the "Other programs" group (row disclosures use the program's id).
    public static let othersDisclosure = "launchers.others"

    public var othersSummary: String { LauncherStrings.othersSummary.filled(["count": "\(others.count)"]) }

    /// How many folded "Other programs" lines hide a warning; the folded line says so.
    public var othersNotes: Int { others.filter(\.warns).count }

    /// "1 note" or "2 notes", nil when nothing folded there is a warning.
    public var othersNotesTitle: String? {
        switch othersNotes {
        case 0: return nil
        case 1: return LauncherStrings.oneNote.text
        default: return LauncherStrings.notes.filled(["count": "\(othersNotes)"])
        }
    }

    /// `list` nil: the program's list could not be read, so only what the service saw is shown, without buttons, under
    /// the read error (checklist 6.5: the coverage warnings are not dropped with the list).
    public static func make(list: LauncherList?, seen: [LauncherSeen]) -> LauncherPagePresentation {
        let offersReview = list?.shellPlanVersion == 1
        let base = list.map { LaunchersPresentation.make(list: $0, showAll: true) }
        var seenById: [String: LauncherSeen] = [:]
        for line in seen where seenById[line.id] == nil { seenById[line.id] = line }

        var rows: [(order: Int, row: LauncherPageRow)] = []
        var others: [LauncherOtherLine] = []
        var listed: Set<String> = []

        for item in list?.launchers ?? [] where listed.insert(item.id).inserted {
            guard let words = base?.rows.first(where: { $0.id == item.id }) else { continue }
            if !item.installed {
                others.append(other(item, LauncherStrings.detailNotInstalled.text, words: words, seen: seenById[item.id]))
            } else if item.state == .usedThroughApp || item.installedAs == "inside_app" {
                let text = "\(LaunchersPresentation.status(item)) \(LauncherStrings.detailInsideApp.text)"
                // A copy inside another app can still be Working (seen in the last 7 days): its own sentence, #766's
                // warnings and the 7-day observation stay, word for word.
                var extra: [String] = []
                if item.state != .usedThroughApp { extra.append(LaunchersPresentation.stateDetail(item)) }
                extra += LaunchersPresentation.warnings(item)
                if offersReview { extra.append(LaunchersPresentation.observation(item)) }
                others.append(other(item, text, words: words, seen: seenById[item.id], extra: extra,
                                    warns: !LaunchersPresentation.warnings(item).isEmpty))
            } else {
                rows.append(row(item, words: words, seen: seenById[item.id], offersReview: offersReview))
            }
        }
        for item in list?.foundNotSupported ?? [] where item.installed && listed.insert(item.id).inserted {
            others.append(other(item, LauncherStrings.otherNotSupported.text, words: nil, seen: seenById[item.id]))
        }
        // A program the service saw that `launchers list` does not name: still one row, with what the service said.
        for line in seen where listed.insert(line.id).inserted {
            rows.append((line.isCovered ? 2 : 1, LauncherPageRow(
                id: line.id, name: line.name, status: seenStatus(line), seen: nil, line: line.detail, details: [], notes: 0,
                primary: nil, detailActions: [])))
        }
        // Programs that need a step first, then those not covered, then the rest; the program's own order within each.
        let ordered = rows.enumerated().sorted { ($0.element.order, $0.offset) < ($1.element.order, $1.offset) }.map(\.element.row)
        return LauncherPagePresentation(rows: ordered, others: others, serviceLine: base?.serviceLine)
    }

    static func needsStep(_ state: LauncherState) -> Bool {
        state == .relaunchNeeded || state == .notSetUp || state == .unknown
    }

    static func row(_ item: LauncherItem, words: LauncherRowPresentation, seen: LauncherSeen?, offersReview: Bool)
        -> (order: Int, row: LauncherPageRow) {
        let step = needsStep(item.state)
        let notCovered = seen.map { !$0.isCovered } ?? false
        let state = LaunchersPresentation.stateDetail(item)
        // The relaunch sentence (with the Orchestrator warning, L6) is a safety line; next, the service's "assume it
        // bypasses Tadpole"; else the state's own sentence.
        let line: String
        if item.state == .relaunchNeeded || !notCovered {
            line = state
        } else {
            line = seen?.detail ?? state
        }
        let warnings = LaunchersPresentation.warnings(item)
        var details: [String] = []
        if line != state { details.append(state) }
        details += warnings
        if offersReview { details.append(LaunchersPresentation.observation(item)) }
        if let seen, seen.detail != line { details.append(seen.detail) }
        if let wired = words.wiredNote { details.append(wired) }
        let seenFolded = notCovered && seen?.detail != line
        let primary = words.actions.first { action in
            action == .checkAgain || (step && (action == .setUp || action == .reviewShells))
        }
        let status = StatusDescriptor(
            words.status, symbol: words.symbol,
            tone: step ? .caution : (item.state == .working ? .good : .neutral), style: step ? .chip : .plain)
        let row = LauncherPageRow(
            id: item.id, name: item.name, status: status, seen: seen.map(seenStatus), line: line, details: details,
            notes: warnings.count + (seenFolded ? 1 : 0), primary: primary,
            detailActions: words.actions.filter { $0 != primary })
        return (step ? 0 : (notCovered ? 1 : 2), row)
    }

    /// Covered is plain text with a check; anything else is a chip that needs a look (docs/design/app-ui.md 4.4).
    static func seenStatus(_ seen: LauncherSeen) -> StatusDescriptor {
        seen.isCovered
            ? StatusDescriptor(seen.label, symbol: "checkmark.circle", tone: .good, style: .plain)
            : StatusDescriptor(seen.label, symbol: "exclamationmark.triangle", tone: .caution, style: .chip)
    }

    private static func other(
        _ item: LauncherItem, _ text: String, words: LauncherRowPresentation?, seen: LauncherSeen?, extra: [String] = [],
        warns: Bool = false
    ) -> LauncherOtherLine {
        LauncherOtherLine(
            id: item.id, name: item.name, text: seen.map { "\(text) \($0.label): \($0.detail)" } ?? text,
            details: extra + (words?.wiredNote.map { [$0] } ?? []), actions: words?.actions ?? [],
            warns: warns || (seen.map { !$0.isCovered } ?? false))
    }
}
