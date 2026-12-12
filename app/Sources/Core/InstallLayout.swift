import Foundation

/// Where `tadpole setup` puts things under the person's home, and what its record says. One place, so the app's setup
/// screens, its login-item control, its shim check and its About page read the same paths (swift-arch WP4, ADR-6).
/// Pure: it builds paths and reads the one record file; it writes nothing.
public enum InstallLayout {
    public static func directory(home: String) -> String { "\(home)/.tadpole" }
    /// The record the setup program writes (`InstallRecord`).
    public static func recordPath(home: String) -> String { "\(directory(home: home))/install.json" }
    /// The `tadpole` command a setup installed.
    public static func installedProgramPath(home: String) -> String { "\(directory(home: home))/bin/tadpole" }
    /// The folder that holds the stand-in for git.
    public static func shimDirectory(home: String) -> String { "\(directory(home: home))/shimbin" }
    /// Where a source build puts the app (`scripts/make-app-bundle.sh`).
    public static func sourceBuildAppPath(home: String) -> String { "\(directory(home: home))/Tadpole.app" }
}

/// What `~/.tadpole/install.json` says about this Mac.
public enum InstallRecord: Equatable, Sendable {
    case missing
    case unreadable
    case version(String)

    /// Reads only the version. The program that wrote the file is the one that judges the rest.
    public static func read(home: String) -> InstallRecord {
        let url = URL(fileURLWithPath: InstallLayout.recordPath(home: home))
        guard FileManager.default.fileExists(atPath: url.path) else { return .missing }
        guard let object = object(at: url), let version = object["version"] as? String else { return .unreadable }
        return .version(version)
    }

    /// The app path setup recorded (for example `/Applications/Tadpole.app`), or nil when there is none. The command line
    /// reads the same field.
    public static func appPath(home: String) -> String? {
        guard let object = object(at: URL(fileURLWithPath: InstallLayout.recordPath(home: home))),
              let path = object["app_path"] as? String, !path.isEmpty
        else { return nil }
        return path
    }

    private static func object(at url: URL) -> [String: Any]? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    }
}
