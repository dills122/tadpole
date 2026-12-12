import AppKit
import SwiftUI
import XCTest
import TadpoleUI
import TadpoleSettings
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleApp

/// #673: banners must take space from the repository prefix, not grow the panel.
@MainActor
final class PopoverBudgetTests: XCTestCase {
    private struct Laid {
        let host: NSHostingView<AnyView>
        let frames: [String: CGRect]
    }
    private var windows: [NSWindow] = []

    override func tearDown() async throws {
        for window in windows { window.contentView = nil; window.close() }
        windows = []
    }

    /// Attach before measuring: native control/text metrics can change by half a point once
    /// hosted. A stale pre-attachment frame is not the self-sizing popover's final viewport.
    private func lay(_ model: AppModel, usableScreenHeight: CGFloat) async throws -> Laid {
        var captured: [String: CGRect] = [:]
        let host = NSHostingView(rootView: AnyView(
            MenuBarContentView(model: model, usableScreenHeight: usableScreenHeight)
                .background(GeometryReader { proxy in
                    Color.clear.preference(key: UIRowFramesKey.self,
                                           value: ["popover-host": proxy.frame(in: .global)])
                })
                .onPreferenceChange(UIRowFramesKey.self) { captured = $0 }))
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 360, height: 800),
                              styleMask: [.borderless], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        windows.append(window)
        window.contentView = host
        await Wait.until("offscreen popover finishes self-sizing") {
            host.layoutSubtreeIfNeeded()
            let fitting = host.fittingSize
            let size = CGSize(width: ceil(fitting.width), height: ceil(fitting.height))
            if host.bounds.size == size, captured["Quit Tadpole"] != nil { return true }
            window.setContentSize(size)
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            return false
        }
        XCTAssertFalse(window.isVisible)
        let root = try XCTUnwrap(captured["popover-host"])
        let frames = captured.mapValues { $0.offsetBy(dx: -root.minX, dy: -root.minY) }
        return Laid(host: host, frames: frames)
    }

    private func scrollViews(in view: NSView) -> [NSScrollView] {
        ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap { scrollViews(in: $0) }
    }

    func testChromeThatCannotFitUsesABoundedScrollFallback() async throws {
        let (model, _, daemon, _) = try await started(attention: 7, kinds: true)
        let laid = try await lay(model, usableScreenHeight: 300)
        XCTAssertLessThanOrEqual(laid.host.fittingSize.height, 260.5)
        let scroll = try XCTUnwrap(scrollViews(in: laid.host).max { $0.frame.height < $1.frame.height })
        XCTAssertGreaterThan(try XCTUnwrap(scroll.documentView).frame.height, scroll.contentView.bounds.height)
        XCTAssertNotNil(laid.frames["Quit Tadpole"], "fixed actions remain available in the scrolling fallback")
        XCTAssertTrue(laid.frames.keys.contains { $0.hasSuffix("more in the window") })
        await model.stop()
        daemon.stop()
    }

    private struct Decided: FirstLaunchStore {
        let hasDecided = true
        func markDecided() {}
    }

    private struct FailedServiceStart: LaunchAgentRegistrar {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { throw ClientError.notConnected }
        func unregister() throws {}
    }

    private actor Source: ReposSource {
        let list: ReposListResult
        var failing = false
        init(_ list: ReposListResult) { self.list = list }
        func fail() { failing = true }
        func load() throws -> (list: ReposListResult, attention: [AttentionItem]) {
            if failing { throw ClientError.notConnected }
            return (list, [])
        }
    }

    private func started(count: Int = 21, attention: Int = 0, kinds: Bool = false) async throws
        -> (AppModel, Source, TestDaemon, WorkGuard) {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let list = try decoder.decode(ReposListResult.self, from: JSONSerialization.data(
            withJSONObject: PolishFixtures.repos(count: count, repos: 8)))
        let source = Source(list)
        let daemon = try TestDaemon(handler: PolishFixtures.handler(repos: 8, attention: attention, kinds: kinds))
        try daemon.start()
        let guardState = WorkGuard()
        let model = AppModel(client: DaemonClient(socketPath: daemon.path), registrar: FailedServiceStart(),
                             firstLaunch: Decided(), repos: ReposModel(source: source), workGuard: guardState)
        model.start()
        await Wait.until("fixture connected") { model.connection.isConnected && model.repos.hasLoaded }
        return (model, source, daemon, guardState)
    }

    func testWrappedRepositoryFactsAreMeasuredBeforeChoosingThePrefix() async throws {
        let (model, _, daemon, _) = try await started(count: 1_234_567_890_123_456)
        let laid = try await lay(model, usableScreenHeight: 556)
        let facts = laid.frames.filter { $0.key.hasPrefix("popover-row-facts:") }.map(\.value)
        XCTAssertTrue(facts.contains { $0.height > 20 }, "fixture must exercise wrapped row facts")
        XCTAssertLessThanOrEqual(laid.host.fittingSize.height, 516.5)
        XCTAssertTrue(laid.frames.keys.contains { $0.hasSuffix("more in the window") })
        await model.stop()
        daemon.stop()
    }

    func testEveryVisibleBannerIsBudgetedBeforeRepositoryRows() async throws {
        for (held, refresh, action) in [(false, true, false), (false, false, true), (true, true, true)] {
            let (model, source, daemon, guardState) = try await started()
            if refresh { await source.fail(); await model.repos.refresh() }
            if action { model.startService() }
            if held { guardState.update = .heldForWork }
            let laid = try await lay(model, usableScreenHeight: 556)
            print("POPOVER-BUDGET held=\(held) refresh=\(refresh) action=\(action) size=\(laid.host.fittingSize)")
            XCTAssertLessThanOrEqual(laid.host.fittingSize.height, 516.5)
            XCTAssertTrue(laid.frames.keys.contains { $0.hasSuffix("more in the window") })
            let quit = try XCTUnwrap(laid.frames["Quit Tadpole"])
            XCTAssertEqual(try XCTUnwrap(laid.frames["popover-chrome"]).minY, 16, accuracy: 0.5)
            XCTAssertEqual(try XCTUnwrap(laid.frames["popover-footer"]).maxY,
                           laid.host.bounds.height - 16, accuracy: 1)
            XCTAssertGreaterThanOrEqual(quit.minY, 0)
            XCTAssertLessThanOrEqual(quit.maxY, 516.5, "actions stay fixed while the repository body scrolls")
            for (visible, key) in [(held, "held-update"), (refresh, "refresh-failed"), (action, "action-error")] {
                if visible {
                    let banner = try XCTUnwrap(laid.frames["popover-banner-\(key)"])
                    XCTAssertGreaterThan(banner.height, 0, "a banner cannot be dropped to meet the budget")
                }
            }
            await model.stop()
            daemon.stop()
        }
    }

    func testHeldUpdateFitsShortScreenAndKeepsMoreAndActions() async throws {
        let (model, _, daemon, guardState) = try await started()
        defer { daemon.stop() }
        guardState.update = .heldForWork
        let laid = try await lay(model, usableScreenHeight: 556)
        print("POPOVER-BUDGET held size=\(laid.host.fittingSize)")
        XCTAssertLessThanOrEqual(laid.host.fittingSize.height, 516.5)
        XCTAssertTrue(laid.frames.keys.contains { $0.hasSuffix("more in the window") })
        for title in ["Open Tadpole", "Review cleanup (2 ready)", "Settings…", "Quit Tadpole"] {
            let frame = try XCTUnwrap(laid.frames[title])
            XCTAssertGreaterThanOrEqual(frame.minY, 0)
            XCTAssertLessThanOrEqual(frame.maxY, 516.5)
        }
        await model.stop()
    }
}
