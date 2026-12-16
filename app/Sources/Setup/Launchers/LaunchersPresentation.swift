import Foundation
import TadpoleUI

/// A button a launcher row can carry.
public enum LauncherAction: String, Equatable, Sendable, CaseIterable {
    case setUp, undo, checkAgain, reviewShells

    public var title: String {
        switch self {
        case .reviewShells: return "Review shells…"
        case .setUp: return LauncherStrings.buttonSetUp.text
        case .undo: return LauncherStrings.buttonUndo.text
        case .checkAgain: return LauncherStrings.buttonCheckAgain.text
        }
    }

    /// VoiceOver names the program, so "Set Up…" is never read without saying which.
    public func accessibilityLabel(_ name: String) -> String {
        switch self {
        case .reviewShells: return "Review shells for \(name)"
        case .setUp: return LauncherStrings.sheetSetUpTitle.filled(["name": name])
        case .undo: return LauncherStrings.sheetUndoTitle.filled(["name": name])
        case .checkAgain: return LauncherStrings.labelCheckAgain.filled(["name": name])
        }
    }
}

/// One program's row, in words. The status is words; the symbol only repeats it (review checklist 5.2).
public struct LauncherRowPresentation: Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let status: String
    public let symbol: String
    public let detail: String
    /// "Set up by Tadpole with one line in ~/.zprofile.", when `launchers setup` recorded it.
    public let wiredNote: String?
    public let actions: [LauncherAction]
}

/// The Launchers section's words, a pure function of `launchers list --all --json` (docs/design/launcher-setup.md 7).
public struct LaunchersPresentation: Equatable, Sendable {
    public let rows: [LauncherRowPresentation]
    /// How many programs are not installed and so not shown (owner answer L5: hidden unless asked for).
    public let hiddenCount: Int
    public let notSupportedLine: String?
    public let serviceLine: String?

    public static func make(list: LauncherList, showAll: Bool) -> LaunchersPresentation {
        let shown = list.launchers.filter { showAll || $0.installed }
        let found = list.foundNotSupported.filter(\.installed).map(\.name)
        return LaunchersPresentation(
            rows: shown.map { row($0, offersReview: list.shellPlanVersion == 1) },
            hiddenCount: list.launchers.count - shown.count,
            notSupportedLine: found.isEmpty ? nil : LauncherStrings.notSupported.filled(["names": found.joined(separator: ", ")]),
            serviceLine: list.serviceRunning ? nil : LauncherStrings.serviceDown.text)
    }

    static func row(_ item: LauncherItem, offersReview: Bool = false) -> LauncherRowPresentation {
        let use = offersReview && item.installed ? " " + observation(item) : ""
        return LauncherRowPresentation(
            id: item.id, name: item.name, status: status(item), symbol: symbol(item.state), detail: detail(item) + use,
            wiredNote: wiredNote(item, offersReview: offersReview),
            actions: actions(item, offersReview: offersReview))
    }

    static func wiredNote(_ item: LauncherItem, offersReview: Bool) -> String? {
        item.wired.map { wiring in
            offersReview ? "Recorded shell files · " + wiring.file : LauncherStrings.wiredBy.filled(["file": wiring.file])
        }
    }

    /// What the shell plan's review adds to a row (#807): the 7-day observation, as a sentence of its own.
    static func observation(_ item: LauncherItem) -> String {
        switch item.seenWithin7Days {
        case .some(true): return "Tadpole saw a worktree creation in the last 7 days."
        case .some(false): return "No worktree creation seen in the last 7 days."
        case nil: return "Recent worktree use is unknown."
        }
    }

    /// The sentences #766 adds after the state's sentence: mixed process reach and misses Tadpole never saw it make. Each
    /// is something the person should know is not fully working, so a folded row marks it.
    static func warnings(_ item: LauncherItem) -> [String] {
        var parts: [String] = []
        if let reach = item.processReach, reach.isMixed {
            parts.append(LauncherStrings.detailMixedReach.filled(["shim": "\(reach.shimFirst)", "readable": "\(reach.readable)"]))
        }
        if item.missesWithoutObservedCreation { parts.append(LauncherStrings.detailUnobservedMisses.text) }
        return parts
    }

    /// The command line's state words, ended as a sentence.
    static func status(_ item: LauncherItem) -> String {
        let text = item.stateText.isEmpty ? "Not known" : item.stateText
        return text.hasSuffix(".") ? text : text + "."
    }

    static func symbol(_ state: LauncherState) -> String {
        switch state {
        case .working: return "checkmark.circle"
        case .relaunchNeeded: return "arrow.clockwise.circle"
        case .waitingForFirstWorktree: return "clock"
        case .notSetUp: return "circle"
        case .usedThroughApp: return "app"
        case .notInstalled: return "minus.circle"
        case .unknown: return "questionmark.circle"
        }
    }

    /// The state's sentence, then what #766 adds: mixed process reach and misses Tadpole never saw it make.
    static func detail(_ item: LauncherItem) -> String {
        ([stateDetail(item)] + warnings(item)).joined(separator: " ")
    }

    static func stateDetail(_ item: LauncherItem) -> String {
        switch item.state {
        case .working: return LauncherStrings.detailWorking.text
        case .relaunchNeeded:
            // Owner answer L6: the Orchestrator wording carries a warning.
            return item.id == "orchestrator" ? LauncherStrings.detailRelaunchOrchestrator.text : LauncherStrings.detailRelaunch.text
        case .waitingForFirstWorktree:
            return item.seenWithin7Days == nil ? LauncherStrings.detailWaitingUnknown.text : LauncherStrings.detailWaiting.text
        case .notSetUp: return LauncherStrings.detailNotSetUp.text
        case .usedThroughApp: return LauncherStrings.detailInsideApp.text
        case .notInstalled: return LauncherStrings.detailNotInstalled.text
        case .unknown: return LauncherStrings.detailUnknown.text
        }
    }

    /// Set Up only for an installed, supported program that Tadpole did not set up and that is not already reaching
    /// the shim; Undo only for what `launchers setup` recorded; Check Again while a relaunch is needed.
    static func actions(_ item: LauncherItem, offersReview: Bool = false) -> [LauncherAction] {
        var out: [LauncherAction] = []
        if item.state == .relaunchNeeded { out.append(.checkAgain) }
        let canSetUp = item.supported && item.installed && item.wired == nil && item.installedAs != "inside_app"
            && (item.state == .notSetUp || item.state == .unknown)
        if offersReview && item.supported && item.installed && item.installedAs != "inside_app" {
            out.append(.reviewShells)
        } else if canSetUp {
            out.append(.setUp)
        }
        if item.wired != nil { out.append(.undo) }
        return out
    }
}

/// Which change a sheet is about.
public enum LauncherChangeKind: Equatable, Sendable {
    case setUp, undo
}

/// The open sheet: which program, which change, and how far it got.
public struct LauncherSheet: Equatable, Sendable {
    public enum Phase: Equatable, Sendable {
        /// The dry run is running. Nothing is changed.
        case loading
        /// The dry run's answer: what would change.
        case preview(LauncherChange)
        /// The real run is running.
        case working
        /// The real run's answer.
        case result(LauncherChange)
        /// Plain words about what went wrong. Nothing was changed by the app.
        case problem(String)
    }

    public let kind: LauncherChangeKind
    public let id: String
    public var name: String
    public var phase: Phase

    public var title: String {
        switch kind {
        case .setUp: return LauncherStrings.sheetSetUpTitle.filled(["name": name])
        case .undo: return LauncherStrings.sheetUndoTitle.filled(["name": name])
        }
    }

    /// The confirm button is offered only over a dry run that says something would change.
    public var canConfirm: Bool {
        // A line that only a Terminal question may add through a link: no confirm that cannot work.
        if case .preview(let change) = phase { return change.outcome == .wouldChange && !change.needsTerminal }
        return false
    }

    /// The sheet's buttons (UISheet rules): Cancel answers Escape; the confirm button names the program and never
    /// answers Return (docs/design/launcher-setup.md 7); Undo is drawn as a removal.
    public var spec: SheetSpec {
        let cancel = SheetButtonSpec("cancel", LauncherStrings.buttonCancel.text, .cancel)
        let done = SheetButtonSpec("done", LauncherStrings.buttonDone.text, .primary, returnKey: true, escapeKey: true)
        switch phase {
        case .loading:
            return SheetSpec(title: title, buttons: [cancel])
        case .working:
            return SheetSpec(title: title, buttons: [SheetButtonSpec("cancel", LauncherStrings.buttonCancel.text, .cancel, enabled: false)])
        case .preview:
            guard canConfirm else { return SheetSpec(title: title, buttons: [done]) }
            let confirm: SheetButtonSpec
            switch kind {
            case .setUp:
                confirm = SheetButtonSpec("confirm", LauncherStrings.buttonConfirmSetUp.filled(["name": name]), .primary)
            case .undo:
                confirm = SheetButtonSpec(
                    "confirm", LauncherStrings.buttonConfirmUndo.filled(["name": name]), .destructive,
                    accessibilityLabel: LauncherStrings.labelConfirmUndo.filled(["name": name]), symbol: SheetSymbol.undoes)
            }
            return SheetSpec(title: title, buttons: [cancel, confirm])
        case .result:
            var buttons: [SheetButtonSpec] = []
            if kind == .setUp {
                buttons.append(SheetButtonSpec("checkAgain", LauncherStrings.buttonCheckAgain.text, .secondary, leading: true))
            }
            buttons.append(done)
            return SheetSpec(title: title, buttons: buttons)
        case .problem:
            return SheetSpec(title: title, buttons: [done])
        }
    }
}

/// The words of a sheet body, a pure function of the program's answer.
public struct LauncherChangeText: Equatable, Sendable {
    public struct Line: Equatable, Sendable, Identifiable {
        public let id: Int
        public let word: String
        public let text: String
    }

    public let heading: String?
    public let steps: [Line]
    /// The exact line, shown whole, when the change adds or removes it.
    public let line: LauncherLine?
    public let notes: [String]
    public let tail: String

    public static func make(_ change: LauncherChange, name: String) -> LauncherChangeText {
        if change.outcome == .refused {
            var notes: [String] = []
            if let reason = change.reason { notes.append(LauncherStrings.sheetCannot.filled(["reason": reason])) }
            if let fix = change.fix { notes.append(LauncherStrings.sheetHowToFix.filled(["fix": fix])) }
            return LauncherChangeText(heading: nil, steps: [], line: nil, notes: notes, tail: change.tail)
        }
        let showsLine = change.steps.contains { $0.id == "path-line" && ($0.status == .wouldDo || $0.status == .done) }
        // The line is shown whole in its own box, so a step does not repeat it.
        let shownLine = showsLine ? change.line?.text : nil
        return LauncherChangeText(
            heading: change.dryRun ? LauncherStrings.sheetWillDo.text : LauncherStrings.sheetDid.text,
            steps: change.steps.map { step in
                var detail = step.detail
                if let text = shownLine, let range = detail.range(of: ": " + text) { detail.removeSubrange(range) }
                // The program's skipped line names a terminal command; the sheet says it in words. A skipped
                // line that names no command gave its own reason (the record could not be saved, the plan changed
                // while asked): that reason is shown, not the one about a command (#581).
                if step.id == "path-line", step.status == .skipped, step.detail.contains("`tadpole ") {
                    return Line(id: step.n, word: word(step.status), text: LauncherStrings.stepLineNotAdded.text)
                }
                return Line(id: step.n, word: word(step.status), text: sentence(detail))
            },
            line: showsLine ? change.line : nil,
            notes: (change.needsTerminal && change.dryRun ? [LauncherStrings.sheetNeedsTerminal.text] : [])
                + notes(change.notes, name: name),
            tail: change.tail)
    }

    static func word(_ status: LauncherStepStatus) -> String {
        switch status {
        case .wouldDo: return LauncherStrings.stepWouldDo.text
        case .alreadyDone: return LauncherStrings.stepAlreadyDone.text
        case .done: return LauncherStrings.buttonDone.text
        case .skipped: return LauncherStrings.stepSkipped.text
        case .failed: return LauncherStrings.stepFailed.text
        case .stays: return LauncherStrings.stepStays.text
        case .unknown: return LauncherStrings.stepUnknown.text
        }
    }

    /// The program's step words start lower case for its table; a sheet line is a sentence.
    static func sentence(_ text: String) -> String {
        guard let first = text.first else { return text }
        let capped = first.uppercased() + text.dropFirst()
        return capped.hasSuffix(".") ? capped : capped + "."
    }

    /// The program's notes, with its terminal commands swapped for the app's buttons: "Undo any time: tadpole …" becomes
    /// the Undo button's sentence, and "Check again any time: tadpole …" is dropped (the sheet has the button).
    static func notes(_ notes: [String], name: String) -> [String] {
        notes.compactMap { note in
            if note.hasPrefix("Undo any time:") { return LauncherStrings.sheetUndoHint.filled(["name": name]) }
            if let range = note.range(of: " Check again any time:") { return String(note[..<range.lowerBound]) }
            if note.contains("`tadpole ") {
                // A sentence that names a command keeps only the words before it.
                return note.components(separatedBy: " Set it up again any time").first
            }
            return note
        }
    }
}
