import Foundation

/// What `~/.tadpole/install.json` says about this Mac.
public enum InstallRecord: Equatable, Sendable {
    case missing
    case unreadable
    case version(String)

    /// Reads only the version. The program that wrote the file is the one that judges the rest.
    public static func read(home: String) -> InstallRecord {
        let url = URL(fileURLWithPath: home).appendingPathComponent(".tadpole/install.json")
        guard FileManager.default.fileExists(atPath: url.path) else { return .missing }
        guard let data = try? Data(contentsOf: url),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let version = object["version"] as? String
        else { return .unreadable }
        return .version(version)
    }
}

/// Whether the app should offer the setup screen when it opens (docs/design/install-and-setup.md 5.4: when the
/// record is missing, or the app is newer than the record).
public enum SetupNeed: Equatable, Sendable {
    case notNeeded
    case firstTime
    case finishUpdating

    public static func decide(record: InstallRecord, bundleVersion: String?, hasBundledProgram: Bool) -> SetupNeed {
        // An app with no `tadpole` inside it (a build run from the command line) has nothing to run: stay quiet.
        guard hasBundledProgram else { return .notNeeded }
        switch record {
        case .missing, .unreadable:
            return .firstTime
        case .version(let installed):
            guard let bundleVersion else { return .notNeeded }
            return installed.compare(bundleVersion, options: .numeric) == .orderedAscending ? .finishUpdating : .notNeeded
        }
    }
}
