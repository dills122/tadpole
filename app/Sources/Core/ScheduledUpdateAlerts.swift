import Foundation

/// What the app does when Sparkle is about to show an update alert (swift audit W2). Sparkle's own window stays; this only
/// decides when the app comes to the front first, so the Sparkle file passes its three questions here and the decisions are
/// tested without Sparkle.
///
/// Why: Tadpole is an agent app (no Dock icon while its window is closed) with an opt-in daily check. Sparkle documents that
/// for such an app a scheduled alert that is not "in immediate focus" is shown "immediately, but behind other running
/// applications" (`SPUStandardUserDriverDelegate.h`, 2.10.1), where nothing in the menu bar says an update is waiting. With
/// the gentle reminders declared supported, Sparkle tells the delegate before it shows the alert, and the app comes forward
/// first. A check the person asked for ("Check now") already has the app in front and needs nothing. [unverified on a real Mac:
/// that the alert then lands in front of the other app; `docs/spikes` and the PR body say how to check it with a test feed]
@MainActor
public final class ScheduledUpdateAlerts {
    private let bringForward: @MainActor () -> Void

    /// `bringForward` activates the app. Nothing here opens a window or touches Sparkle.
    public init(bringForward: @escaping @MainActor () -> Void) { self.bringForward = bringForward }

    /// Declared to Sparkle (`supportsGentleScheduledUpdateReminders`): without it Sparkle never calls the other two.
    public var supportsGentleReminders: Bool { true }

    /// Sparkle asks whether it should show a scheduled update itself. Never since the sidebar footer (owner decisions 9 and
    /// 11, 2026-12-17, #909): a daily check opens nothing by itself. The update is still never one nothing tells the person
    /// about: the footer turns into "Update available" and the menu bar icon gets its dot, both fed by the update found
    /// (`GuardedUserDriver`). The footer's Install… asks Sparkle to check again, which brings this update's own window
    /// forward (Sparkle's documented gentle-reminder pattern) [unverified on a real Mac].
    public func sparkleShouldShowScheduledUpdate(inImmediateFocus: Bool) -> Bool { false }

    /// Sparkle is about to show an update. For a scheduled update `sparkleShows` is always false since the sidebar footer
    /// (`sparkleShouldShowScheduledUpdate`): nothing comes forward. A check the person started has the app in front already.
    public func willShow(sparkleShows: Bool, userInitiated: Bool) {
        guard sparkleShows, !userInitiated else { return }
        bringForward()
    }
}
