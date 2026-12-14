import Foundation
import TadpoleClient

// Test-only helpers shared by the test targets. Not a product, never linked into the app.
// Kept under `app/Tests` so the source scans in the client tests also cover it.

/// The repository root, found from this file's own location (`app/Tests/TadpoleTestSupport`),
/// so it does not depend on which test target calls it.
public func repoRoot() -> URL {
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    return root
}

/// The shared golden files directory (`api/golden`).
public var goldenDirectory: URL { repoRoot().appendingPathComponent("api/golden") }

/// A file in `api/golden`, found from this file's own location (`app/Tests/TadpoleTestSupport`),
/// so it does not depend on which test target calls it.
public func goldenURL(_ name: String) -> URL {
    goldenDirectory.appendingPathComponent(name)
}

/// The golden JSON for `method`, optionally edited, decoded with the real client models.
public func golden<R: Codable & Sendable>(
    _ method: String, edit: (inout [String: Any]) -> Void = { _ in }
) throws -> R {
    let data = try Data(contentsOf: goldenURL("\(method).response.json"))
    var root = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = root["result"] as! [String: Any]
    edit(&result)
    root["result"] = result
    return try TadpoleCoding.makeDecoder().decode(
        RPCResponse<R>.self, from: JSONSerialization.data(withJSONObject: root)).result
}

/// A golden error reply, decoded with the real client models.
public func goldenError(_ name: String) throws -> RPCError {
    try TadpoleCoding.makeDecoder().decode(
        ErrorResponse.self, from: Data(contentsOf: goldenURL("\(name).json"))).error
}
