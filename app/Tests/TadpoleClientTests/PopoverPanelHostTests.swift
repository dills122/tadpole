import AppKit
import SwiftUI
import XCTest
import TadpoleUI
import TadpoleSettings
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleApp

/// The blank popover regression (owner, scratch build of d0a80c56): the menu bar panel opened as
/// an empty 360 x 32 pt rounded rectangle. `MenuBarExtra(.window)` hosts the content in a panel
/// whose minimum content size comes from the hosting controller's `sizeThatFits` at a zero height;
/// the measured column then answered 0 pt and the panel kept only the two 16 pt insets. These
/// tests host the real `MenuBarContentView` the same way: an `NSHostingController` as the content
/// view controller of an offscreen, never-ordered-front `NSPanel`, the panel at the smallest size
/// its constraints allow. `fittingSize` alone did not catch it: it reported the ideal 462 pt.
@MainActor
final class PopoverPanelHostTests: XCTestCase {
    private var panels: [NSPanel] = []

    override func tearDown() async throws {
        for panel in panels { panel.contentViewController = nil; panel.close() }
        panels = []
    }

    private struct Decided: FirstLaunchStore {
        let hasDecided = true
        func markDecided() {}
    }

    private struct FailingRegistrar: LaunchAgentRegistrar {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { throw ClientError.notConnected }
        func unregister() throws {}
    }

    private struct Hosted {
        let height: CGFloat
        let zeroProposal: CGFloat
        let minimum: CGFloat
        let frames: [String: CGRect]
    }

    /// The owner's fixture: two repositories (200 and 13 worktrees), one attention item.
    private static func twoRepos() -> TestDaemon.Handler {
        { method in
            switch method {
            case "repos.list":
                var list = PolishFixtures.repos(count: 200, repos: 2)
                var repos = list["repos"] as! [[String: Any]]
                var counts = repos[1]["counts"] as! [String: Any]
                counts["worktrees"] = 13
                repos[1]["counts"] = counts
                list["repos"] = repos
                return .result(list)
            case "diagnostics.status": return .result(PolishFixtures.status(attention: 1, repos: 2))
            default: return PolishFixtures.handler(repos: 2, attention: 1)(method)
            }
        }
    }

    /// The owner's real shape: one repository with 13 worktrees.
    private static func oneRepo() -> TestDaemon.Handler {
        { method in
            switch method {
            case "repos.list": return .result(PolishFixtures.repos(count: 13, repos: 1))
            case "diagnostics.status": return .result(PolishFixtures.status(attention: 0, repos: 1))
            default: return PolishFixtures.handler(repos: 1, attention: 0)(method)
            }
        }
    }

    private static func noRepos() -> TestDaemon.Handler {
        { method in
            switch method {
            case "repos.list": return .result(PolishFixtures.repos(repos: 0))
            case "diagnostics.status": return .result(PolishFixtures.status(attention: 0, repos: 0))
            default: return PolishFixtures.handler(repos: 0, attention: 0)(method)
            }
        }
    }

    private func connected(_ handler: @escaping TestDaemon.Handler, workGuard: WorkGuard = WorkGuard())
        async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: handler)
        try daemon.start()
        let model = AppModel(client: DaemonClient(socketPath: daemon.path), registrar: FailingRegistrar(),
                             firstLaunch: Decided(), workGuard: workGuard)
        model.start()
        await Wait.until("fixture connected") { model.connection.isConnected && model.repos.hasLoaded && model.status != nil }
        return (model, daemon)
    }

    /// Hosts the popover like the menu bar does and settles the panel at its minimum content size,
    /// the size the owner's panel was left at.
    private func host(_ model: AppModel, usableScreenHeight: CGFloat?) async throws -> Hosted {
        var captured: [String: CGRect] = [:]
        let controller = NSHostingController(rootView: AnyView(
            MenuBarContentView(model: model, usableScreenHeight: usableScreenHeight)
                .background(GeometryReader { proxy in
                    Color.clear.preference(key: UIRowFramesKey.self, value: ["popover-host": proxy.frame(in: .global)])
                })
                .onPreferenceChange(UIRowFramesKey.self) { captured = $0 }))
        let panel = NSPanel(contentRect: CGRect(x: 0, y: 0, width: PopoverLayout.width, height: 1),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        panels.append(panel)
        panel.contentViewController = controller
        // Let the panel's screen reader write its height, then settle at the panel's minimum.
        await Wait.until("the hosted popover settles at its minimum size") {
            panel.contentView?.updateConstraintsForSubtreeIfNeeded()
            controller.view.layoutSubtreeIfNeeded()
            let minimum = panel.contentMinSize
            // The hosting controller has published its minimum (it is 360 wide once it has).
            if minimum.width >= PopoverLayout.width - 0.5, panel.contentLayoutRect.size == minimum,
               captured["Quit Tadpole"] != nil { return true }
            panel.setContentSize(minimum)
            controller.view.layoutSubtreeIfNeeded()
            return false
        }
        XCTAssertFalse(panel.isVisible, "the test panel is never shown on the display")
        let root = try XCTUnwrap(captured["popover-host"])
        return Hosted(
            height: controller.view.bounds.height,
            zeroProposal: controller.sizeThatFits(in: CGSize(width: PopoverLayout.width, height: 0)).height,
            minimum: panel.contentMinSize.height,
            frames: captured.mapValues { $0.offsetBy(dx: -root.minX, dy: -root.minY) })
    }

    /// Every case: taller than the insets, the same height whatever the host proposes, chrome above
    /// a non-empty body above the actions, all inside the panel.
    private func assertShowsContent(_ hosted: Hosted, _ label: String, body minimumBody: CGFloat,
                                    file: StaticString = #filePath, line: UInt = #line) throws {
        print("POPOVER-PANEL \(label) height=\(hosted.height) zeroProposal=\(hosted.zeroProposal) minimum=\(hosted.minimum)")
        XCTAssertGreaterThan(hosted.height, 150, "\(label): the panel collapsed", file: file, line: line)
        XCTAssertEqual(hosted.zeroProposal, hosted.height, accuracy: 0.5,
                       "\(label): a zero-height proposal must not shrink the popover", file: file, line: line)
        XCTAssertEqual(hosted.minimum, hosted.height, accuracy: 0.5,
                       "\(label): the panel's minimum is the content's height", file: file, line: line)
        XCTAssertLessThanOrEqual(hosted.height, PopoverLayout.maxHeight + 0.5, label, file: file, line: line)
        let chrome = try XCTUnwrap(hosted.frames["popover-chrome"], label, file: file, line: line)
        let footer = try XCTUnwrap(hosted.frames["popover-footer"], label, file: file, line: line)
        XCTAssertGreaterThan(chrome.height, 40, label, file: file, line: line)
        XCTAssertGreaterThanOrEqual(footer.minY - chrome.maxY, minimumBody,
                                    "\(label): the repositories body is empty", file: file, line: line)
        let quit = try XCTUnwrap(hosted.frames["Quit Tadpole"], label, file: file, line: line)
        XCTAssertGreaterThan(quit.height, 0, label, file: file, line: line)
        XCTAssertLessThanOrEqual(quit.maxY, hosted.height + 0.5, "\(label): Quit is cut at the foot", file: file, line: line)
    }

    private func rowNames(_ hosted: Hosted) -> [CGRect] {
        hosted.frames.filter { $0.key.hasPrefix("popover-row-name:") }.map(\.value)
    }

    private static let screens: [CGFloat?] = [nil, 900, 556]

    func testOwnersFixtureTwoRepositoriesAndAttentionShowsRows() async throws {
        let (model, daemon) = try await connected(Self.twoRepos())
        for screen in Self.screens {
            let hosted = try await host(model, usableScreenHeight: screen)
            try assertShowsContent(hosted, "two repos, screen \(screen.map { "\($0)" } ?? "real")", body: 2 * 48)
            XCTAssertEqual(rowNames(hosted).count, 2, "both repositories are listed")
            for row in rowNames(hosted) { XCTAssertGreaterThan(row.height, 0); XCTAssertLessThan(row.maxY, hosted.height) }
        }
        await model.stop()
        daemon.stop()
    }

    func testOneRepositoryWithThirteenWorktreesShowsItsRow() async throws {
        let (model, daemon) = try await connected(Self.oneRepo())
        for screen in Self.screens {
            let hosted = try await host(model, usableScreenHeight: screen)
            try assertShowsContent(hosted, "one repo, screen \(screen.map { "\($0)" } ?? "real")", body: 48)
            XCTAssertEqual(rowNames(hosted).count, 1)
        }
        await model.stop()
        daemon.stop()
    }

    func testNoRepositoriesShowsTheEmptyState() async throws {
        let (model, daemon) = try await connected(Self.noRepos())
        let hosted = try await host(model, usableScreenHeight: nil)
        try assertShowsContent(hosted, "no repositories", body: 80)
        XCTAssertTrue(rowNames(hosted).isEmpty)
        await model.stop()
        daemon.stop()
    }

    func testServiceDownShowsTheNote() async throws {
        let model = AppModel(
            client: DaemonClient(socketPath: NSTemporaryDirectory() + "tp-none-\(UInt32.random(in: 0..<999_999))/s.sock",
                                 policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))),
            registrar: FailingRegistrar(), firstLaunch: Decided())
        model.start()
        await Wait.until("the service is down") { if case .daemonDown = model.connection { return true } else { return false } }
        let hosted = try await host(model, usableScreenHeight: nil)
        try assertShowsContent(hosted, "service down", body: 30)
        await model.stop()
    }

    func testHeldUpdateShowsTheNoticeAndRows() async throws {
        let guardState = WorkGuard()
        let (model, daemon) = try await connected(Self.twoRepos(), workGuard: guardState)
        guardState.update = .heldForWork
        for screen in Self.screens {
            let hosted = try await host(model, usableScreenHeight: screen)
            try assertShowsContent(hosted, "held update, screen \(screen.map { "\($0)" } ?? "real")", body: 48)
            XCTAssertGreaterThan(try XCTUnwrap(hosted.frames["popover-banner-held-update"]).height, 0)
            XCTAssertFalse(rowNames(hosted).isEmpty)
        }
        await model.stop()
        daemon.stop()
    }

    func testActionErrorWithDetailsShowsTheBannerAndRows() async throws {
        let (model, daemon) = try await connected(Self.twoRepos())
        model.startService()
        XCTAssertNotNil(model.actionErrorDetails, "fixture must have Details")
        for screen in Self.screens {
            let hosted = try await host(model, usableScreenHeight: screen)
            try assertShowsContent(hosted, "action error, screen \(screen.map { "\($0)" } ?? "real")", body: 48)
            XCTAssertGreaterThan(try XCTUnwrap(hosted.frames["popover-banner-action-error"]).height, 0)
            XCTAssertFalse(rowNames(hosted).isEmpty)
        }
        await model.stop()
        daemon.stop()
    }
}
