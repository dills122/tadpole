import AppKit
import SwiftUI
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
import TadpoleUI
import XCTest
@testable import TadpoleCleanup

/// The rendered layer of the Cleanup state machine: the page, its action bar and its sheet hosted in windows that are
/// never shown. The person's events press the controls on them, and every box, reason, count and button is read back
/// from what was drawn (the accessibility tree) and compared with `FuzzOracle`.
@MainActor
final class CleanupHostedStateTests: XCTestCase {
    /// The rows a page drew once and kept: the planted fault of the rendered canary, the shape of issue #966.
    @Observable final class Frozen {
        var presentation: CleanupPresentation?
    }

    struct Screen: View {
        let model: CleanupModel
        let frozen: Frozen
        let keys: UIListProbe
        var body: some View {
            ProbePage {
                VStack(spacing: 0) {
                    if let kept = frozen.presentation {
                        CleanupListView(presentation: kept, selection: model.selection)
                    } else {
                        CleanupView(model: model)
                    }
                    CleanupActionBar(model: model)
                }
            }
            .environment(\.uiListProbe, keys)
        }
    }

    final class HostedSubject: FuzzSubject {
        let service = HeldCleanupService()
        let model: CleanupModel
        let page: ScrollCostProbe
        let sheet: ScrollCostProbe
        let frozen = Frozen()
        let keys = UIListProbe()
        let freezesAtTheFirstTick: Bool

        init(freezesAtTheFirstTick: Bool = false) {
            self.freezesAtTheFirstTick = freezesAtTheFirstTick
            model = CleanupModel(repoId: fuzzRepo, performer: service, fromLastTimeNotice: FromLastTimeNotice(wait: {}))
            page = ScrollCostProbe(Screen(model: model, frozen: frozen, keys: keys), height: 1_000)
            sheet = ScrollCostProbe(CleanupSheetView(model: model), width: 560, height: 600)
        }

        func controls() -> [HostedControl] { HostedControl.all(under: page.host) }
        func sheetControls() -> [HostedControl] { HostedControl.all(under: sheet.host) }
        func box(_ id: String) -> HostedControl? { controls().first { $0.label == "Select \(id.dropFirst(3))" } }
        func button(_ name: String) -> HostedControl? { controls().first { $0.name == name } }
        func removeButton() -> HostedControl? { sheetControls().first { $0.role == "AXButton" && $0.name.hasPrefix("Remove ") } }

        func tick(_ id: String) {
            if freezesAtTheFirstTick, frozen.presentation == nil { frozen.presentation = model.presentation }
            box(id)?.press()
        }
        func selectAll() { button("Select all ready")?.press() }
        func clear() { button("Clear")?.press() }
        func showCurrent() { controls().first { $0.name.hasPrefix("Show current") }?.press() }
        func review() { button("Review removal…")?.press() }
        func cancel() { sheetControls().first { $0.name == "Cancel" }?.press() }
        func confirm() { removeButton()?.press() }
        func done() { sheetControls().first { $0.name == "Done" }?.press() }

        func draw() {
            page.settle(0.002)
            sheet.settle(0.002)
        }

        func mismatch(_ oracle: FuzzOracle) -> FuzzMismatch? {
            fuzzModelMismatch(self, oracle) ?? pageMismatch(oracle) ?? sheetMismatch(oracle)
        }

        private func pageMismatch(_ oracle: FuzzOracle) -> FuzzMismatch? {
            let tree = controls()
            for name in fuzzNames {
                let boxes = tree.filter { $0.label == "Select \(name)" }
                guard let card = oracle.visible.first(where: { $0.name == name }) else {
                    if !boxes.isEmpty { return FuzzMismatch(check: "drawn rows", detail: "\(name) is drawn and should not be") }
                    continue
                }
                guard boxes.count == 1, let box = boxes.first else {
                    return FuzzMismatch(check: "drawn rows", detail: "\(boxes.count) checkboxes for \(name)")
                }
                let value = oracle.ticks.contains(card.id) ? "checked" : "unchecked"
                if box.value != value {
                    return FuzzMismatch(check: "drawn checkbox", detail: "\(name): expected \(value), drawn \(box.value ?? "nil")")
                }
                if box.isEnabled != oracle.boxEnabled(card) {
                    return FuzzMismatch(check: "drawn checkbox enabled", detail: "\(name): expected \(oracle.boxEnabled(card)), drawn \(box.isEnabled)")
                }
                let help = card.note.map { "Cannot be selected: \($0)" } ?? ""
                if (box.help ?? "") != help {
                    return FuzzMismatch(check: "drawn checkbox reason", detail: "\(name): expected \"\(help)\", drawn \"\(box.help ?? "")\"")
                }
            }
            let sentences = [
                "Not ready to remove", "Used recently", "Merge not confirmed against main",
                "Merged into main, clean, idle 46 days", "Merge not confirmed against main, clean, idle 46 days",
            ]
            for sentence in sentences {
                let expected = oracle.visible.filter { $0.sentence == sentence }.count
                let drawn = tree.filter { $0.says(sentence) }.count
                if drawn != expected {
                    return FuzzMismatch(check: "drawn row sentences", detail: "\"\(sentence)\": expected \(expected), drawn \(drawn)")
                }
            }
            if !tree.contains(where: { $0.says(oracle.summary) }) {
                return FuzzMismatch(check: "drawn summary", detail: "the bar does not say \(oracle.summary)")
            }
            for (name, on) in [("Review removal…", oracle.canReview), ("Clear", oracle.canClear)] {
                let found = tree.first { $0.name == name }
                if found?.isEnabled != on {
                    return FuzzMismatch(check: "drawn \(name) button", detail: "expected enabled \(on), drawn \(String(describing: found?.isEnabled))")
                }
            }
            if tree.contains(where: { $0.name == "Select all ready" }) != oracle.offersSelectAll {
                return FuzzMismatch(check: "drawn Select all ready button", detail: "expected shown \(oracle.offersSelectAll)")
            }
            // Loading, empty, failed and last-time are each said in words, and only then.
            let states: [(String, Bool)] = [
                ("Loading cleanup candidates", !oracle.hasList && !oracle.readError),
                ("Nothing to clean up", oracle.hasList && oracle.visible.isEmpty),
                (fuzzReadFailure, oracle.readError),
                ("This is the list from the last time you looked", oracle.cached),
            ]
            for (words, expected) in states {
                let drawn = tree.contains { ($0.label ?? "").hasPrefix(words) || ($0.value ?? "").hasPrefix(words) }
                if drawn != expected { return FuzzMismatch(check: "drawn page state", detail: "\"\(words)\": expected \(expected), drawn \(drawn)") }
            }
            return nil
        }

        private func sheetMismatch(_ oracle: FuzzOracle) -> FuzzMismatch? {
            let tree = sheetControls()
            let cancel = tree.first { $0.name == "Cancel" }?.isEnabled
            let done = tree.first { $0.name == "Done" }?.isEnabled
            let remove = tree.first { $0.role == "AXButton" && $0.name.hasPrefix("Remove ") }
            func wrong(_ detail: String) -> FuzzMismatch {
                FuzzMismatch(check: "drawn sheet", detail: "\(oracle.phase): \(detail); drawn cancel=\(String(describing: cancel)) done=\(String(describing: done)) remove=\(remove?.name ?? "none")/\(String(describing: remove?.isEnabled))")
            }
            var saysStale = false
            if case .reviewing = oracle.phase { saysStale = oracle.reviewStale }
            if tree.contains(where: { $0.says(fuzzStaleReview) }) != saysStale { return wrong("stale words should be drawn: \(saysStale)") }
            // Remove is off for one of three reasons: the check is stale, the list is being read again, or there is
            // nothing to remove. The first two are said in words.
            var saysRecheck = false
            if case .reviewing(let ids) = oracle.phase {
                let nothingToRemove = ids.isEmpty
                saysRecheck = !oracle.canConfirm && !oracle.reviewStale && !nothingToRemove
            }
            if tree.contains(where: { $0.says(fuzzRecheck) }) != saysRecheck { return wrong("recheck words should be drawn: \(saysRecheck)") }
            switch oracle.phase {
            case .list:
                return cancel == nil && done == nil && remove == nil ? nil : wrong("there should be no sheet")
            case .previewing:
                return cancel == true && done == nil && remove == nil ? nil : wrong("only Cancel")
            case .reviewing(let ids):
                guard cancel == true, done == nil, let remove else { return wrong("Cancel and Remove") }
                guard remove.name.hasPrefix("Remove \(ids.count) Worktree") else { return wrong("Remove names \(ids.count)") }
                if oracle.reviewStale, remove.help != fuzzStaleReview { return wrong("a stale Remove says why") }
                if saysRecheck, remove.help != fuzzRecheck { return wrong("a held Remove says why") }
                return remove.isEnabled == oracle.canConfirm ? nil : wrong("Remove enabled should be \(oracle.canConfirm)")
            case .removing:
                return cancel == false && done == nil && remove == nil ? nil : wrong("Cancel off, nothing else")
            case .finished:
                return done == true && cancel == nil && remove == nil ? nil : wrong("only Done")
            }
        }

        func close() {
            model.dispose()
        }
    }

    override func setUp() async throws { HostedControl.buildTree(true) }
    override func tearDown() async throws { HostedControl.buildTree(false) }

    private let fuzz = CleanupFuzz(layer: "CleanupHostedStateTests") { HostedSubject() }

    func testSeededEventsKeepTheDrawnPageAndItsCallsRight() async {
        // A rendered step costs about 0.1 s, so there are few. These four seeds were picked from the first 3,000 because
        // together they reach every state below; each floor is about half of what they reach, and at least one.
        let reached = await fuzz.check(seeds: [528, 547, 1543, 1642], steps: 50)
        CleanupFuzz.assertReached(reached, atLeast: [
            "ticked or unticked": 6, "tick dropped by an answer": 2, "ticked row changed group": 2, "previewed": 3,
            "review cancelled": 1, "review went stale": 1, "review refused on a stale list": 1, "confirm refused": 1,
            "removal sent": 2, "removed": 1, "outcome lost": 1, "read again after an overlap": 1, "page hidden": 1,
            "painted from the last time": 1,
        ])
    }

    /// The original defect (issue #966, #980), with a move in each direction while rows are ticked, then back again.
    func testTickedRowsThatChangeGroupBothWaysAreDrawnAsTheyAreNow() async {
        // The first preview reply after the second Review is the cancelled one's, arriving late.
        let steps: [FuzzStep] = [
            .ask, .answer(0), .tick(0), .tick(2),
            .serviceRow(0, .blocked), .serviceRow(2, .ready), .ask, .answer(0),
            .ignored(.tick(0)), .tick(2), .tick(2), .tick(1), .review, .cancel,
            .serviceRow(0, .ready), .serviceRow(2, .pickable), .ask, .answer(0),
            .tick(0), .tick(2), .ignored(.selectAll), .clear, .selectAll, .review, .ignored(.preview(0, .all)), .preview(0, .all), .confirm, .removal(.ok),
            .done, .answer(0),
        ]
        let (failure, end) = await fuzz.run(steps, scripted: true)
        XCTAssertNil(failure.map { "\($0.step) \(steps[$0.step]) \($0.mismatch)" })
        // The page matched at every step, so this is also what was sent and drawn: one real removal, and its rows gone.
        let removals = end.sends.filter { !$0.dryRun }
        XCTAssertEqual(removals.count, 1)
        XCTAssertFalse(removals.first?.ids.isEmpty ?? true)
        XCTAssertTrue(Set(end.shown.map(\.id)).isDisjoint(with: removals.first?.ids ?? []))
    }

    /// The read behind Done is nobody's task here, and its rows are worded off the main actor. However long that takes,
    /// the next event waits for it: otherwise the next read overlaps it and a right page is reported wrong.
    func testTheReadBehindDoneIsWaitedFor() async {
        let slow = CleanupFuzz(layer: "CleanupHostedStateTests") {
            let subject = HostedSubject()
            subject.model.presentationBuilder = { inputs in
                if !Thread.isMainThread { Thread.sleep(forTimeInterval: 0.3) }
                return inputs.make()
            }
            return subject
        }
        let failure = await slow.run(
            [
                .ask, .answer(0), .tick(0), .review, .preview(0, .all), .confirm, .removal(.ok), .done, .answer(0), .ask,
                .ignored(.answer(0)),  // the same list again
            ], scripted: true
        ).failure
        XCTAssertNil(failure.map { "\($0.step) \($0.mismatch)" })
    }

    /// A shortened replay can start anywhere: each event a person makes on the page, first, before any list, and the
    /// shortened list that painted twice.
    func testAShortenedReplayCanStartWithAnyPageEvent() async {
        let pageEvents: [FuzzStep] = [
            .seed, .ignored(.tick(0)), .ignored(.selectAll), .ignored(.clear), .showCurrent, .ignored(.review),
            .ignored(.cancel), .ignored(.confirm), .ignored(.done),
        ]
        for steps in pageEvents.map({ [$0, .ask, .answer(-1)] }) + [[.seed, .serviceRow(0, .gone), .ignored(.seed)]] {
            let failure = await fuzz.run(steps, scripted: true).failure
            XCTAssertNil(failure?.mismatch, "\(steps)")
        }
    }

    // MARK: Keys, handed to the offscreen window

    /// Some of the model's cases as drawn: whenever Remove stays off for good, the sheet says why.
    func testAnOpenReviewAcrossARepositoryChangeAsDrawn() async {
        let drawn = [
            "unrelated commit", "reviewed row changed", "second change during the read", "change after change",
            "failed read", "overlapped read", "read never answered",
        ]
        let cases = FuzzStep.repositoryChanges.filter { drawn.contains($0.name) }
        XCTAssertEqual(cases.count, drawn.count)
        for (name, steps) in cases {
            let fuzz = CleanupFuzz(layer: "CleanupHostedStateTests") { HostedSubject() }
            let failure = await fuzz.run(steps, scripted: true).failure
            XCTAssertNil(failure.map { "step \($0.step) \($0.mismatch)" }, name)
        }
    }

    /// A page with the first list answered.
    private func listed() async throws -> HostedSubject {
        let subject = HostedSubject()
        let read = FuzzFlag.after { await subject.model.refresh() }
        await FuzzRun.turns()
        subject.service.answer(read: 0, .success(try fuzzResult(FuzzWorld().cards)))
        await read.wait()
        subject.draw()
        return subject
    }

    /// A page with a review of one row open.
    private func reviewing() async throws -> HostedSubject {
        let subject = try await listed()
        subject.model.toggle(fuzzID("ash"))
        let preview = FuzzFlag.after { await subject.model.review() }
        await FuzzRun.turns()
        subject.service.answer(send: 0, .success(try removeResult(dryRun: true, removed: [removal(fuzzID("ash"), status: "removed")])))
        await preview.wait()
        subject.draw()
        return subject
    }

    func testReturnNeverConfirmsAndEscapeCancels() async throws {
        let subject = try await reviewing()
        defer {
            subject.service.abandon()
            subject.close()
        }
        let window = try XCTUnwrap(subject.sheet.host.window)
        XCTAssertFalse(window.isVisible, "headless only")

        WindowEvents.keyEquivalent(.return, in: window)
        await FuzzRun.turns()
        subject.draw()
        XCTAssertEqual(subject.service.sends.map(\.dryRun), [true], "Return sent a removal")
        guard case .reviewing = subject.model.phase else { return XCTFail("Return left the review: \(subject.model.phase)") }

        // The positive control: the same dispatch does reach the sheet's buttons.
        XCTAssertTrue(WindowEvents.keyEquivalent(.escape, in: window), "Escape reached no control, so Return proves nothing")
        await FuzzRun.turns()
        XCTAssertEqual(subject.model.phase, .list)
        XCTAssertEqual(subject.service.sends.map(\.dryRun), [true])
    }

    /// Space through the list's own command (the key event itself needs a key window, which a test must not take).
    func testTheListsSpaceCommandTicksOnlyAnEnabledRow() async throws {
        let subject = try await listed()
        defer {
            subject.service.abandon()
            subject.close()
        }
        for _ in 0..<fuzzNames.count {
            subject.keys.send(.move(1))
            subject.draw()
            let before = subject.model.selection
            subject.keys.send(.toggleSelection)
            subject.draw()
            let focused = try XCTUnwrap(subject.keys.focusedRow)
            let pickable = [fuzzID("ash"), fuzzID("birch"), fuzzID("cedar")].contains(focused)
            XCTAssertEqual(subject.model.selection, pickable ? before.union([focused]) : before, "Space on \(focused)")
        }
        XCTAssertEqual(subject.model.selection, Set(["ash", "birch", "cedar"].map(fuzzID)), "every enabled row was reached")
    }

    // MARK: The rendered checks can fail

    /// A page that keeps the rows it drew while the model moves on (the shape of #966) must be found.
    func testACanaryThatKeepsOldRowsIsFound() async throws {
        let broken = CleanupFuzz(layer: "CleanupHostedStateTests") { HostedSubject(freezesAtTheFirstTick: true) }
        let found = await broken.run([.ask, .answer(0), .tick(0), .serviceRow(0, .blocked), .ask, .answer(0)], patience: .seconds(2), scripted: true)
        let failure = try XCTUnwrap(found.failure, "rows kept from an old list went unnoticed")
        XCTAssertEqual(failure.step, 5)
        XCTAssertTrue(failure.mismatch.check.hasPrefix("drawn "), failure.mismatch.check)
    }
}
