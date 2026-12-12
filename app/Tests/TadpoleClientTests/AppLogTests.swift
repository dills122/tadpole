import Foundation
import XCTest
@testable import TadpoleClient

/// #379: what the app writes to the system log. Logs stay on the Mac, and nothing private goes in them
/// (core tenets 10 and 15, docs/standards/swift-macos-guide.md section 10).
final class AppLogTests: XCTestCase {
    struct LeakyError: Error, CustomStringConvertible {
        var description: String { "could not read /Users/someone/work/secret-repo on branch feature/private" }
    }

    func testTheSubsystemIsTheBundleIdentifier() {
        XCTAssertEqual(AppLog.subsystem, "io.github.dills122.tadpole")
    }

    func testAnErrorIsLoggedByKindOnly() {
        let kind = AppLog.kind(LeakyError())
        XCTAssertEqual(kind, "LeakyError")
        XCTAssertFalse(kind.contains("/"), "no path in the log text")
        XCTAssertFalse(kind.contains("secret"))
        XCTAssertEqual(AppLog.kind(ClientError.notConnected), "ClientError")
    }

    /// Every value marked public in a log call is `AppLog.kind(...)` or the connection entry's text (a closed-set
    /// category and a model type with its coding path, `ConnectionLogEntry`); a path, branch or message is never public.
    func testNothingButTheErrorKindIsEverLoggedPublic() throws {
        var sources = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { sources.deleteLastPathComponent() }
        sources.appendPathComponent("Sources")
        let files = try XCTUnwrap(FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil))
        var checked = 0
        for case let url as URL in files where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            for line in text.split(separator: "\n") where line.contains("privacy: .public") {
                checked += 1
                XCTAssertTrue(line.contains("AppLog.kind(") || line.contains("entry.text, privacy: .public"),
                              "\(url.lastPathComponent): \(line)")
            }
        }
        XCTAssertGreaterThan(checked, 0, "the scan found the log calls")
    }
}
