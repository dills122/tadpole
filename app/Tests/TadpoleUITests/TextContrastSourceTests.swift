import SwiftUI
import XCTest
@testable import TadpoleUI

/// UI pass 2 (docs/usability/ui-pass-2/): words are never drawn in system orange, red or green. Read against the
/// white window background in light, those colours measured 2.31:1, 3.57:1 and 2.22:1 [measured: NSColor resolved in
/// the aqua appearance, WCAG relative luminance], under the 4.5:1 floor for text up to 17 pt (docs/design/app-ui.md
/// 4.9). The words stay in the primary colour and the symbol beside them carries the colour (design 4.4: "text in the
/// system colour or primary, whichever meets 4.5:1 in both appearances"), so the status is still words plus a symbol.
final class TextContrastSourceTests: XCTestCase {
    /// The colours that fail 4.5:1 as text in light, and the names that resolve to them.
    static let colouredStyles = [
        ".orange", ".red", ".green", "Color.orange", "Color.red", "Color.green", "tone.color", "(tint)",
        "? .red", "? .green", "? .orange",
    ]

    /// Lines allowed to name a failing colour as text. None: the destructive button's red label was the last one (issue #600);
    /// its red is now a symbol (`Image`) beside primary words.
    static let allowed: Set<String> = []

    private func swiftSources() throws -> [(name: String, lines: [String])] {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources")
        let walker = try XCTUnwrap(FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil))
        var out: [(String, [String])] = []
        for case let url as URL in walker where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            out.append((url.lastPathComponent, text.components(separatedBy: "\n")))
        }
        XCTAssertGreaterThan(out.count, 30)
        return out
    }

    /// A `foregroundStyle` in a failing colour sits on a symbol: `Image(` on the same line or on the line before it.
    func testColouredForegroundsAreOnlyOnSymbols() throws {
        var offenders: [String] = []
        for (name, lines) in try swiftSources() {
            for (i, raw) in lines.enumerated() {
                let line = raw.trimmingCharacters(in: .whitespaces)
                guard !line.hasPrefix("//"), let start = line.range(of: ".foregroundStyle(") else { continue }
                let argument = String(line[start.upperBound...].prefix { $0 != "\n" })
                guard Self.colouredStyles.contains(where: { argument.contains($0) }) else { continue }
                let previous = i > 0 ? lines[i - 1].trimmingCharacters(in: .whitespaces) : ""
                if line.hasPrefix("Image(") || line.contains(" Image(") || previous.hasPrefix("Image(") { continue }
                let key = "\(name): \(line)"
                if !Self.allowed.contains(key) { offenders.append(key) }
            }
        }
        XCTAssertEqual(offenders, [], "words in orange, red or green fail 4.5:1 in light; use UIToneLabel")
    }

    /// Issue #600: accent-coloured text (a `.link` button) measured 4.02:1 on white in light, under 4.5:1. Only About's links are
    /// left, in the system link colour (5.26:1 [measured]); everything else is a bordered button with primary words, or, on a
    /// quiet one-row line (the sidebar update footer), a plain button whose words take `UITextColor.link` (`LinkTextContrastTests`).
    func testNoButtonIsDrawnAsAccentColouredLinkText() throws {
        var offenders: [String] = []
        for (name, lines) in try swiftSources() {
            for raw in lines {
                let line = raw.trimmingCharacters(in: .whitespaces)
                if !line.hasPrefix("//"), line.contains(".buttonStyle(.link)"), name != "AboutViews.swift" {
                    offenders.append("\(name): \(line)")
                }
            }
        }
        XCTAssertEqual(offenders, [], "use .bordered with primary words, or UITextColor.link words; not accent link text")
    }

    /// Issue #600: the destructive button's words are primary; its red is a symbol (allowed above: it sits on an `Image`).
    func testTheDestructiveButtonsWordsArePrimaryAndItsRedIsASymbol() throws {
        let sheet = try swiftSources().first { $0.name == "UISheet.swift" }
        let text = try XCTUnwrap(sheet).lines.joined(separator: "\n")
        XCTAssertTrue(text.contains("Image(systemName: symbol).foregroundStyle(spec.isEnabled ? Color.red"), "the red is on the symbol")
        XCTAssertFalse(text.contains("Image(systemName: \"trash\")"), "the trash can is a SheetSymbol the spec asks for, not drawn on every button (issue #612)")
        XCTAssertTrue(text.contains("Text(spec.title)"), "the words carry no colour of their own")
        XCTAssertFalse(text.contains(".tint(.red)"))
        XCTAssertFalse(text.contains("foregroundStyle(spec.isEnabled ? Color.red : Color.secondary)"))
    }

    /// The allowance list is not stale: each allowed line still exists, so it cannot hide a new one by accident.
    func testEveryAllowedLineStillExists() throws {
        let all = Set(try swiftSources().flatMap { file in
            file.lines.map { "\(file.name): \($0.trimmingCharacters(in: .whitespaces))" }
        })
        for key in Self.allowed { XCTAssertTrue(all.contains(key), "stale allowance: \(key)") }
    }

    /// UI pass 2 (the orchestrator's answer "A", 2026-12-10): no view uses the system secondary colour directly. Content takes
    /// `UITextColor.content` (primary: secondary measured 3.95:1 in light) and labels and hints take `UITextColor.hint`,
    /// so the choice is made once, in `Tokens.swift`, and a revert is one line there.
    func testNoViewUsesTheSystemSecondaryColourDirectly() throws {
        var offenders: [String] = []
        for (name, lines) in try swiftSources() where name != "Tokens.swift" {
            for raw in lines {
                let line = raw.trimmingCharacters(in: .whitespaces)
                guard !line.hasPrefix("//"), let start = line.range(of: ".foregroundStyle(") else { continue }
                let argument = line[start.upperBound...]
                guard argument.contains(".secondary") else { continue }
                let key = "\(name): \(line)"
                if !Self.allowed.contains(key) { offenders.append(key) }
            }
        }
        XCTAssertEqual(offenders, [], "use UITextColor.content for text people read, UITextColor.hint for labels and hints")
    }

    /// Content text is primary; labels and hints are secondary. A deliberate revert changes this test with it.
    func testContentIsPrimaryAndHintsAreSecondary() {
        XCTAssertEqual(String(describing: UITextColor.content), String(describing: HierarchicalShapeStyle.primary))
        XCTAssertEqual(String(describing: UITextColor.hint), String(describing: HierarchicalShapeStyle.secondary))
        XCTAssertNotEqual(String(describing: UITextColor.content), String(describing: UITextColor.hint))
    }
}
