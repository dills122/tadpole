import Foundation
import TadpoleClient

/// What the main window needs from the model behind one of its sections (ADR-3.1), so `WindowWorkspace` loops over its
/// sections instead of switching on each one.
///
/// Only the workspace calls these. The two ways to end differ (ADR-3.3): `pause()` is for a section nobody is looking
/// at, or a hidden window; it keeps everything the screen holds and `observe` starts it again. `dispose()` is for a
/// model that is being thrown away (the person chose another repository): it also ends the read-only jobs the model
/// started, such as the Space scans. A confirmed mutation is neither: it keeps its own owner, and its result stays
/// reachable.
@MainActor
public protocol SectionHost: AnyObject, Sendable {
    /// Reads now (unless `refreshNow` is false), then on every event that can change the screen.
    func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool)
    /// Reads once.
    func refresh() async
    /// No more reads until `observe` is called again.
    func pause()
    /// The model is discarded: `pause()`, and every read-only job it started ends.
    func dispose()
}
