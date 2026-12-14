import AppKit
import Foundation
import Observation
import TadpoleCore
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
    private let quit: QuitRequest

    public override init() {
        self.requests = .shared
        self.workGuard = .shared
        self.notice = AlertQuitNotice.shared
        self.quit = .shared
        super.init()
    }

    init(
        requests: ShowWindowRequests, workGuard: WorkGuard = WorkGuard(), notice: QuitNotice = NoQuitNotice(),
        quit: QuitRequest? = nil
    ) {
        self.requests = requests
        self.workGuard = workGuard
        self.notice = notice
        self.quit = quit ?? QuitRequest(workGuard: workGuard, sheets: NoAttachedSheets(), notice: notice, terminate: {})
        super.init()
    }

    /// The quit Apple Event (Sparkle's installer after Install and Relaunch, a Terminal `tadpole setup` or `--rollback`,
    /// the Dock, logging out) goes through `QuitRequest`, not AppKit's own handler: AppKit's drops the quit without a word
    /// while a sheet is open (FIX-UPDATE-RELAUNCH). Installed here, as Apple's documentation asks for replacing a standard
    /// Apple Event handler.
    public func applicationWillFinishLaunching(_ notification: Notification) {
        NSAppleEventManager.shared().setEventHandler(
            self, andSelector: #selector(handleQuitEvent(_:withReplyEvent:)),
            forEventClass: AEEventClass(kCoreEventClass), andEventID: AEEventID(kAEQuitApplication))
    }

    /// A refused quit answers "User canceled" (-128), the error a Terminal `tadpole setup` or `--rollback` reads from
    /// osascript to stop with nothing changed. The sentence itself is shown after the answer, so the sender is not kept
    /// waiting on the alert.
    @objc func handleQuitEvent(_ event: NSAppleEventDescriptor, withReplyEvent reply: NSAppleEventDescriptor) {
        if !quit.request(source: .appleEvent) {
            reply.setParam(NSAppleEventDescriptor(int32: Int32(userCanceledErr)), forKeyword: keyErrorNumber)
        }
    }

    /// The last word on any terminate. Quit from the popover, the app menu and the quit Apple Event come through
    /// `QuitRequest` first (which asks the same guard, logs the decision and closes the sheets); this answers anything else.
    /// The answer is no, with one plain sentence, while a setup or a removal is running. A downloaded update waiting for the
    /// person's answer is cancelled first and this one quit refused (Sparkle would install it on this quit, #546). Nothing is
    /// lost and the person can quit again (`WorkGuard.answerQuit`).
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        // The terminate an allowed `QuitRequest` sends asks here again for the same quit: it was decided and logged there.
        if quit.isAnswering { return .terminateNow }
        guard let sentence = workGuard.answerQuit(source: .system) else { return .terminateNow }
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
///
/// Shown after the quit has been answered (the next turn of the main loop), so an Apple Event sender such as Sparkle's
/// installer or `tadpole setup` is not kept waiting on it. Tadpole is a menu bar app and is usually not the active app when
/// a quit arrives, so the alert floats above other windows and is ordered to the front even if activation is refused.
/// One at a time: a second refusal while one shows is not stacked.
@MainActor
final class AlertQuitNotice: QuitNotice {
    static let shared = AlertQuitNotice()
    private var showing = false

    private init() {}

    func tellStillWorking(_ sentence: String) {
        guard !showing else { return }
        showing = true
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                let alert = NSAlert()
                alert.messageText = "Tadpole is still working"
                alert.informativeText = sentence
                alert.addButton(withTitle: "OK")
                NSApplication.shared.activate()
                alert.window.level = .floating
                alert.window.hidesOnDeactivate = false
                alert.window.orderFrontRegardless()
                alert.runModal()
                self.showing = false
            }
        }
    }
}
