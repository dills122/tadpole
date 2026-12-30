import XCTest
@testable import TadpoleSetup

/// Finishing an update (issue #348). `dryrun-upgrade.json` and `run-first.json` are real answers of the command line
/// built from this branch, made in a scratch HOME with made-up paths [measured]: a first run with `--no-service`, then
/// a dry run after the source programs changed.
@MainActor
final class SetupUpdateTests: XCTestCase {
    func make(_ runner: SetupRunner, need: SetupNeed = .notNeeded, checks: Bool = false, app: String? = "/Applications/Tadpole.app")
        -> (SetupModel, FakeClipboard) {
        let clip = FakeClipboard()
        return (SetupModel(runner: runner, picker: FakePicker(), clipboard: clip, appPath: app, need: need, checksForUpdates: checks), clip)
    }

    // MARK: reading the program's answer

    func testARealFirstRunHasTheUpgradeStepsAsNothingToDo() throws {
        let r = try Fixture.report("run-first")
        XCTAssertEqual(r.step("upgrade-prep")?.status, .ok)
        XCTAssertEqual(r.step("upgrade-verify")?.status, .ok)
        XCTAssertFalse(SetupPresentation.upgradePending(r))
    }

    func testARealUpgradeDryRunSaysTheUpgradeIsPending() throws {
        let r = try Fixture.report("dryrun-upgrade")
        XCTAssertEqual(r.step("upgrade-prep")?.status, .wouldDo)
        XCTAssertTrue(SetupPresentation.upgradePending(r))
    }

    func testARefusedUpgradeStillCountsAsPending() {
        let json = #"{"dry_run":true,"outcome":"refused","changed":false,"steps":[{"n":3,"id":"upgrade-prep","status":"refused","detail":"Not a good moment to upgrade: a worktree is being made.","fix":"Let it finish."}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertTrue(SetupPresentation.upgradePending(r))
    }

    func testTheUpgradeStepsGetPlainWordsAndHideWhenThereIsNothingToDo() throws {
        let fresh = SetupPresentation.planRows(try Fixture.report("run-first"))
        XCTAssertFalse(fresh.contains { $0.id.hasPrefix("upgrade-") }, "no upgrade rows on a first install")
        let rows = SetupPresentation.planRows(try Fixture.report("dryrun-upgrade"))
        let prep = try XCTUnwrap(rows.first { $0.id == "upgrade-prep" })
        XCTAssertEqual(prep.title, SetupStrings.stepUpgradePrepTitle.text)
        XCTAssertEqual(prep.state, .willDo)
        XCTAssertNotEqual(prep.title, SetupStrings.unknownStepTitle.text)
        XCTAssertEqual(rows.first { $0.id == "upgrade-verify" }?.title, SetupStrings.stepUpgradeVerifyTitle.text)
    }

    // MARK: the banner

    func testAVersionMismatchShowsTheBannerAtOnceWithoutRunningAnything() {
        let runner = FakeRunner()
        let (m, _) = make(runner, need: .finishUpdating, checks: true)
        XCTAssertTrue(m.updatePending)
        XCTAssertEqual(runner.calls.count, 0)
    }

    func testAnUpdateNeverOpensTheSetupSheetByItself() {
        let (m, _) = make(FakeRunner(), need: .finishUpdating)
        XCTAssertFalse(m.launchOfferDue, "the sheet runs the first-run setup; an update is finished from Terminal for now")
        XCTAssertFalse(m.takeLaunchOffer())
    }

    func testTheLaunchCheckRunsOneReadOnlyDryRunAndShowsTheBannerWhenAnUpgradeIsPending() async {
        let runner = FakeRunner(fixtures: ["dryrun-upgrade"])
        let (m, _) = make(runner, checks: true)
        XCTAssertFalse(m.updatePending)
        await m.checkForUpdate()
        XCTAssertEqual(runner.calls, [["--json", "setup", "--dry-run", "--app", "/Applications/Tadpole.app"]])
        XCTAssertTrue(m.updatePending)
        XCTAssertNil(m.problem, "a launch check never puts an error on screen")
    }

    func testNothingPendingMeansNoBanner() async {
        let (m, _) = make(FakeRunner(fixtures: ["run-first"]), checks: true)
        await m.checkForUpdate()
        XCTAssertFalse(m.updatePending)
    }

    func testAFailedCheckIsQuietAndKeepsNoBanner() async {
        let (m, _) = make(FakeRunner([.failure(.programMissing)]), checks: true)
        await m.checkForUpdate()
        XCTAssertFalse(m.updatePending)
        XCTAssertNil(m.problem)
    }

    func testWithoutPermissionToCheckNothingRuns() async {
        let runner = FakeRunner(fixtures: ["dryrun-upgrade"])
        let (m, _) = make(runner, checks: false)
        await m.checkForUpdate()
        XCTAssertEqual(runner.calls.count, 0)
        XCTAssertFalse(m.updatePending)
    }

    // MARK: the guide

    func testTheCommandIsQuotedForTheShell() {
        XCTAssertEqual(UpdateGuide.command(appPath: "/Applications/Tadpole.app"), "'/Applications/Tadpole.app/Contents/Helpers/tadpole' setup --keep-app")
        XCTAssertEqual(UpdateGuide.command(appPath: "/Users/example/My Apps/Tadpole's.app"),
                       #"'/Users/example/My Apps/Tadpole'\''s.app/Contents/Helpers/tadpole' setup --keep-app"#)
    }

    func testTheGuideOpensCopiesAndClosesAndRunsNothing() {
        let runner = FakeRunner()
        let (m, clip) = make(runner, need: .finishUpdating)
        XCTAssertFalse(m.finishGuideOpen)
        m.openFinishGuide()
        XCTAssertTrue(m.finishGuideOpen)
        XCTAssertEqual(clip.written, [])
        m.copyUpdateCommand()
        XCTAssertEqual(clip.written, ["'/Applications/Tadpole.app/Contents/Helpers/tadpole' setup --keep-app"])
        XCTAssertEqual(m.copyNotice, SetupStrings.copied.text)
        XCTAssertTrue(m.finishGuideSpec.followsTheRules)
        m.closeFinishGuide()
        XCTAssertFalse(m.finishGuideOpen)
        XCTAssertEqual(runner.calls.count, 0, "the app starts nothing: the person runs the line in Terminal")
    }

    func testWithoutAnAppPathThereIsNoCommandToOffer() {
        let (m, clip) = make(FakeRunner(), need: .finishUpdating, app: nil)
        m.copyUpdateCommand()
        XCTAssertEqual(clip.written, [])
    }

    func testTheGuideWordsAreHonestAboutQuittingAndRollingBack() {
        // #909: the line has --keep-app, so the app stays open and nothing has to be reopened.
        XCTAssertTrue(SetupStrings.finishGuideAsks.text.contains("Tadpole stays open"))
        XCTAssertFalse(SetupStrings.finishGuideAsks.text.contains("quit"))
        XCTAssertTrue(SetupStrings.finishGuideBack.text.contains("--rollback"))
        // S147: setup does not put 0.1.0-alpha.1 to alpha.3 back; both sentences say what happens instead.
        for words in [SetupStrings.finishGuideBack, .stepUpgradePrepUndo] {
            XCTAssertTrue(words.text.contains("0.1.0-alpha.3 or earlier"), words.text)
            XCTAssertTrue(words.text.contains("install it again"), words.text)
        }
    }

    // MARK: the setup sheet must not run an upgrade

    func testTheSetupSheetRefusesToRunAnUpgradeBecauseItWouldQuitTheApp() async {
        let runner = FakeRunner(fixtures: ["dryrun-upgrade"])
        let (m, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.screen, .plan)
        XCTAssertFalse(m.canContinue)
        XCTAssertEqual(m.problem, SetupStrings.problemUpdateInTerminal.text)
        await m.next()
        XCTAssertEqual(m.screen, .plan)
        XCTAssertEqual(runner.calls.filter { !$0.contains("--dry-run") }.count, 0)
        XCTAssertTrue(m.updatePending, "and the banner shows so the person can finish it from the guide")
    }
}
