import Foundation
import TadpoleClient
import os

/// When the service's events may make the app read again (issue #929). The one place that decides it: every list that
/// listens to the service gets its events through `events(from:scope:gate:)`, with two exceptions. The window's worktree
/// table (#999) and Cleanup (#1003) take every event as it comes, because they stop offering actions on what changed at
/// once, and space their own reads by the same `Timing.eventWindow` (`ScreenFeed.follow`).
///
/// The menu bar app runs all day, mostly with nothing on screen. The service's events are hints ("something changed"),
/// and each one used to start a read at once: the repository list read the whole list on every repository event, even
/// with the popover and the window closed. The rule now:
///
/// - **Closed** (no popover, no window): the always-on lists (`Gate.whileOpen`) only remember that something changed.
///   No read. The badge's status (`Gate.whileOpen(background: true)`) reads at most once per `Timing.backgroundInterval`,
///   and only when something changed for it.
/// - **The popover opens**: it shows what it held at once, then reads once (`AppModel.popoverVisibilityChanged(_:)`). What the closed
///   lists remembered is covered by that read and dropped.
/// - **The window opens**: what the always-on lists remembered is let through, so a list that missed a change reads once.
///   The window's own screens read when they are shown, as before.
/// - **Open**: an event lets the read through at once, then the next ones wait out `Timing.eventWindow` and are let
///   through together, so a list reads at most about once per window, and the last hint is never lost.
///
/// A fresh connection (`ClientEvent.connected`) always passes: every list is read again after a reconnect, as before.
/// Events are kept by what they are about (kind and repository), never all of them, so a long closed spell holds at
/// most one hint per repository.
@MainActor
public final class RefreshPolicy {
    public struct Timing: Sendable, Equatable {
        /// While something is open, how long the events after a read wait before they are let through together.
        public var eventWindow: Duration
        /// While everything is closed, how long the badge's status waits before a change is read.
        public var backgroundInterval: Duration

        public init(eventWindow: Duration, backgroundInterval: Duration) {
            self.eventWindow = eventWindow
            self.backgroundInterval = backgroundInterval
        }

        /// At most one read per 10 s while open; the badge at most once per 5 min while closed.
        public static let standard = Timing(eventWindow: .seconds(10), backgroundInterval: .seconds(300))
    }

    /// How a stream's events reach its list.
    public enum Gate: Equatable, Sendable {
        /// An always-on list (the repository list, the status): held while nothing is open. `background` reads a held
        /// change after `Timing.backgroundInterval` even while closed (the badge).
        case whileOpen(background: Bool)
        /// A window screen: it listens only while the window shows it (`WindowWorkspace`), so it is only spaced out.
        case spacedOnly
    }

    /// How a window is waited out. Tests replace it, so that no clock is involved.
    public typealias Sleeper = @MainActor (Duration) async -> Void

    public let timing: Timing
    public var sleeper: Sleeper
    /// The menu bar popover is on screen.
    public private(set) var popoverOpen = false
    /// A Tadpole window is on screen (or a person just asked for one).
    public private(set) var windowOpen = false
    /// Something the person can see is on screen.
    public var isOpen: Bool { popoverOpen || windowOpen }
    /// An always-on list without a background read (the repository list) holds a change: opening the window reads it.
    public var holdsListChange: Bool { channels.values.contains { $0.holdsListChange } }

    /// By a number that is never used twice: a removal that arrives late cannot hit a newer stream.
    private var channels: [Int: PolicyChannel] = [:]
    private var lastChannelId = 0

    public nonisolated init(
        timing: Timing = .standard, sleeper: @escaping Sleeper = { try? await Task.sleep(for: $0) }
    ) {
        self.timing = timing
        self.sleeper = sleeper
    }

    /// How many streams are open now. Tests use it to see that a stopped list leaves none behind.
    public var openStreamCount: Int { channels.count }

    // MARK: Streams

    /// `source`'s events as `gate` lets them through. `scope`, when given, drops the events that cannot change it before
    /// anything is held. Ending the returned stream (its reader stops) ends the subscription to `source`.
    public func events(
        from source: AsyncStream<ClientEvent>, scope: EventScope? = nil, gate: Gate
    ) -> AsyncStream<ClientEvent> {
        let (stream, continuation) = AsyncStream<ClientEvent>.makeStream()
        let channel = PolicyChannel(policy: self, gate: gate, continuation: continuation)
        lastChannelId += 1
        let id = lastChannelId
        channels[id] = channel
        // The pump lives as long as the channel: a channel that is freed (with the policy) cancels it, and so ends the
        // subscription to `source`, even if nobody called `stop()` (ADR-3.2).
        channel.pump.set(Task { [weak channel] in
            for await event in source {
                guard let channel, !Task.isCancelled else { return }
                if let scope, !event.affects(scope) { continue }
                channel.receive(event)
            }
            channel?.finish()
        })
        // Weak at this level: a list still holding its stream must not keep the policy alive.
        continuation.onTermination = { [weak self, weak pump = channel.pump] _ in
            pump?.cancel()
            Task { @MainActor in self?.remove(id) }
        }
        return stream
    }

    private func remove(_ id: Int) {
        channels.removeValue(forKey: id)?.close()
    }

    // MARK: What is on screen

    /// The popover came on screen or went. Returns true when it has just opened: the caller reads the always-on lists
    /// once, which covers every change they held.
    @discardableResult
    public func setPopoverOpen(_ open: Bool) -> Bool {
        guard popoverOpen != open else { return false }
        popoverOpen = open
        guard open else { return false }
        for channel in channels.values { channel.coveredByRead() }
        return true
    }

    /// A window came on screen or the last one went. Coming on screen lets through what the always-on lists held.
    public func setWindowOpen(_ open: Bool) {
        guard windowOpen != open else { return }
        let wasOpen = isOpen
        windowOpen = open
        guard !wasOpen, isOpen else { return }
        for channel in channels.values { channel.opened() }
    }

    /// Ends every stream: nothing is held or waited for afterwards.
    public func stop() {
        let all = channels.values
        channels = [:]
        for channel in all { channel.finish() }
    }
}

/// One list's stream under the policy: what it holds, and the waits that let it through.
@MainActor
private final class PolicyChannel {
    private weak var policy: RefreshPolicy?
    private let gate: RefreshPolicy.Gate
    private let continuation: AsyncStream<ClientEvent>.Continuation
    /// The newest held event per `key`, in the order the keys first came.
    private var held: [String: ClientEvent] = [:]
    private var heldOrder: [String] = []
    /// The wait after a read while open; events in it are held.
    private var window: Task<Void, Never>?
    /// The badge's wait while closed.
    private var background: Task<Void, Never>?
    /// Reads the source stream into `receive`.
    let pump = PumpHandle()

    init(policy: RefreshPolicy, gate: RefreshPolicy.Gate, continuation: AsyncStream<ClientEvent>.Continuation) {
        self.policy = policy
        self.gate = gate
        self.continuation = continuation
    }

    deinit {
        // Freed without `stop()` (the policy went): the list's stream ends and the source is let go.
        pump.cancel()
        continuation.finish()
    }

    /// Whether an event may reach the list now (outside a window).
    private var mayPass: Bool {
        switch gate {
        case .spacedOnly: return true
        case .whileOpen: return policy?.isOpen ?? true
        }
    }

    func receive(_ event: ClientEvent) {
        if event == .connected {
            // A fresh connection reads everything again: what was held is covered by it.
            dropHeld()
            continuation.yield(event)
            startWindowIfIdle()
            return
        }
        guard mayPass, window == nil else {
            hold(event)
            return
        }
        continuation.yield(event)
        startWindowIfIdle()
    }

    var holdsListChange: Bool { gate == .whileOpen(background: false) && !held.isEmpty }

    /// The window opened: a list that held a change reads it now (or when its window ends).
    func opened() {
        guard case .whileOpen = gate, !held.isEmpty, window == nil else { return }
        flush()
    }

    /// The popover's own read covers what the always-on lists held; the next events wait out a window after it.
    func coveredByRead() {
        guard case .whileOpen = gate else { return }
        dropHeld()
        startWindowIfIdle()
    }

    func finish() {
        close()
        continuation.finish()
    }

    func close() {
        window?.cancel()
        window = nil
        background?.cancel()
        background = nil
        held = [:]
        heldOrder = []
    }

    // MARK: Holding

    private func hold(_ event: ClientEvent) {
        let key = Self.key(event)
        if held.updateValue(event, forKey: key) == nil { heldOrder.append(key) }
        if !mayPass { scheduleBackground() }
    }

    private func dropHeld() {
        held = [:]
        heldOrder = []
        background?.cancel()
        background = nil
    }

    private func flush() {
        let events = heldOrder.compactMap { held[$0] }
        dropHeld()
        for event in events { continuation.yield(event) }
        startWindowIfIdle()
    }

    private func startWindowIfIdle() {
        guard window == nil, let policy else { return }
        let wait = policy.timing.eventWindow
        let sleeper = policy.sleeper
        window = Task { [weak self] in
            await sleeper(wait)
            guard !Task.isCancelled else { return }
            self?.windowEnded()
        }
    }

    private func windowEnded() {
        window = nil
        guard !held.isEmpty else { return }
        if mayPass { flush() } else { scheduleBackground() }
    }

    /// While closed, the badge's list reads a held change after the long interval; the others wait for an open.
    private func scheduleBackground() {
        guard gate == .whileOpen(background: true), background == nil, let policy else { return }
        let wait = policy.timing.backgroundInterval
        let sleeper = policy.sleeper
        background = Task { [weak self] in
            await sleeper(wait)
            guard !Task.isCancelled, let self else { return }
            self.background = nil
            guard !self.held.isEmpty else { return }
            self.flush()
        }
    }

    /// What an event is about, as far as any list's scope can tell (`EventScope`): its kind and its repository. Two events
    /// with the same key make the same lists read, so only the newest is kept.
    private static func key(_ event: ClientEvent) -> String {
        switch event {
        case .connected: return "connected"
        case .notification(let note):
            switch note {
            case .repoChanged(let change): return "repo:\(change.repoId)"
            case .worktreeChanged(let change): return "worktree:\(change.repoId)"
            case .attentionChanged: return "attention"
            case .settingsChanged(let change): return "settings:\(change.scope):\(change.repoId ?? "")"
            case .resync: return "resync"
            }
        }
    }
}

/// The task that reads one channel's source, cancelled when the channel is freed or its list stops reading (ADR-3.2).
/// The lock is what makes it `Sendable`: the stream's `onTermination` may cancel it from any thread.
private final class PumpHandle: Sendable {
    private let task = OSAllocatedUnfairLock<Task<Void, Never>?>(initialState: nil)

    func set(_ pump: Task<Void, Never>) { task.withLock { $0 = pump } }

    func cancel() { task.withLock { $0 }?.cancel() }

    deinit { cancel() }
}
