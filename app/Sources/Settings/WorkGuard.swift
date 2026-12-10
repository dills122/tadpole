import Foundation

/// The work that must not be cut off, one flag per kind. Reading lists, previews and setup's read-only looks are not on it.
public struct WorkInFlight: Equatable, Sendable {
    public var setupRunning = false
    public var normalRemoval = false
    public var forceRemoval = false
    public var cleanupRemoval = false

    public init(setupRunning: Bool = false, normalRemoval: Bool = false, forceRemoval: Bool = false, cleanupRemoval: Bool = false) {
        self.setupRunning = setupRunning
        self.normalRemoval = normalRemoval
        self.forceRemoval = forceRemoval
        self.cleanupRemoval = cleanupRemoval
    }

    public var isBusy: Bool { setupRunning || normalRemoval || forceRemoval || cleanupRemoval }
}

/// "Is Tadpole in the middle of something that must not be cut off?" A setup that is changing this Mac, or a removal
/// (normal, force or cleanup) that is deleting folders. Quitting, or an update that relaunches the app, would end the
/// person's view of the outcome, and a relaunch replaces the very bundle the setup program runs from (docs/design/updates.md,
/// audit finding F4). The app model sets `isBusy`; the quit guard and the update client only read it.
@MainActor
public final class WorkGuard {
    /// One for the app. Tests build their own.
    public static let shared = WorkGuard()

    /// True while such work runs. Nothing is busy until a model says so.
    public var isBusy: @MainActor () -> Bool = { false }

    public init() {}

    /// The sentence shown when a quit is refused. Plain words: what is happening, what to do.
    public static let stillWorkingSentence =
        "Tadpole is still setting up or removing something. Quitting now would leave it unfinished and you would not see how it ended. Wait for it to finish, then quit."
}

/// Holds an update's relaunch back while work is running, then lets it go (Sparkle's "postpone relaunch" hook, with Sparkle
/// itself kept out of this type so a fake can drive it). It polls with an injected sleeper, so a test needs no clock.
@MainActor
public final class RelaunchGate {
    private let workGuard: WorkGuard
    private let interval: Duration
    private let sleeper: @Sendable (Duration) async -> Void
    private var waiting: Task<Void, Never>?
    /// The held relaunch. Kept here, on the main actor, so the polling task captures only `self`.
    private var held: (() -> Void)?

    public init(
        workGuard: WorkGuard, interval: Duration = .seconds(2),
        sleeper: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    ) {
        self.workGuard = workGuard
        self.interval = interval
        self.sleeper = sleeper
    }

    /// False: nothing is running, relaunch now. True: work is running, `proceed` is called once, later, when it has finished
    /// (never while work is running). A second call while one is waiting replaces the first.
    public func postpone(until proceed: @escaping () -> Void) -> Bool {
        guard workGuard.isBusy() else { return false }
        waiting?.cancel()
        held = proceed
        let interval = self.interval, sleeper = self.sleeper
        waiting = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                await sleeper(interval)
                guard !Task.isCancelled, let self else { return }
                if !self.workGuard.isBusy() {
                    let go = self.held
                    self.held = nil
                    self.waiting = nil
                    go?()
                    return
                }
            }
        }
        return true
    }

    public var isWaiting: Bool { waiting != nil }

    /// Forget a held relaunch (the update was cancelled).
    public func cancel() {
        waiting?.cancel()
        waiting = nil
        held = nil
    }
}
