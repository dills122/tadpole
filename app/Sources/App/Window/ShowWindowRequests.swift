import AppKit
import Foundation
import Observation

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

    public override init() {
        self.requests = .shared
        super.init()
    }

    init(requests: ShowWindowRequests) {
        self.requests = requests
        super.init()
    }

    /// Always asks for the window, also when one is already up (it comes to the front).
    /// Returns false: Tadpole's own opening replaces the system default, which would not
    /// switch the Dock icon back on.
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        requests.request(.now)
        return false
    }
}
