import AppKit
import SwiftUI
import XCTest
@testable import TadpoleUI

@MainActor
final class InlineBannerDisclosureTests: XCTestCase {
    private struct Subject: View {
        let ready: (Binding<Bool>) -> Void
        @State private var expanded = false

        var body: some View {
            BoundedColumn(maxHeight: 484) {
                InlineBanner(tone: .critical, message: "The service could not be started. Try again.",
                             details: (0..<80).map { "System error detail line \($0): the service could not be started." }
                                .joined(separator: "\n"),
                             showsDetails: $expanded)
            } content: {
                Text("One repository").frame(height: 48)
            } footer: {
                Button("Quit Tadpole") {}.frame(height: 44)
            }
            .padding(16)
            .frame(width: 360)
            .onAppear { ready($expanded) }
        }
    }

    private func scrollViews(in view: NSView) -> [NSScrollView] {
        ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap { scrollViews(in: $0) }
    }

    /// #687 review: the parent's real SwiftUI state must survive ColumnLayout -> whole-column
    /// scroll and back, without replacing the hosting root or re-opening the disclosure.
    func testExpandedDetailsRemainScrollableAcrossTheChromeFallback() async throws {
        let ready = expectation(description: "parent disclosure binding installed")
        ready.assertForOverFulfill = false
        var control: Binding<Bool>?
        let host = NSHostingView(rootView: Subject { binding in
            control = binding
            ready.fulfill()
        })
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 360, height: 800),
                              styleMask: [.borderless], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.contentView = nil; window.close() }
        host.layoutSubtreeIfNeeded()
        await fulfillment(of: [ready], timeout: 5)
        let binding = try XCTUnwrap(control)
        let initialHeight = host.fittingSize.height
        XCTAssertLessThan(initialHeight, 400)

        // An invisible window does not schedule display passes. Pull layout on each turn,
        // waiting on the actual size; the expectation timeout is only a hang guard.
        func settle(_ name: String, until condition: @escaping @MainActor (CGFloat) -> Bool) async {
            let reached = expectation(description: name)
            let layout = Task { @MainActor in
                while !Task.isCancelled {
                    host.needsLayout = true
                    host.layoutSubtreeIfNeeded()
                    if condition(host.fittingSize.height) { reached.fulfill(); return }
                    await Task.yield()
                }
            }
            await fulfillment(of: [reached], timeout: 5)
            layout.cancel()
            await layout.value
        }

        binding.wrappedValue = true
        await settle("expanded details enter scrolling fallback") { $0 > 500 }
        host.layoutSubtreeIfNeeded()
        XCTAssertEqual(host.fittingSize.height, 516, accuracy: 0.5)
        let expandedDocument = try XCTUnwrap(scrollViews(in: host).compactMap(\.documentView).max {
            $0.frame.height < $1.frame.height
        })
        XCTAssertGreaterThan(expandedDocument.frame.height, 1_000,
                             "the requested technical details stay expanded inside the fallback")
        XCTAssertTrue(binding.wrappedValue)

        binding.wrappedValue = false
        await settle("disclosure returns to fixed chrome") { $0 < 400 }
        XCTAssertEqual(host.fittingSize.height, initialHeight, accuracy: 1)
        XCTAssertFalse(window.isVisible)
    }
}
