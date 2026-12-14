import AppKit
import Foundation
import TadpoleCore
import TadpoleSettings

/// The one way Tadpole quits: the popover's Quit, the app menu's Quit (Command-Q) and the quit Apple Event (Sparkle's
/// installer after Install and Relaunch, a Terminal `tadpole setup` or `--rollback`, the Dock, logging out).
///
/// Why it exists (FIX-UPDATE-RELAUNCH, 2026-12-10): AppKit drops `NSApplication.terminate` WITHOUT asking the app delegate
/// while a sheet is attached to a window [measured: a scratch build of the app and a plain AppKit program]. Check now was
/// in the About sheet then, so the sheet was open whenever the person pressed it, Sparkle's quit for Install and Relaunch
/// was dropped, its installer waited, and the app had to be force quit. (Check now moved to Settings, a page, on
/// 2026-12-11; any sheet can still be open when Sparkle quits.) So the quit guard is asked HERE, before AppKit sees the quit:
/// - refused (work runs, or an update waits for an answer or for a result, `WorkGuard.answerQuit`): the sentence is shown
///   and nothing is closed;
/// - allowed: the attached sheets are ended, then the app terminates. `applicationShouldTerminate` still answers last, from
///   the same guard, for any terminate that does not come through here.
///
/// Every decision is written once to the quit log (`QuitLogEntry`, #663), with where the quit came from.
@MainActor
public final class QuitRequest {
    /// The app's own, with the real sheets, alert and terminate. Built here only; tests build their own with fakes.
    public static let shared = QuitRequest(
        workGuard: .shared, sheets: AppKitAttachedSheets(), notice: AlertQuitNotice.shared,
        terminate: { NSApplication.shared.terminate(nil) })

    private let workGuard: WorkGuard
    private let sheets: AttachedSheets
    private let notice: QuitNotice
    private let terminate: @MainActor () -> Void

    /// True while an allowed quit is terminating the app. The terminate asks `applicationShouldTerminate` for this same
    /// quit; the delegate reads this so it neither decides nor logs it a second time.
    public private(set) var isAnswering = false

    public init(workGuard: WorkGuard, sheets: AttachedSheets, notice: QuitNotice, terminate: @escaping @MainActor () -> Void) {
        self.workGuard = workGuard
        self.sheets = sheets
        self.notice = notice
        self.terminate = terminate
    }

    /// True: the quit goes ahead. False: it was refused and the person was told why. `source` is where the person (or the
    /// sender) asked; it goes to the quit log as it is.
    @discardableResult
    public func request(source: QuitSource) -> Bool {
        if let sentence = workGuard.answerQuit(source: source) {
            notice.tellStillWorking(sentence)
            return false
        }
        isAnswering = true
        defer { isAnswering = false }
        sheets.closeAll()
        terminate()
        return true
    }
}

/// The sheets attached to the app's windows. Ended before an allowed quit, because AppKit drops a quit while one is open.
@MainActor
public protocol AttachedSheets {
    func closeAll()
}

/// Nothing to close (tests that do not care).
@MainActor
struct NoAttachedSheets: AttachedSheets {
    func closeAll() {}
}

/// The real windows. Called only for a quit that goes ahead, just before `terminate`.
@MainActor
struct AppKitAttachedSheets: AttachedSheets {
    func closeAll() {
        // A sheet can carry a sheet of its own: end the innermost first. Bounded, so a sheet that will not end cannot
        // keep the quit spinning; `terminate` then behaves as it did before.
        for _ in 0..<8 {
            let parents = NSApplication.shared.windows.filter { $0.attachedSheet != nil }
            if parents.isEmpty { return }
            for window in parents {
                if let sheet = window.attachedSheet, sheet.attachedSheet == nil { window.endSheet(sheet) }
            }
        }
    }
}
