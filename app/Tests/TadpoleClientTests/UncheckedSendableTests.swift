import Foundation
import XCTest

/// #380 and checklist 6.2: every `@unchecked Sendable` and `nonisolated(unsafe)` in the app names, in one line
/// directly above it, what protects the state. The count may go down; a new site needs an owner-visible reason.
final class UncheckedSendableTests: XCTestCase {
    /// Sites left on 2026-12-09 after the review in #380. Lower it when one is removed; never raise it without a reason in the PR.
    static let allowedSites = 5

    func sites() throws -> [(file: String, line: Int, above: String)] {
        var sources = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { sources.deleteLastPathComponent() }
        sources.appendPathComponent("Sources")
        let files = try XCTUnwrap(FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil))
        var found: [(String, Int, String)] = []
        for case let url as URL in files where url.pathExtension == "swift" {
            let lines = try String(contentsOf: url, encoding: .utf8).components(separatedBy: "\n")
            for (i, line) in lines.enumerated() where line.contains("@unchecked Sendable") || line.contains("nonisolated(unsafe)") {
                if line.trimmingCharacters(in: .whitespaces).hasPrefix("//") { continue }
                let above = i > 0 ? lines[i - 1].trimmingCharacters(in: .whitespaces) : ""
                found.append((url.lastPathComponent, i + 1, above))
            }
        }
        return found
    }

    func testEverySiteSaysWhatProtectsItsState() throws {
        let all = try sites()
        XCTAssertFalse(all.isEmpty, "the scan found the sites")
        for s in all {
            XCTAssertTrue(s.above.hasPrefix("// Sendable: "), "\(s.file):\(s.line) has no '// Sendable: <what protects it>' line above it")
        }
    }

    func testTheNumberOfSitesDoesNotGrow() throws {
        XCTAssertLessThanOrEqual(try sites().count, Self.allowedSites)
    }
}
