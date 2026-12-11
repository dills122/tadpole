import AppKit
import SwiftUI
import XCTest
@testable import TadpoleUI

@MainActor
final class BoundedColumnTests: XCTestCase {
    private struct Frames: PreferenceKey {
        static let defaultValue: [String: CGRect] = [:]
        static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
            value.merge(nextValue()) { $1 }
        }
    }

    private func marked<V: View>(_ name: String, _ view: V) -> some View {
        view.background(GeometryReader { proxy in
            Color.clear.preference(key: Frames.self, value: [name: proxy.frame(in: .named("column"))])
        })
    }

    private func scrolls(_ view: NSView) -> [NSScrollView] {
        ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrolls)
    }

    func testActualChromeHeightsReserveSpaceAboveAndBelowTheBody() async throws {
        var frames: [String: CGRect] = [:]
        let measured = expectation(description: "column frames laid out")
        measured.assertForOverFulfill = false
        let view = BoundedColumn(maxHeight: 300) {
            marked("header", Text("Wrapped title and notice").frame(height: 140))
        } content: {
            VStack(spacing: 0) { ForEach(0..<80, id: \.self) { Text("Review \($0)").frame(height: 20) } }
        } footer: {
            marked("footer", Button("Done") {}.frame(height: 60))
        }
        .frame(width: 520)
        .coordinateSpace(name: "column")
        .onPreferenceChange(Frames.self) { value in
            frames = value
            if value.count == 2 { measured.fulfill() }
        }
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        defer { window.contentView = nil }
        host.layoutSubtreeIfNeeded()
        await fulfillment(of: [measured], timeout: 5)
        XCTAssertFalse(window.isVisible)
        let header = try XCTUnwrap(frames["header"])
        let footer = try XCTUnwrap(frames["footer"])
        let scroll = try XCTUnwrap(scrolls(host).first)
        var viewport = host.convert(scroll.bounds, from: scroll)
        if !host.isFlipped { viewport.origin.y = host.bounds.height - viewport.maxY }
        XCTAssertEqual(host.fittingSize.height, 300, accuracy: 0.5)
        XCTAssertEqual(header.height, 140, accuracy: 0.5)
        XCTAssertEqual(footer.height, 60, accuracy: 0.5)
        XCTAssertGreaterThanOrEqual(viewport.minY, header.maxY - 0.5)
        XCTAssertLessThanOrEqual(viewport.maxY, footer.minY + 0.5)
        XCTAssertEqual(viewport.height, 100, accuracy: 0.5)
        XCTAssertLessThanOrEqual(footer.maxY, 300.5)
        XCTAssertGreaterThan(try XCTUnwrap(scroll.documentView).frame.height, viewport.height)
    }

    func testChromeTooTallForTheBudgetScrollsInsteadOfClippingControls() throws {
        let view = BoundedColumn(maxHeight: 300) {
            Text("Long chrome").frame(height: 600)
        } content: {
            Text("Review").frame(height: 100)
        } footer: {
            Button("Done") {}.frame(height: 60)
        }.frame(width: 520)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        defer { window.contentView = nil }
        host.layoutSubtreeIfNeeded()
        XCTAssertFalse(window.isVisible)
        XCTAssertEqual(host.fittingSize.height, 300, accuracy: 0.5)
        let scroll = try XCTUnwrap(scrolls(host).first)
        XCTAssertEqual(scroll.contentView.bounds.height, 300, accuracy: 0.5)
        XCTAssertGreaterThanOrEqual(try XCTUnwrap(scroll.documentView).frame.height, 760)
    }
}
