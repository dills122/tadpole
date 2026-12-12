import Foundation
import XCTest

/// The module graph is a rule, not a habit (ADR-6, swift-arch WP4). It is read from `Package.swift` and from the
/// `import` lines of every target, so it needs no build:
///
/// - every module a target imports is a declared dependency (SwiftPM lets an undeclared one compile through a
///   neighbour; the next change to that neighbour then breaks it from far away);
/// - the layers only point down: Client, then Core, then UI, then the features, then App, then the executable;
/// - a feature never depends on another feature, except the one flow they share (Remove reaches Enroll's normal half).
final class PackageGraphTests: XCTestCase {
    /// Lower layers first. A target may depend only on a lower layer, or on a feature named in `allowedFeatureEdges`.
    static let layers: [[String]] = [
        ["TadpoleClient"],
        ["TadpoleCore"],
        ["TadpoleUI"],
        ["TadpoleRepos", "TadpoleWorktrees", "TadpoleEnroll", "TadpoleSpace", "TadpoleCleanup", "TadpoleRemove", "TadpoleSettings", "TadpoleSetup"],
        ["TadpoleApp"],
        ["TadpoleMenuBar"],
    ]
    /// The one feature-to-feature edge that exists on purpose, until removal is consolidated (ADR-6.2).
    static let allowedFeatureEdges: Set<String> = ["TadpoleRemove->TadpoleEnroll"]

    struct Target {
        let name: String
        let isTest: Bool
        let path: String
        let dependencies: [String]
        let excluded: [String]
    }

    private static var packageDirectory: URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    }

    // MARK: Reading the manifest

    static func targets(manifest: String) -> [Target] {
        // Full-line comments only: a `//` inside a URL string is not a comment.
        let text = manifest.split(separator: "\n", omittingEmptySubsequences: false)
            .filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }
            .joined(separator: "\n")
        let opener = try! NSRegularExpression(pattern: #"\.(target|executableTarget|testTarget)\("#)
        var found: [Target] = []
        for match in opener.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            let kind = String(text[Range(match.range(at: 1), in: text)!])
            let bodyStart = Range(match.range, in: text)!.upperBound
            guard let body = balanced(text, from: bodyStart, open: "(", close: ")") else { continue }
            guard let name = firstString(after: "name:", in: body) else { continue }
            found.append(Target(
                name: name, isTest: kind == "testTarget", path: firstString(after: "path:", in: body) ?? "Sources/\(name)",
                dependencies: strings(inListAfter: "dependencies:", in: body).filter { $0.hasPrefix("Tadpole") },
                excluded: strings(inListAfter: "exclude:", in: body)))
        }
        return found
    }

    /// The text from `start` to the bracket that closes the one already opened.
    private static func balanced(_ text: String, from start: String.Index, open: Character, close: Character) -> String? {
        var depth = 1, index = start, inString = false
        while index < text.endIndex {
            let c = text[index]
            if c == "\"" { inString.toggle() } else if !inString {
                if c == open { depth += 1 } else if c == close {
                    depth -= 1
                    if depth == 0 { return String(text[start..<index]) }
                }
            }
            index = text.index(after: index)
        }
        return nil
    }

    private static func firstString(after label: String, in body: String) -> String? {
        guard let r = body.range(of: label) else { return nil }
        let rest = body[r.upperBound...]
        guard let open = rest.firstIndex(of: "\"") else { return nil }
        let afterOpen = rest.index(after: open)
        guard let close = rest[afterOpen...].firstIndex(of: "\"") else { return nil }
        return String(rest[afterOpen..<close])
    }

    private static func strings(inListAfter label: String, in body: String) -> [String] {
        guard let r = body.range(of: label), let open = body[r.upperBound...].firstIndex(of: "["),
              let list = balanced(body, from: body.index(after: open), open: "[", close: "]")
        else { return [] }
        let quoted = try! NSRegularExpression(pattern: #""([^"]+)""#)
        return quoted.matches(in: list, range: NSRange(list.startIndex..., in: list)).map { String(list[Range($0.range(at: 1), in: list)!]) }
    }

    // MARK: Reading the sources

    /// The `Tadpole…` modules a target's own files import. A folder that is another target's path (Sources/App/Main
    /// inside Sources/App) or is excluded belongs to that one.
    static func imports(of target: Target, among all: [Target], root: URL) -> Set<String> {
        let base = root.appendingPathComponent(target.path).standardizedFileURL
        let skipped = all.map { root.appendingPathComponent($0.path).standardizedFileURL.path }.filter { $0.hasPrefix(base.path + "/") }
            + target.excluded.map { base.appendingPathComponent($0).standardizedFileURL.path }
        let pattern = try! NSRegularExpression(pattern: #"^\s*(?:@testable\s+)?import\s+(Tadpole\w+)"#, options: .anchorsMatchLines)
        var modules: Set<String> = []
        let files = FileManager.default.enumerator(at: base, includingPropertiesForKeys: nil)
        while let url = files?.nextObject() as? URL {
            let path = url.standardizedFileURL.path
            if skipped.contains(where: { path == $0 || path.hasPrefix($0 + "/") }) { continue }
            guard url.pathExtension == "swift", let source = try? String(contentsOf: url, encoding: .utf8) else { continue }
            for m in pattern.matches(in: source, range: NSRange(source.startIndex..., in: source)) {
                modules.insert(String(source[Range(m.range(at: 1), in: source)!]))
            }
        }
        return modules
    }

    // MARK: The rules

    private func loadPackage() throws -> (targets: [Target], root: URL) {
        let root = Self.packageDirectory
        let manifest = try String(contentsOf: root.appendingPathComponent("Package.swift"), encoding: .utf8)
        let targets = Self.targets(manifest: manifest)
        XCTAssertGreaterThan(targets.count, 10, "the manifest was not read")
        return (targets, root)
    }

    func testEveryImportedModuleIsADeclaredDependency() throws {
        let (targets, root) = try loadPackage()
        var problems: [String] = []
        for target in targets {
            let imported = Self.imports(of: target, among: targets, root: root)
            for module in imported.subtracting(target.dependencies).sorted() where module != target.name {
                problems.append("\(target.name) imports \(module) but does not declare it")
            }
        }
        XCTAssertEqual(problems, [], "Declare every module a target imports in Package.swift")
    }

    func testLayersOnlyPointDownAndFeaturesDoNotImportFeatures() throws {
        let (targets, _) = try loadPackage()
        let rank = Dictionary(uniqueKeysWithValues: Self.layers.enumerated().flatMap { index, names in names.map { ($0, index) } })
        var problems: [String] = []
        // Test-only helpers (Tests/...) sit outside the layers; tests may depend on anything.
        for target in targets where !target.isTest && !target.path.hasPrefix("Tests/") {
            guard let from = rank[target.name] else {
                problems.append("\(target.name) is in no layer: add it to PackageGraphTests.layers")
                continue
            }
            for dependency in target.dependencies {
                guard let to = rank[dependency] else {
                    problems.append("\(dependency) is in no layer: add it to PackageGraphTests.layers")
                    continue
                }
                if to < from { continue }
                if Self.allowedFeatureEdges.contains("\(target.name)->\(dependency)") { continue }
                problems.append("\(target.name) -> \(dependency) points sideways or up")
            }
        }
        XCTAssertEqual(problems, [], "Layers: Client, Core, UI, features, App, executable (ADR-6)")
    }

    func testTheOneAllowedFeatureEdgeStillExists() throws {
        // A stale allow-list entry would permit an edge nobody remembers: remove it when the edge goes away.
        let (targets, _) = try loadPackage()
        let edges = Set(targets.filter { !$0.isTest }.flatMap { t in t.dependencies.map { "\(t.name)->\($0)" } })
        XCTAssertEqual(Self.allowedFeatureEdges.subtracting(edges), [], "an allowed edge no longer exists: drop it from the list")
    }

    // MARK: The reader

    func testTheManifestReaderFindsTargetsPathsAndDependencies() {
        let manifest = """
        let package = Package(targets: [
            // a comment
            .target(name: "TadpoleClient", path: "Sources/Client"),
            .target(name: "TadpoleSpace", dependencies: ["TadpoleClient", "TadpoleCleanup"], path: "Sources/Space"),
            .executableTarget(name: "TadpoleMenuBar", dependencies: ["TadpoleApp"], path: "Sources/App/Main"),
        ])
        """
        let parsed = Self.targets(manifest: manifest)
        XCTAssertEqual(parsed.map(\.name), ["TadpoleClient", "TadpoleSpace", "TadpoleMenuBar"])
        XCTAssertEqual(parsed[1].dependencies, ["TadpoleClient", "TadpoleCleanup"])
        XCTAssertEqual(parsed[2].path, "Sources/App/Main")
    }
}
