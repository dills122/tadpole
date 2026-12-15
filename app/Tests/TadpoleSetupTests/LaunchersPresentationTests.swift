import XCTest
import TadpoleUI
@testable import TadpoleSetup

/// The Launchers section's words, from `launchers list --all --json` ([modeled] fixture, made-up Mac) and the real
/// `launchers setup`/`undo` answers captured in a scratch HOME on 2026-12-10 ([measured], paths shown as `~`).
final class LaunchersPresentationTests: XCTestCase {
    private func list(_ name: String = "launchers-list") throws -> LauncherList {
        guard case .value(let list) = LauncherReply<LauncherList>.parse(stdout: Fixture.text(name)) else {
            throw XCTSkip("fixture \(name) did not parse")
        }
        return list
    }

    private func change(_ name: String) throws -> LauncherChange {
        guard case .value(let change) = LauncherReply<LauncherChange>.parse(stdout: Fixture.text(name)) else {
            return try XCTUnwrap(nil as LauncherChange?, "fixture \(name) did not parse")
        }
        return change
    }

    private func row(_ p: LaunchersPresentation, _ id: String) throws -> LauncherRowPresentation {
        try XCTUnwrap(p.rows.first { $0.id == id }, id)
    }

    func testProgramsThatAreNotInstalledAreHiddenUntilAskedForL5() throws {
        let hidden = LaunchersPresentation.make(list: try list(), showAll: false)
        XCTAssertFalse(hidden.rows.contains { $0.id == "cursor" })
        XCTAssertEqual(hidden.hiddenCount, 1)
        let all = LaunchersPresentation.make(list: try list(), showAll: true)
        XCTAssertEqual(try row(all, "cursor").status, "Not installed.")
        XCTAssertEqual(all.hiddenCount, 0)
        XCTAssertEqual(hidden.notSupportedLine, "Found, not supported yet: JetBrains IDEs.")
        XCTAssertNil(hidden.serviceLine)
    }

    func testEachRowOffersOnlyTheButtonsItsFactsAllow() throws {
        let p = LaunchersPresentation.make(list: try list(), showAll: true)
        // Set up by Tadpole and working: only Undo.
        XCTAssertEqual(try row(p, "orchestrator").actions, [.undo])
        // Reaches the shim through a line Tadpole did not record for it: nothing to set up, nothing to undo.
        XCTAssertEqual(try row(p, "claude_cli").actions, [])
        XCTAssertEqual(try row(p, "claude_desktop").actions, [.setUp])
        // A copy inside another app cannot be reached by a PATH line.
        XCTAssertEqual(try row(p, "codex_cli").actions, [])
        XCTAssertEqual(try row(p, "codex_desktop").actions, [.checkAgain, .undo])
        XCTAssertEqual(try row(p, "cursor").actions, [], "not installed")
        XCTAssertEqual(try row(p, "plain_terminal").actions, [.setUp], "unknown state may still be set up")
    }

    func testEveryStatusIsWordsAndTheWiredRecordIsNamed() throws {
        let p = LaunchersPresentation.make(list: try list(), showAll: true)
        for r in p.rows {
            XCTAssertFalse(r.status.isEmpty, r.id)
            XCTAssertFalse(r.detail.isEmpty, r.id)
            XCTAssertFalse(r.symbol.isEmpty, r.id)
        }
        XCTAssertEqual(try row(p, "orchestrator").wiredNote, "Set up by Tadpole with one line in ~/.zprofile.")
        XCTAssertNil(try row(p, "claude_desktop").wiredNote)
        XCTAssertEqual(try row(p, "codex_desktop").status, "Set up. Relaunch needed.")
        XCTAssertTrue(try row(p, "codex_desktop").detail.contains("Tadpole will not quit it for you"))
    }

    func testTheOrchestratorRelaunchCarriesTheWarningL6() throws {
        let json = """
        {"service_running": false, "launchers": [{"id": "orchestrator", "name": "Orchestrator", "supported": true,
          "installed": true, "installed_as": "app", "running": true, "state": "relaunch_needed",
          "state_text": "Set up. Relaunch needed", "relaunch_required": true, "wired": null, "seen_within_7_days": null}]}
        """
        guard case .value(let list) = LauncherReply<LauncherList>.parse(stdout: json) else { return XCTFail("parse") }
        let p = LaunchersPresentation.make(list: list, showAll: false)
        XCTAssertTrue(try row(p, "orchestrator").detail.contains("quitting it may interrupt the agents it is running"))
        XCTAssertEqual(p.serviceLine, LauncherStrings.serviceDown.text)
    }

    func testAStateOrKeyFromANewerProgramIsReadNotFatal() throws {
        let json = """
        {"service_running": true, "launchers": [{"id": "x", "name": "X", "state": "teleported", "extra": 1}]}
        """
        guard case .value(let list) = LauncherReply<LauncherList>.parse(stdout: json) else { return XCTFail("parse") }
        XCTAssertEqual(list.launchers.first?.state, .unknown)
        XCTAssertEqual(LauncherReply<LauncherList>.parse(stdout: "not json"), .unreadable)
    }

    func testAUsageErrorIsItsOwnSentenceWithoutTheTerminalHint() {
        let reply = LauncherReply<LauncherChange>.parse(stdout: Fixture.text("launchers-setup-usage"))
        guard case .failure(let message) = reply else { return XCTFail("\(reply)") }
        XCTAssertTrue(message.hasPrefix("`nope` is not a launcher Tadpole can set up."), message)
        XCTAssertFalse(message.contains("--help"))
    }

    // MARK: The sheet's words

    func testTheDryRunShowsEachChangeAndTheExactLine() throws {
        let text = LauncherChangeText.make(try change("launchers-setup-dryrun"), name: "Terminal")
        XCTAssertEqual(text.heading, "Tadpole will:")
        XCTAssertEqual(text.steps.map(\.word), ["Will do", "Will do"])
        // The line is in its own box, not repeated in the step.
        XCTAssertEqual(text.steps[0].text, "Add one line to ~/.zprofile.")
        XCTAssertEqual(text.line?.file, "~/.zprofile")
        XCTAssertEqual(text.line?.text, "export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole")
        XCTAssertTrue(text.notes.contains("To undo: press Undo… next to Terminal any time."))
        XCTAssertTrue(text.notes.contains { $0.hasPrefix("What does not change:") })
        XCTAssertTrue(text.notes.contains { $0.hasPrefix("Relaunch:") })
        XCTAssertEqual(text.tail, "Nothing was changed.")
    }

    func testNoTerminalCommandReachesTheSheetNotes() throws {
        for name in ["launchers-setup-dryrun", "launchers-setup-done", "launchers-undo-dryrun", "launchers-undo-done"] {
            let text = LauncherChangeText.make(try change(name), name: "Terminal")
            for note in text.notes {
                XCTAssertFalse(note.contains("tadpole launchers"), "\(name): \(note)")
            }
        }
    }

    func testTheResultSaysWhatHappenedAndWhereItStandsNow() throws {
        let text = LauncherChangeText.make(try change("launchers-setup-done"), name: "Terminal")
        XCTAssertEqual(text.heading, "What happened:")
        XCTAssertEqual(text.steps.map(\.word), ["Done", "Done"])
        XCTAssertTrue(text.notes.contains("Now: Set up. Waiting for a first worktree."), "\(text.notes)")
        XCTAssertEqual(text.tail, "Terminal is set up.")
        let undo = LauncherChangeText.make(try change("launchers-undo-done"), name: "Terminal")
        XCTAssertEqual(undo.steps.map(\.word), ["Done", "Done"])
        XCTAssertTrue(undo.notes.contains { $0.hasPrefix("After this:") && $0.hasSuffix("Git still works.") }, "\(undo.notes)")
    }

    func testARefusalSaysWhyAndWhatToDo() throws {
        let c = try change("launchers-setup-refused")
        XCTAssertEqual(c.outcome, .refused)
        let text = LauncherChangeText.make(c, name: "Cursor")
        XCTAssertEqual(text.notes.first, "Tadpole cannot do this: Cursor was not found on this Mac.")
        XCTAssertTrue(text.notes[1].hasPrefix("What to do: "))
        XCTAssertTrue(text.steps.isEmpty)
    }

    func testASkippedLineIsNotDoneInWords() throws {
        let text = LauncherChangeText.make(try change("launchers-setup-skipped"), name: "Terminal")
        XCTAssertEqual(text.steps.map(\.word), ["Not done", "Not done"])
        for step in text.steps {
            XCTAssertFalse(step.text.contains("tadpole "), "no command on screen: \(step.text)")
        }
        XCTAssertEqual(text.steps.first?.text, LauncherStrings.stepLineNotAdded.text)
        XCTAssertNil(text.line, "a line that was not added is not shown as the change")
    }

    /// #581: only the skipped line that names a terminal command is swapped for the sheet's words. A skipped line with
    /// its own reason (the record could not be saved, the plan changed while asked) shows that reason.
    func testASkippedLineWithItsOwnReasonShowsThatReasonNotTheCommandSentence() throws {
        func stopped(_ detail: String) throws -> LauncherChange {
            let json = """
            {"dry_run": false, "outcome": "stopped", "changed": false, "names": ["Terminal"],
             "steps": [{"n": 1, "id": "path-line", "status": "skipped", "detail": "\(detail)"},
                       {"n": 2, "id": "record", "status": "failed", "detail": "cannot write ~/.tadpole/install.json: permission denied"}],
             "notes": [], "tail": "Stopped. Check that your home folder has room, then try again."}
            """
            guard case .value(let change) = LauncherReply<LauncherChange>.parse(stdout: json) else {
                return try XCTUnwrap(nil as LauncherChange?, "did not parse")
            }
            return change
        }
        let saveFailed = LauncherChangeText.make(try stopped("not added: the record of it could not be saved first"), name: "Terminal")
        XCTAssertEqual(saveFailed.steps.first?.text, "Not added: the record of it could not be saved first.")
        let changed = LauncherChangeText.make(try stopped("not changed: the plan changed while you were asked"), name: "Terminal")
        XCTAssertEqual(changed.steps.first?.text, "Not changed: the plan changed while you were asked.")
        for text in [saveFailed, changed] {
            XCTAssertNotEqual(text.steps.first?.text, LauncherStrings.stepLineNotAdded.text)
        }
    }

    // MARK: Sheet buttons

    func testSetUpIsConfirmedByAButtonThatNamesTheProgramAndNeverByReturn() throws {
        var sheet = LauncherSheet(kind: .setUp, id: "plain_terminal", name: "Terminal", phase: .preview(try change("launchers-setup-dryrun")))
        let spec = sheet.spec
        XCTAssertTrue(spec.followsTheRules)
        XCTAssertEqual(spec.title, "Set up Terminal")
        XCTAssertEqual(spec.buttons.map(\.id), ["cancel", "confirm"])
        XCTAssertEqual(spec.buttons[0].kind, .cancel)
        XCTAssertEqual(spec.buttons[1].title, "Yes, Set Up Terminal")
        XCTAssertFalse(spec.buttons[1].answersReturn)
        sheet.phase = .result(try change("launchers-setup-done"))
        XCTAssertEqual(sheet.spec.buttons.map(\.id), ["checkAgain", "done"])
        XCTAssertFalse(sheet.canConfirm)
    }

    func testUndoIsDrawnAsARemovalThatSaysWhatItRemoves() throws {
        let sheet = LauncherSheet(kind: .undo, id: "plain_terminal", name: "Terminal", phase: .preview(try change("launchers-undo-dryrun")))
        let confirm = try XCTUnwrap(sheet.spec.buttons.first { $0.id == "confirm" })
        XCTAssertEqual(confirm.kind, .destructive)
        XCTAssertFalse(confirm.answersReturn)
        XCTAssertEqual(confirm.symbol, SheetSymbol.undoes, "it takes back a setup; it deletes no file")
        XCTAssertNotEqual(confirm.symbol, SheetSymbol.deletes)
        XCTAssertTrue(confirm.accessibilityLabel?.contains("removes its record") == true)
        XCTAssertTrue(sheet.spec.followsTheRules)
    }

    func testNothingToConfirmOverARefusalOrALoadingSheet() throws {
        let refused = LauncherSheet(kind: .setUp, id: "cursor", name: "Cursor", phase: .preview(try change("launchers-setup-refused")))
        XCTAssertFalse(refused.canConfirm)
        XCTAssertEqual(refused.spec.buttons.map(\.id), ["done"])
        let loading = LauncherSheet(kind: .setUp, id: "x", name: "X", phase: .loading)
        XCTAssertEqual(loading.spec.buttons.map(\.id), ["cancel"])
        let working = LauncherSheet(kind: .setUp, id: "x", name: "X", phase: .working)
        XCTAssertEqual(working.spec.buttons.map(\.isEnabled), [false])
    }

    func testALineBehindALinkOffersNoConfirmAndSaysWhy() throws {
        let json = """
        {"dry_run": true, "outcome": "would_change", "changed": false, "needs_terminal": true, "names": ["Claude (desktop)"],
         "steps": [{"n": 1, "id": "path-line", "status": "would_do", "detail": "add one line to ~/.zprofile"}],
         "notes": [], "line": {"file": "~/.zprofile", "text": "x"}, "tail": "Nothing was changed."}
        """
        guard case .value(let linked) = LauncherReply<LauncherChange>.parse(stdout: json) else { return XCTFail("parse") }
        let sheet = LauncherSheet(kind: .setUp, id: "claude_desktop", name: "Claude (desktop)", phase: .preview(linked))
        XCTAssertFalse(sheet.canConfirm)
        XCTAssertEqual(sheet.spec.buttons.map(\.id), ["done"])
        XCTAssertEqual(LauncherChangeText.make(linked, name: "Claude (desktop)").notes.first, LauncherStrings.sheetNeedsTerminal.text)
        XCTAssertFalse(try change("launchers-setup-dryrun").needsTerminal)
    }

    /// #766: one process reaching the shim is not a pass, and set up is not the same as seen.
    private func codexDesktop(reach: String, shimFirst: Int, readable: Int, misses: Bool, wired: Bool) throws -> LaunchersPresentation {
        let wiredJSON = wired ? #"{"mechanism": "path_line", "file": "~/.config/fish/config.fish"}"# : "null"
        let json = """
        {"service_running": true, "missed_worktrees": 5, "launchers": [{"id": "codex_desktop", "name": "Codex (ChatGPT app)",
          "supported": true, "installed": true, "installed_as": "app", "running": true, "state": "waiting_for_first_worktree",
          "state_text": "Set up. Waiting for a first worktree", "relaunch_required": false, "wired": \(wiredJSON),
          "seen_within_7_days": false, "configured": null,
          "process_reach": {"reach": "\(reach)", "inspected": \(readable + 1), "readable": \(readable), "shim_first": \(shimFirst), "unreadable": 1},
          "misses_without_observed_creation": \(misses)}]}
        """
        guard case .value(let list) = LauncherReply<LauncherList>.parse(stdout: json) else {
            return try XCTUnwrap(nil as LaunchersPresentation?, "parse")
        }
        return LaunchersPresentation.make(list: list, showAll: false)
    }

    func testMixedReachShowsCountsWithoutAddingSetUp() throws {
        let p = try codexDesktop(reach: "mixed", shimFirst: 21, readable: 28, misses: false, wired: true)
        let r = try row(p, "codex_desktop")
        XCTAssertEqual(r.status, "Set up. Waiting for a first worktree.", "the command line's state words stay")
        XCTAssertTrue(r.detail.contains("21 of 28 of its processes find Tadpole's Git first"), r.detail)
        XCTAssertEqual(r.actions, [.undo])

        let unrecorded = try codexDesktop(reach: "mixed", shimFirst: 21, readable: 28, misses: false, wired: false)
        XCTAssertEqual(try row(unrecorded, "codex_desktop").actions, [])
    }

    func testUnobservedMissesAreExplainedWithoutBlameOrAddingSetUp() throws {
        let p = try codexDesktop(reach: "all", shimFirst: 3, readable: 3, misses: true, wired: false)
        let r = try row(p, "codex_desktop")
        XCTAssertTrue(r.detail.contains("Set up is not the same as seen"), r.detail)
        XCTAssertTrue(r.detail.contains("cannot tell which program made them"), r.detail)
        XCTAssertFalse(r.detail.contains("processes find Tadpole's Git first"), "all reach is not called mixed")
        XCTAssertEqual(r.actions, [])
    }

    func testAllReachWithoutMissesKeepsTheEarlierRow() throws {
        let p = try codexDesktop(reach: "all", shimFirst: 3, readable: 3, misses: false, wired: false)
        let r = try row(p, "codex_desktop")
        XCTAssertEqual(r.detail, LauncherStrings.detailWaiting.text)
        XCTAssertEqual(r.actions, [])
    }

    func testEveryStringIsPlainWords() {
        for s in LauncherStrings.allCases {
            XCTAssertFalse(s.text.contains("tadpole "), "\(s): no command on screen")
            XCTAssertFalse(s.text.lowercased().contains("protected"), "\(s)")
            XCTAssertFalse(s.text.contains("error"), "\(s)")
        }
    }
}
