import AppKit
import SwiftUI
import XCTest
@testable import TreepoolApp
import TreepoolUI

/// Owner screenshot 2026-12-08 (issue #224): in the repository detail view the worktree list
/// painted on top of the header and the tab row and its last rows over "Quit Tadpole".
/// These tests lay the column out the way `MenuBarContentView` does, at the real popover
/// width, and check frames, not pixels: the scroll area must stay between the fixed
/// regions above and below it, inside the host, and its content must still scroll.
@MainActor
final class PopoverListLayoutTests: XCTestCase {
    static let width: CGFloat = 320
    static let maxList: CGFloat = 360

    /// Frame of a fixed region, in the host's top-left coordinate space.
    struct Frames: PreferenceKey {
        static let defaultValue: [String: CGRect] = [:]
        static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
            value.merge(nextValue()) { $1 }
        }
    }

    func marked<V: View>(_ name: String, _ view: V) -> some View {
        view.background(GeometryReader { proxy in
            Color.clear.preference(key: Frames.self, value: [name: proxy.frame(in: .named("popover"))])
        })
    }

    /// 18 worktree rows of two or three lines, long branch names, like the screenshot.
    func worktreeRows() -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(0..<18, id: \.self) { i in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text("ao/treepool-\(100 + i)/a-fairly-long-branch-name-for-row-\(i)")
                            .font(.body.weight(.medium)).lineLimit(1)
                        Text("linked").font(.caption2)
                    }
                    Text("managed clean current").font(.caption)
                    if i % 2 == 0 { Text("files not measured").font(.caption) }
                }
            }
        }
    }

    /// The detail column as `MenuBarContentView` builds it: fixed header, tab row, list, footer.
    func column<List: View>(_ list: List) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            marked("header", VStack(alignment: .leading, spacing: 10) {
                Text("Tadpole").font(.title3.bold())
                Text("1 repository, 18 worktrees").font(.callout)
                Text("3 items need attention. See Settings and attention.").font(.callout)
                Text("Launcher coverage")
                Text("Settings and attention")
            })
            Divider()
            Text("treepool").font(.headline)
            marked("tabs", Picker("Screen", selection: .constant(0)) {
                Text("Worktrees").tag(0)
                Text("Space").tag(1)
                Text("Cleanup").tag(2)
            }.pickerStyle(.segmented).labelsHidden())
            list
            Divider()
            marked("footer", Text("Quit Tadpole"))
        }
        .padding(12)
        .frame(width: Self.width)
        .coordinateSpace(name: "popover")
    }

    struct Laid {
        let host: NSHostingView<AnyView>
        let scroll: NSScrollView
        let frames: [String: CGRect]
        /// The scroll area's painted frame in the host's top-left coordinate space.
        let list: CGRect
    }

    func lay<V: View>(_ view: V) throws -> Laid {
        var captured: [String: CGRect] = [:]
        let root = AnyView(view.onPreferenceChange(Frames.self) { captured = $0 })
        let host = NSHostingView(rootView: root)
        let size = host.fittingSize
        host.frame = CGRect(origin: .zero, size: size)
        // A window gives AppKit-backed SwiftUI views their real geometry.
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
        host.layoutSubtreeIfNeeded()
        let scroll = try XCTUnwrap(Self.scrollViews(in: host).max { $0.frame.height < $1.frame.height }, "no scroll area")
        var list = host.convert(scroll.bounds, from: scroll)
        if !host.isFlipped { list.origin.y = host.bounds.height - list.maxY }
        return Laid(host: host, scroll: scroll, frames: captured, list: list)
    }

    static func scrollViews(in view: NSView) -> [NSScrollView] {
        (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(scrollViews(in:))
    }

    func assertBounded(_ laid: Laid, file: StaticString = #filePath, line: UInt = #line) throws {
        let header = try XCTUnwrap(laid.frames["header"], file: file, line: line)
        let tabs = try XCTUnwrap(laid.frames["tabs"], file: file, line: line)
        let footer = try XCTUnwrap(laid.frames["footer"], file: file, line: line)
        let list = laid.list
        XCTAssertFalse(list.intersects(header), "list \(list) paints over the header \(header)", file: file, line: line)
        XCTAssertFalse(list.intersects(tabs), "list \(list) paints over the tab row \(tabs)", file: file, line: line)
        XCTAssertFalse(list.intersects(footer), "list \(list) paints over the footer \(footer)", file: file, line: line)
        XCTAssertGreaterThanOrEqual(list.minY, tabs.maxY, "list starts below the tab row", file: file, line: line)
        XCTAssertLessThanOrEqual(list.maxY, footer.minY, "list ends above the footer", file: file, line: line)
        XCTAssertLessThanOrEqual(list.height, Self.maxList + 0.5, "list is capped", file: file, line: line)
        XCTAssertLessThanOrEqual(list.maxY, laid.host.bounds.height, "list stays inside the popover", file: file, line: line)
        // Taller content must scroll inside that definite height, not grow the area.
        let content = try XCTUnwrap(laid.scroll.documentView, file: file, line: line)
        XCTAssertGreaterThan(content.frame.height, laid.scroll.frame.height + 1, "content scrolls", file: file, line: line)
    }

    func testEighteenRowWorktreeListStaysBetweenTheTabRowAndTheFooter() throws {
        let laid = try lay(column(BoundedScroll(maxHeight: Self.maxList) {
            self.worktreeRows().frame(maxWidth: .infinity, alignment: .leading)
        }))
        try assertBounded(laid)
    }

    func testTheHostIsNoTallerThanItsFixedPartsPlusTheCap() throws {
        let laid = try lay(column(BoundedScroll(maxHeight: Self.maxList) {
            self.worktreeRows().frame(maxWidth: .infinity, alignment: .leading)
        }))
        let header = try XCTUnwrap(laid.frames["header"])
        let footer = try XCTUnwrap(laid.frames["footer"])
        XCTAssertEqual(laid.host.bounds.height, footer.maxY + 12, accuracy: 1, "window ends at the footer")
        XCTAssertLessThan(laid.host.bounds.height, header.height + Self.maxList + 200)
    }

    func testAShortListKeepsItsOwnHeight() throws {
        let laid = try lay(column(BoundedScroll(maxHeight: Self.maxList) {
            Text("one row").frame(height: 30).frame(maxWidth: .infinity, alignment: .leading)
        }))
        XCTAssertEqual(laid.list.height, 30, accuracy: 1)
    }
}
