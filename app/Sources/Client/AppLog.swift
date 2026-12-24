import Foundation
import os

/// What the app writes to the system log (Console.app, `log show`). It stays on this Mac: no telemetry, no
/// network (core tenet 10). The text never holds a repository path, a branch or worktree name, or anything the
/// daemon said (tenet 15): an error is logged by its kind only. The only values marked public are `kind` and the text
/// of a closed-set log entry (`entry.text`).
public enum AppLog {
    /// The bundle identifier of the app (`scripts/make-app-bundle.sh`).
    public static let subsystem = "io.github.dills122.tadpole"

    /// Reads and refreshes that talk to the daemon.
    public static let daemon = Logger(subsystem: subsystem, category: "daemon")
    /// The link to the service: every change of its state, with a closed-set category (`ConnectionLog`).
    public static let connection = Logger(subsystem: subsystem, category: "connection")
    /// The cleanup and removal screens.
    public static let cleanup = Logger(subsystem: subsystem, category: "cleanup")
    /// Quit decisions: whether a quit went ahead and, if it was refused, why (`QuitLogEntry`, #663).
    public static let quit = Logger(subsystem: subsystem, category: "quit")
    /// The main window and the Dock icon: windows counted and closed, and each activation policy change (#959).
    public static let window = Logger(subsystem: subsystem, category: "window")

    /// The type of an error ("ClientError"), never its text: the text can carry a path or a daemon message.
    public static func kind(_ error: Error) -> String { String(describing: type(of: error)) }
}
