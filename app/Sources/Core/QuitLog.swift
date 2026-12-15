import Foundation
import TadpoleClient

/// Where a quit came from, as the log records it (#663). A closed set: no window, sheet, menu or sender text.
public enum QuitSource: String, CaseIterable, Sendable {
    /// The app menu's Quit and Command-Q (`TadpoleMainWindowScene`).
    case menu
    /// The popover's Quit (`PopoverView`).
    case popover
    /// The quit Apple Event: Sparkle's installer after Install and Relaunch, a Terminal `tadpole setup` or
    /// `--rollback`, the Dock, logging out (`TadpoleAppDelegate.handleQuitEvent`).
    case appleEvent = "apple_event"
    /// A terminate AppKit sent itself, answered last by `applicationShouldTerminate`.
    case system
}

/// The word the quit log uses for an update's stage (`PendingUpdate`). Closed set.
extension PendingUpdate {
    /// Nil for `.none`: the log leaves the stage out when no update was involved.
    public var logName: String? {
        switch self {
        case .none: nil
        case .awaitingAnswer: "awaiting_answer"
        case .heldForWork: "held_for_work"
        case .installing: "installing"
        }
    }
}

/// One line of the quit log (#663): whether a quit went ahead, and if not, why. The source, the reason and the update's
/// stage are closed sets, so the line holds no path, no user data and none of the sentence shown on screen (core tenets
/// 10 and 15). A support reader can tell a quit refused because work runs (`reason=busy`) from one refused because a
/// downloaded update waited for an answer (`reason=update_awaiting_answer`), and from a quit that went ahead
/// (`allowed=true`).
///
/// The format, one line per decision:
/// `quit: source=<source> allowed=<true|false> reason=<none|busy|update_installing_busy|update_awaiting_answer|update_held> [update=<awaiting_answer|held_for_work|installing>]`
/// The `update=` field is left out when no update was involved.
public struct QuitLogEntry: Equatable, Sendable {
    public let source: QuitSource
    /// Nil means the quit went ahead.
    public let refusal: QuitRefusal?
    /// Where an update the person started stood when the quit was decided; `.none` when none was involved.
    public let update: PendingUpdate

    public init(source: QuitSource, refusal: QuitRefusal?, update: PendingUpdate = .none) {
        self.source = source
        self.refusal = refusal
        self.update = update
    }

    /// The text written to the log, built from the closed sets above.
    public var text: String {
        var text = "quit: source=\(source.rawValue) allowed=\(refusal == nil) reason=\(refusal?.rawValue ?? "none")"
        if let update = update.logName { text += " update=\(update)" }
        return text
    }

    /// The log call. The only value marked public is `text`, built above from closed sets.
    public static func writeToSystemLog(_ entry: QuitLogEntry) {
        AppLog.quit.info("\(entry.text, privacy: .public)")
    }
}
