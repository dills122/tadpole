import Foundation
import XCTest

/// Rule 1 of `UILongList.swift`: the rows of every long list are lean. A `Toggle`, `Button`, `Menu`, `Link` or pointer
/// modifier in a row is what made Cleanup, Overview and Space choppy (issue #697). The scroll harness catches most of
/// them by counting AppKit views, but not all: inside a list row a bordered `Button` measured no AppKit view at all
/// (#700), so this reads the row types' sources too.
final class LeanRowSourceTests: XCTestCase {
    static var sources: URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { url.deleteLastPathComponent() }
        return url.appendingPathComponent("Sources")
    }

    /// The row types drawn by a `UILongList`, by file. Details shown only when a row is opened (Space's folders and
    /// their "Read the evidence" links, in `SpaceSectionView`) are not row types.
    static let rows: [(file: String, type: String)] = [
        ("Cleanup/CleanupView.swift", "CleanupRowView"),
        ("Repos/ReposView.swift", "RepoRowView"),
        ("Space/SpaceView.swift", "SpaceRowView"),
    ]

    /// A control type used as a call (`Button(`, `Menu {`), not a name that ends with one (`onToggle(`, `actionsMenu(`),
    /// and the pointer modifier.
    static let forbidden = try! NSRegularExpression(
        pattern: #"(^|[^A-Za-z0-9_.])(Button|Toggle|Menu|Link|Stepper|TextField)\s*[({]|\.uiPointer\(\)"#)

    /// The source of `struct <type>` up to the closing brace at the start of a line.
    func body(of type: String, in file: String) throws -> String {
        let text = try String(contentsOf: Self.sources.appendingPathComponent(file), encoding: .utf8)
        let start = try XCTUnwrap(text.range(of: "struct \(type)"), "\(type) is in \(file)")
        let rest = text[start.lowerBound...]
        let end = rest.range(of: "\n}\n")?.upperBound ?? rest.endIndex
        return String(rest[..<end])
    }

    func testLongListRowsUseOnlyTheLeanRowKit() throws {
        for (file, type) in Self.rows {
            let code = try body(of: type, in: file).split(separator: "\n")
                .filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") && !$0.trimmingCharacters(in: .whitespaces).hasPrefix("///") }
            for line in code.map(String.init) {
                let found = Self.forbidden.firstMatch(in: line, range: NSRange(line.startIndex..., in: line)) != nil
                XCTAssertFalse(found, "\(type) (\(file)) has a control in a long-list row; use the lean row kit: \(line)")
            }
        }
    }
}
