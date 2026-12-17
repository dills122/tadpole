import AppKit
import SwiftUI
import XCTest
import TadpoleClient
@testable import TadpoleApp
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport

/// The offscreen drawing the "draw every screen" passes share (`UIPolishRenderTests`, `UIPass2RenderTests`): a model
/// on the golden-serving `TestDaemon`, a scratch Git shim given to the Settings probe, and a `shoot` that lays a view out
/// the way the system would host it and writes the picture when the pass's folder variable is set. Without the variable
/// the same layouts are drawn and the assertions run, and nothing is written. The window's sidebar, toolbar and the
/// system popover frame are AppKit chrome that needs a real screen, so they are not in the pictures. [unverified] on a
/// real Mac.
///
/// A pass subclasses this and sets the `class var`s below; it has no tests of its own.
@MainActor
class RenderHarness: XCTestCase {
    /// The environment variable that names the folder the pictures go to.
    class var outputVariable: String { "TADPOLE_RENDER_HARNESS_DIR" }
    /// The folder the scratch shim root is made in, and the start of its name (teardown removes only such a folder).
    class var scratchParent: URL { FileManager.default.temporaryDirectory }
    class var scratchPrefix: String { "tadpole-render-" }
    /// The rest of the scratch folder's name.
    class var scratchUnique: String { UUID().uuidString }
    /// The opaque backdrop in light mode: the popover's material and the window's own background are not drawn
    /// offscreen, and a transparent picture hides light text on a light viewer.
    class var lightBackdrop: Color { .white }
    /// The window width `shoot` starts from when it is given neither a size nor a width.
    class var defaultWidth: CGFloat { 520 }

    static let windowSizes = [CGSize(width: 1100, height: 680), CGSize(width: 860, height: 540)]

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

    /// The real popover and window have an "Open Tadpole" button because the app installs a window lifecycle.
    let lifecycle = WindowLifecycle(activation: NoActivation())

    /// A shim directory first on the probe's PATH, so the Git shim line shows a shim that is first and the output never
    /// depends on the machine's own PATH. The probe is given this PATH; the process's own PATH is never changed (#465 F3).
    var shimProbe: PathShimProbe?
    private var tempRoot: URL?
    /// Windows made for drawing stay alive until the test ends: an AppKit table view released in an autorelease pool
    /// after its window is gone crashed the test (EXC_BAD_ACCESS in objc_release).
    private var windows: [NSWindow] = []

    override func setUp() async throws {
        // The table remembers its sort in UserDefaults; start every drawing from the default.
        UserDefaults.standard.removeObject(forKey: "tadpole.worktrees.sort")
        let root = Self.scratchParent.appendingPathComponent(Self.scratchPrefix + Self.scratchUnique, isDirectory: true)
        let shim = root.appendingPathComponent("shimbin", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        try FileManager.default.createDirectory(at: shim, withIntermediateDirectories: false)
        FileManager.default.createFile(atPath: shim.appendingPathComponent("git").path, contents: Data("#!/bin/sh\n".utf8),
                                       attributes: [.posixPermissions: 0o755])
        FileManager.default.createFile(atPath: shim.appendingPathComponent("git-shim.conf").path, contents: Data())
        tempRoot = root
        shimProbe = PathShimProbe(path: shim.path + ":/usr/bin:/bin")
    }

    override func tearDown() async throws {
        UserDefaults.standard.removeObject(forKey: "tadpole.worktrees.sort")
        for w in windows { w.contentView = nil; w.orderOut(nil) }
        windows = []
        // Only the folder this invocation made: directly in the scratch parent and with this pass's own prefix.
        if let tempRoot,
           tempRoot.deletingLastPathComponent().standardizedFileURL.path == Self.scratchParent.standardizedFileURL.path,
           tempRoot.lastPathComponent.hasPrefix(Self.scratchPrefix) {
            try? FileManager.default.removeItem(at: tempRoot)
        }
        tempRoot = nil
    }

    // MARK: Models

    /// A model on a fixture daemon, once its first load (the repository list and the status) is in.
    func started(_ handler: TestDaemon.Handler? = nil, setup: SetupModel = .unavailable,
                 launchers: LaunchersModel = .unavailable) async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: handler ?? PolishFixtures.handler())
        try daemon.start()
        let model = AppModel(client: fastClient(daemon.path), registrar: NoLaunchd(), setup: setup, launchers: launchers,
                             shimProbe: shimProbe)
        model.start()
        try await waitFor("the model's first load") { model.repos.hasLoaded && model.status != nil }
        return (model, daemon)
    }

    /// A model whose service is not there, once its first connection attempt has failed.
    func serviceDown() async throws -> AppModel {
        let dead = AppModel(client: absentClient("tp-none"), registrar: NoLaunchd(), shimProbe: shimProbe)
        dead.start()
        try await waitFor("the first connection attempt to fail") {
            if case .daemonDown = dead.connection { return true }
            return false
        }
        return dead
    }

    /// Waits until `condition` is true, and wakes only when something it reads changes: the models are `@Observable`,
    /// so each change they make is the signal. No clock and no polling (checklist 3.4, #562). The test keeps every
    /// window it drew alive, so each poll step of a wall-clock wait would redraw all of them and take seconds under
    /// load; waiting on the change itself makes a slow machine slow, never wrong. `condition` must read only
    /// observable state, or this would wait for a change that never comes.
    func waitFor(_ what: String = "", _ condition: @escaping @MainActor () -> Bool) async throws {
        while !condition() {
            await withCheckedContinuation { (changed: CheckedContinuation<Void, Never>) in
                withObservationTracking { _ = condition() } onChange: { changed.resume() }
            }
        }
    }

    // MARK: Drawing

    /// Lays `view` out the way the system would host it, a fixed size for a window or the fitting height at a fixed
    /// width for a popover or sheet, and writes `<name>-light.png` or `<name>-dark.png` when the output folder is set.
    /// `scale` defaults to 2 for a fitted view and 1 for a fixed size. Returns the size drawn.
    @discardableResult
    func shoot<V: View>(_ view: V, _ name: String, dark: Bool, size: CGSize? = nil, width: CGFloat? = nil,
                        scale: CGFloat? = nil) -> CGSize {
        let backdrop = dark ? Color(white: 0.12) : Self.lightBackdrop
        let host = NSHostingView(rootView: AnyView(view.environment(\.colorScheme, dark ? .dark : .light).background(backdrop)))
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: width ?? size?.width ?? Self.defaultWidth, height: size?.height ?? 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        windows.append(window)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        let finalSize = size ?? CGSize(width: width ?? host.fittingSize.width, height: host.fittingSize.height)
        window.setContentSize(finalSize)
        host.frame = CGRect(origin: .zero, size: finalSize)
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        if EvidencePNG.directory(Self.outputVariable) != nil {
            let scale = scale ?? (size == nil ? 2 : 1)
            let rep = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(finalSize.width * scale), pixelsHigh: Int(finalSize.height * scale),
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
            rep.size = finalSize
            host.cacheDisplay(in: host.bounds, to: rep)
            try? EvidencePNG.write(rep, "\(name)-\(dark ? "dark" : "light")", to: Self.outputVariable)
        }
        return finalSize
    }

    /// The main window at both window sizes in both appearances; `name` gives each picture's name from the width.
    func windows(_ model: AppModel, _ name: (Int) -> String) {
        for size in Self.windowSizes {
            for dark in [false, true] {
                shoot(MainWindowView(model: model).environment(\.windowLifecycle, lifecycle), name(Int(size.width)), dark: dark, size: size)
            }
        }
    }
}
