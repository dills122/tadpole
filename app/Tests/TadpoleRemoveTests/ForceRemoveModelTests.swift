import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleRemove

@MainActor
final class ForceRemoveModelTests: XCTestCase {
    func opened(_ p: FakeForce) async -> ForceRemoveModel {
        let m = ForceRemoveModel(performer: p)
        await m.open(worktreeId: "wt_feat01")
        return m
    }

    func testOpenIsAPreviewOnlyAndDeletesNothing() async throws {
        let p = try FakeForce()
        let m = await opened(p)
        XCTAssertEqual(p.calls, ["preview wt_feat01"])
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.path, reviewedPath)
        XCTAssertEqual(r.atRisk, ["3 untracked items (a folder counts as one)", "1 commit only in this worktree's branch"])
        XCTAssertTrue(m.typed.isEmpty)
        XCTAssertFalse(m.canConfirm)
    }

    func testWarningNamesThePathAndTheRisksAndSaysGitsCheckIsSkipped() async throws {
        let m = await opened(try FakeForce())
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        let w = ForceWarning.make(r)
        XCTAssertTrue(w.headline.contains(reviewedPath))
        XCTAssertTrue(w.lines.contains { $0.contains("3 untracked items (a folder counts as one)") })
        XCTAssertTrue(w.lines.joined(separator: " ").contains("Git's own safety check is skipped"))
        XCTAssertTrue(w.lines.joined(separator: " ").contains("cannot be undone"))
        XCTAssertTrue(w.lines.joined(separator: " ").contains("The branch is kept"))
        XCTAssertEqual(w.typePrompt, "Type the full path to confirm: \(reviewedPath)")
    }

    func testConfirmNeedsTheExactPathTyped() async throws {
        let p = try FakeForce()
        let m = await opened(p)
        for wrong in ["", "yes", "force", reviewedPath + " ", reviewedPath + "/", String(reviewedPath.dropLast()),
                      reviewedPath.uppercased()] {
            m.typed = wrong
            XCTAssertFalse(m.canConfirm, "typed \(wrong.debugDescription)")
            await m.confirm()
        }
        XCTAssertEqual(p.calls, ["preview wt_feat01"], "nothing was sent")
        guard case .reviewing = m.phase else { return XCTFail("\(m.phase)") }
    }

    func testConfirmSendsTheReviewedIdAndPath() async throws {
        let p = try FakeForce()
        let m = await opened(p)
        m.typed = reviewedPath
        XCTAssertTrue(m.canConfirm)
        await m.confirm()
        XCTAssertEqual(p.calls, ["preview wt_feat01", "force wt_feat01 \(reviewedPath)"])
        XCTAssertEqual(m.phase, .finished(.done("\(reviewedPath) was force removed. Its branch was kept.")))
    }

    // Issue #526 F6: Cancel or close while the force removal runs is refused; the answer still lands.
    func testCancelWhileRemovingKeepsRemovingAndTheOutcomeLands() async throws {
        let p = try FakeForce()
        let gate = Gate()
        p.forceGate = gate
        let m = await opened(p)
        m.typed = reviewedPath
        let confirm = Task { await m.confirm() }
        await gate.reached()
        XCTAssertEqual(m.phase, .removing)
        m.cancel()
        m.close()
        XCTAssertEqual(m.phase, .removing, "Cancel does nothing while the removal runs")
        gate.open()
        await confirm.value
        XCTAssertEqual(m.phase, .finished(.done("\(reviewedPath) was force removed. Its branch was kept.")))
    }

    func testBlockersRefuseForceEvenWithTheRightPath() async throws {
        for blocker in ["main", "locked", "busy", "changing", "unavailable"] {
            let p = try FakeForce(preview: .success(try removeReply(blockers: [blocker])))
            let m = await opened(p)
            m.typed = reviewedPath
            XCTAssertFalse(m.canConfirm, blocker)
            await m.confirm()
            XCTAssertEqual(p.calls, ["preview wt_feat01"], blocker)
        }
    }

    func testAPreviewThatSaysItWasNotADryRunIsNeverShownAsAPreview() async throws {
        let p = try FakeForce(preview: .success(try removeReply(dryRun: false, result: removalResult(status: "removed"))))
        let m = await opened(p)
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("did not treat that as a preview"))
        XCTAssertEqual(p.calls, ["preview wt_feat01"])
    }

    func testConfirmationMismatchFromTheServiceMeansNothingWasDeleted() async throws {
        let p = try FakeForce(force: .failure(ClientError.rpc(try goldenError("worktrees.forceRemove.error.confirmation_mismatch"))))
        let m = await opened(p)
        m.typed = reviewedPath
        await m.confirm()
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("did not match"))
        XCTAssertTrue(msg.contains("Nothing was deleted"))
    }

    func testALostConnectionOrUnreadableReplyDuringRemovalNeverSaysNothingWasChanged() async throws {
        for error in [ClientError.connectionLost, ClientError.decoding("RemovalResult")] {
            let p = try FakeForce(force: .failure(error))
            let m = await opened(p)
            m.typed = reviewedPath
            await m.confirm()
            XCTAssertEqual(p.calls.last, "force wt_feat01 \(reviewedPath)")
            guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
            XCTAssertTrue(msg.contains("may be partly or fully deleted"), "\(error)")
            XCTAssertTrue(msg.contains("Check it before trying again"), "\(error)")
            XCTAssertFalse(msg.contains("nothing was changed"), "\(error)")
        }
    }

    func testNotConnectedBeforeSendingStillSaysNothingWasChanged() async throws {
        let p = try FakeForce(force: .failure(ClientError.notConnected))
        let m = await opened(p)
        m.typed = reviewedPath
        await m.confirm()
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("nothing was changed"))
    }

    func testSkippedAndFailedResultsAreNotCalledRemoved()async throws {
        let skipped = try FakeForce(force: .success(try forceResult(status: "skipped", reason: "busy")))
        let m1 = await opened(skipped)
        m1.typed = reviewedPath
        await m1.confirm()
        XCTAssertEqual(m1.phase, .finished(.failed("\(reviewedPath) was not removed. It is in use or changed recently. Nothing was deleted.")))

        let failed = try FakeForce(force: .success(try forceResult(status: "failed", reason: "git_refused")))
        let m2 = await opened(failed)
        m2.typed = reviewedPath
        await m2.confirm()
        guard case .finished(.failed(let msg)) = m2.phase else { return XCTFail("\(m2.phase)") }
        XCTAssertTrue(msg.hasPrefix("Removing \(reviewedPath) failed."))
        XCTAssertTrue(msg.contains("Check the folder"))
    }

    func testCancelClosesAndClearsWhatWasTyped() async throws {
        let p = try FakeForce()
        let m = await opened(p)
        m.typed = reviewedPath
        m.cancel()
        XCTAssertEqual(m.phase, .closed)
        XCTAssertTrue(m.typed.isEmpty)
        await m.confirm()
        XCTAssertEqual(p.calls, ["preview wt_feat01"])
        await m.open(worktreeId: "wt_feat01")
        XCTAssertTrue(m.typed.isEmpty, "a fresh review never keeps an old typed path")
    }

    func testPreviewFailureShowsTheServiceNotRunning() async throws {
        let m = await opened(try FakeForce(preview: .failure(ClientError.notConnected)))
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("nothing was changed"))
    }

    /// #165: the "could not check some system processes" line is for the normal removal of a
    /// clean, settled worktree only. A force removal is never worded that way.
    func testForceRemovalNeverShowsTheCouldNotCheckProcessesLine() async throws {
        let m = await opened(try FakeForce(preview: .success(removeReply())))
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertNil(r.processNote)
        var withNote = r
        withNote.processNote = "Tadpole could not check some system processes."
        let w = ForceWarning.make(withNote)
        let all = ([w.headline, w.typePrompt] + w.lines).joined(separator: " ")
        XCTAssertFalse(all.contains("system processes"), all)
    }
}
