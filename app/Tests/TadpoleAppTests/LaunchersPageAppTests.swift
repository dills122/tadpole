import AppKit
import os
import XCTest
import TadpoleEnroll
import TadpoleSetup
import TadpoleTestSupport
import TadpoleClient
import TadpoleSettings
@testable import TadpoleApp

/// The Launchers page in the window (owner decision 2026-12-15): what the service saw joins each program's row, and
/// every disclosure starts folded each time the page is opened.
@MainActor
final class LaunchersPageAppTests: XCTestCase {
    private struct Probe: ShimProbe {
        let result: ShimState
        let calls = OSAllocatedUnfairLock(initialState: 0)
        var count: Int { calls.withLock { $0 } }

        func check() -> ShimState {
            XCTAssertFalse(Thread.isMainThread)
            calls.withLock { $0 += 1 }
            return result
        }
    }

    @MainActor private final class Screens: ScreenPresence {
        var windowOnScreen: Bool? = false
        var popoverOnScreen = false
        var changed: (@MainActor (Bool) -> Void)?
        func saw(mainWindow: NSWindow) {}
        func saw(popover: NSWindow) {}
        func show(_ visible: Bool) {
            windowOnScreen = visible
            changed?(true)
        }
    }

    func testMountedLaunchersChecksOnShowReturnAndManualRefreshWithoutService() async {
        let probe = Probe(result: .notFound(firstGit: nil))
        var environment = AppEnvironment.testing(client: absentClient("tp-shim-refresh"))
        environment.shimProbe = probe
        let screens = Screens()
        environment.screens = screens
        let model = AppModel(environment: environment)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        screens.show(false)
        let screen = HostProbe(MainSectionContent(model: model), width: 700)
        defer { screen.close() }
        screen.resize(CGSize(width: 700, height: 640))
        func expectChecks(_ count: Int) async {
            screen.settle()
            await Wait.until("shim check \(count)") { probe.count >= count }
            XCTAssertEqual(probe.count, count)
        }
        XCTAssertEqual(probe.count, 0)
        screens.show(true)
        await expectChecks(1)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        screen.settle()
        XCTAssertEqual(probe.count, 1)
        screens.show(false)
        screen.settle()
        await model.refreshAll()
        screen.settle()
        XCTAssertEqual(probe.count, 1, "a hidden refresh must not probe the shim")
        screens.show(true)
        await expectChecks(2)
        let before = model.manualRefreshRevision
        let first = model.beginManualRefresh()
        let joined = model.beginManualRefresh()
        XCTAssertEqual(model.manualRefreshRevision, before + 1, "joining an existing refresh must not start another check")
        await first.value
        await joined.value
        XCTAssertFalse(model.isRefreshing)
        XCTAssertEqual(model.manualRefreshRevision, before + 1, "the change survives a fast disconnected refresh")
        await expectChecks(3)
        XCTAssertTrue(model.navigate(to: .overview))
        screen.settle()
        XCTAssertEqual(probe.count, 3)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        await expectChecks(4)

        // Setup can install the shim without starting the service or hiding the main window.
        model.openSetup()
        screen.settle()
        XCTAssertTrue(model.windowSetupOpen)
        XCTAssertEqual(probe.count, 4)
        XCTAssertTrue(model.setup.close())
        await expectChecks(5)

        model.openSetup()
        screens.show(false)
        screen.settle()
        XCTAssertTrue(model.setup.close())
        screen.settle()
        XCTAssertEqual(probe.count, 5, "dismissing setup while hidden must not start a probe")
        screens.show(true)
        await expectChecks(6)
        XCTAssertNil(model.workspace.settings)
        await model.stop()
    }

    func testLaunchersRechecksWhenSetupFinishesAfterStopWaitingAndDone() async throws {
        let runner = GuardWaitingRunner(), clock = GuardWaitClock()
        let setup = SetupModel(runner: runner, picker: GuardWaitFolders(), clipboard: GuardWaitClipboard(), appPath: nil,
                               need: .firstTime, now: { clock.instant }, waitSleeper: { _ in })
        let probe = Probe(result: .notFound(firstGit: nil))
        var environment = AppEnvironment.testing(client: absentClient("tp-late-shim"), setup: setup)
        environment.shimProbe = probe
        let model = AppModel(environment: environment)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        model.openSetup()
        let screen = HostProbe(MainSectionContent(model: model), width: 700)
        defer { screen.close() }
        screen.resize(CGSize(width: 700, height: 640))
        for _ in 0..<5 { await setup.next() }
        let run = Task { await setup.setUp() }
        await Wait.until("setup helper started") { runner.entered }
        clock.instant = clock.instant.advanced(by: SetupModel.stopWaitingDelay)
        setup.requestStopWaiting()
        setup.confirmStopWaiting()
        await Wait.finishes("Stop waiting releases the app before the helper finishes") { await run.value }
        XCTAssertTrue(setup.hasActiveRun)
        XCTAssertTrue(setup.close())
        screen.settle()
        await Wait.until("Launchers reappears while setup is still running") { probe.count >= 1 }
        XCTAssertEqual(probe.count, 1)

        try runner.finish("run-done")
        await Wait.until("helper finished") { !setup.hasActiveRun }
        screen.settle()
        await Wait.until("late setup completion rechecks the shim") { probe.count >= 2 }
        XCTAssertEqual(probe.count, 2)
        XCTAssertFalse(model.windowSetupOpen)
        await model.stop()
    }

    func testShimChecksOnlyOnArrivalAndRefreshAndRejectsOldAnswers() async throws {
        var load = LauncherShimLoad()
        let initial = LauncherShimLoad.Revision(manualRefresh: 0, setupRunning: false)
        let refreshed = LauncherShimLoad.Revision(manualRefresh: 1, setupRunning: false)
        load.update(visibleRevision: nil)
        XCTAssertNil(load.request)
        load.update(visibleRevision: initial)
        let first = try XCTUnwrap(load.request)
        XCTAssertNil(load.info, "no answer yet is not a missing shim")
        load.update(visibleRevision: initial)
        XCTAssertEqual(load.request, first, "reselecting Launchers does not start another read")

        load.update(visibleRevision: refreshed)
        let second = try XCTUnwrap(load.request)
        XCTAssertNotEqual(second, first)
        load.update(visibleRevision: refreshed)
        XCTAssertEqual(load.request, second, "the end of a manual refresh is not another request")
        let missing = await LauncherShimInfo.read(using: Probe(result: .notFound(firstGit: nil)))
        let installed = await LauncherShimInfo.read(using: Probe(result: .first(dir: "/tools")))
        load.accept(installed, for: second)
        load.accept(missing, for: first)
        XCTAssertEqual(load.info?.detail, installed.detail)

        load.update(visibleRevision: nil)
        XCTAssertNil(load.request)
        load.accept(missing, for: second)
        XCTAssertEqual(load.info?.detail, installed.detail)
        load.update(visibleRevision: refreshed)
        let third = try XCTUnwrap(load.request)
        XCTAssertNotEqual(third, second)
        load.accept(missing, for: third)
        XCTAssertNotNil(load.info?.marker)
    }

    func testDirectLaunchersChecksTheShimWithoutSettingsOrTheService() async throws {
        XCTAssertEqual(MainSection.launcherCoverage.shortcut, "4")
        let cases: [(ShimState, Bool)] = [
            (.first(dir: "/tools"), false),
            (.installed(dir: "/tools"), false),
            (.notFirst(shimDir: "/tools", firstGit: "/other/git"), true),
            (.notFirst(shimDir: "/tools", firstGit: nil), true),
            (.notFirst(shimDir: "/Volumes/Build$Tools/Pat's bin", firstGit: "/usr/bin/git"), true),
            (.notFound(firstGit: nil), true),
        ]
        for (state, warns) in cases {
            var environment = AppEnvironment.testing(client: absentClient("tp-shim"))
            environment.shimProbe = Probe(result: state)
            let model = AppModel(environment: environment)
            XCTAssertTrue(model.navigate(to: .launcherCoverage))
            XCTAssertFalse(model.connection.isConnected)
            XCTAssertEqual(model.attentionGroupCount, 0)
            let page = MainSectionContent(model: model)
            let section = try XCTUnwrap(page.launcherShim)
            let info = await section.read()
            let settings = SettingsPresentation.make(
                app: nil, overrides: [], status: nil, repos: nil, shim: state, serviceDown: true)
            XCTAssertEqual(info.detail, settings.shimText)
            XCTAssertEqual(info.summary, settings.summary(.shim))
            XCTAssertEqual(info.marker, warns ? settings.shimSummary : nil)
            let warning = settings.attention.first { $0.source == .shim }
            XCTAssertEqual(warning != nil, warns)
            XCTAssertEqual(info.copyPath, warning?.actions.first)
            XCTAssertNil(model.workspace.settings)
            XCTAssertTrue(model.navigate(to: .overview))
            XCTAssertNil(page.launcherShim)
            await model.stop()
        }
    }

    func testTheServicesWordsAreMappedOnePerProgram() throws {
        let status: StatusResult = try golden("diagnostics.status")
        let explanation = CoverageExplanation.make(status: status)
        let seen = LauncherSeenMapping.seen(explanation)
        XCTAssertEqual(seen.map(\.id), explanation.launchers.map(\.launcher))
        XCTAssertEqual(seen.map(\.label), explanation.launchers.map(\.label))
        XCTAssertEqual(seen.map(\.detail), explanation.launchers.map(\.detail))
        XCTAssertEqual(seen.map(\.isCovered), explanation.launchers.map(\.isCovered))
        XCTAssertTrue(LauncherSeenMapping.seen(nil).isEmpty, "no answer: nothing is claimed")
    }

    func testOpeningThePageFoldsEveryDisclosureAndStayingKeepsThem() async {
        let model = makeWindowTestModel()
        model.launchers.setDetails("orchestrator", open: true)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        XCTAssertTrue(model.launchers.openDetails.isEmpty, "opened from another screen: folded")
        model.launchers.setDetails("orchestrator", open: true)
        model.navigate(to: .launcherCoverage)
        XCTAssertTrue(model.launchers.detailsOpen("orchestrator"), "selecting the page it is on keeps what was opened")
        model.navigate(to: .settings)
        await model.open(section: .launcherCoverage)
        XCTAssertTrue(model.launchers.openDetails.isEmpty, "opened again: folded, nothing remembered")
        await model.stop()
    }
}
