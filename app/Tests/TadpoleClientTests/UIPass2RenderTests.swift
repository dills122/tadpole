import AppKit
import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleApp
@testable import TadpoleCleanup
@testable import TadpoleEnroll
@testable import TadpoleRemove
@testable import TadpoleRepos
@testable import TadpoleSettings
@testable import TadpoleSetup
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleWorktrees

/// UI pass 2 (docs/usability/ui-pass-2/): every window screen drawn offscreen at the default (1100 × 680) and the
/// smallest (860 × 540) window, in light and dark, with the made-up data of `PolishFixtures`. With `TADPOLE_UI_PASS2_DIR`
/// set, each picture is written there as a PNG; without it the same screens are drawn and nothing is written. The
/// window's sidebar and toolbar are AppKit chrome and are not drawn offscreen; the sheets are drawn at their own width
/// by `testSheets` here and by the Setup and About render tests. An offscreen `NSHostingView` exposes no accessibility
/// children (SwiftUI builds that tree only for a live accessibility client), so labels are checked from the sources
/// (`AccessibilitySourceTests`), not here. [unverified] on a real Mac.
@MainActor
final class UIPass2RenderTests: RenderHarness {
    override class var outputVariable: String { "TADPOLE_UI_PASS2_DIR" }
    // A short folder under /tmp, so the Settings picture shows no per-user temporary path (checklist 7.2).
    override class var scratchParent: URL { URL(fileURLWithPath: "/tmp", isDirectory: true) }
    override class var scratchPrefix: String { "tp-pass2-" }
    override class var scratchUnique: String { UUID().uuidString.prefix(6).lowercased() }

    /// Answers the `tadpole launchers` and `tadpole setup` calls from the Setup target's fixture files, in order.
    final class FixtureRunner: SetupRunner, @unchecked Sendable {
        private let lock = NSLock()
        private var answers: [String]
        init(_ fixtures: [String]) { answers = fixtures }
        func run(arguments: [String]) async throws -> SetupRunOutput {
            SetupRunOutput(exitCode: 0, stdout: Self.fixture(next()), stderr: "")
        }

        private func next() -> String {
            lock.withLock { answers.isEmpty ? "launchers-list" : answers.removeFirst() }
        }

        static func fixture(_ name: String) -> String { (try? setupFixture(name)) ?? "" }
    }

    struct NoPicker: FolderPicking { func chooseFolders() -> [String] { [] } }
    struct NoClipboard: ClipboardWriting { func write(_ text: String) {} }

    /// Both window sizes, both appearances.
    func window(_ model: AppModel, _ name: String) {
        windows(model) { "window-\(name)-\($0)" }
    }

    /// A sheet at its own width and fitting height, both appearances, never over the design's 600 pt cap
    /// (docs/design/app-ui.md 4.2). The height is printed: a sheet over 540 pt is taller than the smallest window, and
    /// how AppKit places it then is not checked here. [unverified] on a real Mac
    func sheet<V: View>(_ view: V, _ name: String, width: CGFloat = 520, file: StaticString = #filePath, line: UInt = #line) {
        for dark in [false, true] {
            let size = shoot(view, "sheet-\(name)", dark: dark, width: width)
            XCTAssertLessThanOrEqual(size.height, UISheet<EmptyView>.maxHeight + 1, "\(name) is over the sheet cap", file: file, line: line)
            if !dark { print("UI-PASS-2 sheet \(name): \(Int(size.width)) x \(Int(size.height))") }
        }
    }

    // MARK: Window screens

    func testEveryWindowScreen() async throws {
        let launchers = LaunchersModel(runner: FixtureRunner(["launchers-list"]))
        await launchers.refresh()
        let (model, daemon) = try await started(PolishFixtures.handler(repos: 3, attention: 7, kinds: true), launchers: launchers)
        _ = await model.open(section: .overview)
        window(model, "overview")
        _ = await model.open(section: .attention)
        try await waitFor { model.workspace.settings?.hasLoaded == true }
        window(model, "attention")
        _ = await model.open(section: .launcherCoverage)
        window(model, "launchers")
        _ = await model.open(section: .settings)
        try await waitFor { model.workspace.settings?.hasLoaded == true }
        window(model, "settings")

        let id = PolishFixtures.repoId
        _ = await model.openRepository(id, section: .worktrees)
        try await waitFor { model.workspace.worktrees?.hasLoaded == true }
        let table = try XCTUnwrap(model.workspace.worktrees?.table)
        window(model, "worktrees-table")
        table.selection = table.rows[2].id
        table.showsInspector = true
        window(model, "worktrees-inspector-open")
        table.showsInspector = false
        for dark in [false, true] {
            shoot(WorktreeInspector(row: table.rows[2], onRemove: { _ in }, onForceRemove: { _ in }).frame(width: 320, height: 640),
                  "inspector-branch", dark: dark, size: CGSize(width: 320, height: 640))
            shoot(WorktreeInspector(row: table.rows[5], onRemove: { _ in }, onForceRemove: { _ in }).frame(width: 320, height: 640),
                  "inspector-missing", dark: dark, size: CGSize(width: 320, height: 640))
        }
        table.search = "restage"
        table.toggle(.notCovered)
        window(model, "worktrees-filtered")
        table.search = "no-such-worktree"
        window(model, "worktrees-no-match")
        table.clearFilters()

        _ = await model.openRepository(id, section: .space)
        try await waitFor { model.workspace.space?.hasLoaded == true }
        window(model, "space")
        _ = await model.openRepository(id, section: .cleanup)
        try await waitFor { model.workspace.cleanup?.hasLoaded == true }
        window(model, "cleanup")
        await model.stop()
        daemon.stop()
    }

    /// The first-run window (no repository yet: the empty Overview behind the setup sheet) and the banners that sit
    /// above every screen: the update banner and the service-down banner.
    func testFirstRunAndBanners() async throws {
        let setup = SetupModel(runner: FixtureRunner([]), picker: NoPicker(), clipboard: NoClipboard(),
                               appPath: "/Applications/Tadpole.app", need: .finishUpdating)
        let (empty, d1) = try await started(PolishFixtures.handler(repos: 0, attention: 0), setup: setup)
        _ = await empty.open(section: .overview)
        window(empty, "first-run-empty-update-banner")
        await empty.stop()
        d1.stop()

        let dead = try await serviceDown()
        _ = await dead.open(section: .overview)
        window(dead, "service-down")
        _ = await dead.open(section: .attention)
        window(dead, "service-down-attention")
        await dead.stop()
    }

    // MARK: Sheets

    /// The fixture daemon, but `cleanup.remove` answers as a preview: one worktree would go, one would be skipped.
    static func previewingCleanup() -> TestDaemon.Handler {
        let base = PolishFixtures.handler()
        return { method in
            guard method == "cleanup.remove" else { return base(method) }
            func entry(_ i: Int, _ status: String, _ reason: Any) -> [String: Any] {
                ["worktree_id": "wt_polish\(i)", "path": "/Users/dev/.ao/data/worktrees/tadpole/tadpole-\(100 + i)",
                 "status": status, "reason": reason, "estimated_bytes": 310_000_000,
                 "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
            }
            return .result([
                "dry_run": true, "removed": [entry(7, "removed", NSNull())], "skipped": [entry(15, "skipped", "busy")],
                "failed": [], "combined_estimate_bytes": 310_000_000, "measured_reclaimed_bytes": 0,
            ])
        }
    }

    func testSheets() async throws {
        let (model, daemon) = try await started(Self.previewingCleanup())
        let id = PolishFixtures.repoId
        model.startEnroll()
        sheet(RepoDialogView(model: model.repoDialog), "enroll-path")
        model.repoDialog.cancel()
        await model.requestRepoAction(.pause, repoId: id)
        sheet(RepoDialogView(model: model.repoDialog), "pause")
        model.repoDialog.cancel()
        await model.requestRepoAction(.remove, repoId: id)
        sheet(RepoDialogView(model: model.repoDialog), "remove-from-tadpole")
        model.repoDialog.cancel()
        await model.requestRemoveWorktree(worktreeId: "wt_polish2")
        try await waitFor { model.removeFlow.isOpen }
        sheet(RemoveFlowView(flow: model.removeFlow), "remove-worktree")
        model.removeFlow.normal.cancel()
        await model.requestForceRemove(worktreeId: "wt_polish2")
        try await waitFor { model.removeFlow.force.isOpen }
        sheet(RemoveFlowView(flow: model.removeFlow), "force-remove", width: 560)
        model.removeFlow.force.cancel()
        _ = await model.openRepository(id, section: .cleanup)
        try await waitFor { model.workspace.cleanup?.hasLoaded == true }
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        let ready = try XCTUnwrap(cleanup.presentation.groups.first { $0.group == .readyToRemove }?.rows.first(where: \.selectable))
        cleanup.toggle(ready.id)
        await cleanup.review()
        sheet(CleanupSheetView(model: cleanup), "cleanup-review")
        await model.stop()
        daemon.stop()

        let launchers = LaunchersModel(runner: FixtureRunner(["launchers-list", "launchers-setup-dryrun"]))
        await launchers.refresh()
        await launchers.begin(.setUp, id: "plain_terminal")
        sheet(LauncherSheetView(model: launchers), "launcher-set-up", width: 520)
    }
}
