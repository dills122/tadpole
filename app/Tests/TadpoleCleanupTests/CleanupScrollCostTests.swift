import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
import TadpoleUI
@testable import TadpoleCleanup

/// The scroll-cost harness for the Cleanup list (spike LIST-SCROLL, issues #697 and #698). The screen is the real
/// `CleanupView` over a real model, in the window's page shape, hosted the AppKit way in a window that is never shown.
///
/// Deterministic checks run on every pull request: scrolling builds no AppKit views per row, each row that scrolls in
/// runs its body about once, and a poll that changes one row runs one row body. The CPU-time budgets run only in a
/// release build with `TADPOLE_SCROLL_BUDGETS=1` (manual pre-release check, `scripts/check.sh scroll`); see `ScrollBudget`.
@MainActor
final class CleanupScrollCostTests: XCTestCase {
    func loaded(_ n: Int) async throws -> CleanupModel {
        let m = CleanupModel(performer: try FakePerformer(candidates: .success(try ownerRatioCandidates(count: n))))
        await m.refresh()
        return m
    }

    func probe(_ m: CleanupModel, _ listProbe: UIListProbe? = nil) -> ScrollCostProbe {
        ScrollCostProbe(ProbePage { CleanupView(model: m, hostsSheet: true) }.environment(\.uiListProbe, listProbe))
    }

    /// A Cleanup list of `n` rows scrolled 120 frames of 40 pt and dragged to the end.
    func report(_ n: Int, _ listProbe: UIListProbe? = nil) async throws -> ScrollCostProbe.Report {
        let p = probe(try await loaded(n), listProbe)
        defer { p.close() }
        XCTAssertTrue(p.isOffscreen, "the probe window is never shown")
        let r = p.run("cleanup", rows: n)
        if ScrollBudget.printsReports { print(r) }
        return r
    }

    /// The AppKit views a one-row list builds: the screen's own controls (Show current, sort headers, the scroll view).
    func baseline() async throws -> Int {
        let p = probe(try await loaded(1))
        defer { p.close() }
        return p.builtViews
    }

    /// A row that brings a `Toggle`, a `Button` or a pointer modifier adds AppKit views for every row that scrolls in
    /// (before #698: about +160 after 4,800 pt). The lean rows add none, so the whole list stays within +10.
    func testScrollingBuildsNoAppKitViewsPerRow() async throws {
        let base = try await baseline()
        for n in ScrollBudget.rowCounts {
            let r = try await report(n)
            XCTAssertGreaterThan(r.scrolledPoints, 4_000, "\(n) rows: the list scrolled (\(r.scrolledPoints) pt)")
            XCTAssertLessThanOrEqual(
                r.viewsScrolled, base + 10, "\(n) rows: \(r.viewsScrolled) AppKit views after scrolling, \(base) for one row")
        }
    }

    /// Each row that scrolls in runs its body about once: rows are compared by value, so nothing else redraws them.
    func testEachRowThatScrollsInRunsItsBodyAboutOnce() async throws {
        for n in ScrollBudget.rowCounts {
            let counter = UIListProbe()
            let p = probe(try await loaded(n), counter)
            let before = counter.rowBodies
            let r = p.run("cleanup", rows: n)
            let bodies = counter.rowBodies - before
            p.close()
            let rowsPassed = r.scrolledPoints / (r.documentHeight / CGFloat(n))
            XCTAssertGreaterThan(bodies, 0, "\(n) rows: the rows are the standard list's")
            XCTAssertLessThanOrEqual(Double(bodies) / Double(rowsPassed), 1.5, "\(n) rows: \(bodies) bodies for \(rowsPassed) rows")
        }
    }

    /// A poll that changes one worktree's size redraws that one row, not every row on screen; an unchanged poll
    /// redraws none.
    func testAPollThatChangesOneRowRedrawsOneRow() async throws {
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: 200)))
        let m = CleanupModel(performer: performer)
        await m.refresh()
        let counter = UIListProbe()
        let p = probe(m, counter)
        defer { p.close() }
        let first = try XCTUnwrap(m.presentation.groups.first?.rows.first?.id)
        let index = try XCTUnwrap(Int(first.dropFirst("wt_".count)))
        var before = counter.rowBodies
        await m.refresh()
        p.settle()
        XCTAssertEqual(counter.rowBodies - before, 0, "an unchanged answer redraws no row")
        performer.candidatesResult = .success(try ownerRatioCandidates(count: 200, bumped: index))
        before = counter.rowBodies
        await m.refresh()
        p.settle()
        XCTAssertEqual(counter.rowBodies - before, 1, "only the changed row redraws")
        // A checkbox redraws its own row only.
        before = counter.rowBodies
        m.toggle(first)
        p.settle()
        XCTAssertEqual(counter.rowBodies - before, 1, "a click redraws the clicked row")
    }

    /// Manual pre-release check (`scripts/check.sh scroll`): a 40 pt frame fits a 120 Hz frame.
    func testScrollingFitsTheFrameBudget() async throws {
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        for n in ScrollBudget.rowCounts {
            let r = try await report(n)
            print(r)
            XCTAssertLessThanOrEqual(r.cpuMedian, ScrollBudget.medianCPU, "\(n) rows: \(r)")
            XCTAssertLessThanOrEqual(r.cpuP95, ScrollBudget.p95CPU, "\(n) rows: \(r)")
            XCTAssertLessThanOrEqual(r.dragToEndCPU, ScrollBudget.dragToEndCPU, "\(n) rows: \(r)")
        }
    }

    /// A daemon answer with every size changed (a poll while sizes are measured) lands while the list is on screen:
    /// the main thread's CPU time from the refresh to the next drawn frame.
    func pollCost(_ n: Int) async throws -> Double {
        let performer = try FakePerformer(candidates: .success(try ownerRatioCandidates(count: n)))
        let m = CleanupModel(performer: performer)
        await m.refresh()
        let p = probe(m)
        defer { p.close() }
        p.frame(to: 2_000)
        performer.candidatesResult = .success(try ownerRatioCandidates(count: n, sizeSalt: 17))
        let c0 = ScrollCostProbe.cpuMs()
        await m.refresh()
        p.frame(to: 2_000)
        let cost = ScrollCostProbe.cpuMs() - c0
        XCTAssertEqual(m.presentation.groups.first?.rows.first?.sizeBytes.map { $0 % 1_000_000 }, 17, "the new sizes landed")
        if ScrollBudget.printsReports { print("POLL-COST {\"rows\":\(n),\"main_cpu_ms\":\(String(format: "%.2f", cost))}") }
        return cost
    }

    /// Manual pre-release check (`scripts/check.sh scroll`): a poll's main-thread share fits a 60 Hz frame at 2,000
    /// rows (before #698 the whole presentation was rebuilt on the main actor: 150 ms at 2,000 rows).
    func testAPollWhileTheListIsOnScreenFitsAFrame() async throws {
        if ScrollBudget.printsReports { for n in ScrollBudget.rowCounts { _ = try await pollCost(n) } }
        try XCTSkipUnless(ScrollBudget.timingEnabled, "CPU-time budgets run in a release build with TADPOLE_SCROLL_BUDGETS=1")
        let cost = try await pollCost(2_000)
        XCTAssertLessThanOrEqual(cost, ScrollBudget.updateCPU, "a poll at 2,000 rows took \(cost) ms of the main thread")
    }
}
