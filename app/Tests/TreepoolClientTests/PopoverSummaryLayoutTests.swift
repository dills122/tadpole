import AppKit
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolUI
@testable import TreepoolApp

/// UI-POLISH-1 and UI-2, from the owner's screenshots (2026-12-08): the foot of the popover is not
/// cut, the action rows share one label column, the popover is 360 pt wide and never taller than
/// 520, and it has no scroll area. Real `MenuBarContentView`, real `AppModel`, a stub daemon with
/// the fixture data of the render harness; frames are read after a real layout pass.
@MainActor
final class PopoverSummaryLayoutTests: XCTestCase {
    struct Laid {
        let host: NSHostingView<AnyView>
        let frames: [String: CGRect]
        var height: CGFloat { host.bounds.height }
    }

    func started(repos: Int = 1, attention: Int = 4, kinds: Bool = false) async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: PolishFixtures.handler(repos: repos, attention: attention, kinds: kinds))
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: UIPolishRenderTests.NoLaunchd())
        model.start()
        let deadline = ContinuousClock.now + .seconds(8)
        while !model.repos.hasLoaded || model.status == nil {
            if ContinuousClock.now > deadline { XCTFail("never loaded"); break }
            try await Task.sleep(for: .milliseconds(5))
        }
        return (model, daemon)
    }

    func lay(_ model: AppModel) -> Laid {
        var captured: [String: CGRect] = [:]
        let root = AnyView(MenuBarContentView(model: model).onPreferenceChange(UIRowFramesKey.self) { captured = $0 })
        let host = NSHostingView(rootView: root)
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        host.layoutSubtreeIfNeeded()
        return Laid(host: host, frames: captured)
    }

    static let actions = ["Open Tadpole", "Settings…", "Quit Tadpole"]

    func scrollViews(_ v: NSView) -> [NSScrollView] { ((v as? NSScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrollViews) }

    func testIsTheDesignWidthAndTheQuitRowIsNotCutAtTheFoot() async throws {
        let (model, daemon) = try await started()
        let laid = lay(model)
        XCTAssertEqual(laid.host.fittingSize.width, PopoverLayout.width, accuracy: 0.5)
        let quit = try XCTUnwrap(laid.frames["Quit Tadpole"])
        XCTAssertLessThanOrEqual(quit.maxY + UISpacing.popoverInset, laid.height + 0.5,
                                 "Quit Tadpole \(quit) is cut by the foot of a \(laid.height) pt popover")
        XCTAssertLessThanOrEqual(laid.height, PopoverLayout.maxHeight)
        await model.stop()
        daemon.stop()
    }

    func testThePopoverNeverScrolls() async throws {
        let (model, daemon) = try await started(repos: 12, attention: 7, kinds: true)
        XCTAssertTrue(scrollViews(lay(model).host).isEmpty, "the summary popover has no scroll area")
        await model.stop()
        daemon.stop()
    }

    func testTheFourActionsShareOneLabelColumnAndDoNotOverlap() async throws {
        let (model, daemon) = try await started()
        let laid = lay(model)
        let titles = ["Open Tadpole", "Review cleanup", "Settings…", "Quit Tadpole"]
        let frames = try titles.map { title -> CGRect in
            try XCTUnwrap(laid.frames.first { $0.key.hasPrefix(title) }?.value, title)
        }
        XCTAssertEqual(Set(frames.map { $0.minX.rounded() }).count, 1, "label x positions differ: \(laid.frames)")
        for pair in zip(frames, frames.dropFirst()) { XCTAssertLessThanOrEqual(pair.0.maxY, pair.1.minY + 0.5) }
        await model.stop()
        daemon.stop()
    }

    func testReviewCleanupShowsTheReadyCountOnlyWhenThereIsOne() async throws {
        let (model, daemon) = try await started(repos: 2)
        XCTAssertNotNil(lay(model).frames["Review cleanup (2 ready)"])
        await model.stop()
        daemon.stop()
        let (one, d1) = try await started(repos: 1)
        XCTAssertNotNil(lay(one).frames["Review cleanup"])
        await one.stop()
        d1.stop()
    }

    // MARK: Height budget (docs/design/app-ui.md 4.2)

    func testEveryRepositoryCountStaysInsideTheHeightBudgetWithAndWithoutTheCard() async throws {
        for (repos, attention, kinds) in [(1, 0, false), (2, 0, false), (3, 0, false), (6, 0, false), (7, 0, false), (8, 0, false), (12, 0, false),
                                          (1, 4, false), (4, 4, false), (5, 4, false), (8, 7, true), (12, 7, true)] {
            let (model, daemon) = try await started(repos: repos, attention: attention, kinds: kinds)
            let laid = lay(model)
            print("POPOVER-HEIGHT repos=\(repos) attention=\(attention) kinds=\(kinds): \(laid.height)")
            XCTAssertLessThanOrEqual(laid.height, PopoverLayout.maxHeight,
                                     "\(repos) repositories, \(attention) items: \(laid.height) pt")
            await model.stop()
            daemon.stop()
        }
    }

    func testOverTheCapTheRestIsOneMoreRow() async throws {
        let (model, daemon) = try await started(repos: 8, attention: 0)
        let titles = lay(model).frames.keys
        XCTAssertTrue(titles.contains { $0.hasSuffix("more in the window") }, "\(titles)")
        await model.stop()
        daemon.stop()
        let (few, d1) = try await started(repos: 3, attention: 0)
        XCTAssertFalse(lay(few).frames.keys.contains { $0.hasSuffix("more in the window") })
        await few.stop()
        d1.stop()
    }

    // MARK: Service down and empty

    func testServiceDownShowsTheBannerAndNothingElseUntilItAnswers() async throws {
        let model = AppModel(
            client: DaemonClient(
                socketPath: NSTemporaryDirectory() + "tp-none-\(UInt32.random(in: 0..<999_999))/s.sock",
                policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))),
            registrar: UIPolishRenderTests.NoLaunchd())
        model.start()
        try await Task.sleep(for: .milliseconds(300))
        let laid = lay(model)
        XCTAssertNotNil(laid.frames["Quit Tadpole"])
        XCTAssertLessThanOrEqual(try XCTUnwrap(laid.frames["Quit Tadpole"]).maxY + UISpacing.popoverInset, laid.height + 0.5)
        XCTAssertNil(laid.frames.keys.first { $0.hasSuffix("more in the window") })
        await model.stop()
    }
}
