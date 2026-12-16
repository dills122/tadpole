import Foundation

/// Every sentence of the app's Launchers section that the app writes itself, in one place so the owner can review the
/// wording as a list (`LauncherStrings.allCases`). The sentences about one program's change (what it needs, what does
/// not change, what to do after) come from the `tadpole launchers` program, so the app and the command line say the
/// same thing. `{name}` marks a place filled in by `filled(_:)`. [PROPOSED] wording, for the owner's review
/// (docs/design/launcher-setup.md section 7).
public enum LauncherStrings: String, CaseIterable, Sendable {
    // MARK: Section
    case sectionTitle = "Programs"
    case sectionIntro = "Tadpole can put its Git first for each program that makes worktrees. Each step is shown before anything changes, and each one can be undone."
    case aboutPage = "About this page"
    case notSupported = "Found, not supported yet: {names}."
    case serviceDown = "The Tadpole service is not running, so what it has seen is not known. Nothing is shown as Working."
    case loading = "Looking for programs…"
    case nothingFound = "No program that Tadpole can set up was found on this Mac."
    case wiredBy = "Set up by Tadpole with one line in {file}."

    // MARK: Folded parts (owner decision 2026-12-15: one list, the rest one click away)
    case details = "Details"
    case detailsOneNote = "Details · 1 note"
    case detailsNotes = "Details · {count} notes"
    case labelDetails = "Details for {name}"
    case othersTitle = "Other programs"
    case othersSummary = "{count} · not set up from here"
    case oneNote = "1 note"
    case notes = "{count} notes"
    case otherNotSupported = "Found, not supported yet."

    // MARK: Row details
    case detailWorking = "Seen making a worktree through Tadpole in the last 7 days."
    case detailRelaunch = "Quit it and open it again so it picks up the change. Tadpole will not quit it for you."
    case detailRelaunchOrchestrator = "Close and reopen Orchestrator when no agent is in the middle of a task: quitting it may interrupt the agents it is running. Tadpole will not quit it for you."
    case detailWaiting = "Not seen making a worktree in 7 days. The next worktree it makes will show here."
    case detailWaitingUnknown = "Whether Tadpole has seen it is not known: the Tadpole service is not running."
    case detailNotSetUp = "Its worktrees are made by plain Git. Set Up puts Tadpole's Git first for it."
    case detailInsideApp = "This copy runs inside another app. Set up that app instead."
    case detailUnknown = "Your login shell could not be asked which Git comes first. Check again in a moment."
    case checkedAgain = "Checked again: {name} {status} {detail}"
    case detailNotInstalled = "Not on this Mac."
    case detailMixedReach = "{shim} of {readable} of its processes find Tadpole's Git first. A worktree made from one of the others is made by plain Git."
    case detailUnobservedMisses = "Set up is not the same as seen: some worktrees in your repositories were made by plain Git, and Tadpole has not seen this program make one. Tadpole cannot tell which program made them."

    // MARK: Buttons
    case buttonSetUp = "Set Up…"
    case buttonUndo = "Undo…"
    case buttonCheckAgain = "Check Again"
    case buttonCancel = "Cancel"
    case buttonDone = "Done"
    case buttonConfirmSetUp = "Yes, Set Up {name}"
    case buttonConfirmUndo = "Undo Set Up of {name}"
    case labelCheckAgain = "Check {name} again"
    case labelConfirmUndo = "Undo the set up of {name}: removes its record, and the PATH line if no other program uses it"

    // MARK: Sheet
    case sheetSetUpTitle = "Set up {name}"
    case sheetUndoTitle = "Undo the set up of {name}"
    case sheetLoading = "Working out what would change. Nothing is changed yet."
    case sheetWorking = "Making the change…"
    case sheetWillDo = "Tadpole will:"
    case sheetDid = "What happened:"
    case sheetLine = "The line:"
    case sheetUndoHint = "To undo: press Undo… next to {name} any time."
    case sheetCannot = "Tadpole cannot do this: {reason}"
    case sheetHowToFix = "What to do: {fix}"
    case sheetNeedsTerminal = "Your shell file is a link to another file. Tadpole changes a file through a link only after asking you in Terminal, so it cannot be set up from here."

    // MARK: Step words (never colour alone)
    case stepWouldDo = "Will do"
    case stepAlreadyDone = "Already done"
    case stepSkipped = "Not done"
    case stepFailed = "Failed"
    case stepStays = "Stays"
    case stepUnknown = "Not known"
    case stepLineNotAdded = "The PATH line was not added: it was not part of the plan you confirmed, or it needs a question in Terminal. Press Set Up… again to see the plan as it is now."

    // MARK: Problems
    case problemProgramMissing = "Tadpole could not find its own command-line program, so nothing was changed. Run setup from the app again, or open Tadpole from your Applications folder."
    case problemCouldNotStart = "Tadpole could not start its command-line program, so nothing was changed. Try again."
    case problemUnreadable = "The command-line program answered in a way this app could not read. Check Again shows what is set up now."

    public var text: String { rawValue }

    public func filled(_ values: [String: String]) -> String {
        values.reduce(rawValue) { $0.replacingOccurrences(of: "{\($1.key)}", with: $1.value) }
    }
}
