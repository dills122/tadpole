import AppKit
import SwiftUI
import XCTest

/// AppKit owns the controller and its minimum-size negotiation. Never orders a window in.
@MainActor
final class PolishHostProbe {
    let controller: NSHostingController<AnyView>
    let panel: NSPanel
    private let root: AnyView

    init<V: View>(_ root: V, width: CGFloat = 860, height: CGFloat = 540, dark: Bool = false) {
        self.root = AnyView(root.environment(\.colorScheme, dark ? .dark : .light)
            .background(Color(nsColor: .windowBackgroundColor)))
        controller = NSHostingController(rootView: self.root)
        panel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: width, height: height),
                        styleMask: [.titled, .resizable, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        panel.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        panel.contentViewController = controller
        panel.setContentSize(CGSize(width: width, height: height))
        controller.view.layoutSubtreeIfNeeded()
        _ = controller.view.fittingSize
    }

    func checkProposals(file: StaticString = #filePath, line: UInt = #line) {
        for size in [CGSize.zero,
                     CGSize(width: 860, height: 540), CGSize(width: 10_000, height: 10_000)] {
            let fit = controller.sizeThatFits(in: size)
            XCTAssertTrue(fit.width.isFinite && fit.height.isFinite, "\(size) -> \(fit)", file: file, line: line)
            XCTAssertGreaterThan(fit.width, 0, "proposal \(size), answer \(fit)", file: file, line: line)
            XCTAssertGreaterThan(fit.height, 0, "proposal \(size), answer \(fit)", file: file, line: line)
        }
        // AppKit's API takes CGSize, not ProposedViewSize. This host relay explicitly asks
        // the same root for its nil proposal; infinity would ask for its maximum instead.
        let nilController = NSHostingController(rootView: NilProposal { root })
        let nilPanel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: 860, height: 540),
                               styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        nilPanel.isReleasedWhenClosed = false
        nilPanel.contentViewController = nilController
        let ideal = nilController.sizeThatFits(in: CGSize(width: 860, height: 540))
        XCTAssertTrue(ideal.width.isFinite && ideal.height.isFinite, file: file, line: line)
        XCTAssertGreaterThan(ideal.width, 0, file: file, line: line)
        XCTAssertGreaterThan(ideal.height, 0, file: file, line: line)
        XCTAssertFalse(nilPanel.isVisible, file: file, line: line)
        nilPanel.contentViewController = nil
        nilPanel.close()
        XCTAssertGreaterThan(controller.view.fittingSize.height, 0, file: file, line: line)
        controller.view.updateConstraintsForSubtreeIfNeeded()
        print("POLISH-HOST minimum=\(panel.contentMinSize) zero=\(controller.sizeThatFits(in: .zero)) ideal=\(ideal)")
        XCTAssertGreaterThan(panel.contentMinSize.width, 0, file: file, line: line)
        XCTAssertGreaterThan(panel.contentMinSize.height, 0, file: file, line: line)
        XCTAssertTrue(panel.contentMinSize.width.isFinite && panel.contentMinSize.height.isFinite, file: file, line: line)
        XCTAssertFalse(panel.isVisible, file: file, line: line)
    }

    func bitmap() throws -> NSBitmapImageRep {
        controller.view.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(controller.view.bitmapImageRepForCachingDisplay(in: controller.view.bounds))
        panel.displayIfNeeded()
        panel.appearance?.performAsCurrentDrawingAppearance {
            controller.view.cacheDisplay(in: controller.view.bounds, to: rep)
        }
        var colors = Set<UInt32>()
        for x in stride(from: 0, to: rep.pixelsWide, by: 3) {
            for y in stride(from: 0, to: rep.pixelsHigh, by: 3) {
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                let q = { (n: CGFloat) in UInt32(max(0, min(255, n * 255))) / 8 }
                colors.insert(q(c.redComponent) << 16 | q(c.greenComponent) << 8 | q(c.blueComponent))
            }
        }
        XCTAssertGreaterThan(colors.count, 8, "blank offscreen rendering")
        XCTAssertFalse(panel.isVisible)
        return rep
    }

    func close() { panel.contentViewController = nil; panel.close() }
}

private struct NilProposal: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(.unspecified) ?? .zero
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: .unspecified)
    }
}
