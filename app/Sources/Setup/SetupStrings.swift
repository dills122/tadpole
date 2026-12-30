import Foundation

/// Every sentence the first-run setup screens show, in one place so the owner can review the wording as a list
/// (`SetupStrings.allCases`). The raw value is the sentence. `{name}` marks a place filled in by `filled(_:)`.
/// Plain words: what happens, what it means, what to do (docs/standards/review-checklist.md 5.1).
public enum SetupStrings: String, CaseIterable, Sendable {
    // MARK: Frame
    case stepCount = "Step {n} of {total}"
    case buttonContinue = "Continue"
    case buttonBack = "Back"
    case buttonCancel = "Cancel"
    case buttonNotNow = "Not Now"
    case buttonDone = "Done"
    case buttonSetUp = "Set Up"
    case buttonRunAgain = "Run Setup Again"
    case buttonCopyReport = "Copy Health Report"
    case buttonCopyLine = "Copy the Line"
    case buttonAddFolder = "Add Folder…"
    case buttonTakeOff = "Take Off List"
    case copied = "Copied."

    // MARK: Welcome
    case welcomeTitle = "Welcome to Tadpole"
    case welcomeIntro = "Tadpole lets new Git worktrees share disk space instead of each holding a full copy of your files. Making a worktree takes longer than with plain Git: about three times as long in a repository of many small files. To share disk space it needs a few small things put in place on this Mac."
    case welcomePromise = "You choose each step. Nothing on your Mac changes until you press Set Up on the last screen, and every step says how to undo it."
    case welcomeSafety = "Nothing asks for an administrator password, and nothing is downloaded."

    // MARK: Finish updating
    case updateBannerMessage = "Tadpole was updated. Finish updating so the background service and the Git helper match this version."
    case updateBannerButton = "Finish Updating…"
    case finishGuideTitle = "Finish updating Tadpole"
    case finishGuideIntro = "This copy of the app is newer than the programs it set up on this Mac, so the background service and the Git helper are still the old version. Finishing the update replaces them and keeps one copy of the old version."
    case finishGuideStep = "Open Terminal, paste this line and press Return:"
    case finishGuideAsks = "Setup shows every step first and asks before it changes anything. Tadpole stays open while it works."
    case finishGuideBack = "If something goes wrong, run the same line again with --rollback added at the end. It puts the previous version back. For 0.1.0-alpha.3 or earlier it says how to install it again instead."
    case buttonCopyCommand = "Copy Command"
    case a11yCommand = "The line to run in Terminal"

    // MARK: Plan
    case planTitle = "What setup will do"
    case planIntro = "This is the whole list. The steps marked \"You choose\" are asked about on the next screens."
    case planLoading = "Looking at this Mac. Nothing is changed."
    case planYouChoose = "You choose"
    case planUndoAll = "Every step can be undone. The command \"~/.tadpole/bin/tadpole uninstall\" in Terminal removes exactly what setup added. Each step below also says what it would remove."

    // MARK: PATH line
    case pathTitle = "Add one line to your shell file?"
    case pathIntro = "Terminal windows find Tadpole's Git helper only if its folder comes first on the PATH. This one line does that. It is the only change setup would make to a file that belongs to you."
    case pathFileLabel = "File"
    case pathLineLabel = "The line"
    case pathToggle = "Add this line to {file}"
    case pathOffNote = "If you leave this off, nothing is changed. Tadpole still works from the app, but Terminal windows and coding agents may use plain Git until you add the line yourself. You will see the line again at the end, ready to copy."
    case pathCaveat = "Only new Terminal windows see the line. Apps started from the Dock do not read it."
    case pathLinked = "{file} is a link to another file, so setup will not change it from this app. In Terminal, run \"tadpole setup --add-path-line\": it shows where the link points and asks first. Or add the line yourself."
    case pathAlready = "The line is already in {file}. Setup only notes it there and does not change the file."
    case pathUnavailable = "Setup cannot tell which shell file to edit, so it changes none. If you want Tadpole's Git first in Terminal, add the line yourself."

    // MARK: Questions
    case questionsTitle = "Service and login"
    case questionsIntro = "Tadpole has a small background service that keeps track of your repositories and worktrees and checks a worktree before it is removed. These are the usual starting answers; change any you like."
    case questionServiceNow = "Start Tadpole's service now"
    case questionServiceNowHelp = "Without the service this app cannot list your repositories and worktrees, or remove or clean them up. To undo: restart your Mac, or stop it with \"~/.tadpole/bin/tadpole service stop\" in Terminal."
    case questionServiceLogin = "Start the service every time I log in"
    case questionServiceLoginHelp = "So you never have to start it again. To undo: run \"~/.tadpole/bin/tadpole service uninstall\" in Terminal. It removes the login file it wrote."
    case questionAppLogin = "Open the Tadpole app every time I log in"
    case questionAppLoginHelp = "Puts the Tadpole icon in your menu bar after you log in. To undo: turn off \"Start Tadpole at login\" in Settings."
    case questionSelfTest = "Run a quick self-test when setup is done"
    case questionSelfTestHelp = "Makes a throwaway repository, creates one worktree in it and deletes it again. Your own repositories are not touched, so there is nothing to undo."
    case questionServiceOffNote = "With the service off, the self-test is skipped."

    // MARK: Repositories
    case reposTitle = "Choose repositories"
    case reposIntro = "Pick the Git repositories where you want new worktrees to share disk space. Tadpole never searches your folders: it looks only at the ones you add here. You can add more later."
    case reposNone = "No repositories chosen. That is fine; you can add them later from the Overview."
    case reposListLabel = "Chosen repositories"
    case reposUndo = "To undo: on the Overview, choose Remove from Tadpole in the repository's … menu. Nothing is deleted, and existing worktrees are never touched."
    case reposPickerMessage = "Choose a folder inside a Git repository."
    case reposPickerPrompt = "Add"

    // MARK: Review
    case reviewTitle = "Ready to set up"
    case reviewIntro = "Nothing has changed yet. This is what will happen when you press Set Up."
    case reviewLoading = "Checking your choices. Nothing is changed."
    case reviewRepositoriesTitle = "What Tadpole found in your repositories"
    case reviewRepositoriesNote = "This look changed nothing."

    // MARK: Working
    case workingTitle = "Setting up"
    case workingNote = "This usually takes a few seconds. Each finished step is written to the record as it completes. If the app closes now, open this screen again: setup picks up where it stopped."
    case workingCannotClose = "This window can be closed when setup is done."

    // MARK: Result
    case resultDoneTitle = "Tadpole is set up"
    case resultNothingTitle = "Everything was already set up"
    case resultSkippedTitle = "No installation changes needed"
    case resultSkippedBody = "Setup made no changes. The list below shows which steps were left out."
    case resultStoppedTitle = "Setup stopped part of the way"
    case resultStoppedBody = "The steps that finished are kept. Fix the problem shown below, then press Run Setup Again. It skips what is already done."
    case resultRefusedTitle = "Setup cannot go ahead"
    case resultRefusedBody = "Nothing was changed on your Mac. The reason and what to do are below."
    case resultDoneBody = "Everything you chose is in place. The list at the bottom says what happened, step by step."
    case resultOneStepTitle = "One step left"
    case resultOneStepBody = "Tadpole is installed. The shell files you chose have not been changed yet. Review them to finish."
    case resultOneStepPlainGit = "Until then, Terminal may still use plain Git."
    case resultShellsUnchangedTitle = "Tadpole is installed"
    case resultShellsUnchangedBody = "Your shell files were not changed, so Terminal may still use plain Git. Use Review shells… if you want Tadpole to add the line."
    case buttonReviewShells = "Review shells…"
    case whatNowTitle = "What now"
    case stepsTitle = "Step by step"
    case whatNowNewTerminal = "Open a new Terminal window. The PATH line reaches new windows only."
    case whatNowNoLine = "To use Tadpole's Git in Terminal, add the PATH line shown below and open a new Terminal window."
    case whatNowTryIt = "In a repository you added, run \"git worktree add ../try\". Tadpole makes it by cloning files from another worktree, so they share disk space until you change them."
    case whatNowMenuBar = "Open the Tadpole icon in the menu bar any time to see your repositories."
    case whatNowPause = "To switch Tadpole off for a repository, use Pause on its row in the Overview."
    case leftOutLineTitle = "The PATH line you did not add"
    case leftOutLineBody = "If you change your mind, add this line to your shell file yourself."
    case doctorTitle = "Health check"
    case doctorOk = "The health check, which ran inside this app, found nothing to fix. To check your Terminal too, open a new Terminal window and run \"~/.tadpole/bin/tadpole doctor\"."
    case doctorNeedsLook = "The health check found something to look at. It ran inside this app, which does not see your Terminal's PATH, so a line about the PATH or the Git helper may not apply to your Terminal. Open a new Terminal window and run \"~/.tadpole/bin/tadpole doctor\" to check it there."
    case undoFooter = "To take Tadpole out again later, each step above says what to remove."

    // MARK: Steps: what it does, and how to undo it
    case stepPreflightTitle = "Check this Mac"
    case stepPreflightDoes = "Looks at your Mac and your Git. It only reads; it changes nothing."
    case stepPreflightUndo = "Nothing to undo."
    case stepManifestTitle = "Keep a record"
    case stepManifestDoes = "Writes a small list in the .tadpole folder of everything setup does, so it can be undone exactly."
    case stepManifestUndo = "To undo: delete the record file in the .tadpole folder, after undoing the other steps."
    case stepBinariesTitle = "Copy the Tadpole programs"
    case stepBinariesDoes = "Copies the tadpole command and the tadpoled service into the .tadpole/bin folder."
    case stepBinariesUndo = "To undo: delete the two files in the .tadpole/bin folder."
    case stepShimTitle = "Put in the Git helper"
    case stepShimDoes = "Puts a small stand-in for git in the .tadpole/shimbin folder. It remembers your real Git and hands everything else to it."
    case stepShimUndo = "To undo: delete the files git and git-shim.conf in the .tadpole/shimbin folder."
    case stepPathLineTitle = "Add one line to your shell file"
    case stepPathLineDoes = "Lets new Terminal windows find the Tadpole Git helper first."
    case stepPathLineUndo = "To undo: delete that one line from the file. It ends with \"# added by Tadpole\"."
    case stepServiceLoginTitle = "Start the service at login"
    case stepServiceLoginDoes = "Starts Tadpole's background service every time you log in."
    case stepServiceLoginUndo = "To undo: run \"~/.tadpole/bin/tadpole service uninstall\" in Terminal."
    case stepServiceTitle = "Start the service now"
    case stepServiceDoes = "Starts Tadpole's background service, which keeps track of your repositories and worktrees."
    case stepServiceUndo = "To undo: restart your Mac, or run \"~/.tadpole/bin/tadpole service stop\" in Terminal."
    case stepEnrolTitle = "Add your repositories"
    case stepEnrolDoes = "Puts the repositories you chose under Tadpole, after a read-only look at each. Worktrees that already exist are not touched."
    case stepEnrolUndo = "To undo: remove the repository from Tadpole on the Overview. Nothing is deleted."
    case stepSelfTestTitle = "Run a quick self-test"
    case stepSelfTestDoes = "Makes a throwaway repository, creates one worktree in it, checks it and deletes everything again."
    case stepSelfTestUndo = "Nothing to undo: it cleans up after itself."
    case stepAppTitle = "Remember where the app is"
    case stepAppDoes = "Records where Tadpole.app is, so the login item can open it."
    case stepAppUndo = "Nothing separate to undo: it is part of the record file and goes with it."
    case stepAppLoginTitle = "Open the app at login"
    case stepAppLoginDoes = "Opens the Tadpole app every time you log in."
    case stepAppLoginUndo = "To undo: turn off \"Start Tadpole at login\" in Settings."
    case stepUpgradePrepTitle = "Keep the old version"
    case stepUpgradePrepDoes = "Because this app is newer than the programs on this Mac: quits the app and the service, and keeps the old programs and a copy of the service's records, so you can go back."
    case stepUpgradePrepUndo = "To undo: run \"~/.tadpole/bin/tadpole setup --rollback\" in Terminal. It puts the old version back. For 0.1.0-alpha.3 or earlier it says how to install it again instead."
    case stepUpgradeVerifyTitle = "Check the new version"
    case stepUpgradeVerifyDoes = "After the update, checks that the service answers and that your repositories and worktrees are as they were."
    case stepUpgradeVerifyUndo = "Nothing to undo: it only checks."
    case unknownStepTitle = "Another step"
    case unknownStepDoes = "A step this version of the app has no description for. The text below comes from the setup program."
    case unknownStepUndo = "To undo: the setup program's own notes say how."

    // MARK: Step states
    case stateWillDo = "Will do"
    case stateWorking = "Working"
    case stateChecked = "Checked"
    case stateDone = "Finished"
    case stateAlreadyDone = "Already done"
    case stateLeftOut = "Left out"
    case stateFailed = "Did not work"
    case stateRefused = "Cannot go ahead"
    case stateNotRun = "Not run"

    // MARK: Problems (plain words; the program's own text never reaches the screen)
    case problemProgramMissing = "Tadpole could not find its own setup program, so nothing was changed. Download Tadpole again, put it in your Applications folder and open it from there."
    case problemCouldNotStart = "Tadpole could not start its setup program, so nothing was changed. Try again; if it keeps happening, restart your Mac."
    case problemUnreadable = "The setup program answered in a way this app could not read. If you had pressed Set Up, open this screen again to see which steps finished."
    case problemUpdateInTerminal = "This copy of Tadpole is newer than the programs it set up. Finishing an update has to quit this app, so it is done from Terminal for now. Use Finish Updating in the banner to see how."
    case problemCannotContinue = "Setup cannot go ahead yet. The reason and what to do are shown below."

    // MARK: Accessibility
    case a11yStepDone = "{title}: {state}"
    case a11yTakeOff = "Take {path} off the list. The folder itself is not touched."
    case a11yWorking = "Setup is working"
    case a11yPathLine = "The line setup would add"

    public var text: String { rawValue }

    /// The sentence with each `{name}` replaced.
    public func filled(_ values: [String: String]) -> String {
        values.reduce(rawValue) { $0.replacingOccurrences(of: "{\($1.key)}", with: $1.value) }
    }
}
