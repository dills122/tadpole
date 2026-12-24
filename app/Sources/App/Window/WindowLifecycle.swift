import AppKit
import SwiftUI
import TadpoleClient

/// One line of the window log (#959), so a Dock icon that stayed can be explained afterwards: fixed words and a count,
/// never a window title, a path or a name.
enum WindowLogEntry {
    case counted(open: Int)
    case closed(wasCounted: Bool, open: Int)
    case policy(regular: Bool, accepted: Bool)

    var text: String {
        switch self {
        case .counted(let open): "counted a window, open \(open)"
        case .closed(let wasCounted, let open): "closed \(wasCounted ? "a counted" : "an uncounted") window, open \(open)"
        case .policy(let regular, let accepted):
            "activation policy \(regular ? "regular" : "accessory") \(accepted ? "accepted" : "refused")"
        }
    }

    func write() {
        let entry = self
        AppLog.window.notice("Window: \(entry.text, privacy: .public)")
    }
}

/// The three things the app does to its own activation. The real one talks to `NSApplication`;
/// tests use a fake, because a test must never change the Dock icon of the machine it runs on.
@MainActor
public protocol ActivationControlling: AnyObject {
    /// Dock icon and menu bar of a normal app (while a Tadpole window is open).
    func setRegular()
    /// Menu bar icon only (no Dock icon, no app menu).
    func setAccessory()
    func activate()
}

@MainActor
public final class NSAppActivation: ActivationControlling {
    public init() {}
    public func setRegular() { apply(.regular) }
    public func setAccessory() { apply(.accessory) }
    public func activate() { NSApplication.shared.activate() }

    private func apply(_ policy: NSApplication.ActivationPolicy) {
        let accepted = NSApplication.shared.setActivationPolicy(policy)
        WindowLogEntry.policy(regular: policy == .regular, accepted: accepted).write()
    }
}

/// The main window's life as seen by the menu bar app (docs/design/app-ui.md 4.11, owner
/// decision section 6 item 1): the Dock icon exists only while a Tadpole window is open.
///
/// Everything here is [unverified] on a real Mac: no worker can click or screenshot. The
/// order of events is tested with a fake `ActivationControlling`; whether macOS 26 really
/// shows and hides the Dock icon and opens the window is for docs/usability/ui-1-click-check.md.
@MainActor
public final class WindowLifecycle {
    private let activation: ActivationControlling
    private let launchGrace: Duration
    private let now: @MainActor () -> ContinuousClock.Instant
    private let startedAt: ContinuousClock.Instant
    private let visibilityChanged: @MainActor (Bool) -> Void
    private let windowSeen: @MainActor (NSWindow) -> Void
    private var requested = false
    private var open: Set<ObjectIdentifier> = []
    /// `present` showed the window and AppKit has not told this object about any window since: the one that closes next
    /// is that window, though it was never counted (swift-audit B3, O).
    private var shownByPresent = false
    /// The last value given to `visibilityChanged`; nil before the first.
    private var reportedVisible: Bool?

    public init(
        activation: ActivationControlling, launchGrace: Duration = .seconds(2),
        now: @escaping @MainActor () -> ContinuousClock.Instant = { .now },
        visibilityChanged: @escaping @MainActor (Bool) -> Void = { _ in },
        windowSeen: @escaping @MainActor (NSWindow) -> Void = { _ in }
    ) {
        self.activation = activation
        self.launchGrace = launchGrace
        self.now = now
        self.startedAt = now()
        self.visibilityChanged = visibilityChanged
        self.windowSeen = windowSeen
    }

    public var openWindowCount: Int { open.count }

    public func isTadpoleWindow(_ window: NSWindow) -> Bool { open.contains(ObjectIdentifier(window)) }

    /// Something asked for the window on purpose (a button, a command or the first-launch rule).
    public func noteOpenRequested() { requested = true }

    /// Opens the window the way one author reports working on macOS 15 (docs/design/app-ui.md 4.11
    /// item 2): the regular activation policy, a short wait, the open call, then activate.
    public func present(delay: Duration = .milliseconds(100), open: @MainActor () -> Void) async {
        noteOpenRequested()
        activation.setRegular()
        if delay > .zero { try? await Task.sleep(for: delay) }
        open()
        if self.open.isEmpty { shownByPresent = true }
        // Fails open: a window may be showing now even if AppKit never tells this object (a reopened window that does
        // not become key). Its reads must not stay paused; the next close of a counted window pauses them again.
        report(visible: true)
        activation.activate()
    }

    /// A Tadpole window came on screen. Returns false when nobody asked for it and the app has
    /// only just launched: macOS presents a `Window` scene at launch (and may restore one), but
    /// the window opens at launch only when no repository is enrolled. The caller closes it.
    public func windowAppeared(_ window: NSWindow) -> Bool {
        windowSeen(window)
        if !requested && now() - startedAt < launchGrace { return false }
        shownByPresent = false
        if open.insert(ObjectIdentifier(window)).inserted {
            WindowLogEntry.counted(open: open.count).write()
            activation.setRegular()
            report(visible: true)
        }
        return true
    }

    /// A Tadpole window closed. When it was the last one the Dock icon goes away; the app
    /// keeps running with only its menu bar icon.
    public func windowClosed(_ window: NSWindow) {
        let wasCounted = open.remove(ObjectIdentifier(window)) != nil
        WindowLogEntry.closed(wasCounted: wasCounted, open: open.count).write()
        guard wasCounted || shownByPresent else { return }
        shownByPresent = false
        if open.isEmpty {
            report(visible: false)
            activation.setAccessory()
        }
    }

    private func report(visible: Bool) {
        guard reportedVisible != visible else { return }
        reportedVisible = visible
        visibilityChanged(visible)
    }
}

/// Closing the menu bar popover when the window opens (docs/design/app-ui.md 4.11 item 4).
/// SwiftUI has no call for it. Best effort: hide the panel that was key when the button was
/// clicked. [unverified] If the popover stays open on a real Mac, the planned fallback is an
/// `NSStatusItem` plus an `NSPopover`, which can be closed from code.
@MainActor
public enum PopoverDismisser {
    /// Only a panel that is not a Tadpole window: the menu bar extra window is a panel, the main
    /// window is not, and it must never be hidden by this.
    public static func shouldDismiss(_ window: NSWindow?, isTadpoleWindow: Bool) -> Bool {
        guard let window, !isTadpoleWindow else { return false }
        return window is NSPanel
    }

    public static func dismiss(_ window: NSWindow?, lifecycle: WindowLifecycle) {
        guard let window,
              shouldDismiss(window, isTadpoleWindow: lifecycle.isTadpoleWindow(window)) else { return }
        window.orderOut(nil)
    }
}

/// Opens the main window on a section, or on a repository. The screen is chosen before the window appears, so it lands in
/// the right place.
@MainActor
public enum TadpoleWindow {
    /// `navigates` is false when the caller found a sheet up (`AppModel.mayNavigate`, decided at the click, before anything the
    /// click itself opens): the window then only comes forward and keeps its screen and its sheet (swift audit W1).
    public static func show(
        model: AppModel, lifecycle: WindowLifecycle, section: MainSection?, repoId: String? = nil, navigates: Bool = true,
        popover: NSWindow?, delay: Duration = .milliseconds(100), open: @MainActor () -> Void
    ) async {
        if navigates {
            // Refused while a cleanup removal runs: the window then opens on the cleanup screen.
            if let repoId { model.navigateToRepository(repoId, section: section ?? .worktrees) }
            else if let section { model.navigate(to: section) }
        }
        await lifecycle.present(delay: delay, open: open)
        PopoverDismisser.dismiss(popover, lifecycle: lifecycle)
    }
}

private struct WindowLifecycleKey: EnvironmentKey {
    static let defaultValue: WindowLifecycle? = nil
}

extension EnvironmentValues {
    /// Nil in tests and in a popover built without a window scene; the "Open Tadpole" button
    /// then does not appear.
    public var windowLifecycle: WindowLifecycle? {
        get { self[WindowLifecycleKey.self] }
        set { self[WindowLifecycleKey.self] = newValue }
    }
}
