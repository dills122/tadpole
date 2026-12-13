import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleEnroll

@MainActor
final class RepoDialogModelTests: XCTestCase {
    func make(_ actions: FakeActions = FakeActions(), _ cov: FakeCoverage = FakeCoverage())
        -> (RepoDialogModel, FakeActions, FakeCoverage)
    {
        (RepoDialogModel(actions: actions, coverage: cov), actions, cov)
    }

    // MARK: Enroll

    func testEnrollAsksForAPathThenReviewsThenSendsOnlyOnConfirm() async {
        let (m, actions, _) = make()
        XCTAssertEqual(m.phase, .closed)
        m.startEnroll()
        XCTAssertEqual(m.phase, .choosingPath(error: nil))
        await m.submitPath("/tmp/some/repo")
        XCTAssertEqual(m.phase, .reviewing)
        XCTAssertEqual(m.confirmation?.title, "Start managing this repository?")
        XCTAssertEqual(m.coverage?.headline, "2 of 5 worktrees were made through Tadpole. The rest were not, or Tadpole cannot tell.")
        XCTAssertEqual(actions.calls, [], "review sends nothing")
        await m.confirm()
        XCTAssertEqual(actions.calls, ["enroll /tmp/some/repo"])
        guard case .finished(let outcome, let coverage) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertFalse(outcome.isFailure)
        XCTAssertEqual(coverage.first, "5 worktrees, 2 made through Tadpole.")
        m.close()
        XCTAssertEqual(m.phase, .closed)
    }

    func testPickedFolderKeepsItsSpaceAndCannotFallBackAfterAMove() async throws {
        let files = FileManager.default
        let parent = URL(filePath: "/private/tmp", directoryHint: .isDirectory).appending(path: UUID().uuidString)
        let picked = parent.appending(path: "app ")
        try files.createDirectory(at: picked, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: parent) }
        try files.createDirectory(at: parent.appending(path: "app"), withIntermediateDirectories: false)
        let (m, actions, _) = make()
        m.startEnroll()
        await m.submitPath(.picked(picked.path))
        XCTAssertEqual(m.action, .enroll(path: picked.path, picked: true))
        await m.confirm()
        XCTAssertEqual(actions.calls, ["enroll \(picked.path)"])
        m.close()
        m.startEnroll()
        await m.submitPath(.picked(picked.path))
        try files.moveItem(at: picked, to: parent.appending(path: "moved"))
        await m.confirm()
        XCTAssertEqual(actions.calls, ["enroll \(picked.path)"])
        m.close()
        m.startEnroll()
        await m.submitPath(.picked(picked.path))
        guard case .choosingPath(.some) = m.phase else { return XCTFail("Missing pick reached review") }
        XCTAssertNil(m.action)
    }

    func testARelativePathIsRefusedBeforeAnythingIsSent() async {
        let (m, actions, _) = make()
        m.startEnroll()
        await m.submitPath("code/project")
        XCTAssertEqual(m.phase, .choosingPath(error: "Enter the full path of the folder, starting with / or ~."))
        await m.submitPath("")
        XCTAssertEqual(actions.calls, [])
        await m.submitPath("~/code/project")
        XCTAssertEqual(m.phase, .reviewing)
        guard case .enroll(let p, _)? = m.action else { return XCTFail() }
        XCTAssertTrue(p.hasSuffix("/code/project") && p.hasPrefix("/"))
    }

    func testCancelAtReviewSendsNothingAndConfirmAfterCancelDoesNothing() async {
        let (m, actions, _) = make()
        m.startEnroll()
        await m.submitPath("/tmp/r")
        m.cancel()
        XCTAssertEqual(m.phase, .closed)
        await m.confirm()
        XCTAssertEqual(actions.calls, [])
    }

    // MARK: Pause, resume, remove

    func testPauseExplainsDisableAgainstTheOtherTwoAndSendsOnConfirm() async {
        let (m, actions, _) = make()
        await m.open(.pause(repoRef()))
        XCTAssertEqual(m.phase, .reviewing)
        XCTAssertEqual(m.guideKind, .disable)
        XCTAssertEqual(m.otherChoices.map(\.kind), [.removeFromApp, .removeWorktree])
        XCTAssertEqual(m.confirmation?.confirmLabel, "Pause")
        XCTAssertEqual(actions.calls, [])
        await m.confirm()
        XCTAssertEqual(actions.calls, ["pause repo_a1b2c3"])
        XCTAssertEqual(m.phase, .finished(.done("acme-web is paused. New worktrees use plain Git."), coverage: []))
    }

    func testRemoveFromTadpoleSaysNoFileIsDeletedAndPointsAtWorktreeRemoval() async {
        let (m, actions, _) = make()
        await m.open(.remove(repoRef()))
        XCTAssertEqual(m.guideKind, .removeFromApp)
        XCTAssertTrue(m.confirmation!.doesNot.contains { $0.hasPrefix("Does not delete the repository") })
        XCTAssertTrue(m.otherChoices.contains { $0.kind == .removeWorktree && $0.deletesFiles })
        XCTAssertEqual(m.coverage?.repoLines.first, "5 worktrees, 2 made through Tadpole.", "scoped to this repository")
        await m.confirm()
        XCTAssertEqual(actions.calls, ["remove repo_a1b2c3"])
        guard case .finished(let o, _) = m.phase else { return XCTFail() }
        XCTAssertEqual(o.message, "acme-web was removed from Tadpole. 3 worktrees are no longer tracked. No file was deleted.")
    }

    func testResumeShowsCoverageAfterwards() async {
        let (m, actions, _) = make()
        await m.open(.resume(repoRef("repo_d4e5f6", name: "renderer", worktrees: 0)))
        XCTAssertNil(m.guideKind)
        XCTAssertEqual(m.coverage?.headline, "No worktrees to report on yet.")
        await m.confirm()
        XCTAssertEqual(actions.calls, ["resume repo_d4e5f6"])
        guard case .finished(_, let coverage) = m.phase else { return XCTFail() }
        XCTAssertFalse(coverage.isEmpty)
    }

    // MARK: Robustness

    func testConfirmTwiceSendsOnce() async {
        let (m, actions, _) = make()
        await m.open(.pause(repoRef()))
        await m.confirm()
        await m.confirm()
        XCTAssertEqual(actions.calls.count, 1)
    }

    func testOpeningWhileOpenOrEnrollViaOpenIsIgnored() async {
        let (m, _, _) = make()
        await m.open(.enroll(path: "/tmp/x"))
        XCTAssertEqual(m.phase, .closed, "enroll goes through startEnroll and submitPath")
        await m.open(.pause(repoRef()))
        await m.open(.remove(repoRef()))
        XCTAssertEqual(m.guideKind, .disable, "the open dialog was not replaced")
    }

    func testADaemonErrorIsShownInTheDaemonsWords() async throws {
        let actions = FakeActions()
        actions.failure = ClientError.rpc(try goldenError("repos.resume.error.volume_unavailable"))
        let (m, _, _) = make(actions)
        await m.open(.resume(repoRef()))
        await m.confirm()
        XCTAssertEqual(m.phase, .finished(.failed("The repository volume is offline. Nothing was changed."), coverage: []))
    }

    func testServiceDownAtConfirmSaysNothingWasChanged() async {
        let actions = FakeActions()
        actions.failure = ClientError.notConnected
        let (m, _, _) = make(actions)
        await m.open(.pause(repoRef()))
        await m.confirm()
        guard case .finished(let o, _) = m.phase else { return XCTFail() }
        XCTAssertTrue(o.isFailure)
        XCTAssertTrue(o.message.contains("nothing was changed"))
    }

    // Issue #521: enroll writes into the repository, so after the request was sent a lost
    // connection must not promise that nothing changed.
    func testAConnectionLostAfterSendingDoesNotSayNothingWasChanged() async {
        let actions = FakeActions()
        actions.failure = ClientError.connectionLost
        let (m, _, _) = make(actions)
        m.startEnroll()
        await m.submitPath("/Users/dev/code/acme-web")
        await m.confirm()
        guard case .finished(let o, _) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(o.isFailure)
        XCTAssertFalse(o.message.lowercased().contains("nothing was changed"), o.message)
        XCTAssertTrue(o.message.contains("may have been carried out"), o.message)
    }

    func testCoverageThatCannotBeReadIsSaidSoAndDoesNotBlockTheDecision() async {
        let cov = FakeCoverage()
        cov.fail = true
        let (m, actions, _) = make(FakeActions(), cov)
        await m.open(.pause(repoRef()))
        XCTAssertNil(m.coverage)
        XCTAssertTrue(m.coverageError!.hasPrefix("Coverage could not be read right now."))
        XCTAssertEqual(m.phase, .reviewing)
        await m.confirm()
        XCTAssertEqual(actions.calls, ["pause repo_a1b2c3"])
    }
}

@MainActor
final class RepoDialogStaleCoverageTests: XCTestCase {
    /// Cancel A while its coverage is still loading, open B; A's late answer must not show.
    func testALateAnswerFromACancelledDialogDoesNotReplaceTheNextDialogsCoverage() async {
        let gate = GatedCoverage()
        let m = RepoDialogModel(actions: FakeActions(), coverage: gate)

        let a = Task { await m.open(.pause(repoRef("repo_a"))) }
        await waitUntil { gate.parked == 1 }
        m.cancel()
        let b = Task { await m.open(.pause(repoRef("repo_b"))) }
        await waitUntil { gate.parked == 2 }

        gate.release(1)  // B answers first
        await b.value
        XCTAssertEqual(m.coverage?.headline, "0 of 101 worktrees were made through Tadpole. The rest were not, or Tadpole cannot tell.",
                       "B's answer (call index 1)")
        let shown = m.coverage

        gate.release(0)  // A answers late
        await a.value
        XCTAssertEqual(m.coverage, shown, "A's late answer is dropped")
        XCTAssertEqual(m.action, .pause(repoRef("repo_b")))
        XCTAssertNil(m.coverageError)
    }

    func testALateErrorFromACancelledDialogDoesNotReplaceASuccessfulLoad() async {
        let gate = FailingThenOkCoverage()
        let m = RepoDialogModel(actions: FakeActions(), coverage: gate)
        let a = Task { await m.open(.pause(repoRef("repo_a"))) }
        await waitUntil { gate.parked == 1 }
        m.cancel()
        let b = Task { await m.open(.pause(repoRef("repo_b"))) }
        await waitUntil { gate.parked == 2 }
        gate.release(1)
        await b.value
        XCTAssertNotNil(m.coverage)
        gate.release(0)
        await a.value
        XCTAssertNotNil(m.coverage, "the old failure is dropped")
        XCTAssertNil(m.coverageError)
    }

    func testACancelledDialogsLateAnswerDoesNotReopenOrChangeAClosedDialog() async {
        let gate = GatedCoverage()
        let m = RepoDialogModel(actions: FakeActions(), coverage: gate)
        let a = Task { await m.open(.pause(repoRef())) }
        await waitUntil { gate.parked == 1 }
        m.cancel()
        gate.release(0)
        await a.value
        XCTAssertEqual(m.phase, .closed)
        XCTAssertNil(m.coverage)
    }
}

/// First call fails when released, second succeeds.
final class FailingThenOkCoverage: CoverageSource, @unchecked Sendable {
    private let gate = GatedCoverage()
    var parked: Int { gate.parked }
    func release(_ n: Int) { gate.release(n) }
    func load() async throws -> (status: StatusResult, repos: [Repo]) {
        let index = gate.started
        let r = try await gate.load()
        if index == 0 { throw ClientError.notConnected }
        return r
    }
}
