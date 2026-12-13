import Foundation

/// The picker returns a literal path. Only an edit in the text field opts into trimming and ~ expansion.
public enum EnrollPath: Equatable, Sendable {
    case typed(String)
    case picked(String)

    public var text: String {
        get {
            switch self {
            case .typed(let value), .picked(let value): return value
            }
        }
        set {
            if newValue != text { self = .typed(newValue) }
        }
    }

    /// Check syntax only. SwiftUI reads this on every edit, before any home lookup or disk access.
    public var canSubmit: Bool {
        switch self {
        case .picked(let path): return Self.isAbsolute(path)
        case .typed(let raw): return Self.typedPath(raw) != nil
        }
    }

    public var action: RepoAction? {
        switch self {
        case .picked(let path):
            guard Self.isAbsolute(path) else { return nil }
            return .enroll(path: path, picked: true)
        case .typed(let raw):
            guard let path = Self.normalized(raw) else { return nil }
            return .enroll(path: path)
        }
    }

    private static func isAbsolute(_ path: String) -> Bool { path.hasPrefix("/") && path.count > 1 }

    private static func typedPath(_ raw: String) -> String? {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return isAbsolute(text) || text == "~" || text.hasPrefix("~/") ? text : nil
    }

    public static func normalized(_ raw: String, home: String = NSHomeDirectory()) -> String? {
        guard var text = typedPath(raw) else { return nil }
        if text == "~" { text = home } else if text.hasPrefix("~/") { text = home + String(text.dropFirst(1)) }
        guard isAbsolute(text) else { return nil }
        let path = URL(filePath: text, directoryHint: .isDirectory).standardized.path
        return path == "/" ? nil : path
    }
}
