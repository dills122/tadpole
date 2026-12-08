import AppKit
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolUI
@testable import TreepoolApp

/// UI-POLISH-1, from the owner's screenshots (2026-12-08): the foot of the popover is not cut,
/// the icon links share one label column, the attention line wraps in full on every screen, and a
/// screen opens at its top. Real `MenuBarContentView`, real `AppModel`, a stub daemon with the
/// fixture data of the render harness; frames are read after a real layout pass.
@MainActor
final class PopoverPolishLayoutTests: XCTestCase {
    static let attention = "4 items need attention. See Settings and attention."

    struct Laid {
        let host: NSHostingView<AnyView>
        let frames: [String: CGRect]
        var height: CGFloat { host.bounds.height }
    }

    func started() async throws -> (AppModel, TestDaemon) {
        let daemon = try TestDaemon(handler: PolishFixtures.handler())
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

    func testMainPopoverIsTheDesignWidthAndTheQuitRowIsNotCutAtTheFoot() async throws {
        let (model, daemon) = try await started()
        let laid = lay(model)
        XCTAssertEqual(laid.host.fittingSize.width, MenuBarContentView.width, accuracy: 0.5)
        let quit = try XCTUnwrap(laid.frames["Quit Tadpole"])
        // The label sits inside its row (4 pt padding) and the popover keeps its 16 pt inset below.
        XCTAssertLessThanOrEqual(quit.maxY + UISpacing.popoverInset, laid.height + 0.5,
                                 "Quit Tadpole \(quit) is cut by the foot of a \(laid.height) pt popover")
        XCTAssertLessThanOrEqual(laid.height, 520, "the summary popover stays inside the 520 pt budget")
        await model.stop()
        daemon.stop()
    }

    func testIconLinksOnTheMainPopoverShareOneLabelColumn() async throws {
        let (model, daemon) = try await started()
        let laid = lay(model)
        let titles = [Self.attention, "Launcher coverage", "Settings and attention", "Quit Tadpole"]
        let xs = Set(try titles.map { try XCTUnwrap(laid.frames[$0], $0).minX.rounded() })
        XCTAssertEqual(xs.count, 1, "label x positions differ: \(laid.frames)")
        await model.stop()
        daemon.stop()
    }

    func testTheAttentionLineWrapsInFullAndRowsDoNotOverlap() async throws {
        let (model, daemon) = try await started()
        let laid = lay(model)
        let attention = try XCTUnwrap(laid.frames[Self.attention])
        let needed = (Self.attention as NSString).boundingRect(
            with: CGSize(width: attention.width, height: .greatestFiniteMagnitude),
            options: .usesLineFragmentOrigin, attributes: [.font: NSFont.preferredFont(forTextStyle: .body)]).height
        XCTAssertGreaterThanOrEqual(attention.height, needed.rounded(.down) - 1, "the attention line is cut: \(attention)")
        let rows = [Self.attention, "Launcher coverage", "Settings and attention", "Quit Tadpole"]
            .compactMap { laid.frames[$0] }.sorted { $0.minY < $1.minY }
        for pair in zip(rows, rows.dropFirst()) { XCTAssertLessThanOrEqual(pair.0.maxY, pair.1.minY + 0.5) }
        await model.stop()
        daemon.stop()
    }

    func testTheAttentionLineIsTheSameInEveryScreenItAppearsOn() async throws {
        // Owner screenshots: it wrapped on one screen and ended in an ellipsis on two others. It is a
        // link on the main screens and absent on the sub-screens, never a differently-cut copy.
        let (model, daemon) = try await started()
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.selectRepo(id)
        let deadline = ContinuousClock.now + .seconds(8)
        while model.worktrees?.hasLoaded != true, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(5)) }
        let repoScreen = lay(model)
        let a = try XCTUnwrap(repoScreen.frames[Self.attention])
        model.closeRepo()
        let main = lay(model)
        let b = try XCTUnwrap(main.frames[Self.attention])
        XCTAssertEqual(a.height, b.height, accuracy: 0.5)
        XCTAssertEqual(a.width, b.width, accuracy: 0.5)
        await model.stop()
        daemon.stop()
    }

    func testSettingsOpensAtItsTopNotPartWayDown() async throws {
        let (model, daemon) = try await started()
        await model.openSettings()
        let laid = lay(model)
        func scrolls(_ v: NSView) -> [NSScrollView] { ((v as? NSScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrolls) }
        let scroll = try XCTUnwrap(scrolls(laid.host).max { $0.frame.height < $1.frame.height })
        XCTAssertEqual(scroll.contentView.bounds.origin.y, 0, accuracy: 0.5, "the settings page opened scrolled down")
        await model.stop()
        daemon.stop()
    }

    func testNoPopoverScreenIsWiderThanTheWindowOrOverlapsItsFoot() async throws {
        let (model, daemon) = try await started()
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.selectRepo(id)
        let deadline = ContinuousClock.now + .seconds(8)
        while model.worktrees?.hasLoaded != true, ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(5)) }
        for screen in 0..<3 {
            switch screen {
            case 1: model.openSpace()
            case 2: await model.openCleanup()
            default: break
            }
            let laid = lay(model)
            let quit = try XCTUnwrap(laid.frames["Quit Tadpole"])
            XCTAssertLessThanOrEqual(quit.maxY + UISpacing.popoverInset, laid.height + 0.5, "screen \(screen) cuts the foot")
            XCTAssertLessThanOrEqual(laid.host.fittingSize.width, MenuBarContentView.width + 0.5)
        }
        await model.stop()
        daemon.stop()
    }
}
