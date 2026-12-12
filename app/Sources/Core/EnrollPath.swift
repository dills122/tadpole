import Foundation

/// Turns what the user typed into an absolute path, or nil when it cannot be one. The
/// daemon refuses relative paths, so the app asks for an absolute one instead of guessing.
public enum EnrollPath {
    public static func normalized(_ raw: String, home: String = NSHomeDirectory()) -> String? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if text == "~" { text = home } else if text.hasPrefix("~/") { text = home + String(text.dropFirst(1)) }
        guard text.hasPrefix("/"), text.count > 1 else { return nil }
        return URL(fileURLWithPath: text).standardizedFileURL.path
    }
}
