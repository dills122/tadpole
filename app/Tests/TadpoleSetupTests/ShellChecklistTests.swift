import XCTest
import TadpoleTestSupport
@testable import TadpoleSetup

@MainActor
final class ShellChecklistTests: XCTestCase {
    static let token = String(repeating: "d", count: 64)

    static func preview(target: String = "/home/.zprofile", linked: Bool = false) -> SetupRunOutput {
        let text = """
        {"shell_plan_version":1,"dry_run":true,"outcome":"preview",
         "shell_plan":{"fingerprint":"\(token)","relaunch":"Open a new window.",
          "rows":[{"shell":"zsh","file":"/home/.zprofile","line":"export PATH","action":"append",
          "target":"\(target)","is_symlink":\(linked),"scope":"Login zsh","origin":"none","setup":false,"launchers":[]}]}}
        """
        return SetupRunOutput(exitCode: 0, stdout: text, stderr: "")
    }

    func testNewLauncherNeedsSelectionAndDedicatedApprovalOnce() async throws {
        let list = SetupRunOutput(exitCode: 0, stdout: #"{"shell_plan_version":1,"launchers":[]}"#, stderr: "")
        let result = SetupRunOutput(exitCode: 4, stdout: """
        {"dry_run":false,"outcome":"stopped","results":[{"file":"/home/.zprofile","status":"review"}]}
        """, stderr: "")
        let runner = FakeRunner([.success(list), .success(Self.preview()), .success(Self.preview()), .success(result)])
        let launcher = LaunchersModel(runner: runner)
        await launcher.refresh()
        await launcher.begin(.setUp, id: "cursor")
        let model = try XCTUnwrap(launcher.shells)
        XCTAssertTrue(model.selected.isEmpty)
        await model.load(review: true)
        await model.apply()
        XCTAssertEqual(runner.calls.count, 2)
        let row = try XCTUnwrap(model.rows.first)
        model.select(row, enabled: true)
        await model.load(review: true)
        XCTAssertEqual(model.phase, .reviewing)
        XCTAssertEqual(runner.calls.last, ["launchers", "setup", "cursor", "--shell", "zsh", "--json", "--shell-plan", "--dry-run"])
        XCTAssertFalse(model.spec(title: "Test").buttons.contains { $0.answersReturn })
        await model.apply()
        await model.apply()
        XCTAssertEqual(runner.calls.count, 4)
        XCTAssertEqual(runner.calls.last, ["launchers", "setup", "cursor", "--shell", "zsh", "--json", "--apply-shell-plan", Self.token])
        XCTAssertTrue(model.message.contains("/home/.zprofile — review"))
        XCTAssertTrue(launcher.close())
    }

    func testReviewRemainsAvailableForWiredAndWaitingPrograms() throws {
        let text = Fixture.text("launchers-list").replacingOccurrences(of: #""schema": 1"#, with: #""schema": 1, "shell_plan_version": 1"#)
        let list = try JSONDecoder().decode(LauncherList.self, from: Data(text.utf8))
        let rows = LaunchersPresentation.make(list: list, showAll: true).rows
        let wired = try XCTUnwrap(rows.first { $0.id == "orchestrator" })
        XCTAssertEqual(wired.actions, [.reviewShells, .undo])
        XCTAssertTrue(wired.detail.contains("last 7 days"))
        let waiting = try XCTUnwrap(rows.first { $0.id == "claude_cli" })
        XCTAssertEqual(waiting.actions, [.reviewShells])
        XCTAssertTrue(waiting.detail.contains("No worktree creation seen"))
        XCTAssertEqual(rows.first { $0.id == "codex_cli" }?.actions, [])
        XCTAssertEqual(rows.first { $0.id == "cursor" }?.actions, [])
        XCTAssertEqual(rows.first { $0.id == "codex_desktop" }?.actions, [.checkAgain, .reviewShells, .undo])
    }

    func testChangedTargetsAndLinksNeverReachApply() async throws {
        let runner = FakeRunner([.success(Self.preview()), .success(Self.preview(target: "/changed")),
                                 .success(Self.preview(linked: true))])
        let model = ShellChecklist(runner: runner)
        await model.load()
        model.select(try XCTUnwrap(model.rows.first), enabled: true)
        await model.load(review: true)
        XCTAssertEqual(model.phase, .finished)
        await model.apply()
        await model.load()
        model.select(try XCTUnwrap(model.rows.first), enabled: true)
        XCTAssertTrue(model.selected.isEmpty)
        await model.apply()
        XCTAssertTrue(runner.calls.allSatisfy { $0.contains("--dry-run") })
    }

    func testFirstSetupInstallsBeforeAskingForFreshShellConsent() async throws {
        let plan = #"{"shell_plan_version":1,"dry_run":true,"outcome":"would_change","steps":[]}"#
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: plan, stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-default"), stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: "")),
            .success(Self.preview()),
        ])
        let model = SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime)
        model.open()
        model.choices.addPathLine = true
        for _ in 0..<5 { await model.next() }
        XCTAssertTrue(model.supportsShells)
        await model.setUp()
        XCTAssertEqual(model.screen, .result)
        XCTAssertFalse(runner.calls.dropFirst().contains { $0.contains("--add-path-line") })
        await model.reviewShells()
        let shells = try XCTUnwrap(model.shells)
        XCTAssertEqual(shells.phase, .choosing)
        XCTAssertTrue(shells.selected.isEmpty)
        XCTAssertEqual(runner.calls.last, ["setup", "--shells", "all", "--json", "--shell-plan", "--dry-run"])
        XCTAssertTrue(model.close())
        XCTAssertNil(model.shells)
    }

    func testSkippedInstallationStillOffersReviewOfTheSelectedShell() async throws {
        let plan = """
        {"shell_plan_version":1,"dry_run":true,"outcome":"would_change","steps":[],
         "shell_inventory":[{"shell":"zsh","detected":true,"file":"/home/.zprofile","line":"export PATH","action":"append"}]}
        """
        func skipped(dryRun: Bool) -> SetupRunOutput {
            SetupRunOutput(exitCode: 0, stdout: """
            {"dry_run":\(dryRun),"outcome":"skipped","changed":false,"steps":[
              {"n":6,"id":"path-line","status":"skipped","detail":"Left out."}]}
            """, stderr: "")
        }
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: plan, stderr: "")),
            .success(skipped(dryRun: true)), .success(skipped(dryRun: false)), .success(Self.preview()),
        ])
        let model = SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .notNeeded)
        model.open()
        await model.next()
        await model.next()
        model.choices.shellFiles = ["zsh"]
        model.choices.selfTest = false
        for _ in 0..<3 { await model.next() }
        XCTAssertEqual(model.screen, .review)
        XCTAssertTrue(model.canContinue)
        await model.setUp()
        let summary = try XCTUnwrap(model.summary)
        XCTAssertFalse(summary.needsAttention)
        XCTAssertFalse(summary.whatNow.contains(SetupStrings.whatNowNoLine.text))
        XCTAssertEqual(summary.title, "One step left")
        XCTAssertEqual(
            summary.body,
            "Tadpole is installed. The shell files you chose have not been changed yet. Review them to finish. "
                + "Until then, Terminal may still use plain Git.")
        XCTAssertFalse(summary.whatNow.contains(SetupStrings.whatNowTryIt.text))
        XCTAssertEqual(model.spec.title, "One step left")
        XCTAssertEqual(model.spec.buttons.first { $0.answersReturn }?.id, "reviewShells")
        XCTAssertEqual(model.spec.buttons.first { $0.answersEscape }?.id, "done")
        XCTAssertTrue(model.spec.followsTheRules)
        // The footer button opens the review, as the button on the page did.
        model.perform("reviewShells")
        await Wait.until("the shell review opens") {
            model.shells?.phase == .choosing && model.shells?.selected.isEmpty == false
        }
        let shells = try XCTUnwrap(model.shells)
        XCTAssertEqual(shells.phase, .choosing)
        XCTAssertEqual(shells.selected, ["/home/.zprofile"])
        XCTAssertFalse(runner.calls.dropFirst().contains { $0.contains("--self-test") || $0.contains("--add-path-line") })
        XCTAssertEqual(runner.calls.last, ["setup", "--shells", "all", "--json", "--shell-plan", "--dry-run"])
    }

    /// A setup that has been run with the given shell files ticked (none unless named), as a current helper answers it: the PATH line left out.
    private func finishedWithNothingTicked(inventory: String, ticking: [String] = []) async -> SetupModel {
        let plan = """
        {"shell_plan_version":1,"dry_run":true,"outcome":"would_change","steps":[],"shell_inventory":[\(inventory)]}
        """
        func run(dryRun: Bool) -> SetupRunOutput {
            SetupRunOutput(exitCode: 0, stdout: """
            {"dry_run":\(dryRun),"outcome":"done","changed":true,"steps":[
              {"n":6,"id":"path-line","status":"skipped","detail":"Left out."}]}
            """, stderr: "")
        }
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: plan, stderr: "")), .success(run(dryRun: true)),
            .success(run(dryRun: false)),
        ])
        let model = SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime)
        model.open()
        for step in 0..<5 {
            if step == 2 { for shell in ticking { model.choices.shellFiles.insert(shell) } }
            await model.next()
        }
        await model.setUp()
        return model
    }

    func testWithNoShellFileTickedTheResultSaysNoneWasChanged() async throws {
        let model = await finishedWithNothingTicked(inventory: "")
        let summary = try XCTUnwrap(model.summary)
        XCTAssertEqual(summary.title, "Tadpole is installed")
        XCTAssertEqual(
            summary.body,
            "Your shell files were not changed, so Terminal may still use plain Git. "
                + "Use Review shells… if you want Tadpole to add the line.")
        XCTAssertFalse(summary.whatNow.contains(SetupStrings.whatNowTryIt.text))
        XCTAssertEqual(model.spec.buttons.first { $0.answersReturn }?.id, "done")
        XCTAssertTrue(model.spec.buttons.contains { $0.id == "reviewShells" })
        XCTAssertTrue(model.spec.followsTheRules)
    }

    func testAShellThatAlreadyHasTheLineKeepsTheDoneResult() async throws {
        let model = await finishedWithNothingTicked(
            inventory: #"{"shell":"zsh","detected":true,"file":"/home/.zprofile","line":"export PATH","action":"present"}"#)
        let summary = try XCTUnwrap(model.summary)
        XCTAssertEqual(summary.title, SetupStrings.resultDoneTitle.text)
        XCTAssertEqual(summary.body, SetupStrings.resultDoneBody.text)
        XCTAssertTrue(summary.whatNow.contains(SetupStrings.whatNowTryIt.text))
        XCTAssertEqual(model.spec.buttons.first { $0.answersReturn }?.id, "done")
        XCTAssertTrue(model.spec.buttons.contains { $0.id == "reviewShells" })
    }

    /// One shell already runs Tadpole and another waits for its review: nothing may say Terminal is still on plain Git.
    func testAnotherShellWaitingForReviewDoesNotSayTerminalUsesPlainGit() async throws {
        let model = await finishedWithNothingTicked(
            inventory: #"{"shell":"zsh","detected":true,"file":"/home/.zprofile","line":"export PATH","action":"present"},"#
                + #"{"shell":"bash","detected":true,"file":"/home/.bash_profile","line":"export PATH","action":"append"}"#,
            ticking: ["bash"])
        let summary = try XCTUnwrap(model.summary)
        XCTAssertEqual(summary.title, "One step left")
        XCTAssertEqual(
            summary.body,
            "Tadpole is installed. The shell files you chose have not been changed yet. Review them to finish.")
        XCTAssertTrue(summary.whatNow.contains(SetupStrings.whatNowTryIt.text))
        XCTAssertEqual(model.spec.buttons.first { $0.answersReturn }?.id, "reviewShells")
    }

    func testBlockedProfileDoesNotBlockTheOtherSteps() async {
        let blocked = """
        {"shell_plan_version":1,"dry_run":true,"outcome":"refused","steps":[
          {"n":6,"id":"path-line","status":"refused","detail":"Managed file."}]}
        """
        let safe = #"{"shell_plan_version":1,"dry_run":true,"outcome":"would_change","steps":[]}"#
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 4, stdout: blocked, stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: safe, stderr: "")),
        ])
        let model = SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime)
        model.open()
        await model.next()
        XCTAssertTrue(model.canContinue)
        XCTAssertEqual(runner.calls.count, 2)
        XCTAssertTrue(runner.calls.allSatisfy { $0.contains("--dry-run") })
        XCTAssertFalse(runner.calls.last?.contains("--add-path-line") ?? true)
    }

    func testUnknownHelperCannotFallBackToSingleFileApproval() async {
        let list = SetupRunOutput(exitCode: 0, stdout: #"{"shell_plan_version":2,"launchers":[]}"#, stderr: "")
        let runner = FakeRunner([.success(list)])
        let launcher = LaunchersModel(runner: runner)
        await launcher.refresh()
        await launcher.begin(.setUp, id: "cursor")
        await launcher.confirm()
        XCTAssertNil(launcher.shells)
        XCTAssertEqual(runner.calls.count, 1)
    }

    func testClosedChecklistDropsLateAnswer() async {
        let runner = GatedRunner(answer: Self.preview())
        let model = ShellChecklist(runner: runner)
        let loading = Task { await model.load() }
        var entered = runner.enteredStream.makeAsyncIterator()
        _ = await entered.next()
        model.cancel()
        runner.release()
        await loading.value
        XCTAssertTrue(model.rows.isEmpty)
        XCTAssertEqual(model.phase, .finished)
    }
}
