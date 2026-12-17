import Foundation

/// How a person finishes an update from Terminal (kept behind Details for alpha.5 and for ad hoc builds, #909). With
/// `--keep-app` the command line does not ask the running app to quit, so there is nothing to reopen afterwards.
public enum UpdateGuide {
    /// The line to paste: the `tadpole` program inside the app, quoted for the shell, running `setup --keep-app`.
    public static func command(appPath: String) -> String {
        "\(shellQuoted(appPath + "/Contents/Helpers/tadpole")) setup --keep-app"
    }

    /// Single quotes around the text, each single quote inside written as `'\''`.
    static func shellQuoted(_ text: String) -> String {
        "'" + text.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }
}
