import AppKit
import TadpoleCore

/// What of the app is really on screen, asked at the moment it matters. The window lifecycle only knows that a window
/// was opened and not closed; this says whether that window is minimised, covered or hidden.
@MainActor
public protocol ScreenPresence: AnyObject {
    /// A main window a person can see. nil before any main window was seen: the lifecycle's word then stands.
    var windowOnScreen: Bool? { get }
    /// The menu bar popover is ordered in and not fully covered.
    var popoverOnScreen: Bool { get }
    /// Called when either answer may have changed. `mainWindow` is true when the main window's may have: the popover's
    /// and other panels' changes say nothing about a window AppKit has not drawn yet.
    var changed: (@MainActor (_ mainWindow: Bool) -> Void)? { get set }
    func saw(mainWindow: NSWindow)
    func saw(popover: NSWindow)
}

/// Asks AppKit. [unverified] on a real Mac: tests cannot cover, minimise or hide a window; they test `isOnScreen` and
/// use a fake `ScreenPresence` for the rest.
@MainActor
public final class AppKitScreenPresence: NSObject, ScreenPresence {
    public var changed: (@MainActor (_ mainWindow: Bool) -> Void)?
    private let mainWindows = NSHashTable<NSWindow>.weakObjects()
    private weak var popover: NSWindow?

    public override init() {
        super.init()
        // Registered by selector, so there is nothing to remove when this object goes.
        for name in [
            NSWindow.didChangeOcclusionStateNotification, NSWindow.didMiniaturizeNotification,
            NSWindow.didDeminiaturizeNotification, NSApplication.didHideNotification,
            NSApplication.didUnhideNotification,
        ] {
            NotificationCenter.default.addObserver(self, selector: #selector(somethingChanged(_:)), name: name, object: nil)
        }
    }

    @objc private func somethingChanged(_ note: Notification) {
        // A notification about no window is the app's (hidden, unhidden).
        changed?((note.object as? NSWindow).map { mainWindows.contains($0) } ?? true)
    }

    public func saw(mainWindow: NSWindow) { mainWindows.add(mainWindow) }
    public func saw(popover: NSWindow) { self.popover = popover }

    public var windowOnScreen: Bool? {
        let windows = mainWindows.allObjects
        guard !windows.isEmpty else { return nil }
        return windows.contains { window in
            Self.isOnScreen(
                visible: window.isVisible, miniaturized: window.isMiniaturized,
                covered: !window.occlusionState.contains(.visible), appHidden: NSApplication.shared.isHidden)
        }
    }

    public var popoverOnScreen: Bool {
        guard let popover else { return false }
        return Self.isOnScreen(
            visible: popover.isVisible, miniaturized: false, covered: !popover.occlusionState.contains(.visible),
            appHidden: false)
    }

    nonisolated static func isOnScreen(visible: Bool, miniaturized: Bool, covered: Bool, appHidden: Bool) -> Bool {
        visible && !miniaturized && !covered && !appHidden
    }
}

/// The clock and the wait behind `VisibleRefresh`. Tests replace both, so that no time passes.
public struct VisibleRefreshTiming {
    let now: @MainActor () -> Date
    let sleeper: RefreshPolicy.Sleeper

    public init(now: @escaping @MainActor () -> Date, sleeper: @escaping RefreshPolicy.Sleeper) {
        self.now = now
        self.sleeper = sleeper
    }

    /// `Task.sleep` counts the time the Mac is asleep, so a wait that ran out during sleep ends at wake.
    public static var standard: VisibleRefreshTiming {
        VisibleRefreshTiming(now: { Date() }, sleeper: { try? await Task.sleep(for: $0) })
    }
}

/// Reads again what a person is looking at (owner decision 2026-12-23). The service no longer looks at worktrees on its
/// own timer, so an open screen asks: about every six minutes while it is on screen, and at once when it comes back with
/// an old answer. With nothing on screen there is no timer and no read.
///
/// What is on screen is asked through `onScreen` each time, the timer's tick included, so a missed notification cannot
/// make a hidden screen read.
@MainActor
final class VisibleRefresh {
    enum Target: Hashable, Sendable { case repositories, worktrees, space, cleanup }

    /// One list that is on screen now, when the service last answered it, and how to read it.
    struct Read {
        let target: Target
        let lastAnswer: Date?
        let run: @MainActor () async -> Void
    }

    /// Longer than the service keeps disk space numbers (5 min), so a read finds them due and not just short of it.
    static let interval: TimeInterval = 6 * 60
    /// The service reuses a look this long: reading again sooner gets the same answer.
    static let catchUpAge: TimeInterval = 30

    var onScreen: @MainActor () -> [Read] = { [] }

    private let timing: VisibleRefreshTiming
    private var shown: Set<Target> = []
    /// When a read of each list was last started here or reported with `noteRead`.
    private var started: [Target: Date] = [:]
    private var timer: (due: Date, task: Task<Void, Never>)?
    private var stopped = false

    init(timing: VisibleRefreshTiming) { self.timing = timing }

    /// Somebody else is about to read `target` (the popover opening, a screen being shown), so it is not read twice.
    func noteRead(_ target: Target) { started[target] = timing.now() }

    /// Everything on screen is being read by someone else (a new connection reads every open list).
    func noteReadsStarted() {
        for read in onScreen() { noteRead(read.target) }
    }

    /// What is on screen may have changed, or the timer ran out: reads what is due and sets the next wait.
    func evaluate() {
        guard !stopped else { return }
        let reads = onScreen()
        let appeared = Set(reads.map(\.target)).subtracting(shown)
        shown = Set(reads.map(\.target))
        let now = timing.now()
        var next: Date?
        for read in reads {
            var last = [read.lastAnswer, started[read.target]].compactMap { $0 }.max()
            let age = last.map { now.timeIntervalSince($0) } ?? .infinity
            if age >= Self.interval || (appeared.contains(read.target) && age >= Self.catchUpAge) {
                noteRead(read.target)
                last = now
                let run = read.run
                Task { await run() }
            }
            let due = (last ?? now).addingTimeInterval(Self.interval)
            next = next.map { min($0, due) } ?? due
        }
        arm(next)
    }

    func stop() {
        stopped = true
        arm(nil)
    }

    private func arm(_ due: Date?) {
        if let due, let timer, timer.due == due { return }
        timer?.task.cancel()
        timer = nil
        guard let due else { return }
        let wait = Duration.seconds(max(0, due.timeIntervalSince(timing.now())))
        let sleeper = timing.sleeper
        timer = (due, Task { [weak self] in
            await sleeper(wait)
            guard !Task.isCancelled, let self else { return }
            self.timer = nil
            self.evaluate()
        })
    }
}
