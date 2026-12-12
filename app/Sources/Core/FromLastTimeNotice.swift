import Foundation

/// When a Space or Cleanup list painted from the last time (issue #327) says so: only once the service has not answered
/// for a short while, or at once when the refresh failed (FIX-SECTION-SWAP, owner report 2026-12-11).
///
/// The service usually answers within a moment of the screen opening. A note shown at once then came and went on every
/// swap between Space and Cleanup: it flashed on screen and the rows jumped under it. Waiting first keeps the note for
/// when it tells the person something: the list is old and the service is slow, or it could not be refreshed.
/// The list itself is still marked from the last time from the first paint (Cleanup keeps selection off until then).
public struct FromLastTimeNotice: Sendable {
    /// How long the service may take before the note shows. One second [inferred]: in the owner's swaps the note vanished
    /// "quick", so a normal answer comes well within it; a slower one gets the note. [unverified on a real Mac] with a
    /// slow service.
    public static let standardDelay: Duration = .seconds(1)

    /// Returns when the note may show. A cancelled wait shows nothing (the service answered first).
    public let wait: @MainActor @Sendable () async -> Void

    /// Waits `delay` on the clock.
    public init(after delay: Duration = FromLastTimeNotice.standardDelay) {
        wait = { try? await Task.sleep(for: delay) }
    }

    /// Tests: the note may show when `wait` returns, so no clock is involved.
    public init(wait: @escaping @MainActor @Sendable () async -> Void) {
        self.wait = wait
    }

    public static var standard: FromLastTimeNotice { FromLastTimeNotice() }
}
