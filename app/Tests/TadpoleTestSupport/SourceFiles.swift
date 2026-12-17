import Foundation

// The app's own files, found from `repoRoot()` so a test never walks up from its own `#filePath` (#451 R1).
// The source-reading tests read these because an offscreen view exposes no accessibility tree or key equivalent.

/// The Swift package folder (`app/`).
public func appDirectory() -> URL { repoRoot().appendingPathComponent("app") }

/// `app/Sources`, or a file or folder under it.
public func appSourceURL(_ relative: String = "") -> URL {
    let sources = appDirectory().appendingPathComponent("Sources")
    return relative.isEmpty ? sources : sources.appendingPathComponent(relative)
}

/// The text of `app/Sources/<relative>`.
public func appSource(_ relative: String) throws -> String {
    try String(contentsOf: appSourceURL(relative), encoding: .utf8)
}

/// `app/Tests`: every test target's files.
public func appTestsURL() -> URL { appDirectory().appendingPathComponent("Tests") }

/// A captured `tadpole setup` or `tadpole launchers` answer: `app/Tests/TadpoleSetupTests/Fixtures/<name>.json`.
public func setupFixtureURL(_ name: String) -> URL {
    appTestsURL().appendingPathComponent("TadpoleSetupTests/Fixtures/\(name).json")
}

/// The text of a Setup fixture (`setupFixtureURL`).
public func setupFixture(_ name: String) throws -> String {
    try String(contentsOf: setupFixtureURL(name), encoding: .utf8)
}


/// Every Swift file under `app/Tests` (name and text) except the caller's own, which names what it looks for. The
/// "no test builds the real X" checks read these.
public func appTestSources(skipping caller: StaticString = #filePath) throws -> [(name: String, text: String)] {
    let me = URL(fileURLWithPath: "\(caller)").lastPathComponent
    var found: [(String, String)] = []
    for case let url as URL in FileManager.default.enumerator(at: appTestsURL(), includingPropertiesForKeys: nil)!
    where url.pathExtension == "swift" && url.lastPathComponent != me {
        found.append((url.lastPathComponent, try String(contentsOf: url, encoding: .utf8)))
    }
    return found
}
