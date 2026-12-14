import AppKit
import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleApp
@testable import TadpoleEnroll
@testable import TadpoleRepos
@testable import TadpoleRemove
import TadpoleSettings
@testable import TadpoleCleanup
import TadpoleUI
@testable import TadpoleWorktrees

/// UI-POLISH-1 harness: every popover screen and every window section, drawn offscreen at the
/// real sizes in light and dark, with realistic data from `PolishFixtures`.
///
/// With `TREEPOOL_POLISH_DIR` set, each picture is written there as a PNG (that is how the
/// before and after pictures under docs/usability/ui-polish-1/ were made). Without it the same
/// layouts are drawn and the assertions run, and nothing is written. Offscreen drawing does not
/// paint the window's sidebar, toolbar or the system popover frame (they are AppKit chrome that
/// needs a real screen), so those are not in the pictures. [unverified on a real Mac]
@MainActor
final class UIPolishRenderTests: XCTestCase {
    static let popoverWidth: CGFloat = 360

    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws {}
        func unregister() throws {}
    }

    @MainActor final class NoActivation: ActivationControlling {
        func setRegular() {}
        func setAccessory() {}
        func activate() {}
    }

    /// The real popover has an "Open Tadpole" button because the app installs a window lifecycle.
    let lifecycle = WindowLifecycle(activation: NoActivation())

    /// A shim directory first on PATH, so the Git shim line shows a shim that is first and the output
    /// never depends on the machine's own PATH. It lives in a temporary root unique to this test
    /// invocation, which is the only thing teardown removes (concurrent runs from other worktrees
    /// and anything else in the temp directory are untouched).
    private var shimProbe: PathShimProbe?
    private var tempRoot: URL?
    /// Windows made for drawing stay alive until the test ends: an AppKit table view released in an
    /// autorelease pool after its window is gone crashed the test (EXC_BAD_ACCESS in objc_release).
    private var windows: [NSWindow] = []

    override func setUp() async throws {
        // The table remembers its sort in UserDefaults; start every drawing from the default.
        UserDefaults.standard.removeObject(forKey: "tadpole.worktrees.sort")
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("tadpole-polish-\(UUID().uuidString)", isDirectory: true)
        let shim = root.appendingPathComponent("shimbin", isDirectory: true)
        try FileManager.default.createDirectory(
            at: root, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        try FileManager.default.createDirectory(at: shim, withIntermediateDirectories: false)
        FileManager.default.createFile(atPath: shim.appendingPathComponent("git").path, contents: Data("#!/bin/sh\n".utf8),
                                       attributes: [.posixPermissions: 0o755])
        FileManager.default.createFile(atPath: shim.appendingPathComponent("git-shim.conf").path, contents: Data())
        tempRoot = root
        // The probe is given this PATH; the process's own PATH is never changed (#465 F3).
        shimProbe = PathShimProbe(path: shim.path + ":/usr/bin:/bin")
    }

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: "tadpole.worktrees.sort")
        for w in windows { w.contentView = nil; w.orderOut(nil) }
        windows = []
        // Only the directory this invocation made: under the temp directory and with its own unique name.
        if let tempRoot,
           tempRoot.deletingLastPathComponent().standardizedFileURL == FileManager.default.temporaryDirectory.standardizedFileURL,
           tempRoot.lastPathComponent.hasPrefix("tadpole-polish-") {
            try? FileManager.default.removeItem(at: tempRoot)
        }
        tempRoot = nil
    }

    /// #465 F3: the shim directory is given to the Settings probe, not put on the PATH of the whole test process, where
    /// every other test running in it (and every child it starts) would see it.
    func testTheProcessPathNeverHoldsTheShimDirectory() throws {
        let path = ProcessInfo.processInfo.environment["PATH"] ?? ""
        XCTAssertFalse(path.contains("tadpole-polish-"), path)
        guard case .first = try XCTUnwrap(shimProbe).check() else { return XCTFail("the probe is not given the shim directory") }
    }

    static var outDir: URL? {
        ProcessInfo.processInfo.environment["TREEPOOL_POLISH_DIR"].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    func started(_ handler: TestDaemon.Handler? = nil) async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: handler ?? PolishFixtures.handler())
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd(), shimProbe: shimProbe)
        model.start()
        try await waitFor("the model's first load") { model.repos.hasLoaded && model.status != nil }
        return (model, daemon)
    }

    /// Waits until `condition` is true, and wakes only when something it reads changes: the
    /// models are `@Observable`, so each change they make is the signal. No clock and no polling
    /// (checklist 3.4, #562). The test keeps every window it drew alive, so each poll step of the
    /// old 8 s wall-clock wait redrew all of them and took seconds under load; waiting on the
    /// change itself makes a slow machine slow, never wrong. `condition` must read only
    /// observable state, or this would wait for a change that never comes.
    func waitFor(_ what: String, _ condition: @escaping @MainActor () -> Bool) async throws {
        while !condition() {
            await withCheckedContinuation { (changed: CheckedContinuation<Void, Never>) in
                withObservationTracking { _ = condition() } onChange: { changed.resume() }
            }
        }
    }

    // MARK: Drawing

    struct Shot {
        let size: CGSize
        let image: NSBitmapImageRep?
        let host: NSHostingView<AnyView>
    }

    /// Lays `view` out the way the system would host it: a fixed size for the window, the fitting
    /// size at a fixed width for the popover.
    @discardableResult
    func shoot<V: View>(_ view: V, _ name: String, dark: Bool, size: CGSize? = nil, width: CGFloat? = nil,
                        scale: CGFloat = 2) -> Shot {
        // An opaque backdrop: the popover's material and the window's own background are not drawn
        // offscreen, and a transparent picture hides light text on a light viewer.
        let backdrop = dark ? Color(white: 0.12) : Color(white: 0.96)
        let host = NSHostingView(rootView: AnyView(
            view.environment(\.colorScheme, dark ? .dark : .light).background(backdrop)))
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: width ?? size?.width ?? 400, height: size?.height ?? 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        windows.append(window)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        let finalSize: CGSize
        if let size {
            finalSize = size
        } else {
            let fit = host.fittingSize
            finalSize = CGSize(width: width ?? fit.width, height: fit.height)
        }
        window.setContentSize(finalSize)
        host.frame = CGRect(origin: .zero, size: finalSize)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        var out: NSBitmapImageRep?
        if let dir = Self.outDir {
            let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(finalSize.width * scale), pixelsHigh: Int(finalSize.height * scale),
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
            rep.size = finalSize
            host.cacheDisplay(in: host.bounds, to: rep)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let file = dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png")
            try? rep.representation(using: .png, properties: [:])?.write(to: file)
            out = rep
        }
        return Shot(size: finalSize, image: out, host: host)
    }

    func popover(_ model: AppModel, _ name: String) {
        for dark in [false, true] { shoot(MenuBarContentView(model: model).environment(\.windowLifecycle, lifecycle), "popover-\(name)", dark: dark, width: Self.popoverWidth) }
    }

    func window(_ model: AppModel, _ name: String) {
        for size in [CGSize(width: 1100, height: 680), CGSize(width: 860, height: 540)] {
            for dark in [false, true] {
                shoot(MainWindowView(model: model).environment(\.windowLifecycle, lifecycle), "window-\(Int(size.width))-\(name)", dark: dark, size: size, scale: 1)
            }
        }
    }

    // MARK: Screens

    func testPopoverSummaries() async throws {
        // The owner's case: one repository, an attention card.
        let (one, d1) = try await started()
        popover(one, "1-main")
        await one.stop()
        d1.stop()
        // Three kinds of attention, three repositories.
        let (kinds, d2) = try await started(PolishFixtures.handler(repos: 3, attention: 7, kinds: true))
        popover(kinds, "2-three-kinds")
        await kinds.stop()
        d2.stop()
        // Many repositories without and with the card: the cap and the "more" row.
        let (many, d3) = try await started(PolishFixtures.handler(repos: 8, attention: 0))
        popover(many, "3-many-no-card")
        await many.stop()
        d3.stop()
        let (cardMany, d4) = try await started(PolishFixtures.handler(repos: 8, attention: 4))
        popover(cardMany, "4-many-with-card")
        await cardMany.stop()
        d4.stop()
        let (paused, d5) = try await started(PolishFixtures.handler(repos: 2, attention: 0, paused: true))
        popover(paused, "5-paused")
        await paused.stop()
        d5.stop()
    }

    func testPopoverEmptyAndServiceDown() async throws {
        let (empty, d1) = try await started(PolishFixtures.handler(repos: 0, attention: 0))
        popover(empty, "6-empty")
        await empty.stop()
        d1.stop()
        let dead = AppModel(
            client: DaemonClient(socketPath: NSTemporaryDirectory() + "tp-none-\(UInt32.random(in: 0..<999_999))/s.sock",
                                 policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))),
            registrar: NoLaunchd(), shimProbe: shimProbe)
        dead.start()
        try await waitFor("the first connection attempt to fail") {
            if case .daemonDown = dead.connection { return true }
            return false
        }
        popover(dead, "7-service-down")
        await dead.stop()
    }

    /// Issue #224: the popover's readability pictures (docs/usability/popover-readability/). Each
    /// state at a normal screen and at the shortest real one named there (a 13-inch at "Larger
    /// Text", 1024 × 640 pt, about 556 pt usable under the menu bar and the Dock [inferred]). The
    /// popover is 360 wide on every screen, so height is the only size that changes.
    func testPopoverReadabilityPictures() async throws {
        let screens: [(String, CGFloat)] = [("default", 900), ("smallest", 556)]
        func draw(_ model: AppModel, _ name: String, screens: [(String, CGFloat)]) {
            for (size, height) in screens {
                for dark in [false, true] {
                    shoot(MenuBarContentView(model: model, usableScreenHeight: height).environment(\.windowLifecycle, lifecycle),
                          "popover-\(name)-\(size)", dark: dark, width: Self.popoverWidth)
                }
            }
        }
        let cases: [(String, TestDaemon.Handler)] = [
            ("1-one-repo-card", PolishFixtures.handler()),
            ("2-three-kinds", PolishFixtures.handler(repos: 3, attention: 7, kinds: true)),
            ("3-many-with-card", PolishFixtures.handler(repos: 8, attention: 4)),
            ("4-long-names-paused", PolishFixtures.handler(repos: 2, attention: 0, paused: true, names: PolishFixtures.longRepoNames)),
            ("5-empty", PolishFixtures.handler(repos: 0, attention: 0)),
        ]
        for (name, handler) in cases {
            let (model, daemon) = try await started(handler)
            draw(model, name, screens: name == "5-empty" ? [screens[0]] : screens)
            await model.stop()
            daemon.stop()
        }
        let dead = AppModel(
            client: DaemonClient(socketPath: NSTemporaryDirectory() + "tp-none-\(UInt32.random(in: 0..<999_999))/s.sock",
                                 policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))),
            registrar: NoLaunchd(), shimProbe: shimProbe)
        dead.start()
        try await waitFor("the first connection attempt to fail") {
            if case .daemonDown = dead.connection { return true }
            return false
        }
        draw(dead, "6-service-down", screens: [screens[0]])
        await dead.stop()
    }

    /// UI-7: every sheet in its main states, at the sheet's own width.
    func testSheetStates() async throws {
        let (model, daemon) = try await started()
        func sheet<V: View>(_ name: String, width: CGFloat = 520, _ view: V) {
            for dark in [false, true] { shoot(view, "sheet-\(name)", dark: dark, width: width, scale: 2) }
        }
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.startEnroll()
        sheet("enroll-path", RepoDialogView(model: model.repoDialog))
        model.repoDialog.cancel()
        await model.requestRepoAction(.pause, repoId: id)
        sheet("pause-review", RepoDialogView(model: model.repoDialog))
        model.repoDialog.cancel()
        await model.requestRepoAction(.remove, repoId: id)
        sheet("remove-from-tadpole", RepoDialogView(model: model.repoDialog))
        model.repoDialog.cancel()
        await model.requestRemoveWorktree(worktreeId: "wt_polish1")
        try await waitFor("remove review") { model.removeFlow.isOpen }
        sheet("remove-worktree", RemoveFlowView(flow: model.removeFlow))
        model.removeFlow.normal.cancel()
        await model.requestForceRemove(worktreeId: "wt_polish1")
        try await waitFor("force review") { model.removeFlow.force.isOpen }
        sheet("force-untyped", width: 560, RemoveFlowView(flow: model.removeFlow))
        if case .reviewing(let review) = model.removeFlow.force.phase {
            model.removeFlow.force.typed = review.path
            sheet("force-typed", width: 560, RemoveFlowView(flow: model.removeFlow))
        }
        model.removeFlow.force.cancel()
        _ = await model.openRepository(id, section: .cleanup)
        try await waitFor("cleanup loaded") { model.workspace.cleanup?.hasLoaded == true }
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        if let ready = cleanup.presentation.groups.first(where: { $0.group == .readyToRemove })?.rows.first(where: \.selectable) {
            cleanup.toggle(ready.id)
            await cleanup.review()
            sheet("cleanup-review", CleanupSheetView(model: cleanup))
            // The fixture daemon answers every removal as a real one, so the result is drawn from values.
            let lists = CleanupResultLists(
                summary: "Removed 2 worktrees, skipped 1, failed 1. Estimated before: about 358.0 MB. Measured after: 341.2 MB less disk used (change in free space).",
                removed: [.init(id: "a", text: "/Users/dev/code/tadpole-worktrees/restage-doc-7"), .init(id: "b", text: "/Users/dev/code/tadpole-worktrees/app-wire-2-15")],
                skipped: [.init(id: "c", text: "/Users/dev/code/tadpole-worktrees/index-refresh: skipped. A program is using it.")],
                failed: [.init(id: "d", text: "/Users/dev/code/tadpole-worktrees/old-spike: failed. Git refused to remove it.")])
            sheet("cleanup-result", UISheet(CleanupSheet.spec(phase: .finished(.done(lists.summary))), perform: { _ in }) {
                CleanupResultView(lists: lists)
            })
        }
        await model.stop()
        daemon.stop()
    }

    /// UI-3: the Overview as cards grouped by disk, in each state.
    func presentation(_ json: [String: Any], attention: [AttentionItem] = []) throws -> ReposPresentation {
        let data = try JSONSerialization.data(withJSONObject: json)
        return .make(list: try TadpoleCoding.makeDecoder().decode(ReposListResult.self, from: data), attention: attention)
    }

    func testOverviewStates() async throws {
        let (model, daemon) = try await started(PolishFixtures.handler(repos: 4, attention: 4, paused: true))
        _ = await model.open(section: .overview)
        window(model, "overview-cards")
        await model.stop()
        daemon.stop()
        let wide: CGFloat = 720
        let shapes: [(String, AnyView)] = [
            ("overview-one", AnyView(ReposListView(presentation: try presentation(PolishFixtures.repos()), onSelect: { _ in }, onRowAction: { _, _ in }))),
            ("overview-two-disks", AnyView(ReposListView(presentation: try presentation(PolishFixtures.repos(repos: 4, paused: true, fast: true)), onSelect: { _ in }, onRowAction: { _, _ in }))),
            ("overview-offline", AnyView(ReposListView(presentation: try presentation(PolishFixtures.repos(repos: 4, fast: false)), onSelect: { _ in }, onRowAction: { _, _ in }))),
            ("overview-empty", AnyView(ReposListView(presentation: .empty, onEnroll: {}))),
            ("overview-loading", AnyView(ReposListView(presentation: .empty, hasLoaded: false))),
            ("overview-error", AnyView(ReposListView(presentation: try presentation(PolishFixtures.repos()), loadError: "the service did not answer", onSelect: { _ in }))),
        ]
        for (name, view) in shapes {
            for dark in [false, true] {
                shoot(view.padding(20).frame(width: wide), "state-\(name)", dark: dark, width: wide, scale: 1)
            }
        }
    }

    /// UI-4: the worktrees table, its inspector, a search and a filter chip, at the two window sizes.
    func testWorktreesTableStates() async throws {
        let (model, daemon) = try await started()
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        _ = await model.openRepository(id, section: .worktrees)
        try await waitFor("worktrees loaded") { model.workspace.worktrees?.hasLoaded == true }
        let table = try XCTUnwrap(model.workspace.worktrees?.table)
        window(model, "table-default")
        table.selection = table.rows[2].id
        table.showsInspector = true
        window(model, "table-inspector")
        table.showsInspector = false
        // The inspector's own content (the offscreen window cannot draw the inspector column).
        for (name, index) in [("inspector-branch", 2), ("inspector-detached", 6), ("inspector-missing", 5)] {
            for dark in [false, true] {
                shoot(WorktreeInspector(row: table.rows[index], onRemove: { _ in }, onForceRemove: { _ in })
                        .frame(width: 320, height: 640), "window-\(name)", dark: dark, size: CGSize(width: 320, height: 640), scale: 1)
            }
        }
        table.search = "restage"
        table.toggle(.notCovered)
        window(model, "table-filtered")
        table.clearFilters()
        table.sortBy(.space)
        table.sortBy(.space)
        window(model, "table-space-sorted")
        await model.stop()
        daemon.stop()
    }

    func testWindowSections() async throws {
        let (model, daemon) = try await started()
        for section in [MainSection.overview, .launcherCoverage, .attention] {
            _ = await model.open(section: section)
            window(model, section.rawValue)
        }
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        for section in [MainSection.worktrees, .space, .cleanup] {
            _ = await model.openRepository(id, section: section)
            try await waitFor("\(section) loaded") {
                switch section {
                case .space: return model.workspace.space?.hasLoaded == true
                case .cleanup: return model.workspace.cleanup?.hasLoaded == true
                default: return model.workspace.worktrees?.hasLoaded == true
                }
            }
            window(model, section.rawValue)
        }
        _ = await model.open(section: .settings)
        window(model, "settings")
        await model.stop()
        daemon.stop()
    }
}
