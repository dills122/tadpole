import AppKit
import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolApp
@testable import TreepoolEnroll
@testable import TreepoolWorktrees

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
    private var savedPath: String?
    private var tempRoot: URL?

    override func setUp() async throws {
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
        savedPath = ProcessInfo.processInfo.environment["PATH"]
        setenv("PATH", shim.path + ":/usr/bin:/bin", 1)
    }

    override func tearDown() async throws {
        if let savedPath { setenv("PATH", savedPath, 1) }
        // Only the directory this invocation made: under the temp directory and with its own unique name.
        if let tempRoot,
           tempRoot.deletingLastPathComponent().standardizedFileURL == FileManager.default.temporaryDirectory.standardizedFileURL,
           tempRoot.lastPathComponent.hasPrefix("tadpole-polish-") {
            try? FileManager.default.removeItem(at: tempRoot)
        }
        tempRoot = nil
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
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        let deadline = ContinuousClock.now + .seconds(8)
        while !model.repos.hasLoaded || model.status == nil {
            if ContinuousClock.now > deadline { XCTFail("never loaded"); break }
            try await Task.sleep(for: .milliseconds(5))
        }
        return (model, daemon)
    }

    func waitFor(_ what: String, _ condition: @escaping @MainActor () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(8)
        while !condition() {
            if ContinuousClock.now > deadline { return XCTFail("\(what) never happened") }
            try await Task.sleep(for: .milliseconds(5))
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

    func testPopoverScreens() async throws {
        let (model, daemon) = try await started()
        popover(model, "1-main")
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.selectRepo(id)
        try await waitFor("worktrees") { model.worktrees?.hasLoaded == true }
        popover(model, "2-worktrees")
        // One row open: the details grid and the two buttons.
        let rows = try XCTUnwrap(model.worktrees?.presentation.rows)
        for dark in [false, true] {
            shoot(VStack(alignment: .leading, spacing: 4) {
                WorktreeRowView(row: rows[1], onRemove: { _ in }, onForceRemove: { _ in }, startsExpanded: true)
                WorktreeRowView(row: rows[2], onRemove: { _ in }, onForceRemove: { _ in })
            }.padding(16).frame(width: Self.popoverWidth), "popover-2b-worktree-expanded", dark: dark, width: Self.popoverWidth)
        }
        model.openSpace()
        try await waitFor("space") { model.space?.hasLoaded == true }
        popover(model, "3-space")
        await model.openCleanup()
        popover(model, "4-cleanup")
        model.closeRepo()
        model.showCoverage(true)
        popover(model, "5-coverage")
        model.showCoverage(false)
        await model.openSettings()
        popover(model, "6-settings")
        model.closeSettings()
        await model.requestRemoveWorktree(worktreeId: "wt_polish1")
        try await waitFor("remove review") { model.removeFlow.isOpen }
        popover(model, "7-remove")
        model.removeFlow.normal.cancel()
        model.startEnroll()
        popover(model, "8-enroll")
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }

    func testPopoverEmptyAndServiceDown() async throws {
        let (empty, d1) = try await started(PolishFixtures.handler(repos: 0, attention: 0))
        popover(empty, "9-empty")
        await empty.stop()
        d1.stop()
        let dead = AppModel(
            client: DaemonClient(socketPath: NSTemporaryDirectory() + "tp-none-\(UInt32.random(in: 0..<999_999))/s.sock",
                                 policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))),
            registrar: NoLaunchd())
        dead.start()
        try await Task.sleep(for: .milliseconds(300))
        popover(dead, "10-service-down")
        await dead.stop()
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
