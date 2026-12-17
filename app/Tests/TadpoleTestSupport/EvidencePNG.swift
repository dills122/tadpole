import AppKit

/// The manual evidence switches: a render test writes its pictures as PNGs only when the environment variable it names
/// is set to a folder. Nothing sets these in CI, so a normal run draws and checks the same pictures and writes nothing.
public enum EvidencePNG {
    /// The folder `$variable` names, or nil when it is not set.
    public static func directory(_ variable: String) -> URL? {
        ProcessInfo.processInfo.environment[variable].map { URL(fileURLWithPath: $0, isDirectory: true) }
    }

    /// Writes `rep` as `<name>.png` in the folder `$variable` names, making the folder if needed; does nothing when the
    /// variable is not set. A caller that must not fail on a write uses `try?`.
    public static func write(_ rep: NSBitmapImageRep, _ name: String, to variable: String) throws {
        guard let dir = directory(variable) else { return }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try rep.representation(using: .png, properties: [:])?.write(to: dir.appendingPathComponent("\(name).png"))
    }
}
