import Foundation
import Observation
import TadpoleClient

/// The one owner of `diagnostics.status` (ADR-5.1). The badge, the Attention page, the repositories list's attention
/// column and the repository dialog's launcher coverage all read it, and none of them asks the service for it.
///
/// It is seeded by the handshake (`connectionChanged(.connected(status))`), refreshed by an attention event or a resync
/// (`EventScope.status`), and read again by an explicit `refresh()` or `read()` (the window's Refresh, a closed dialog,
/// the repository dialog opening). A fresh connection does not read it again: the handshake just did.
///
/// It is built on `ScreenFeed`, so a read obeys the newest-answer rule (ADR-2.1): an older answer never replaces a newer
/// one, and an answer from before the link went down or before `stop()` is dropped. A failed read changes nothing, and
/// the banner already says when the service is away.
///
/// Two views of the same answer: `current` is what the service said while the link is up (the badge and the menu claim
/// nothing otherwise), and `lastKnown` is the last answer even when the link is down (a page that draws last time's data
/// keeps drawing it). `revision` counts the answers applied, so two screens can tell they show the same one.
@MainActor
@Observable
public final class StatusStore {
    @ObservationIgnored let feed = ScreenFeed<StatusResult>()
    /// Asks the service. Tests replace it to hold an answer.
    @ObservationIgnored public var reader: @Sendable () async throws -> StatusResult
    /// How many statuses have been applied (seeded or read). Zero until the first one.
    public private(set) var revision = 0

    public init(reader: @escaping @Sendable () async throws -> StatusResult) {
        self.reader = reader
    }

    public convenience init(client: DaemonClient) {
        self.init(reader: { try await client.status() })
    }

    /// The status while the service is reachable. Nil before the first answer and while the link is down.
    public var current: StatusResult? { feed.state.linkIsDown ? nil : feed.state.value }

    /// The last status the service gave, kept while the link is down.
    public var lastKnown: StatusResult? { feed.state.value }

    // MARK: Seeding

    /// The connection changed. A read asked for before this is older than the state, so it is dropped (a `.connected`
    /// state carries its own status). A state that is not connected hides the status from `current`.
    public func connectionChanged(_ state: ConnectionState) {
        feed.begin()
        if case .connected(let status) = state {
            feed.setLinkDown(false)
            apply(status)
        }
        if !state.isConnected { feed.setLinkDown(true) }
    }

    // MARK: Reading

    /// Reads once, for a person's Refresh or a closed dialog. A failure keeps what is held and is logged.
    public func refresh() async {
        do {
            _ = try await readOnce()
        } catch is CancellationError {
        } catch {
            AppLog.daemon.error("Could not refresh the status: \(AppLog.kind(error), privacy: .public)")
        }
    }

    /// Reads once and applies the answer, for a screen that wants the service's word now and not what was held (the
    /// repository dialog's coverage). Returns the newest status: when another read finished after this one was asked,
    /// that one. Throws the service's error when it cannot answer; the store keeps what it held.
    @discardableResult
    public func read() async throws -> StatusResult {
        if let answer = try await readOnce() { return answer }
        // A newer read, a lost connection or a stop came in between: this answer is not news.
        if let held = current { return held }
        throw ClientError.notConnected
    }

    /// Nil when the answer was not the newest and was dropped.
    private func readOnce() async throws -> StatusResult? {
        let ticket = feed.begin()
        let answer = try await reader()
        guard feed.accepts(ticket) else { return nil }
        apply(answer)
        return answer
    }

    private func apply(_ status: StatusResult) {
        feed.succeeded(status, at: Date())
        revision += 1
    }

    // MARK: Events

    /// Reads again on every event that can change the status (`EventScope.status`: an attention event or a resync).
    /// Events are hints: a burst becomes one read and at most one more. Observing again replaces the earlier loop.
    public func observe(_ events: AsyncStream<ClientEvent>) {
        feed.observe(
            events, refreshNow: false, wants: { $0.affects(.status) },
            refresh: { [weak self] in await self?.refresh() })
    }

    /// The explicit end: no more reads from events, and answers on their way are dropped.
    public func stop() { feed.stop() }
}
