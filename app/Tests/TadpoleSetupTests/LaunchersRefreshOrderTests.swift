import XCTest
@testable import TadpoleSetup

/// Swift audit B1, item E: two list reads overlap (Check Again pressed twice, or a refresh after a confirm); only the
/// newest read may fill the list, set the problem or clear "loading". The runner holds every call until the test answers.
@MainActor
final class LaunchersRefreshOrderTests: XCTestCase {
    private func list(orchestrator state: String) -> Result<SetupRunOutput, SetupRunError> {
        let text = Fixture.text("launchers-list").replacingOccurrences(of: "\"state\": \"working\"", with: "\"state\": \"\(state)\"")
        return .success(SetupRunOutput(exitCode: 0, stdout: text, stderr: ""))
    }

    private func orchestrator(_ m: LaunchersModel) -> LauncherState? {
        m.list?.launchers.first { $0.id == "orchestrator" }?.state
    }

    func testAnOlderListDoesNotReplaceANewerOne() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let older = Task { await model.refresh() }
        await runner.waitForCalls(1)
        let newer = Task { await model.refresh() }
        await runner.waitForCalls(2)

        runner.answer(1, list(orchestrator: "working"))
        await newer.value
        XCTAssertEqual(orchestrator(model), .working)
        runner.answer(0, list(orchestrator: "not_set_up"))
        await older.value
        XCTAssertEqual(orchestrator(model), .working, "the older answer arrived last and must not win")
        XCTAssertFalse(model.isLoading)
    }

    func testAnOlderFailureDoesNotMarkANewerGoodListAsAProblem() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let older = Task { await model.refresh() }
        await runner.waitForCalls(1)
        let newer = Task { await model.refresh() }
        await runner.waitForCalls(2)

        runner.answer(1, list(orchestrator: "working"))
        await newer.value
        runner.answer(0, .failure(.programMissing))
        await older.value
        XCTAssertNil(model.problem, "an older failure is not news once a newer read has answered")
        XCTAssertEqual(orchestrator(model), .working)
    }

    /// The older read finishing first must not clear "loading" while the newer one still runs.
    func testLoadingStaysOnUntilTheNewestReadEnds() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let older = Task { await model.refresh() }
        await runner.waitForCalls(1)
        let newer = Task { await model.refresh() }
        await runner.waitForCalls(2)

        runner.answer(0, list(orchestrator: "not_set_up"))
        await older.value
        XCTAssertTrue(model.isLoading, "the newer read is still running")
        XCTAssertNil(model.list, "the older answer is dropped, not shown")
        runner.answer(1, list(orchestrator: "working"))
        await newer.value
        XCTAssertFalse(model.isLoading)
        XCTAssertEqual(orchestrator(model), .working)
    }
}
