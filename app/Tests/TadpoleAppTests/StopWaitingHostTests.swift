import AppKit
import SwiftUI
import XCTest
import TadpoleSetup
import TadpoleTestSupport
import TadpoleUI

@MainActor
final class StopWaitingHostTests: XCTestCase {
    func testSetupStatesUseTheControllerHostAtEveryProposalAppearanceAndScrollerStyle() async throws {
        for fixture in ["run-stopped", "run-done"] {
            for dark in [false, true] {
                let runner = GuardWaitingRunner(), clock = GuardWaitClock()
                let model = SetupModel(runner: runner, picker: GuardWaitFolders(), clipboard: GuardWaitClipboard(), appPath: nil,
                                       need: .firstTime, now: { clock.instant }, waitSleeper: { _ in })
                model.open()
                for _ in 0..<5 { await model.next() }
                let run = Task { await model.setUp() }
                await Wait.until("setup starts") { runner.entered }
                try capture(model, state: "working", dark: dark)
                clock.instant = clock.instant.advanced(by: .seconds(300))
                try capture(model, state: "five-minutes", dark: dark)
                model.requestStopWaiting()
                try capture(model, state: "confirm", dark: dark)
                model.confirmStopWaiting()
                await run.value
                XCTAssertTrue(model.close())
                model.open()
                try capture(model, state: "stopped-reopened", dark: dark)
                try runner.finish(fixture)
                await Wait.until("late result") { !model.hasActiveRun }
                try capture(model, state: fixture == "run-done" ? "finished-success" : "finished", dark: dark)
            }
        }
    }

    private func capture(_ model: SetupModel, state: String, dark: Bool) throws {
        for style in [NSScroller.Style.overlay, .legacy] {
            // Process-local preferred style only; no system preference or owner window is changed.
            let method = try XCTUnwrap(class_getClassMethod(NSScroller.self, #selector(getter: NSScroller.preferredScrollerStyle)))
            let block: @convention(block) (AnyObject) -> NSScroller.Style = { _ in style }
            let replacement = imp_implementationWithBlock(block)
            let original = method_setImplementation(method, replacement)
            defer { method_setImplementation(method, original); imp_removeBlock(replacement) }
            try host(model, state: state, dark: dark, style: style)
        }
    }

    private func host(_ model: SetupModel, state: String, dark: Bool, style: NSScroller.Style) throws {
        let root = AnyView(SetupSheetView(model: model).environment(\.colorScheme, dark ? .dark : .light)
            .background(Color(nsColor: .windowBackgroundColor)))
        let controller = NSHostingController(rootView: root)
        let panel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: 520, height: 500),
                            styleMask: [.titled, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        panel.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        panel.contentViewController = controller
        defer { panel.contentViewController = nil; panel.close() }
        for proposal in [CGSize.zero, CGSize(width: 520, height: 300), CGSize(width: 10_000, height: 10_000)] {
            let answer = controller.sizeThatFits(in: proposal)
            XCTAssertEqual(answer.width, 520, accuracy: 1, "\(state) \(proposal)")
            XCTAssertTrue(answer.height.isFinite)
            XCTAssertGreaterThan(answer.height, 0, "\(state) \(proposal)")
            XCTAssertLessThanOrEqual(answer.height, UISheet<Text>.maxHeight + 1)
        }
        // AppKit takes CGSize. This relay explicitly sends SwiftUI nil, rather than infinity (maximum).
        let nilController = NSHostingController(rootView: StopWaitNilProposal { root })
        let nilPanel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: 520, height: 500),
                               styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        nilPanel.isReleasedWhenClosed = false
        nilPanel.contentViewController = nilController
        let ideal = nilController.sizeThatFits(in: CGSize(width: 520, height: 500))
        XCTAssertEqual(ideal.width, 520, accuracy: 1)
        XCTAssertGreaterThan(ideal.height, 0)
        XCTAssertLessThanOrEqual(ideal.height, UISheet<Text>.maxHeight + 1)
        XCTAssertFalse(nilPanel.isVisible)
        nilPanel.contentViewController = nil
        nilPanel.close()
        controller.view.updateConstraintsForSubtreeIfNeeded()
        XCTAssertGreaterThan(panel.contentMinSize.width, 0)
        XCTAssertGreaterThan(panel.contentMinSize.height, 0)
        XCTAssertLessThanOrEqual(panel.contentMinSize.height, UISheet<Text>.maxHeight + 1)
        panel.setContentSize(CGSize(width: 520, height: ideal.height))
        controller.view.layoutSubtreeIfNeeded()
        panel.displayIfNeeded()
        let bitmap = try XCTUnwrap(controller.view.bitmapImageRepForCachingDisplay(in: controller.view.bounds))
        panel.appearance?.performAsCurrentDrawingAppearance {
            controller.view.cacheDisplay(in: controller.view.bounds, to: bitmap)
        }
        var colours = Set<UInt32>()
        for x in stride(from: 0, to: bitmap.pixelsWide, by: 3) {
            for y in stride(from: 0, to: bitmap.pixelsHigh, by: 3) {
                guard let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                let q = { (n: CGFloat) in UInt32(max(0, min(255, n * 255))) / 8 }
                colours.insert(q(c.redComponent) << 16 | q(c.greenComponent) << 8 | q(c.blueComponent))
            }
        }
        XCTAssertGreaterThan(colours.count, 8, "\(state) painted a blank sheet")
        XCTAssertFalse(panel.isVisible)
        print("SETUP-WAIT-HOST \(state) dark=\(dark) scroller=\(style.rawValue) min=\(panel.contentMinSize) nil=\(ideal)")
        if let dir = ProcessInfo.processInfo.environment["TADPOLE_SETUP_SNAPSHOTS"] {
            let url = URL(fileURLWithPath: dir, isDirectory: true)
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try bitmap.representation(using: .png, properties: [:])?.write(to:
                url.appendingPathComponent("\(state)-\(dark ? "dark" : "light")-\(style.rawValue).png"))
        }
    }
}

private struct StopWaitNilProposal: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(.unspecified) ?? .zero
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: .unspecified)
    }
}
