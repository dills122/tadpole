import Foundation

/// What the command line asks for (issue #263). Pure; the executable passes
/// `CommandLine.arguments.dropFirst()`.
public enum LaunchCommand: Equatable, Sendable {
    /// Start (or signal the running copy). `showWindow` is `--show-window`.
    case run(showWindow: Bool)
    case help
    /// An unknown `--flag`: refused, so a typo is never silently ignored.
    case invalid(String)
}

public enum LaunchArguments {
    public static let showWindowFlag = "--show-window"

    /// `--help` and `-h` win over everything. Unknown `--flags` are refused. Single-dash
    /// arguments (`-NSDocumentRevisionsDebugMode YES`, `-psn_...`) and bare words are ignored:
    /// macOS and Xcode add those on their own.
    public static func parse(_ arguments: [String]) -> LaunchCommand {
        if arguments.contains("--help") || arguments.contains("-h") { return .help }
        var showWindow = false
        for argument in arguments {
            if argument == showWindowFlag {
                showWindow = true
            } else if argument.hasPrefix("--") {
                return .invalid(argument)
            }
        }
        return .run(showWindow: showWindow)
    }

    public static func usage(program: String) -> String {
        """
        Usage: \(program) [--show-window] [--help]

        Tadpole's menu bar app.

          --show-window   Open the main window. If Tadpole is already running, ask that copy
                          to open it; otherwise start, and open it once the repository list
                          has loaded.
          -h, --help      Show this text and exit.

        Starting a second copy never starts a second app: it asks the running one to open its
        window and exits. Use this when the menu bar is too full to show the Tadpole icon
        (on a Mac with a notch, icons that do not fit are hidden).

        """
    }
}
