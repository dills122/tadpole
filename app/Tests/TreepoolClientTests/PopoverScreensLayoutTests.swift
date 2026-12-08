import AppKit
import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolApp

/// Owner screenshot 2026-12-08 (issue #224): in the repository detail view the worktree list
/// painted over the header, the tab row and "Quit Tadpole". This lays the real
/// `MenuBarContentView` out at the popover width with 18 worktrees and checks, from frames,
/// that every screen that shows a list keeps it between the fixed rows above and below it.
@MainActor
final class PopoverScreensLayoutTests: XCTestCase {
    static let maxList = MenuBarContentView.maxScrollHeight
    /// Footer rows below the list: spacing, divider, spacing, "Quit Tadpole", bottom padding.
    static let footerFloor: CGFloat = 40

    func started(_ daemon: TestDaemon) async throws -> AppModel {
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: MenuBarScreensWiringTests.NoLaunchd())
        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while !model.repos.hasLoaded || model.status == nil {
            if ContinuousClock.now > deadline { XCTFail("never loaded"); break }
            try await Task.sleep(for: .milliseconds(5))
        }
        return model
    }

    func openRepo(_ model: AppModel, rows: Int) async throws {
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.selectRepo(id)
        let deadline = ContinuousClock.now + .seconds(5)
        while (model.worktrees?.presentation.rows.count ?? 0) != rows {
            if ContinuousClock.now > deadline { return XCTFail("worktrees never loaded") }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    struct Laid {
        let hostHeight: CGFloat
        let list: CGRect
        let tabs: CGRect?
        let contentHeight: CGFloat
        let viewportHeight: CGFloat
    }

    /// The popover's frames in a top-left coordinate space, after a real layout pass.
    func lay(_ model: AppModel) throws -> Laid {
        let host = NSHostingView(rootView: MenuBarContentView(model: model))
        host.frame = CGRect(origin: .zero, size: host.fittingSize)
        let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        host.layoutSubtreeIfNeeded()
        let scroll = try XCTUnwrap(Self.all(NSScrollView.self, in: host).max { $0.frame.height < $1.frame.height }, "no scroll area")
        func topLeft(_ view: NSView) -> CGRect {
            var r = host.convert(view.bounds, from: view)
            if !host.isFlipped { r.origin.y = host.bounds.height - r.maxY }
            return r
        }
        return Laid(
            hostHeight: host.bounds.height, list: topLeft(scroll),
            tabs: Self.all(NSSegmentedControl.self, in: host).first.map(topLeft),
            contentHeight: scroll.documentView?.frame.height ?? 0, viewportHeight: scroll.frame.height)
    }

    static func all<V: NSView>(_ type: V.Type, in view: NSView) -> [V] {
        ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { all(type, in: $0) }
    }

    func assertListIsBounded(_ laid: Laid, afterTabs: Bool, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertLessThanOrEqual(laid.list.height, Self.maxList + 0.5, "list is capped: \(laid.list)", file: file, line: line)
        XCTAssertGreaterThan(laid.list.minY, 40, "list starts below the header: \(laid.list)", file: file, line: line)
        XCTAssertLessThanOrEqual(
            laid.list.maxY, laid.hostHeight - Self.footerFloor,
            "list ends above the footer: \(laid.list) in \(laid.hostHeight)", file: file, line: line)
        if afterTabs {
            XCTAssertNotNil(laid.tabs, "tab row is there", file: file, line: line)
            XCTAssertGreaterThanOrEqual(
                laid.list.minY, laid.tabs?.maxY ?? .infinity, "list starts below the tab row", file: file, line: line)
        }
    }

    func testEighteenWorktreesStayBelowTheTabRowAndAboveTheFooterAndScroll() async throws {
        let daemon = try TestDaemon { $0 == "worktrees.list" ? .manyWorktrees(count: 18) : TestDaemon.defaultHandler($0) }
        let model = try await started(daemon)
        try await openRepo(model, rows: 18)
        let laid = try lay(model)
        assertListIsBounded(laid, afterTabs: true)
        XCTAssertGreaterThan(laid.contentHeight, laid.viewportHeight + 1, "the 18 rows scroll inside the capped area")
        await model.stop()
        daemon.stop()
    }

    func testSpaceAndCleanupScreensUseTheSameBoundedArea() async throws {
        let daemon = try TestDaemon { $0 == "worktrees.list" ? .manyWorktrees(count: 18) : TestDaemon.defaultHandler($0) }
        let model = try await started(daemon)
        try await openRepo(model, rows: 18)
        model.openSpace()
        let deadline = ContinuousClock.now + .seconds(5)
        while model.space?.hasLoaded != true, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(5)) }
        assertListIsBounded(try lay(model), afterTabs: true)
        await model.openCleanup()
        assertListIsBounded(try lay(model), afterTabs: true)
        await model.stop()
        daemon.stop()
    }

    func testCoverageAndSettingsScreensUseTheSameBoundedArea() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        model.showCoverage(true)
        assertListIsBounded(try lay(model), afterTabs: false)
        model.showCoverage(false)
        await model.openSettings()
        assertListIsBounded(try lay(model), afterTabs: false)
        await model.stop()
        daemon.stop()
    }
}
