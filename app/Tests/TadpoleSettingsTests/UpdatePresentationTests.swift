import Foundation
import XCTest
import TadpoleUI
@testable import TadpoleSettings

/// The words of every update state (owner decisions 9 to 13, 2026-12-17; `update-footer-design.md` section 4). Pure.
final class UpdatePresentationTests: XCTestCase {
    private func p(_ s: UpdateStatus) -> UpdatePresentation { UpdatePresentation.make(s) }

    /// S147: setup does not go back to 0.1.0-alpha.1 to alpha.3, so S12 offers the install guide in place of that
    /// button. It never relies on the reason for the way back: a helper that gave no answer names none.
    func testAStuckUpdateFromAVersionSetupDoesNotPutBackOffersTheInstallGuideInstead() {
        let early = ["0.1.0-alpha.1", "0.1.0-alpha.2", "0.1.0-alpha.3", "0.1.0-alpha.3-rc2", "0.1.0-alpha.2+build.7",
                     "0.1.0-alpha.1-rc1+build.7"]
        let later = ["0.1.0-alpha.4", "0.1.0-alpha.4-rc1", "0.1.0-alpha.10", "0.1.0-alpha.30", "0.1.0-alpha.3-rc",
                     "0.1.0-alpha.3-rcx", "0.1.0", "0.1.1-alpha.1", "1.0.0-alpha.2"]
        for (old, goesBack) in early.map({ ($0, false) }) + later.map({ ($0, true) }) {
            let popover = p(.failedStuck(reason: UpdateFinishController.Words.noAnswer, old: old)).popover
            XCTAssertEqual(popover?.buttons.map(\.action), [
                .finish(.copyReport), goesBack ? .finish(.goBack) : .openInstallGuide, .finish(.tryAgain),
            ], old)
            XCTAssertEqual(popover?.buttons.filter(\.primary).map(\.action), [.finish(.tryAgain)], old)
        }
    }

    func testEveryStateHasWordsAndASymbolNeverColourAlone() {
        for s in UpdateStatusTests.every {
            let x = p(s)
            XCTAssertFalse(x.title.isEmpty, "S\(s.number)")
            XCTAssertFalse(x.accessibilityLabel.isEmpty, "S\(s.number)")
            // Every state carries a symbol or a spinner; only S0 (updates off) is words alone.
            if s.number != 0 { XCTAssertTrue(x.symbol != nil || x.spinner, "S\(s.number)") }
            for word in [x.title, x.detail ?? "", x.accessibilityLabel, x.popover?.message ?? ""] {
                XCTAssertFalse(word.lowercased().contains("protected"), "S\(s.number)")
                XCTAssertFalse(word.contains("tadpole setup"), "S\(s.number): no command on screen")
            }
        }
    }

    func testOnlyS12IsRed() {
        for s in UpdateStatusTests.every {
            XCTAssertEqual(p(s).tone == .critical, s.number == 12, "S\(s.number)")
        }
    }

    func testTheMenuBarDotLineAndPillShowExactlyTheDecidedStates() {
        let dot = UpdateStatusTests.every.filter { p($0).menuBarDot }.map(\.number)
        let line = UpdateStatusTests.every.filter { p($0).popoverLine }.map(\.number)
        let pill = UpdateStatusTests.every.filter { p($0).toolbarPill }.map(\.number)
        XCTAssertEqual(dot, [4, 6, 10, 11, 12], "owner decision 11")
        XCTAssertEqual(line, [4, 6, 7, 9, 10, 11, 12])
        XCTAssertEqual(pill, [4, 6, 10, 11, 12], "owner decision 12")
        // A held relaunch still waits for the person's work: the dot and the line stay.
        XCTAssertTrue(p(.readyToRelaunch(version: "5", heldBy: "the current work")).menuBarDot)
    }

    func testQuietLinesAndCards() {
        let quiet = UpdateStatusTests.every.filter { p($0).look == .quiet }.map(\.number)
        XCTAssertEqual(quiet, [0, 1, 2, 3, 9])
    }

    func testNothingClaimsUpToDateBeforeACheckRan() {
        let before = p(.upToDate(version: "0.1.0-alpha.4", lastChecked: nil))
        XCTAssertEqual(before.title, "alpha.4")
        XCTAssertEqual(before.symbol, "circle.dashed", "no tick before a check")
        XCTAssertEqual(before.lineTitles, ["alpha.4", ""], "at the narrowest sidebar the version goes, not into an ellipsis")
        XCTAssertEqual(before.button, UpdatePresentation.Button("Check for Updates", .check))
        XCTAssertFalse(before.title.contains("Up to date"))
        XCTAssertEqual(before.help, "Tadpole 0.1.0-alpha.4")
        XCTAssertEqual(before.accessibilityLabel, "Tadpole 0.1.0-alpha.4. Check for Updates")
        let unknown = p(.upToDate(version: nil, lastChecked: nil))
        XCTAssertEqual([unknown.title, unknown.help, unknown.accessibilityLabel], ["Tadpole", "Tadpole", "Tadpole. Check for Updates"])
        let after = p(.upToDate(version: "0.1.0-alpha.4", lastChecked: Date()))
        XCTAssertEqual(after.title, "Up to date")
        XCTAssertEqual(after.detail, "alpha.4")
        XCTAssertEqual(after.symbol, "checkmark.circle")
        XCTAssertEqual(after.tapAction, .check, "a click checks again")
        XCTAssertTrue(after.help?.hasPrefix("Checked ") == true)
    }

    func testTheFooterWordsOfEachState() {
        XCTAssertEqual(p(.unavailable(version: "0.1.0-alpha.4")).title, "Updates off in this build")
        XCTAssertEqual(p(.unavailable(version: "0.1.0-alpha.4")).help, "Tadpole 0.1.0-alpha.4")
        XCTAssertNil(p(.unavailable(version: nil)).button, "S0 has no action")
        XCTAssertEqual(p(.checking).title, "Checking for updates…")
        XCTAssertTrue(p(.checking).spinner)
        // Short on the line beside "Try Again"; the whole sentence is the help text and what VoiceOver reads.
        XCTAssertEqual(p(.checkFailed).title, "Couldn't check")
        XCTAssertEqual(p(.checkFailed).lineTitles, ["Couldn't check"], "its words never go: they are what went wrong")
        XCTAssertEqual(p(.checkFailed).help, "Couldn't check for updates")
        XCTAssertEqual(p(.checkFailed).accessibilityLabel, "Couldn't check for updates")
        XCTAssertEqual(p(.checkFailed).button, UpdatePresentation.Button("Try Again", .check))
        XCTAssertEqual(p(.checkFailed).tone, .neutral, "not red: nothing is wrong with the Mac")

        let available = p(.available(version: "0.1.0-alpha.5"))
        XCTAssertEqual([available.title, available.detail], ["Update available", "alpha.5"])
        XCTAssertEqual(available.button, UpdatePresentation.Button("Install…", .showSparkleWindow))

        let down = p(.downloading(version: "0.1.0-alpha.5", fraction: 0.42, preparing: false))
        XCTAssertEqual([down.title, down.detail, down.counter], ["Downloading…", "alpha.5", "42%"])
        XCTAssertEqual(down.progress, 0.42)
        XCTAssertNil(down.button, "cancel lives in Sparkle's window")
        XCTAssertEqual(p(.downloading(version: "0.1.0-alpha.5", fraction: nil, preparing: true)).title, "Preparing…")

        let ready = p(.readyToRelaunch(version: "0.1.0-alpha.5", heldBy: nil))
        XCTAssertEqual([ready.title, ready.detail], ["Ready to update", "Relaunch to finish"])
        XCTAssertEqual(ready.button?.title, "Relaunch")
        let held = p(.readyToRelaunch(version: "0.1.0-alpha.5", heldBy: "the current work"))
        XCTAssertEqual(held.detail, "Waits for the work to end")
        XCTAssertEqual(held.help, "Updates after the current work finishes")
        XCTAssertNil(held.button, "it relaunches by itself after the work")

        let finishing = p(.finishing(step: 3, of: 6))
        XCTAssertEqual([finishing.title, finishing.detail, finishing.counter], ["Finishing update…", "Git keeps working", "3 of 6"])
        XCTAssertEqual(finishing.progress, 0.5)
        XCTAssertNil(finishing.button, "S7 cannot be stopped")
        // Before the run's plan arrives (#909 PR 3): "Finishing update…" alone, no "0 of 0" and no bar.
        let starting = p(.finishing(step: 0, of: 0))
        XCTAssertEqual(starting.title, "Finishing update…")
        XCTAssertNil(starting.counter)
        XCTAssertNil(starting.progress)
        XCTAssertEqual(starting.accessibilityLabel, "Finishing update… Git keeps working")

        let waiting = p(.waiting(.worktreeBeingCreated))
        XCTAssertEqual([waiting.title, waiting.detail], ["Update waiting", "Until a worktree is made"])
        XCTAssertEqual(waiting.help, "Update will finish when the worktree being created is done.")
        XCTAssertNil(waiting.button, "Retry now is in the popover")
        XCTAssertEqual(waiting.popover?.buttons.map(\.title), ["Retry now"])

        let done = p(.done(version: "0.1.0-alpha.5"))
        XCTAssertEqual(done.title, "Updated to alpha.5")
        XCTAssertEqual(done.lineTitles, ["Updated to alpha.5", "Updated", ""], "shorter only where the title would be cut")
        XCTAssertEqual(done.help, "Tadpole 0.1.0-alpha.5")
        XCTAssertEqual(done.accessibilityLabel, "Updated to 0.1.0-alpha.5")
        XCTAssertEqual(done.button, UpdatePresentation.Button("What's new", .whatsNew))
        XCTAssertTrue(done.dismissible)

        let rolled = p(.failedRolledBack(reason: "There wasn't room to keep the previous version.", old: "0.1.0-alpha.4"))
        XCTAssertEqual([rolled.title, rolled.detail], ["Update didn't finish", "Still using alpha.4"])
        XCTAssertEqual(rolled.tone, .caution)
        XCTAssertEqual(rolled.button?.action, .finish(.tryAgain))

        let stuck = p(.failedStuck(reason: "The new service didn't answer.", old: "0.1.0-alpha.4"))
        XCTAssertEqual([stuck.title, stuck.detail], ["Update stopped part way", "Git still works"])
        XCTAssertEqual(stuck.popover?.buttons.map(\.title), ["Copy report", "Go back to alpha.4", "Try Again"], "owner decision 4")
        XCTAssertEqual(stuck.popover?.buttons.filter(\.primary).count, 1)
        XCTAssertTrue(stuck.popover?.message.contains("Git still works") == true)
    }

    /// Each S10 kind: its short label on the footer, its sentence and choices in the popover (treepool-578 section 3.2).
    func testEachAttentionKindHasItsOwnWordsAndChoices() {
        let expected: [UpdateAttention.Kind: (label: String, buttons: [String])] = [
            .downgrade: ("Older app", ["Open install guide"]),
            .bundleCheckFailed: ("Signature check", ["Open Releases page"]),
            .changedOutsideTadpole: ("Programs changed", ["Copy report", "Replace"]),
            .pinnedGitMissing: ("Git is missing", ["/usr/bin/git", "/opt/homebrew/bin/git"]),
            .keptVersionBlocks: ("Old copy in the way", ["Retire the old copy"]),
            .repeatedFailure: ("Failed 3 times", ["Copy report", "Try Again"]),
            .heldAfterRollback: ("On hold", ["Update now"]),
        ]
        for kind in UpdateAttention.Kind.allCases {
            let a = UpdateAttention(kind: kind, installed: "0.1.0-alpha.5", old: "0.1.0-alpha.4", missingGit: "/Library/x/git",
                                    gitChoices: ["/usr/bin/git", "/opt/homebrew/bin/git"], reason: "a worktree was being created")
            let x = p(.needsAttention(a))
            XCTAssertEqual(x.title, "Update needs a look")
            XCTAssertEqual(x.detail, expected[kind]?.label, "\(kind)")
            XCTAssertEqual(x.button?.title, "Review…")
            XCTAssertNil(x.button?.action, "Review… opens the popover; nothing runs")
            XCTAssertEqual(x.popover?.buttons.map(\.title), expected[kind]?.buttons, "\(kind)")
            XCTAssertEqual(x.popover?.buttons.filter(\.primary).count, 1, "\(kind)")
            XCTAssertEqual(x.tone, .caution)
        }
        XCTAssertTrue(p(.needsAttention(UpdateAttention(kind: .downgrade, installed: "0.1.0-alpha.5"))).popover!.message
            .hasPrefix("This app is older than its programs (alpha.5)."))
        XCTAssertEqual(p(.needsAttention(UpdateAttention(kind: .heldAfterRollback, old: "0.1.0-alpha.4"))).popover?.message,
                       "You went back to alpha.4. Tadpole won't update its programs until you say so.")
    }

    /// Third review of #911: with no other Git found, the popover still offers a way on (Copy report, the install guide).
    func testAMissingGitWithNothingToChooseIsNotADeadEnd() {
        let x = p(.needsAttention(UpdateAttention(kind: .pinnedGitMissing, missingGit: "/x/git")))
        XCTAssertEqual(x.popover?.buttons.map(\.title), ["Copy report", "Open install guide"])
        XCTAssertEqual(x.popover?.buttons.filter(\.primary).count, 1)
    }

    func testTheConsentAndSettingsSentences() {
        XCTAssertTrue(UpdatePresentation.Words.consent.contains("~/.tadpole"))
        XCTAssertTrue(UpdatePresentation.Words.consent.contains("are not changed"))
        XCTAssertEqual(UpdatePresentation.Words.settingsLine, "Updates show at the bottom of the sidebar.")
    }
}
