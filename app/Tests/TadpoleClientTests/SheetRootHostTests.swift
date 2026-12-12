import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleApp
@testable import TadpoleCleanup
@testable import TadpoleEnroll
@testable import TadpoleRemove
@testable import TadpoleSettings
@testable import TadpoleSetup
import TadpoleUI

/// #691, rungs L1 and L3 of #694, for every root `MainWindowView` presents as a sheet: each is hosted the way AppKit
/// hosts it (`HostProbe`: an `NSHostingController` in a never-shown `NSPanel`) and must answer its ideal height, within
/// the 500 pt sheet budget, to zero, 0 × 0, nil and very large proposals; the panel's minimum must be that height; drawn
/// at that minimum in light and dark it is not blank. The roots are listed as values (`SheetRoot`), so a sheet added to
/// the window is one more line here, and a sheet whose content changes (About, #696) is still measured the same way.
/// [unverified] whether SwiftUI's own `.sheet` window sizes from the minimum or the ideal on a real Mac: the owner checks.
@MainActor
final class SheetRootHostTests: XCTestCase {
    private typealias Pass2 = UIPass2RenderTests

    /// One sheet root as the window presents it, built fresh for each appearance.
    struct SheetRoot {
        let name: String
        let width: CGFloat
        let make: @MainActor () -> AnyView
    }

    private var probes: [HostProbe] = []

    override func tearDown() async throws {
        for probe in probes { probe.close() }
        probes = []
    }

    /// Runs the L1 and L3 rules over `roots`.
    private func check(_ roots: [SheetRoot], file: StaticString = #filePath, line: UInt = #line) {
        for root in roots {
            for dark in [false, true] {
                let probe = HostProbe(root.make(), width: root.width, appearance: dark ? .darkAqua : .aqua)
                probes.append(probe)
                let sizes = probe.measure(width: root.width)
                let label = "\(root.name) \(dark ? "dark" : "light")"
                XCTAssertEqual(sizes.ideal.width, root.width, accuracy: 0.5, label, file: file, line: line)
                HostProbe.assertHoldsItsHeight(
                    sizes, budget: UISheet<EmptyView>.maxHeight, atLeast: 100, label, file: file, line: line)
                HostProbe.assertDrawsContent(
                    probe, "sheet-root-\(root.name)-\(dark ? "dark" : "light")", file: file, line: line)
            }
        }
    }

    private func started(_ handler: @escaping TestDaemon.Handler) async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: handler)
        try daemon.start()
        let client = DaemonClient(socketPath: daemon.path,
                                  policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: Pass2.NoLaunchd())
        model.start()
        await Wait.until("fixture connected") { model.repos.hasLoaded && model.status != nil }
        return (model, daemon)
    }

    private static let held = WorkGuard.updateHeldNotice

    /// Enroll, Pause, Remove from Tadpole, Remove worktree (normal and force), Cleanup review and result: the roots that
    /// need the daemon, each in the state the window shows.
    func testEveryDaemonBackedSheetRootHoldsItsHeight() async throws {
        let (model, daemon) = try await started(Pass2.previewingCleanup())
        let id = PolishFixtures.repoId

        model.startEnroll()
        check([SheetRoot(name: "enroll", width: 520) { AnyView(RepoDialogView(model: model.repoDialog)) }])
        model.repoDialog.cancel()
        await model.requestRepoAction(.pause, repoId: id)
        check([SheetRoot(name: "pause", width: 520) { AnyView(RepoDialogView(model: model.repoDialog)) }])
        model.repoDialog.cancel()
        await model.requestRepoAction(.remove, repoId: id)
        check([SheetRoot(name: "remove-from-tadpole", width: 520) { AnyView(RepoDialogView(model: model.repoDialog)) }])
        model.repoDialog.cancel()

        await model.requestRemoveWorktree(worktreeId: "wt_polish2")
        await Wait.until("remove sheet open") { model.removeFlow.isOpen }
        check([
            SheetRoot(name: "remove-worktree", width: 520) { AnyView(RemoveFlowView(flow: model.removeFlow)) },
            SheetRoot(name: "remove-worktree-held", width: 520) {
                AnyView(RemoveFlowView(flow: model.removeFlow).environment(\.sheetNotice, Self.held))
            },
        ])
        model.removeFlow.normal.cancel()
        await model.requestForceRemove(worktreeId: "wt_polish2")
        await Wait.until("force sheet open") { model.removeFlow.force.isOpen }
        check([SheetRoot(name: "force-remove", width: 560) { AnyView(RemoveFlowView(flow: model.removeFlow)) }])
        model.removeFlow.force.cancel()

        _ = await model.openRepository(id, section: .cleanup)
        await Wait.until("cleanup loaded") { model.workspace.cleanup?.hasLoaded == true }
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        let ready = try XCTUnwrap(cleanup.presentation.groups.first { $0.group == .readyToRemove }?.rows.first(where: \.selectable))
        cleanup.toggle(ready.id)
        await cleanup.review()
        check([SheetRoot(name: "cleanup-review", width: 520) { AnyView(CleanupSheetView(model: cleanup)) }])
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("cleanup did not reach its result: \(cleanup.phase)") }
        check([
            SheetRoot(name: "cleanup-result", width: 520) { AnyView(CleanupSheetView(model: cleanup)) },
            SheetRoot(name: "cleanup-result-held", width: 520) {
                AnyView(CleanupSheetView(model: cleanup).environment(\.sheetNotice, Self.held))
            },
        ])
        await model.stop()
        daemon.stop()
    }

    /// Setup, Launchers, About and Finish Updating: the roots that need no daemon.
    func testEveryLocalSheetRootHoldsItsHeight() async {
        let setup = SetupModel(runner: Pass2.FixtureRunner([]), picker: Pass2.NoPicker(), clipboard: Pass2.NoClipboard(),
                               appPath: "/Applications/Tadpole.app", need: .finishUpdating)
        setup.open()
        let launchers = LaunchersModel(runner: Pass2.FixtureRunner(["launchers-list", "launchers-setup-dryrun"]))
        await launchers.refresh()
        await launchers.begin(.setUp, id: "plain_terminal")
        let about = AboutModel(info: {
            AboutInfo(appVersion: "0.1.0-alpha.2", installedVersion: "0.1.0-alpha.2", updatePending: false)
        })
        check([
            SheetRoot(name: "setup", width: 520) { AnyView(SetupSheetView(model: setup)) },
            SheetRoot(name: "setup-held", width: 520) {
                AnyView(SetupSheetView(model: setup).environment(\.sheetNotice, Self.held))
            },
            SheetRoot(name: "launchers", width: 520) { AnyView(LauncherSheetView(model: launchers)) },
            SheetRoot(name: "about", width: AboutSheetView.width) { AnyView(AboutSheetView(model: about)) },
            SheetRoot(name: "finish-updating", width: 520) { AnyView(FinishUpdatingSheetView(model: setup)) },
        ])
    }
}
