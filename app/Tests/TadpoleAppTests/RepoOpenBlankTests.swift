import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleApp

/// FIX-REPO-OPEN-BLANK (the owner's real install, build 498): clicking a repository card whose repository has exactly
/// one worktree, its main checkout, left the window a blank sidebar and grey stripes for good.
///
/// Cause: the Worktrees page is a non-scrolling page, and the window's `NavigationSplitView` asks the detail pane for
/// its height at a near-zero width. A one-row table's footer note (and every row's wrapped text) then answered a
/// column of hundreds of points. The split view took that for the content's height and laid the whole window out
/// taller than the screen, centred, so only its middle showed. These tests host the real window the way AppKit does
/// (rung L1/L2/L3 of the #694 ladder) and open each repository shape through the card's own action.
///
/// Why the earlier tests passed: `PolishHostTests` hosts this window but asks only that every answer is finite and
/// above 0, on a five-row repository; `MainWindowRenderTests` never opens a repository; the table tests pin a fixed
/// frame. None asked that the window's height stays the window's height.
@MainActor
final class RepoOpenBlankTests: XCTestCase {
    private nonisolated static let repoId = "repo_solo"

    /// What the daemon answers for the repository's worktree read.
    private enum Shape {
        /// The repository the owner clicked: its main checkout only, outside Tadpole, with unknown change counts.
        case mainCheckoutOnly
        case noWorktrees
        case many(Int)
        /// The main checkout's folder is gone from disk.
        case missingOnDisk
        case failing
        /// The read waits for the test.
        case slow(ReadGate)
    }

    private struct ShapedSource: WorktreesSource {
        let shape: Shape
        func load(repoId: String) async throws -> [Worktree] {
            switch shape {
            case .failing: throw ClientError.timeout
            case .slow(let gate): await gate.pass()
            default: break
            }
            let count: Int
            switch shape {
            case .noWorktrees: count = 0
            case .many(let n): count = n
            default: count = 1
            }
            let list: WorktreesListResult = try goldenResult("worktrees.list") { r in
                var main = (r["worktrees"] as! [[String: Any]])[0]
                main["repo_id"] = RepoOpenBlankTests.repoId
                main["path"] = "/Users/dev/solo"
                main["local_changes"] = ["state": "changes", "staged": NSNull(), "unstaged": NSNull(),
                                         "untracked": true, "ignored": NSNull()]
                if case .missingOnDisk = shape { main["presence"] = "missing" }
                r["worktrees"] = (0..<count).map { i -> [String: Any] in
                    guard i > 0 else { return main }
                    var linked = main
                    linked["id"] = "wt_linked_\(i)"
                    linked["kind"] = "linked"
                    linked["path"] = "/Users/dev/solo-worktrees/feature-\(i)"
                    linked["protections"] = [String]()
                    linked["coverage"] = ["state": "managed", "reason": NSNull()]
                    return linked
                }
            }
            return list.worktrees
        }
    }

    /// The Overview's list: the one repository, with the counts the daemon gave it.
    private struct SoloRepos: ReposSource {
        func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
            let list: ReposListResult = try goldenResult("repos.list") { r in
                var repo = (r["repos"] as! [[String: Any]])[0]
                repo["id"] = RepoOpenBlankTests.repoId
                repo["display_name"] = "solo"
                repo["primary_path"] = "/Users/dev/solo"
                repo["common_dir"] = "/Users/dev/solo/.git"
                repo["counts"] = ["worktrees": 1, "managed": 0, "pending": 0, "missed": 0, "unmanaged": 1, "unknown": 0,
                                  "needs_review": 0, "ready_to_remove": 0]
                r["repos"] = [repo]
            }
            return (list, [])
        }
    }

    private func makeModel(_ shape: Shape) async -> AppModel {
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-blank-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(),
            repos: ReposModel(source: SoloRepos()), worktreesSource: ShapedSource(shape: shape))
        await model.repos.refresh()
        return model
    }

    private let windowSize = CGSize(width: 1100, height: 680)

    private func all<V: NSView>(_ type: V.Type, in view: NSView) -> [V] {
        ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { all(type, in: $0) }
    }

    /// The window, hosted as AppKit hosts it, must still be exactly the window: nothing taller, nothing centred past
    /// its edges, the sidebar's seven sections in it, something drawn, and an ideal height no taller than the minimum.
    private func assertWindowHolds(_ model: AppModel, _ label: String, file: StaticString = #filePath, line: UInt = #line) {
        let probe = HostProbe(MainWindowView(model: model), width: windowSize.width)
        defer { probe.close() }
        probe.resize(windowSize)
        let view = probe.controller.view
        for _ in 0..<5 { probe.settle() }

        // L2: the split view is the window's size and sits at its origin; an oversized one is centred, which cuts
        // the middle out (the owner's screenshot: no sidebar rows, stripes only).
        guard let split = all(NSSplitView.self, in: view).first else {
            return XCTFail("\(label): no split view", file: file, line: line)
        }
        let host = split.superview?.superview ?? split
        XCTAssertEqual(split.frame.height, windowSize.height, accuracy: 1, "\(label): the split view is \(split.frame) in a window of \(windowSize)", file: file, line: line)
        XCTAssertEqual(host.frame.minY, 0, accuracy: 1, "\(label): the window's content is shifted to y=\(host.frame.minY)", file: file, line: line)
        XCTAssertEqual(host.frame.height, windowSize.height, accuracy: 1, "\(label): the content host is \(host.frame.height) pt tall", file: file, line: line)

        // The sidebar lists every section and fits the window.
        // (The detail's native table is an outline view too; the sidebar is the narrow one.)
        let outline = all(NSOutlineView.self, in: view).first { ($0.enclosingScrollView?.frame.width ?? .infinity) <= MainWindowMetrics.sidebarMax }
        XCTAssertEqual(outline?.numberOfRows, MainSection.sidebar.count, "\(label): sidebar rows", file: file, line: line)
        XCTAssertLessThanOrEqual(outline?.enclosingScrollView?.frame.height ?? .infinity, windowSize.height + 1,
                                 "\(label): the sidebar list is taller than the window", file: file, line: line)

        // L1: the ideal and the near-zero answers are never taller than the window's minimum height.
        let ideal = view.fittingSize.height
        let zero = probe.controller.sizeThatFits(in: .zero).height
        let thin = probe.controller.sizeThatFits(in: CGSize(width: 1, height: 1)).height
        XCTAssertLessThanOrEqual(ideal, MainWindowMetrics.minHeight + 0.5, "\(label): ideal height", file: file, line: line)
        XCTAssertLessThanOrEqual(zero, MainWindowMetrics.minHeight + 0.5, "\(label): zero proposal", file: file, line: line)
        XCTAssertLessThanOrEqual(thin, MainWindowMetrics.minHeight + 0.5, "\(label): 1 x 1 proposal", file: file, line: line)

        // L3: drawn, not blank.
        if let rep = probe.snapshot() {
            HostProbe.write(rep, "repo-open-\(label.replacingOccurrences(of: " ", with: "-"))")
            XCTAssertGreaterThan(HostProbe.inkShare(rep), 0.005, "\(label): drew blank", file: file, line: line)
        } else {
            XCTFail("\(label): no bitmap", file: file, line: line)
        }
    }

    /// What the page can say once its read ends: rows, a plain error or an empty list, never loading for ever.
    private func assertPageAnswered(_ model: AppModel, _ label: String, file: StaticString = #filePath, line: UInt = #line) {
        guard let detail = model.workspace.worktrees else { return XCTFail("\(label): no repository open", file: file, line: line) }
        XCTAssertTrue(detail.hasLoaded || detail.loadError != nil, "\(label): still loading", file: file, line: line)
    }

    /// Opens the repository the way the Overview card does (`MainSectionContent.repositoryList`'s `onSelect`).
    private func clickCard(_ model: AppModel, _ label: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(model.navigateToRepository(Self.repoId), "\(label): the card refused", file: file, line: line)
        XCTAssertEqual(model.section, .worktrees, label, file: file, line: line)
    }

    // MARK: Every repository shape, opened through the card

    private func check(_ shape: Shape, _ label: String, file: StaticString = #filePath, line: UInt = #line) async {
        let model = await makeModel(shape)
        clickCard(model, label, file: file, line: line)
        await Wait.until("\(label): the read ends", file: file, line: line) {
            model.workspace.worktrees?.hasLoaded == true || model.workspace.worktrees?.loadError != nil
        }
        assertPageAnswered(model, label, file: file, line: line)
        assertWindowHolds(model, label, file: file, line: line)
        await model.stop()
    }

    func testARepositoryWithOnlyItsMainCheckoutOpensAndHoldsTheWindow() async {
        await check(.mainCheckoutOnly, "main checkout only")
    }

    func testARepositoryWithNoWorktreesOpensAndHoldsTheWindow() async {
        await check(.noWorktrees, "no worktrees")
    }

    func testARepositoryWithManyWorktreesOpensAndHoldsTheWindow() async {
        await check(.many(29), "29 worktrees")
    }

    func testAMissingFolderOpensAndHoldsTheWindow() async {
        await check(.missingOnDisk, "missing on disk")
    }

    func testAFailedReadShowsItsErrorAndHoldsTheWindow() async {
        await check(.failing, "read fails")
    }

    func testASlowReadHoldsTheWindowWhileItLoadsAndAfter() async {
        let gate = ReadGate()
        let model = await makeModel(.slow(gate))
        clickCard(model, "slow")
        for _ in 0..<20 { await Task.yield() }
        XCTAssertEqual(model.workspace.worktrees?.hasLoaded, false, "the read is still waiting")
        assertWindowHolds(model, "slow, loading")
        gate.open(stayOpen: true)
        await Wait.until("the slow read ends") { model.workspace.worktrees?.hasLoaded == true }
        assertWindowHolds(model, "slow, answered")
        await model.stop()
    }

    // MARK: The lifecycle around the click

    /// Back to the Overview and into the repository again, and the sidebar's own Worktrees item, each a way to the
    /// same page with the model already built.
    func testLeavingAndReturningKeepsTheWindowWhole() async {
        let model = await makeModel(.mainCheckoutOnly)
        clickCard(model, "first open")
        await Wait.until("first read") { model.workspace.worktrees?.hasLoaded == true }
        model.navigate(to: .overview)
        assertWindowHolds(model, "overview after the repository")
        clickCard(model, "second open")
        await Wait.until("second read") { model.workspace.worktrees?.hasLoaded == true }
        assertWindowHolds(model, "second open")
        model.navigate(to: .settings)
        model.navigate(to: .worktrees)
        assertWindowHolds(model, "worktrees from the sidebar")
        await model.stop()
    }

    /// The window was closed (its reads paused) and a card is clicked in the reopened one: the click resumes the reads
    /// and the page still answers (#693's family).
    func testAClickAfterTheWindowWasHiddenAnswersAndHoldsTheWindow() async {
        let model = await makeModel(.mainCheckoutOnly)
        model.workspace.setVisible(false)
        clickCard(model, "reopened")
        await Wait.until("the read after a reopen") { model.workspace.worktrees?.hasLoaded == true }
        assertPageAnswered(model, "reopened")
        assertWindowHolds(model, "reopened")
        await model.stop()
    }

    /// The page's footer note for a lone main checkout is on screen in the test above; this pins that it is the
    /// shape under test, so a later change to the note cannot make the test pass for the wrong reason.
    func testTheLoneMainCheckoutShapeShowsTheOnlyMainCheckoutNote() async {
        let model = await makeModel(.mainCheckoutOnly)
        clickCard(model, "note")
        await Wait.until("read") { model.workspace.worktrees?.hasLoaded == true }
        XCTAssertEqual(model.workspace.worktrees?.table.hasOnlyTheMainCheckout, true)
        XCTAssertEqual(model.workspace.worktrees?.table.rows.count, 1)
        await model.stop()
    }

    /// The page's width floor sits under the narrowest pane the window really gives (its minimum less the widest
    /// sidebar), so it never clips a real pane.
    func testThePageFloorIsBelowTheNarrowestRealPane() {
        XCTAssertLessThanOrEqual(ScreenPage<EmptyView>.minimumPaneWidth, MainWindowMetrics.minWidth - MainWindowMetrics.sidebarMax)
    }
}
