import Foundation
import XCTest

/// Composition has one root (ADR-6.5, swift-arch WP4): `main` builds one `AppEnvironment`, and no model, scene or helper
/// reaches for a process-wide singleton or a real daemon adapter by itself. Read from the sources, so it needs no build.
final class CompositionRootTests: XCTestCase {
    private var sources: URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources")
    }

    /// Every line of every source file, with its path and line number.
    private func lines() -> [(where: String, text: String)] {
        var found: [(String, String)] = []
        let files = FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil)
        while let url = files?.nextObject() as? URL {
            guard url.pathExtension == "swift" else { continue }
            let text = (try? String(contentsOf: url, encoding: .utf8)) ?? ""
            for (index, line) in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
                found.append(("\(url.path.replacingOccurrences(of: sources.path + "/", with: "")):\(index + 1)", String(line)))
            }
        }
        return found
    }

    private func code(_ line: String) -> String {
        line.range(of: "//").map { String(line[..<$0.lowerBound]) } ?? line
    }

    func testNoDefaultArgumentOrPropertyDefaultNamesASharedSingleton() throws {
        // `x: Type = .shared`, `x: Type = Type.shared`. A call such as `NSApplication.shared.activate()` has no `: Type =`.
        let pattern = try NSRegularExpression(pattern: #":\s*[A-Za-z0-9_<>?.\[\]]+\s*=\s*(?:[A-Za-z0-9_]+)?\.shared\b"#)
        let hits = lines().filter { line in
            let text = code(line.text)
            return pattern.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)) != nil
        }.map { "\($0.where): \($0.text.trimmingCharacters(in: .whitespaces))" }
        XCTAssertEqual(hits, [], "A default must not name a .shared singleton: pass it in from main (ADR-6.5)")
    }

    func testNoModelFallsBackToARealDaemonAdapter() throws {
        let hits = lines().filter { line in
            code(line.text).range(of: #"\?\?\s*Daemon[A-Za-z]+\("#, options: .regularExpression) != nil
        }.map { "\($0.where): \($0.text.trimmingCharacters(in: .whitespaces))" }
        XCTAssertEqual(hits, [], "Adapters are built once, in AppEnvironment.daemonBacked (ADR-6.5)")
    }

    func testTheDaemonAdaptersAreBuiltOnlyInTheEnvironment() throws {
        // The adapters named in `AppEnvironment.daemonBacked`: no other file under Sources/App builds one.
        let adapters = try NSRegularExpression(
            pattern: #"\bDaemon(ReposSource|RepoActions|CoverageSource|WorktreeRemoval|ForceRemoval|WorktreesSource|CleanupPerformer|SettingsPerformer)\(client:"#)
        let hits = lines().filter { line in
            guard line.where.hasPrefix("App/"), !line.where.hasPrefix("App/AppEnvironment.swift") else { return false }
            let text = code(line.text)
            return adapters.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)) != nil
        }.map { "\($0.where): \($0.text.trimmingCharacters(in: .whitespaces))" }
        XCTAssertEqual(hits, [], "Build adapters in AppEnvironment.daemonBacked only")
    }
}
