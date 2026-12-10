import AppKit
import Foundation
import Observation
import TadpoleSettings

/// "Open the window" asked from outside the window: a second launch, `--show-window`, or a
/// reopen from the Dock, Spotlight or Finder (issue #263). The menu bar icon's hook
/// (`FirstLaunchWindowHook`) watches it and opens the window the usual way.
@MainActor @Observable
public final class ShowWindowRequests {
    public static let shared = ShowWindowRequests()

    public enum Timing: Equatable, Sendable {
        /// A person asked while the app runs: open now, whatever has loaded.
        case now
        /// Asked on the command line at start: wait for the first load so the window is not
        /// empty, but not for ever (see `loadWait`).
        case afterFirstLoad
    }

    public private(set) var pending: Timing?

    @ObservationIgnored private let loadWait: Duration
    @ObservationIgnored private let sleep: @Sendable (Duration) async -> Void

    /// `loadWait`: with the service down no repository list ever loads, and the person still
    /// asked for the window (it shows how to start the service), so a waiting request becomes
    /// immediate after this long.
    public init(
        loadWait: Duration = .seconds(3),
        sleep: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    ) {
        self.loadWait = loadWait
        self.sleep = sleep
    }

    public func request(_ timing: Timing) {
        switch (pending, timing) {
        case (.now, _), (_, .now):
            pending = .now
        case (nil, .afterFirstLoad):
            pending = .afterFirstLoad
            let wait = loadWait, sleep = self.sleep
            Task { [weak self] in
                await sleep(wait)
                self?.loadWaitElapsed()
            }
        case (.afterFirstLoad, .afterFirstLoad):
            break
        }
    }

    func loadWaitElapsed() {
        if pending == .afterFirstLoad { pending = .now }
    }

    /// The decision "open the window now?". `loadFinished` is the repository list having
    /// answered (loaded or failed).
    public func isDue(loadFinished: Bool) -> Bool {
        switch pending {
        case .now: true
        case .afterFirstLoad: loadFinished
        case nil: false
        }
    }

    /// True once per due request; clears it.
    public func take(loadFinished: Bool) -> Bool {
        guard isDue(loadFinished: loadFinished) else { return false }
        pending = nil
        return true
    }
}

/// macOS opens (reopens) an app that is already running, from the Dock, Spotlight or Finder
/// once it is a bundle (item 6.1a). Until then a bare binary gets the second-launch path.
@MainActor
public final class TadpoleAppDelegate: NSObject, NSApplicationDelegate {
    private let requests: ShowWindowRequests
    private let workGuard: WorkGuard
    private let notice: QuitNotice

    public override init() {
        self.requests = .shared
        self.workGuard = .shared
        self.notice = AlertQuitNotice()
        super.init()
    }

    init(requests: ShowWindowRequests, workGuard: WorkGuard = WorkGuard(), notice: QuitNotice = NoQuitNotice()) {
        self.requests = requests
        self.workGuard = workGuard
        self.notice = notice
        super.init()
    }

    /// Quit (the popover button, the app menu, Command-Q, a Terminal `tadpole setup` asking the app to quit) and an update's
    /// relaunch all come through here. The answer is no, with one plain sentence, while a setup or a removal is running, and
    /// while a downloaded update waits for the person's answer (Sparkle would install it on this quit, #546). Nothing is
    /// lost and the person can quit again afterwards (`QuitDecision`).
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let sentence = QuitDecision.refusal(busy: workGuard.isBusy(), update: workGuard.update) else { return .terminateNow }
        notice.tellStillWorking(sentence)
        return .terminateCancel
    }

    /// Always asks for the window, also when one is already up (it comes to the front).
    /// Returns false: Tadpole's own opening replaces the system default, which would not
    /// switch the Dock icon back on.
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        requests.request(.now)
        return false
    }
}

/// Tells the person why Quit did nothing. The real one is an alert, built in this one place; tests use a fake.
@MainActor
public protocol QuitNotice {
    func tellStillWorking(_ sentence: String)
}

/// Nothing wired (tests, previews): says nothing.
@MainActor
struct NoQuitNotice: QuitNotice {
    func tellStillWorking(_ sentence: String) {}
}

/// The real notice: a plain alert with one button. NO TEST may construct it (it would put a window on the screen).
@MainActor
struct AlertQuitNotice: QuitNotice {
    func tellStillWorking(_ sentence: String) {
        let alert = NSAlert()
        alert.messageText = "Tadpole is still working"
        alert.informativeText = sentence
        alert.addButton(withTitle: "OK")
        alert.runModal()
    }
}
