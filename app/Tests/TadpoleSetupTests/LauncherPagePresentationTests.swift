import XCTest
import TadpoleUI
@testable import TadpoleSetup

/// The Launchers page's one list (owner decision 2026-12-15): each program once, one short line, at most one button,
/// every other sentence folded word for word under "Details", and every safety sentence on screen. The list is the
/// [modeled] `launchers list` fixture; the service's words are the ones `CoverageExplanation` writes for each state.
final class LauncherPagePresentationTests: XCTestCase {
    static let missedDetail = "Tadpole has not seen it create a worktree through the Git shim in the last 7 days. "
        + "Until it does, assume it bypasses Tadpole."

    static let seen = [
        LauncherSeen(id: "orchestrator", name: "Orchestrator", label: "Seen using Tadpole",
                     detail: "Worktrees it creates go through Tadpole.", isCovered: true),
        LauncherSeen(id: "claude_cli", name: "Claude Code (terminal)", label: "Not seen in 7 days",
                     detail: missedDetail, isCovered: false),
        LauncherSeen(id: "codex_desktop", name: "Codex (ChatGPT app)", label: "Being checked",
                     detail: "It changed a moment ago, so Tadpole is waiting. Not covered yet.", isCovered: false),
    ]

    private func list(_ text: String = Fixture.text("launchers-list")) throws -> LauncherList {
        guard case .value(let list) = LauncherReply<LauncherList>.parse(stdout: text) else {
            return try XCTUnwrap(nil as LauncherList?, "parse")
        }
        return list
    }

    private func page(_ seen: [LauncherSeen] = seen, _ text: String = Fixture.text("launchers-list")) throws -> LauncherPagePresentation {
        LauncherPagePresentation.make(list: try list(text), seen: seen)
    }

    private func row(_ p: LauncherPagePresentation, _ id: String) throws -> LauncherPageRow {
        try XCTUnwrap(p.rows.first { $0.id == id }, id)
    }

    // MARK: One list

    func testEachProgramIsListedOnceAcrossTheRowsAndTheFoldedOthers() throws {
        let extra = LauncherSeen(id: "opencode", name: "OpenCode", label: "Bypasses Tadpole",
                                 detail: "It creates worktrees without Tadpole. Those worktrees are not covered.", isCovered: false)
        let p = try page(Self.seen + [extra, Self.seen[0]])
        let ids = p.rows.map(\.id) + p.others.map(\.id)
        XCTAssertEqual(Set(ids).count, ids.count, "no program is listed twice: \(ids)")
        // Every program of the list and of the service, once: 7 supported, 1 not supported, 1 only the service saw.
        XCTAssertEqual(Set(ids), ["orchestrator", "claude_cli", "claude_desktop", "codex_cli", "codex_desktop", "cursor",
                                  "plain_terminal", "jetbrains", "opencode"])
        // The service's words join the program's own row: no second "Programs" list.
        XCTAssertEqual(try row(p, "orchestrator").seen?.words, "Seen using Tadpole")
        XCTAssertEqual(try row(p, "claude_cli").seen?.words, "Not seen in 7 days")
        let only = try row(p, "opencode")
        XCTAssertEqual(only.status.words, "Bypasses Tadpole")
        XCTAssertEqual(only.line, extra.detail)
        XCTAssertNil(only.primary)
    }

    func testProgramsThatCannotBeSetUpHereAreFoldedUnderOtherPrograms() throws {
        let p = try page()
        XCTAssertEqual(p.others.map(\.id), ["codex_cli", "cursor", "jetbrains"])
        XCTAssertEqual(p.others[0].text, "Used through the ChatGPT app. This copy runs inside another app. Set up that app instead.")
        XCTAssertEqual(p.others[1].text, LauncherStrings.detailNotInstalled.text)
        XCTAssertEqual(p.others[2].text, "Found, not supported yet.")
        XCTAssertEqual(p.othersSummary, "3 · not set up from here")
        XCTAssertFalse(p.rows.contains { ["codex_cli", "cursor", "jetbrains"].contains($0.id) })
    }

    func testProgramsThatNeedAStepComeFirstThenThoseNotCovered() throws {
        let p = try page()
        XCTAssertEqual(p.rows.map(\.id), ["claude_desktop", "codex_desktop", "plain_terminal", "claude_cli", "orchestrator"])
    }

    // MARK: One line, one button

    func testEachRowHasOneShortLineAndAtMostOneButtonTheRestFolded() throws {
        let p = try page()
        XCTAssertEqual(try row(p, "claude_desktop").primary, .setUp)
        XCTAssertEqual(try row(p, "claude_desktop").detailActions, [])
        XCTAssertEqual(try row(p, "plain_terminal").primary, .setUp, "a state Tadpole cannot tell may still be set up")
        // Relaunch: Check Again is the step; Undo… is folded and still opens the same sheet.
        XCTAssertEqual(try row(p, "codex_desktop").primary, .checkAgain)
        XCTAssertEqual(try row(p, "codex_desktop").detailActions, [.undo])
        // Working: nothing to do; Undo… is folded.
        XCTAssertNil(try row(p, "orchestrator").primary)
        XCTAssertEqual(try row(p, "orchestrator").detailActions, [.undo])
        for r in p.rows {
            XCTAssertFalse(r.line.isEmpty, r.id)
            XCTAssertEqual(Set(r.detailActions + [r.primary].compactMap { $0 }),
                           Set(LaunchersPresentation.make(list: try list(), showAll: true).rows.first { $0.id == r.id }?.actions ?? []),
                           "\(r.id): every button is still reachable")
        }
    }

    func testAStepIsAChipAndAHealthyStateIsPlainText() throws {
        let p = try page()
        XCTAssertEqual(try row(p, "claude_desktop").status.style, .chip)
        XCTAssertEqual(try row(p, "codex_desktop").status.style, .chip)
        XCTAssertEqual(try row(p, "orchestrator").status.style, .plain)
        XCTAssertEqual(try row(p, "orchestrator").status.words, "Working.")
        XCTAssertEqual(try row(p, "orchestrator").seen?.style, .plain, "covered is plain")
        XCTAssertEqual(try row(p, "claude_cli").seen?.style, .chip, "not covered needs a look")
        for r in p.rows { XCTAssertNotNil(r.status.symbol, "\(r.id): never colour alone") }
    }

    // MARK: Nothing lost, safety never folded

    func testNoSentenceIsLostOnlyMovedUnderDetails() throws {
        let p = try page()
        let full = LaunchersPresentation.make(list: try list(), showAll: true)
        for r in p.rows {
            let words = try XCTUnwrap(full.rows.first { $0.id == r.id })
            let shown = [r.line] + r.details
            XCTAssertTrue(shown.contains(LaunchersPresentation.stateDetail(try XCTUnwrap(try list().launchers.first { $0.id == r.id }))), r.id)
            if let wired = words.wiredNote { XCTAssertTrue(r.details.contains(wired), r.id) }
            if let seen = Self.seen.first(where: { $0.id == r.id }) { XCTAssertTrue(shown.contains(seen.detail), r.id) }
        }
    }

    func testTheServiceSayingNotCoveredIsTheVisibleLineNotFolded() throws {
        let r = try row(try page(), "claude_cli")
        XCTAssertEqual(r.line, Self.missedDetail, "\"assume it bypasses Tadpole\" is never softened or folded")
        XCTAssertEqual(r.details.first, LauncherStrings.detailWaiting.text)
        XCTAssertEqual(r.notes, 0, "the warning is on screen, so the fold carries no note for it")
    }

    func testTheRelaunchWarningStaysTheVisibleLineAndTheFoldedWarningIsMarked() throws {
        let json = """
        {"service_running": true, "launchers": [{"id": "orchestrator", "name": "Orchestrator", "supported": true,
          "installed": true, "installed_as": "app", "running": true, "state": "relaunch_needed",
          "state_text": "Set up. Relaunch needed", "relaunch_required": true, "wired": null, "seen_within_7_days": null}]}
        """
        let notSeen = LauncherSeen(id: "orchestrator", name: "Orchestrator", label: "Not seen in 7 days",
                                   detail: Self.missedDetail, isCovered: false)
        let r = try row(try page([notSeen], json), "orchestrator")
        XCTAssertEqual(r.line, LauncherStrings.detailRelaunchOrchestrator.text, "L6: on screen, word for word")
        XCTAssertTrue(r.line.contains("quitting it may interrupt the agents it is running"))
        XCTAssertEqual(r.details, [Self.missedDetail])
        XCTAssertEqual(r.notes, 1)
        XCTAssertEqual(r.detailsTitle, "Details · 1 note")
        XCTAssertEqual(r.primary, .checkAgain)
    }

    func testMixedReachAndUnobservedMissesAreFoldedWithAMarker() throws {
        let json = """
        {"service_running": true, "launchers": [{"id": "codex_desktop", "name": "Codex (ChatGPT app)", "supported": true,
          "installed": true, "installed_as": "app", "running": true, "state": "working", "state_text": "Working",
          "relaunch_required": false, "wired": null, "seen_within_7_days": true,
          "process_reach": {"reach": "mixed", "inspected": 6, "readable": 5, "shim_first": 3, "unreadable": 1},
          "misses_without_observed_creation": true}]}
        """
        let r = try row(try page([], json), "codex_desktop")
        XCTAssertEqual(r.line, LauncherStrings.detailWorking.text)
        XCTAssertEqual(r.details.count, 2)
        XCTAssertTrue(r.details[0].contains("3 of 5 of its processes find Tadpole's Git first"))
        XCTAssertTrue(r.details[1].contains("Set up is not the same as seen"))
        XCTAssertEqual(r.notes, 2)
        XCTAssertEqual(r.detailsTitle, "Details · 2 notes")
        let plain = try row(try page(), "orchestrator")
        XCTAssertEqual(plain.notes, 0)
        XCTAssertEqual(plain.detailsTitle, "Details")
    }

    // MARK: Review of #872 (codex P2s)

    func testARecordedSetUpKeepsItsUndoAfterTheProgramIsRemovedOrMovedInsideAnApp() throws {
        let wired = #"{"mechanism": "path_line", "file": "~/.zprofile", "set_up_at": "2026-12-10T14:00:00Z", "relaunch_required": false}"#
        let json = """
        {"service_running": true, "launchers": [
          {"id": "cursor", "name": "Cursor", "supported": true, "installed": false, "installed_as": null, "running": false,
           "state": "not_installed", "state_text": "Not installed", "relaunch_required": false, "wired": \(wired), "seen_within_7_days": false},
          {"id": "codex_cli", "name": "Codex (terminal)", "supported": true, "installed": true, "installed_as": "inside_app",
           "running": false, "state": "used_through_app", "state_text": "Used through the ChatGPT app", "relaunch_required": false,
           "wired": \(wired), "seen_within_7_days": false}]}
        """
        let p = try page([], json)
        XCTAssertTrue(p.rows.isEmpty)
        for id in ["cursor", "codex_cli"] {
            let line = try XCTUnwrap(p.others.first { $0.id == id }, id)
            XCTAssertEqual(line.actions, [.undo], "\(id): the set up can still be undone (checklist 2.6)")
            XCTAssertEqual(line.details, ["Set up by Tadpole with one line in ~/.zprofile."], id)
        }
        // Without a record there is nothing to undo and nothing to show.
        let plain = try page()
        XCTAssertTrue(plain.others.allSatisfy { $0.actions.isEmpty && $0.details.isEmpty })
    }

    func testAWarningFoldedUnderOtherProgramsMarksTheFoldedLine() throws {
        XCTAssertEqual(try page().othersNotes, 0)
        XCTAssertNil(try page().othersNotesTitle)
        let cursorMissed = LauncherSeen(id: "cursor", name: "Cursor", label: "Not seen in 7 days", detail: Self.missedDetail, isCovered: false)
        let p = try page(Self.seen + [cursorMissed])
        let line = try XCTUnwrap(p.others.first { $0.id == "cursor" })
        XCTAssertTrue(line.warns)
        XCTAssertTrue(line.text.contains("assume it bypasses Tadpole"), "the warning is kept word for word inside")
        XCTAssertEqual(p.othersNotes, 1)
        XCTAssertEqual(p.othersNotesTitle, "1 note")
        let covered = LauncherSeen(id: "cursor", name: "Cursor", label: "Seen using Tadpole", detail: "x", isCovered: true)
        XCTAssertEqual(try page(Self.seen + [covered]).othersNotes, 0, "covered is not a warning")
    }

    func testVoiceOverHearsTheFoldedWarningCount() throws {
        let p = try page()
        XCTAssertEqual(try row(p, "orchestrator").detailsAccessibilityLabel, "Details for Orchestrator")
        XCTAssertEqual(try row(p, "codex_desktop").detailsAccessibilityLabel, "Details for Codex (ChatGPT app), 1 note")
        let json = """
        {"service_running": true, "launchers": [{"id": "codex_desktop", "name": "Codex (ChatGPT app)", "supported": true,
          "installed": true, "installed_as": "app", "running": true, "state": "working", "state_text": "Working",
          "relaunch_required": false, "wired": null, "seen_within_7_days": true,
          "process_reach": {"reach": "mixed", "inspected": 6, "readable": 5, "shim_first": 3, "unreadable": 1},
          "misses_without_observed_creation": true}]}
        """
        XCTAssertEqual(try row(try page([], json), "codex_desktop").detailsAccessibilityLabel, "Details for Codex (ChatGPT app), 2 notes")
    }

    func testAWorkingCopyInsideAnotherAppKeepsItsSentencesUnderOtherPrograms() throws {
        let json = """
        {"service_running": true, "shell_plan_version": 1, "launchers": [{"id": "codex_cli", "name": "Codex (terminal)",
          "supported": true, "installed": true, "installed_as": "inside_app", "running": true, "state": "working",
          "state_text": "Working", "relaunch_required": false, "wired": null, "seen_within_7_days": true,
          "process_reach": {"reach": "mixed", "inspected": 6, "readable": 5, "shim_first": 3, "unreadable": 1}}]}
        """
        let line = try XCTUnwrap(try page([], json).others.first { $0.id == "codex_cli" })
        XCTAssertEqual(line.text, "Working. This copy runs inside another app. Set up that app instead.")
        XCTAssertEqual(line.details.first, LauncherStrings.detailWorking.text, "the working sentence is kept")
        XCTAssertTrue(line.details.contains { $0.contains("3 of 5 of its processes") })
        XCTAssertTrue(line.details.contains("Tadpole saw a worktree creation in the last 7 days."), "the 7-day observation is kept")
        XCTAssertTrue(line.warns, "mixed reach is a warning: the folded line is marked")
        // The usual inside-app copy says only what it is.
        XCTAssertTrue(try page().others.first { $0.id == "codex_cli" }?.details.isEmpty == true)
    }

    func testWhenTheListCannotBeReadTheServicesRowsStayWithoutButtons() {
        let p = LauncherPagePresentation.make(list: nil, seen: Self.seen)
        XCTAssertEqual(Set(p.rows.map(\.id)), ["orchestrator", "claude_cli", "codex_desktop"])
        XCTAssertTrue(p.rows.allSatisfy { $0.primary == nil && $0.detailActions.isEmpty }, "no set up without the program's list")
        XCTAssertEqual(p.rows.first { $0.id == "claude_cli" }?.line, Self.missedDetail, "the bypass warning stays on screen")
        XCTAssertEqual(p.rows.first?.id, "claude_cli", "not covered first")
        XCTAssertTrue(p.others.isEmpty)
        XCTAssertNil(p.serviceLine)
    }

    func testTheServiceBeingDownStaysOnTheList() throws {
        let json = #"{"service_running": false, "launchers": []}"#
        XCTAssertEqual(try page([], json).serviceLine, LauncherStrings.serviceDown.text)
        XCTAssertNil(try page().serviceLine)
    }

    // MARK: Review shells (#807, #868)

    func testReviewShellsIsOfferedOnEveryEligibleRowWhenTheListCarriesTheShellPlan() throws {
        let text = Fixture.text("launchers-list")
            .replacingOccurrences(of: #""schema": 1"#, with: #""schema": 1, "shell_plan_version": 1"#)
        let p = try page(Self.seen, text)
        // A program that needs a step: Review shells… is the step.
        XCTAssertEqual(try row(p, "claude_desktop").primary, .reviewShells)
        XCTAssertEqual(try row(p, "plain_terminal").primary, .reviewShells)
        // Set up and working, or waiting: reviewing is still offered, folded with Undo….
        XCTAssertNil(try row(p, "orchestrator").primary)
        XCTAssertEqual(try row(p, "orchestrator").detailActions, [.reviewShells, .undo])
        XCTAssertEqual(try row(p, "claude_cli").detailActions, [.reviewShells])
        XCTAssertEqual(try row(p, "codex_desktop").primary, .checkAgain)
        XCTAssertEqual(try row(p, "codex_desktop").detailActions, [.reviewShells, .undo])
        XCTAssertTrue(try row(p, "orchestrator").details.contains("Tadpole saw a worktree creation in the last 7 days."))
        // Without the shell plan nothing offers it.
        XCTAssertFalse(try page().rows.contains { $0.primary == .reviewShells || $0.detailActions.contains(.reviewShells) })
    }

    func testTheNewWordsArePlain() {
        for s: LauncherStrings in [.sectionTitle, .aboutPage, .details, .detailsOneNote, .detailsNotes, .labelDetails, .othersTitle,
                                   .othersSummary, .otherNotSupported] {
            XCTAssertFalse(s.text.contains("tadpole "), "\(s)")
            XCTAssertFalse(s.text.lowercased().contains("protected"), "\(s)")
        }
    }
}
