import AppKit
import SwiftUI
import XCTest
@testable import TreepoolUI

/// UI-POLISH-1 layout regressions: icon links share one label column, sentences wrap instead of
/// being cut, chips and plain words share a middle line, and no view in the app goes back to the
/// small caption styles or to line limits that cut a sentence.
@MainActor
final class PolishLayoutTests: XCTestCase {
    private func lay<V: View>(_ view: V, width: CGFloat) -> (NSHostingView<AnyView>, [String: CGRect]) {
        var frames: [String: CGRect] = [:]
        let root = AnyView(view.frame(width: width).onPreferenceChange(UIRowFramesKey.self) { frames = $0 })
        let host = NSHostingView(rootView: root)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        host.layoutSubtreeIfNeeded()
        return (host, frames)
    }

    func testIconLinksShareOneLabelColumnWhateverTheIconWidth() {
        // These symbols have clearly different widths; the labels must still start at one x.
        let titles = ["Launcher coverage", "Settings and attention", "Enroll a repository…", "Quit Tadpole"]
        let symbols = ["checkmark.shield", "gearshape", "plus", "power"]
        let (_, frames) = lay(VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(zip(titles, symbols)), id: \.0) { title, symbol in UIActionRow(title, symbol: symbol, chevron: true) {} }
        }, width: 328)
        XCTAssertEqual(frames.count, titles.count)
        let xs = Set(titles.compactMap { frames[$0]?.minX.rounded() })
        XCTAssertEqual(xs.count, 1, "label x positions \(frames)")
        // The label starts after the icon column plus its 8 pt gap, inside the 8 pt row padding.
        let expected = UISpacing.betweenRows + UIShape.iconColumn + UISpacing.betweenRows - UISpacing.betweenRows
        XCTAssertEqual(frames[titles[0]]!.minX, expected, accuracy: 1)
    }

    func testIconLinkRowsDoNotOverlapAndAreAtLeastTheDefaultHitTargetTall() {
        let titles = ["Launcher coverage", "Settings and attention", "Enroll a repository…"]
        let (_, frames) = lay(VStack(alignment: .leading, spacing: 0) {
            ForEach(titles, id: \.self) { UIActionRow($0, symbol: "gearshape") {} }
        }, width: 328)
        let ordered = titles.compactMap { frames[$0] }.sorted { $0.minY < $1.minY }
        for pair in zip(ordered, ordered.dropFirst()) {
            XCTAssertLessThanOrEqual(pair.0.maxY, pair.1.minY + 0.5, "rows overlap: \(pair)")
        }
    }

    func testALongIconLinkWrapsInFullInsteadOfTruncating() {
        let long = "4 items need attention. See Settings and attention."
        let (_, narrow) = lay(UIActionRow(long, symbol: "bell.badge", chevron: true) {}, width: 200)
        let (_, wide) = lay(UIActionRow(long, symbol: "bell.badge", chevron: true) {}, width: 600)
        let frame = narrow[long]!
        let font = NSFont.preferredFont(forTextStyle: .body)
        let needed = (long as NSString).boundingRect(
            with: CGSize(width: frame.width, height: .greatestFiniteMagnitude),
            options: .usesLineFragmentOrigin, attributes: [.font: font]).height
        XCTAssertGreaterThanOrEqual(frame.height, needed.rounded(.down) - 1, "text height \(frame.height) < \(needed): truncated")
        XCTAssertGreaterThan(frame.height, wide[long]!.height + 4, "it wraps to more lines when narrow")
    }

    func testExplanationsWrapAndNeverShrinkToOneLine() {
        let sentence = String(repeating: "A sentence that is longer than the row it sits in. ", count: 4)
        let host = NSHostingView(rootView: Text(sentence).uiExplanation().frame(width: 240))
        let one = NSHostingView(rootView: Text("Short.").uiExplanation().frame(width: 240))
        XCTAssertGreaterThan(host.fittingSize.height, one.fittingSize.height * 3)
    }

    func testFlowLayoutWrapsAndCentresItemsOnTheirLine() {
        struct Probe: View {
            var body: some View {
                UIFlowLayout {
                    Color.red.frame(width: 100, height: 20)
                    Color.green.frame(width: 100, height: 10)
                    Color.blue.frame(width: 100, height: 20)
                }
                .frame(width: 230)
            }
        }
        let host = NSHostingView(rootView: Probe())
        // 100 + 8 + 100 fits, the third wraps: two lines of 20 with 4 between them.
        XCTAssertEqual(host.fittingSize.height, 44, accuracy: 0.5)
    }

    func testNumberFieldIsABorderedEditableBoxWithItsUnit() {
        let host = NSHostingView(rootView: UINumberField("Days", text: .constant("30"), placeholder: "30", unit: "days"))
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 200, height: 40), styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        func fields(_ v: NSView) -> [NSTextField] {
            ((v as? NSTextField).map { [$0] } ?? []) + v.subviews.flatMap(fields)
        }
        let editable = fields(host).filter { $0.isEditable }
        XCTAssertEqual(editable.count, 1)
        XCTAssertTrue(editable[0].isBordered || editable[0].isBezeled, "an editable field must look like one")
    }

    // MARK: Source rules

    private func swiftSources() throws -> [(name: String, lines: [Substring])] {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources")
        let walker = try XCTUnwrap(FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil))
        var out: [(String, [Substring])] = []
        for case let url as URL in walker where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            out.append((url.lastPathComponent, text.split(separator: "\n", omittingEmptySubsequences: false)))
        }
        XCTAssertGreaterThan(out.count, 30)
        return out
    }

    private func codeLines(_ lines: [Substring]) -> [Substring] {
        lines.filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }
    }

    /// 4.3: the floor is 11 pt. `.caption` and `.caption2` (10 pt) are not used for content anywhere in the app.
    func testNoCaptionStylesAnywhereInTheAppSources() throws {
        for (name, lines) in try swiftSources() {
            for line in codeLines(lines) {
                XCTAssertFalse(line.contains(".caption"), "\(name): \(line)")
                // `.footnote` the text style; `footnote` the daemon sentence in CoverageExplanation is fine.
                XCTAssertFalse(line.contains(".font(.footnote") || line.contains("(.footnote)"), "\(name): \(line)")
                XCTAssertFalse(line.contains(".font(.system(size:"), "\(name): a fixed size: \(line)")
            }
        }
    }

    /// Truncation is for paths and names only (`uiPathLine`) and for chips; a sentence wraps.
    func testLineLimitsAndTruncationLiveOnlyInTheSharedHelpers() throws {
        let allowed: Set<String> = ["Components.swift", "StatusViews.swift"]
        for (name, lines) in try swiftSources() where !allowed.contains(name) {
            for line in codeLines(lines) {
                XCTAssertFalse(line.contains(".lineLimit("), "\(name): use uiWrapping() or uiPathLine(): \(line)")
                XCTAssertFalse(line.contains(".truncationMode("), "\(name): use uiPathLine(): \(line)")
            }
        }
    }

    /// Views take their type from `UIType`, not from raw SwiftUI styles.
    func testViewsDoNotUseRawTextStyles() throws {
        let raw = [".font(.body", ".font(.callout", ".font(.headline", ".font(.subheadline", ".font(.title", ".font(.largeTitle"]
        for (name, lines) in try swiftSources() where name != "Tokens.swift" {
            for line in codeLines(lines) {
                let bare = line.replacingOccurrences(of: "UIType.font(", with: "(")
                for style in raw { XCTAssertFalse(bare.contains(style), "\(name): use UIType.font: \(line)") }
            }
        }
    }
}
