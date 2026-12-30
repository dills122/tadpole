import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleCleanup
import TadpoleRepos
import TadpoleUI
@testable import TadpoleApp
import TadpoleTestSupport

/// Holds every read until the test opens it, so a test sees the window while the service has not answered yet.
final class ReadGate: @unchecked Sendable {
    // Guarded by `lock`: the waiting reads and whether the gate stays open.
    private let lock = NSLock()
    private var waiting: [CheckedContinuation<Void, Never>] = []
    private var isOpen = false

    func pass() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now = lock.withLock { () -> Bool in
                if isOpen { return true }
                waiting.append(c)
                return false
            }
            if now { c.resume() }
        }
    }

    /// Lets every waiting read through; later reads wait again unless `stayOpen`.
    func open(stayOpen: Bool = false) {
        let all = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            isOpen = stayOpen
            defer { waiting = [] }
            return waiting
        }
        all.forEach { $0.resume() }
    }

    func close() { lock.withLock { isOpen = false } }
}

final class GatedCandidatesPerformer: CleanupPerformer, @unchecked Sendable {
    // Immutable after init.
    let gate: ReadGate
    init(gate: ReadGate) { self.gate = gate }
    func candidates(repoId: String?) async throws -> CandidatesResult {
        await gate.pass()
        return try golden("cleanup.candidates")
    }
    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        try golden("cleanup.remove") { r in
            r["dry_run"] = dryRun
            r["skipped"] = []
            r["failed"] = []
        }
    }
}

/// FIX-SECTION-SWAP: the real window, hosted offscreen in a window that is never shown, swapped Cleanup -> Worktrees ->
/// Cleanup with a service that answers only when the test says. Checked turn by turn: the screen that was
/// left is gone, and nothing appears only to vanish a moment later when the answer lands.
@MainActor
final class SectionSwapTests: XCTestCase {
    private var window: NSWindow!
    private var host: NSHostingView<AnyView>!
    private let probe = ScreenPresenceProbe()
    private let gate = ReadGate()
    /// When the "from the last time" note may show: only when the test opens it (no clock).
    private let noticeGate = ReadGate()

    private func host(_ model: AppModel) {
        host = NSHostingView(rootView: AnyView(MainWindowView(model: model).environment(\.screenPresenceProbe, probe)))
        window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 1100, height: 680), styleMask: [.titled, .resizable],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: 1100, height: 680)
    }

    override func tearDown() async throws {
        gate.open(stayOpen: true)
        noticeGate.open(stayOpen: true)
        window?.contentView = nil
        window = nil
        host = nil
    }

    /// One main-actor turn: pending work runs, then SwiftUI applies the model's changes and lays out.
    private func turn() async {
        await Task.yield()
        pump()
    }

    /// One pass of the run loop, with no wait (SwiftUI applies changes there), then layout.
    private func pump() {
        RunLoop.current.run(until: Date())
        host.layoutSubtreeIfNeeded()
    }

    /// Turns until `done` holds; fails after `limit` turns.
    private func turns(until done: () -> Bool, limit: Int = 200, _ what: String, line: UInt = #line) async {
        for _ in 0..<limit {
            if done() { return }
            await turn()
        }
        XCTFail("never: \(what)", line: line)
    }

    private func makeModel() throws -> AppModel {
        let model = makeWindowTestModel(emptyRepos: false, cleanup: GatedCandidatesPerformer(gate: gate))
        let notice = noticeGate
        model.workspace.fromLastTimeNotice = FromLastTimeNotice(wait: { await notice.pass() })
        return model
    }

    /// Opens Cleanup for the first time, so it keeps its list for the next visit, then leaves it for Worktrees, which
    /// discards its model: the next visit starts from the kept list.
    private func visitCleanupAndLeave(_ model: AppModel) async {
        await model.repos.refresh()
        host(model)
        // The first visit: no earlier list, so it loads (a spinner, then the rows); the list is then kept.
        XCTAssertTrue(model.navigateToRepository("repo_a", section: .cleanup))
        gate.open(stayOpen: true)
        await turns(until: { model.workspace.cleanup?.hasLoaded == true && model.workspace.cleanup?.isFromLastTime == false }, "Cleanup loads")
        await turns(until: { self.probe.present.contains("cleanup") }, "Cleanup shows")
        XCTAssertTrue(model.navigate(to: .worktrees))
        await turns(until: { !self.probe.present.contains { $0.hasPrefix("cleanup") } }, "Cleanup is left")
        gate.close()
    }

    /// Opens `section` and lets the service answer after `answerAfter` turns. Returns the marks seen on each turn.
    private func swap(_ model: AppModel, to section: MainSection, answerAfter: Int = 3, line: UInt = #line) async -> [Set<String>] {
        probe.reset()
        XCTAssertTrue(model.navigate(to: section), line: line)
        var seen: [Set<String>] = []
        for i in 0..<answerAfter + 8 {
            await turn()
            seen.append(probe.present)
            if i == answerAfter { gate.open() }
        }
        return seen
    }

    func testSwappingToCleanupAndBackShowsNothingThatVanishesWhenTheAnswerLands() async throws {
        let model = try makeModel()
        await visitCleanupAndLeave(model)

        for section in [MainSection.cleanup, .worktrees, .cleanup, .worktrees] {
            let seen = await swap(model, to: section)
            let what = "swap to \(section): marks per turn \(seen.map { $0.sorted() })"
            // The swap replaces the screen: from the first turn on, the new one is there and the old one is gone.
            for (i, marks) in seen.enumerated() {
                if section == .cleanup {
                    XCTAssertTrue(marks.contains("cleanup"), "turn \(i): \(what)")
                } else {
                    XCTAssertFalse(marks.contains { $0.hasPrefix("cleanup") }, "turn \(i): the screen left is still there; \(what)")
                }
            }
            // The service answers within a few turns: the "from the last time… Refreshing…" note never flashes.
            XCTAssertFalse(probe.everShown.contains("cleanup.fromLastTime"), "a note appeared and vanished; \(what)")
        }
        await model.stop()
    }

    /// The note still shows when it tells the person something: the service has not answered after the wait. It then
    /// stays until the answer lands.
    func testASlowServiceStillGetsTheNoteUntilItAnswers() async throws {
        let model = try makeModel()
        await visitCleanupAndLeave(model)
        probe.reset()
        XCTAssertTrue(model.navigate(to: .cleanup))
        for _ in 0..<4 { await turn() }
        XCTAssertFalse(probe.present.contains("cleanup.fromLastTime"), "not before the wait is over")
        noticeGate.open()
        await turns(until: { self.probe.present.contains("cleanup.fromLastTime") }, "the note shows once the wait is over")
        gate.open()
        await turns(until: { !self.probe.present.contains("cleanup.fromLastTime") }, "the note goes when the answer lands")
        await model.stop()
    }
}
