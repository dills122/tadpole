import Foundation
import TadpoleUI

/// How each update state is shown: the sidebar footer, its popover, the toolbar pill and the menu bar (owner decisions
/// 9 to 13, 2026-12-17; `update-footer-design.md`). A pure function of `UpdateStatus`, so every word is tested. Words always
/// come with a symbol, never colour alone; red is S12 only.
public struct UpdatePresentation: Equatable, Sendable {
    /// A quiet line (no background) or a card (material or glass, tinted only when it concerns the person).
    public enum Look: Equatable, Sendable { case quiet, card }

    public struct Button: Equatable, Sendable {
        public let title: String
        /// Nil: the button opens the footer's popover (S10 "Review…").
        public let action: UpdateAction?
        /// The accent button of a popover. Never answers Return: an update step changes the Mac.
        public let primary: Bool
        public init(_ title: String, _ action: UpdateAction?, primary: Bool = false) {
            self.title = title
            self.action = action
            self.primary = primary
        }
    }

    /// The footer's popover (S8, S10, S11, S12): a heading, one or two sentences, and the choices.
    public struct Popover: Equatable, Sendable {
        public let title: String
        public let symbol: String
        public let message: String
        public let buttons: [Button]
    }

    public let look: Look
    public let tone: StatusTone
    /// SF Symbol for the state. Nil only for S0 (the words stand alone).
    public let symbol: String?
    /// True for S2 and S7: a spinner instead of the symbol (static with Reduce Motion).
    public let spinner: Bool
    public let title: String
    /// The words a quiet line may show, widest first: a later entry only where the earlier one would be cut beside the
    /// line's action. An empty last entry lets the words go at the narrowest sidebar (the symbol and the action stay).
    /// S9: "Updated to alpha.6", "Updated", none; S1 before a check: "alpha.5", none. Otherwise just the title, cut in the
    /// middle if it must be. The help text and VoiceOver keep the whole title.
    public let lineTitles: [String]
    /// The second line (a card), or the trailing word of a quiet line.
    public let detail: String?
    /// "3 of 6" on S7.
    public let counter: String?
    /// 0 to 1 for a progress bar (S5, S7). Nil: no bar.
    public let progress: Double?
    /// The footer's one action: a small bordered button on a card, link-coloured words at the end of a quiet line (S1 before
    /// a check, S3, S9), so a quiet line stays one row.
    public let button: Button?
    /// A click on the footer itself opens the popover (S8, S10 to S12).
    public let opensPopover: Bool
    /// What a click on a quiet footer does (S1 after a check: check again).
    public let tapAction: UpdateAction?
    /// The full sentence where the footer shortened it, and the full version. Shown as help text.
    public let help: String?
    public let popover: Popover?
    /// S9's dismiss control.
    public let dismissible: Bool
    /// The small dot on the menu bar icon (owner decision 11: S4, S6, S10, S11, S12).
    public let menuBarDot: Bool
    /// The menu bar popover's top line (S4, S6, S7, S9, S10, S11, S12).
    public let popoverLine: Bool
    /// The toolbar pill while the sidebar is hidden (owner decision 12: S4, S6, S10 to S12).
    public let toolbarPill: Bool
    /// What VoiceOver reads for the footer, and what it announces when the state changes.
    public let accessibilityLabel: String

    // swiftlint:disable:next function_body_length cyclomatic_complexity
    public static func make(_ state: UpdateStatus) -> UpdatePresentation {
        let short = UpdateVersionText.short
        switch state {
        case .unavailable(let v):
            // The version is in the help text and About; the line stays short enough for the sidebar.
            return quiet(title: Words.updatesOffAlone, help: v.map { Words.versionHelp($0) },
                         label: Words.updatesOffAlone + (v.map { ", Tadpole \($0)" } ?? ""))
        case .upToDate(let v, nil):
            // One quiet row like "Up to date", but a dashed circle: nothing has been checked yet, so no tick.
            let version = v.map { Words.versionHelp($0) } ?? "Tadpole"
            let title = v.map(short) ?? "Tadpole"
            return quiet(
                symbol: "circle.dashed", title: title, lineTitles: [title, ""], button: Button(Words.checkForUpdates, .check),
                help: version, label: "\(version). \(Words.checkForUpdates)")
        case .upToDate(let v, .some(let checked)):
            return quiet(
                symbol: "checkmark.circle", title: Words.upToDate, detail: v.map(short), help: Words.checkedHelp(checked),
                label: "\(Words.upToDate), \(v ?? "")", tap: .check)
        case .checking:
            return quiet(spinner: true, title: Words.checking, label: Words.checking)
        case .checkFailed:
            // Short on the line so "Try Again" fits beside it; the whole sentence is the help text and what VoiceOver reads.
            return quiet(
                symbol: "exclamationmark.triangle", title: Words.couldNotCheckShort, button: Button(Words.tryAgain, .check),
                help: Words.couldNotCheck, label: Words.couldNotCheck)
        case .available(let v):
            return card(
                tone: .accent, symbol: "arrow.down.circle.fill", title: Words.available, detail: short(v),
                button: Button(Words.install, .showSparkleWindow), help: Words.versionHelp(v), dot: true, line: true, pill: true,
                label: "\(Words.available), \(Words.version) \(v)")
        case .downloading(let v, let fraction, let preparing):
            let percent = preparing ? nil : fraction.map { "\(Int(($0 * 100).rounded()))%" }
            let title = preparing ? Words.preparing("") : Words.downloading("")
            return card(
                tone: .accent, symbol: "arrow.down.circle", title: title, detail: v.map(short), counter: percent,
                progress: preparing ? nil : (fraction ?? 0),
                label: preparing ? Words.preparing(v ?? "") : Words.downloading(v ?? "") + (fraction.map { ", \(Int(($0 * 100).rounded())) percent" } ?? ""))
        case .readyToRelaunch(let v, nil):
            return card(
                tone: .accent, symbol: "arrow.clockwise.circle.fill", title: Words.ready, detail: Words.relaunchToFinish,
                button: Button(Words.relaunch, .showSparkleWindow), help: v.map(Words.versionHelp), dot: true, line: true, pill: true,
                label: "\(Words.ready). \(Words.relaunchToFinish)")
        case .readyToRelaunch(_, .some(let work)):
            let sentence = Words.updatesAfter(work)
            return card(
                tone: .neutral, symbol: "pause.circle", title: Words.ready, detail: Words.waitsForWork, help: sentence,
                dot: true, line: true, pill: true, label: "\(Words.ready). \(sentence)")
        case .finishing(let step, let of):
            // Before the run's plan arrives the number of steps is not known yet (`of` is 0): no counter, no bar.
            let known = of > 0
            return card(
                tone: .accent, spinner: true, title: Words.finishing, detail: Words.gitKeepsWorking,
                counter: known ? "\(step) of \(of)" : nil, progress: known ? Double(step) / Double(of) : nil, line: true,
                label: known
                    ? "\(Words.finishing) Step \(step) of \(of). \(Words.gitKeepsWorking)"
                    : "\(Words.finishing) \(Words.gitKeepsWorking)")
        case .waiting(let reason):
            let sentence = Words.waitSentence(reason)
            return card(
                tone: .neutral, symbol: "hourglass", title: Words.waiting, detail: Words.waitShort(reason), help: sentence,
                popover: Popover(title: Words.waiting, symbol: "hourglass", message: sentence + " " + Words.nothingChanged,
                                 buttons: [Button(Words.retryNow, .finish(.retryNow), primary: true)]),
                label: "\(Words.waiting). \(sentence)")
        case .done(let v):
            return UpdatePresentation(
                look: .quiet, tone: .good, symbol: "checkmark.circle.fill", spinner: false, title: Words.updatedTo(short(v)),
                lineTitles: [Words.updatedTo(short(v)), Words.updatedTo(""), ""], detail: nil, counter: nil, progress: nil,
                button: Button(Words.whatsNew, .whatsNew), opensPopover: false,
                tapAction: nil, help: Words.versionHelp(v), popover: nil, dismissible: true, menuBarDot: false, popoverLine: true,
                toolbarPill: false, accessibilityLabel: Words.updatedTo(v))
        case .needsAttention(let a):
            let pop = attentionPopover(a)
            return card(
                tone: .caution, symbol: "exclamationmark.triangle.fill", title: Words.needsALook, detail: Words.kindLabel(a.kind),
                button: Button(Words.review, nil), popover: pop, dot: true, line: true, pill: true,
                label: "\(Words.needsALook). \(pop.message)")
        case .failedRolledBack(let reason, let old):
            let stillUsing = Words.stillUsing(short(old))
            return card(
                tone: .caution, symbol: "arrow.uturn.backward.circle", title: Words.didNotFinish, detail: stillUsing,
                button: Button(Words.tryAgain, .finish(.tryAgain)),
                popover: Popover(title: Words.didNotFinish, symbol: "arrow.uturn.backward.circle", message: reason + " " + stillUsing + ".",
                                 buttons: [Button(Words.copyReport, .finish(.copyReport)), Button(Words.tryAgain, .finish(.tryAgain), primary: true)]),
                dot: true, line: true, pill: true, label: "\(Words.didNotFinish). \(stillUsing).")
        case .failedStuck(let reason, let old):
            var buttons = [Button(Words.copyReport, .finish(.copyReport))]
            if let old {
                // Setup does not put the early alphas back: the guide says how to install one again (S147).
                buttons.append(UpdateVersionText.setupGoesBack(to: old)
                    ? Button(Words.goBack(short(old)), .finish(.goBack)) : Button("Open install guide", .openInstallGuide))
            }
            buttons.append(Button(Words.tryAgain, .finish(.tryAgain), primary: true))
            return card(
                tone: .critical, symbol: "xmark.octagon.fill", title: Words.stoppedPartWay, detail: Words.gitStillWorks,
                button: Button(Words.tryAgain, .finish(.tryAgain)),
                popover: Popover(title: Words.stoppedPartWay, symbol: "xmark.octagon.fill", message: reason + " " + Words.gitStillWorks + ".",
                                 buttons: buttons),
                dot: true, line: true, pill: true, label: "\(Words.stoppedPartWay). \(Words.gitStillWorks).")
        }
    }

    /// S10's popover: each kind's sentence and choices (treepool-578 section 3.2). Nothing runs until a button is pressed.
    static func attentionPopover(_ a: UpdateAttention) -> Popover {
        let short = UpdateVersionText.short
        let title = Words.needsALook, symbol = "exclamationmark.triangle.fill"
        switch a.kind {
        case .downgrade:
            return Popover(title: title, symbol: symbol,
                message: "This app is older than its programs (\(short(a.installed)))." + " Going backwards is not done from here.",
                buttons: [Button("Open install guide", .openInstallGuide, primary: true)])
        case .bundleCheckFailed:
            return Popover(title: title, symbol: symbol,
                message: "This copy of Tadpole cannot finish the update: its signature does not check out. Nothing was changed.",
                buttons: [Button("Open Releases page", .openReleases, primary: true)])
        case .changedOutsideTadpole:
            return Popover(title: title, symbol: symbol,
                message: "Tadpole's programs in ~/.tadpole are not the ones it installed. Replace them with this version's?",
                buttons: [Button(Words.copyReport, .finish(.copyReport)), Button("Replace", .finish(.replacePrograms), primary: true)])
        case .pinnedGitMissing:
            let gone = a.missingGit.map { " (\($0))" } ?? ""
            // No other Git found: no dead end. The report and the install guide say how to put one back (third review of #911).
            guard !a.gitChoices.isEmpty else {
                return Popover(title: title, symbol: symbol,
                    message: "The Git that Tadpole's helper uses\(gone) is gone, and no other Git was found on this Mac.",
                    buttons: [Button(Words.copyReport, .finish(.copyReport)), Button("Open install guide", .openInstallGuide, primary: true)])
            }
            return Popover(title: title, symbol: symbol,
                message: "The Git that Tadpole's helper uses\(gone) is gone. Choose which Git to use.",
                buttons: a.gitChoices.enumerated().map { Button($0.element, .finish(.useGit($0.element)), primary: $0.offset == 0) })
        case .keptVersionBlocks:
            let old = a.old.map { " (\(short($0)))" } ?? ""
            return Popover(title: title, symbol: symbol,
                message: "The previous version Tadpole keeps\(old) cannot hold the update's record. Retiring it removes only that kept copy.",
                buttons: [Button("Retire the old copy", .finish(.retireOldCopy), primary: true)])
        case .repeatedFailure:
            let why = a.reason.map { ": \($0)" } ?? ""
            return Popover(title: title, symbol: symbol,
                message: "The update could not finish after 3 tries\(why). Git still works.",
                buttons: [Button(Words.copyReport, .finish(.copyReport)), Button(Words.tryAgain, .finish(.tryAgain), primary: true)])
        case .heldAfterRollback:
            let old = short(a.old)
            return Popover(title: title, symbol: symbol,
                message: "You went back to \(old.isEmpty ? "the previous version" : old). Tadpole won't update its programs until you say so.",
                buttons: [Button("Update now", .finish(.updateNow), primary: true)])
        }
    }

    private static func quiet(
        symbol: String? = nil, spinner: Bool = false, title: String, lineTitles: [String]? = nil, detail: String? = nil,
        button: Button? = nil, help: String? = nil, label: String, tap: UpdateAction? = nil
    ) -> UpdatePresentation {
        UpdatePresentation(
            look: .quiet, tone: .neutral, symbol: symbol, spinner: spinner, title: title, lineTitles: lineTitles ?? [title],
            detail: detail, counter: nil,
            progress: nil,
            button: button, opensPopover: false, tapAction: tap, help: help, popover: nil, dismissible: false,
            menuBarDot: false, popoverLine: false, toolbarPill: false, accessibilityLabel: label)
    }

    // swiftlint:disable:next function_parameter_count
    private static func card(
        tone: StatusTone, symbol: String? = nil, spinner: Bool = false, title: String, detail: String? = nil, counter: String? = nil,
        progress: Double? = nil, button: Button? = nil, help: String? = nil, popover: Popover? = nil, dot: Bool = false,
        line: Bool = false, pill: Bool = false, label: String
    ) -> UpdatePresentation {
        UpdatePresentation(
            look: .card, tone: tone, symbol: symbol, spinner: spinner, title: title, lineTitles: [title], detail: detail, counter: counter,
            progress: progress,
            button: button, opensPopover: popover != nil, tapAction: nil, help: help, popover: popover, dismissible: false,
            menuBarDot: dot, popoverLine: line, toolbarPill: pill, accessibilityLabel: label)
    }

    init(
        look: Look, tone: StatusTone, symbol: String?, spinner: Bool, title: String, lineTitles: [String], detail: String?,
        counter: String?,
        progress: Double?, button: Button?, opensPopover: Bool, tapAction: UpdateAction?, help: String?, popover: Popover?,
        dismissible: Bool,
        menuBarDot: Bool, popoverLine: Bool, toolbarPill: Bool, accessibilityLabel: String
    ) {
        self.look = look
        self.tone = tone
        self.symbol = symbol
        self.spinner = spinner
        self.title = title
        self.lineTitles = lineTitles
        self.detail = detail
        self.counter = counter
        self.progress = progress
        self.button = button
        self.opensPopover = opensPopover
        self.tapAction = tapAction
        self.help = help
        self.popover = popover
        self.dismissible = dismissible
        self.menuBarDot = menuBarDot
        self.popoverLine = popoverLine
        self.toolbarPill = toolbarPill
        self.accessibilityLabel = accessibilityLabel
    }

    /// Every sentence the update surfaces write, in one place for review. Drafts from `update-footer-design.md` and
    /// treepool-578's `update-finish-design.md`, approved with the design on 2026-12-17.
    public enum Words {
        public static let checkForUpdates = "Check for Updates"
        public static let checkForUpdatesMenu = "Check for Updates…"
        public static let upToDate = "Up to date"
        public static let checking = "Checking for updates…"
        public static let couldNotCheck = "Couldn't check for updates"
        public static let couldNotCheckShort = "Couldn't check"
        public static let tryAgain = "Try Again"
        public static let available = "Update available"
        public static let install = "Install…"
        public static let ready = "Ready to update"
        public static let relaunchToFinish = "Relaunch to finish"
        public static let relaunch = "Relaunch"
        public static let finishing = "Finishing update…"
        public static let gitKeepsWorking = "Git keeps working"
        public static let waiting = "Update waiting"
        public static let retryNow = "Retry now"
        public static let nothingChanged = "Nothing was changed; it tries again by itself."
        public static let whatsNew = "What's new"
        public static let needsALook = "Update needs a look"
        public static let review = "Review…"
        public static let didNotFinish = "Update didn't finish"
        public static let stoppedPartWay = "Update stopped part way"
        public static let gitStillWorks = "Git still works"
        public static let copyReport = "Copy report"
        public static let updatesOffAlone = "Updates off in this build"
        public static let waitsForWork = "Waits for the work to end"
        public static let version = "version"
        public static let consent = "Installing an update also updates Tadpole's background service and Git helper in your home folder "
            + "(~/.tadpole). Your shell files, login items, Git settings and repositories are not changed. The previous version is kept "
            + "so you can go back."
        public static let settingsLine = "Updates show at the bottom of the sidebar."

        public static func versionHelp(_ v: String) -> String { "Tadpole \(v)" }
        public static func checkedHelp(_ date: Date) -> String {
            "Checked " + date.formatted(.relative(presentation: .named))
        }
        public static func downloading(_ v: String) -> String { v.isEmpty ? "Downloading…" : "Downloading \(v)…" }
        public static func preparing(_ v: String) -> String { v.isEmpty ? "Preparing…" : "Preparing \(v)…" }
        public static func updatesAfter(_ work: String) -> String { "Updates after \(work) finishes" }
        public static func updatedTo(_ v: String) -> String { v.isEmpty ? "Updated" : "Updated to \(v)" }
        public static func stillUsing(_ old: String) -> String { old.isEmpty ? "Still using the previous version" : "Still using \(old)" }
        public static func goBack(_ old: String) -> String { old.isEmpty ? "Go back" : "Go back to \(old)" }

        public static func waitShort(_ r: UpdateWaitReason) -> String {
            switch r {
            case .worktreeBeingCreated: return "Until a worktree is made"
            case .anotherSetup: return "Until another setup ends"
            case .serviceStopping: return "Until the service stops"
            case .workInApp: return "Until the current work ends"
            case .other: return "Tries again by itself"
            }
        }

        public static func waitSentence(_ r: UpdateWaitReason) -> String {
            switch r {
            case .worktreeBeingCreated: return "Update will finish when the worktree being created is done."
            case .anotherSetup: return "Update will finish when another setup ends."
            case .serviceStopping: return "Update will finish when the service has stopped."
            case .workInApp: return "Update will finish when the setup or removal running in Tadpole ends."
            case .other: return "Update will finish shortly."
            }
        }

        public static func kindLabel(_ k: UpdateAttention.Kind) -> String {
            switch k {
            case .downgrade: return "Older app"
            case .bundleCheckFailed: return "Signature check"
            case .changedOutsideTadpole: return "Programs changed"
            case .pinnedGitMissing: return "Git is missing"
            case .keptVersionBlocks: return "Old copy in the way"
            case .repeatedFailure: return "Failed 3 times"
            case .heldAfterRollback: return "On hold"
            }
        }
    }
}
