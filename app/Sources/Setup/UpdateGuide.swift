import Foundation

/// How a person finishes an update from Terminal. The command line quits the running app while it upgrades (it asks the
/// recorded app to quit before replacing the programs), so the app cannot run it from its own window without closing
/// itself; the guide gives the line instead.
public enum UpdateGuide {
    /// The line to paste: the `tadpole` program inside the app, quoted for the shell, running `setup`.
    public static func command(appPath: String) -> String {
        "\(shellQuoted(appPath + "/Contents/Helpers/tadpole")) setup"
    }

    /// Single quotes around the text, each single quote inside written as `'\''`.
    static func shellQuoted(_ text: String) -> String {
        "'" + text.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }
}
