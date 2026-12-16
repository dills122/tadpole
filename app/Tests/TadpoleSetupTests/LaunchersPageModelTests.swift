import XCTest
@testable import TadpoleSetup

/// The Launchers page's state in its model: which disclosures are open (none, each time the page is shown), and the
/// shell plan version read from the list the program printed (#868). A fake runner: no program is started.
@MainActor
final class LaunchersPageModelTests: XCTestCase {
    private func listOutput(shellPlan: Bool) -> Result<SetupRunOutput, SetupRunError> {
        var text = Fixture.text("launchers-list")
        if shellPlan { text = text.replacingOccurrences(of: #""schema": 1"#, with: #""schema": 1, "shell_plan_version": 1"#) }
        return .success(SetupRunOutput(exitCode: 0, stdout: text, stderr: ""))
    }

    func testEveryDisclosureStartsFoldedAndFoldsAgainWhenThePageIsShown() async {
        let model = LaunchersModel(runner: FakeRunner([listOutput(shellPlan: false), listOutput(shellPlan: false)]))
        await model.refresh()
        XCTAssertTrue(model.openDetails.isEmpty, "nothing is open at first")
        model.setDetails("orchestrator", open: true)
        model.setDetails(LauncherPagePresentation.othersDisclosure, open: true)
        XCTAssertTrue(model.detailsOpen("orchestrator"))
        XCTAssertFalse(model.detailsOpen("claude_desktop"), "one row's details open alone")
        // A refresh keeps what the person opened while looking.
        await model.refresh()
        XCTAssertTrue(model.detailsOpen("orchestrator"))
        model.setDetails("orchestrator", open: false)
        XCTAssertFalse(model.detailsOpen("orchestrator"))
        // Shown again: folded, nothing remembered.
        model.foldDetails()
        XCTAssertTrue(model.openDetails.isEmpty)
    }

    func testTheListsShellPlanVersionReachesTheRowsReviewShells() async throws {
        let model = LaunchersModel(runner: FakeRunner([listOutput(shellPlan: true)]))
        await model.refresh()
        let page = try XCTUnwrap(model.page(seen: []))
        XCTAssertEqual(page.rows.first { $0.id == "claude_desktop" }?.primary, .reviewShells)
        XCTAssertEqual(page.rows.first { $0.id == "orchestrator" }?.detailActions, [.reviewShells, .undo])
    }

    func testWithoutTheShellPlanVersionSetUpStaysTheStep() async throws {
        let model = LaunchersModel(runner: FakeRunner([listOutput(shellPlan: false)]))
        await model.refresh()
        let page = try XCTUnwrap(model.page(seen: []))
        XCTAssertEqual(page.rows.first { $0.id == "claude_desktop" }?.primary, .setUp)
    }

    func testAFailedFirstReadStillShowsWhatTheServiceSaw() async throws {
        let model = LaunchersModel(runner: FakeRunner([.success(SetupRunOutput(exitCode: 1, stdout: "not json", stderr: ""))]))
        await model.refresh()
        XCTAssertNotNil(model.problem, "the read error is said")
        XCTAssertNil(model.list)
        let page = try XCTUnwrap(model.page(seen: LauncherPagePresentationTests.seen))
        XCTAssertEqual(page.rows.count, 3)
        XCTAssertTrue(page.rows.allSatisfy { $0.primary == nil })
        XCTAssertNil(model.page(seen: []), "nothing seen and nothing read: the error alone")
    }

    func testNoPageBeforeTheListIsRead() {
        XCTAssertNil(LaunchersModel(runner: FakeRunner([])).page(seen: []))
    }
}
