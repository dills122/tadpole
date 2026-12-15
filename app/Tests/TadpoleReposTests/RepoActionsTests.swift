import Foundation
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleRepos

/// Records what the model sends and answers with the real golden results. No daemon.
final class FakePerformer: RepoActionsPerformer, @unchecked Sendable {
    private let lock = NSLock()
    private var _calls: [String] = []
    var failure: Error?

    var calls: [String] { lock.lock(); defer { lock.unlock() }; return _calls }
    private func record(_ s: String) { lock.lock(); _calls.append(s); lock.unlock() }

    func enroll(path: String) async throws -> EnrollResult {
        record("enroll \(path)")
        if let failure { throw failure }
        return try golden("repos.enroll")
    }
    func pause(repoId: String) async throws -> RepoResult {
        record("pause \(repoId)")
        if let failure { throw failure }
        return try golden("repos.pause")
    }
    func resume(repoId: String) async throws -> ResumeResult {
        record("resume \(repoId)")
        if let failure { throw failure }
        return try golden("repos.resume")
    }
    func remove(repoId: String) async throws -> RepoRemoveResult {
        record("remove \(repoId)")
        if let failure { throw failure }
        return try golden("repos.remove")
    }
}

@MainActor
final class RepoActionsTests: XCTestCase {
    func loadedModel(_ performer: FakePerformer?) async throws -> ReposModel {
        let list: ReposListResult = try golden("repos.list")
        let status: StatusResult = try golden("diagnostics.status")
        let model = ReposModel(
            source: FakeReposSource([.success((list, status.attention))]), actions: performer, status: .seeded(status))
        await model.refresh()
        return model
    }

    // MARK: Confirmation before anything is sent

    func testRequestingAnActionSendsNothingUntilConfirmed() async throws {
        let performer = FakePerformer()
        let model = try await loadedModel(performer)
        model.request(.pause, repoId: "repo_a1b2c3")
        XCTAssertNotNil(model.confirmation)
        XCTAssertEqual(performer.calls, [])
        model.cancelPending()
        XCTAssertNil(model.pending)
        await model.confirmPending()
        XCTAssertEqual(performer.calls, [], "cancel must leave nothing to confirm")
    }

    func testConfirmSendsExactlyTheOneActionAndRefetches() async throws {
        let performer = FakePerformer()
        let source = FakeReposSource([.success(try stubList())])
        let model = ReposModel(source: source, actions: performer, status: try .seededFromGolden())
        await model.refresh()
        model.request(.pause, repoId: "repo_a1b2c3")
        await model.confirmPending()
        XCTAssertEqual(performer.calls, ["pause repo_a1b2c3"])
        XCTAssertEqual(source.loads, 2, "the list is refetched after the action")
        XCTAssertEqual(model.outcome, .done("acme-web is paused. New worktrees use plain Git."))
        XCTAssertNil(model.pending)
        // A second confirm has nothing to send.
        await model.confirmPending()
        XCTAssertEqual(performer.calls.count, 1)
    }

    func stubList() throws -> (list: ReposListResult, attention: [AttentionItem]) {
        let list: ReposListResult = try golden("repos.list")
        let status: StatusResult = try golden("diagnostics.status")
        return (list, status.attention)
    }

    func testEachActionSendsItsOwnMethodWithTheRepoId() async throws {
        let performer = FakePerformer()
        let model = try await loadedModel(performer)
        model.request(.resume, repoId: "repo_d4e5f6")
        await model.confirmPending()
        model.request(.remove, repoId: "repo_a1b2c3")
        await model.confirmPending()
        model.request(.enroll(path: "/tmp/some/repo"))
        await model.confirmPending()
        XCTAssertEqual(performer.calls, ["resume repo_d4e5f6", "remove repo_a1b2c3", "enroll /tmp/some/repo"])
    }

    func testAnUnknownRepoIdOpensNoConfirmation() async throws {
        let model = try await loadedModel(FakePerformer())
        model.request(.remove, repoId: "repo_nope")
        XCTAssertNil(model.pending)
    }

    func testAModelWithoutAPerformerIsReadOnly() async throws {
        let model = try await loadedModel(nil)
        XCTAssertFalse(model.canAct)
        model.request(.pause, repoId: "repo_a1b2c3")
        XCTAssertNil(model.pending)
    }

    // MARK: Errors

    func testADaemonErrorIsShownInTheDaemonsWordsAndTheListIsRefetched() async throws {
        let performer = FakePerformer()
        performer.failure = ClientError.rpc(try goldenError("repos.resume.error.volume_unavailable"))
        let source = FakeReposSource([.success(try stubList())])
        let model = ReposModel(source: source, actions: performer, status: try .seededFromGolden())
        await model.refresh()
        model.request(.resume, repoId: "repo_d4e5f6")
        await model.confirmPending()
        XCTAssertEqual(model.outcome, .failed("The repository volume is offline. Nothing was changed."))
        XCTAssertEqual(source.loads, 2)
        XCTAssertTrue(model.canAct, "a failure must not leave the model stuck")
    }

    func testNotImplementedIsPlainAndNotRawJSON() throws {
        let e = ClientError.rpc(try goldenError("rpc.error.not_implemented"))
        XCTAssertEqual(RepoActionWording.failure(e), "This version of the Tadpole service does not support that yet.")
    }

    /// #744 D8: an older service answers a method it lacks with "Unknown method."; that is not shown as it is.
    func testAnOlderServicesUnknownMethodIsPlain() throws {
        let e = ClientError.rpc(try goldenError("rpc.error.method_not_found"))
        XCTAssertEqual(RepoActionWording.failure(e), "This version of the Tadpole service does not support that yet.")
    }

    // Issue #521: only a request that was never sent may promise that nothing changed.
    func testARequestThatWasNeverSentSaysNothingWasChanged() {
        let msg = RepoActionWording.failure(ClientError.notConnected)
        XCTAssertTrue(msg.contains("not running"))
        XCTAssertTrue(msg.contains("nothing was changed"))
    }

    // Issue #521: a connection lost after the request was sent may follow a change the service made.
    func testAConnectionLostAfterSendingNeverSaysNothingWasChanged() {
        let msg = RepoActionWording.failure(ClientError.connectionLost)
        XCTAssertFalse(msg.lowercased().contains("nothing was changed"), msg)
        XCTAssertTrue(msg.contains("may have been carried out"), msg)
        XCTAssertTrue(msg.contains("Check the list before trying again"), msg)
    }

    // Issue #521: removals reuse the force wording when the request was sent but not answered.
    func testARemovalThatWasSentButNotAnsweredMayBePartlyOrFullyDeleted() {
        for error in [ClientError.connectionLost, ClientError.decoding("RemovalResult")] {
            let one = RepoActionWording.removalFailure(error)
            XCTAssertTrue(one.contains("may be partly or fully deleted"), "\(error)")
            XCTAssertFalse(one.lowercased().contains("nothing was changed"), "\(error)")
            let several = RepoActionWording.removalFailure(error, several: true)
            XCTAssertTrue(several.contains("may be partly or fully deleted"), "\(error)")
            XCTAssertTrue(several.contains("Check the list before trying again"), "\(error)")
        }
        XCTAssertEqual(RepoActionWording.removalFailure(ClientError.notConnected),
                       RepoActionWording.failure(ClientError.notConnected), "never sent: nothing was changed")
    }

    // Issue #412: developer text never reaches the visible message; it is kept behind Details.
    func testDecodingAndSocketErrorsAreShownInPlainWordsWithoutDeveloperText() {
        let errors: [ClientError] = [
            .decoding("Worktree at worktrees[2].space.privateBytes"), .socketPathTooLong(121),
        ]
        for e in errors {
            let visible = RepoActionWording.failure(e)
            XCTAssertFalse(visible.contains(e.description), "developer text leaked: \(visible)")
            for fragment in ["decode", "Worktree at", "worktrees[2]", "privateBytes", "121", "bytes", "Unix"] {
                XCTAssertFalse(visible.contains(fragment), "\(fragment) leaked into: \(visible)")
            }
        }
    }

    /// Review of #491: a reply that cannot be read arrived after the request was sent, so the words must not
    /// promise that nothing changed. Only a failure before anything is sent may say so.
    func testAnUnreadableReplyDoesNotPromiseNothingChanged() {
        let decoding = RepoActionWording.failure(ClientError.decoding("Result at removed[0]"))
        XCTAssertFalse(decoding.lowercased().contains("nothing was changed"), decoding)
        XCTAssertTrue(decoding.contains("Check the list before trying again."), decoding)
        let socket = RepoActionWording.failure(ClientError.socketPathTooLong(121))
        XCTAssertTrue(socket.contains("Nothing was changed."), "known to fail before the request was sent")
    }

    func testTheDeveloperTextOfThoseErrorsIsStillReachableForDetails() {
        XCTAssertEqual(
            RepoActionWording.developerDetails(ClientError.decoding("Worktree at worktrees[2].space")),
            "could not decode daemon message (Worktree at worktrees[2].space)")
        XCTAssertEqual(
            RepoActionWording.developerDetails(ClientError.socketPathTooLong(121)), "socket path is 121 bytes, over the Unix limit")
    }

    func testPlainFailuresHaveNoDetailsAndAnUnknownErrorKeepsItsTextOnlyInDetails() {
        XCTAssertNil(RepoActionWording.developerDetails(ClientError.timeout))
        XCTAssertNil(RepoActionWording.developerDetails(ClientError.notConnected))
        struct Odd: Error, CustomStringConvertible { var description: String { "odd internal state 0x2a" } }
        XCTAssertEqual(RepoActionWording.failure(Odd()), "Something went wrong. Try again.")
        XCTAssertEqual(RepoActionWording.developerDetails(Odd()), "odd internal state 0x2a")
    }

    func testEnrollNotARepositoryUsesTheDaemonsMessage() throws {
        let e = ClientError.rpc(try goldenError("repos.enroll.error.not_a_repository"))
        XCTAssertEqual(RepoActionWording.failure(e), "The path is not inside a Git repository.")
    }

    // MARK: Words

    func testEveryConfirmationSaysWhatItDoesAndDoesNotDo() throws {
        let ref = RepoRef(id: "r", name: "acme-web", path: "/p", worktreeCount: 3)
        let actions: [RepoAction] = [.enroll(path: "/p"), .pause(ref), .resume(ref), .remove(ref)]
        for action in actions {
            let c = ActionConfirmation.make(for: action)
            XCTAssertFalse(c.does.isEmpty, "\(action)")
            XCTAssertFalse(c.doesNot.isEmpty, "\(action)")
            let all = (c.does + c.doesNot).joined(separator: " ").lowercased()
            // The internal name is Tadpole now, so the product name may appear (the marker path is
            // `tadpole/enabled`); what must never show is the name before the rename.
            XCTAssertFalse(all.contains("treepool"), // legacy-name: proves no old name reaches user text
                           "user text shows the old name: \(action)")
            XCTAssertTrue(c.doesNot.joined(separator: " ").contains("delete") || c.doesNot.joined(separator: " ").contains("change"),
                          "\(action) must say what it leaves alone")
        }
    }

    func testRemoveSaysPlainlyThatNoFileIsDeletedAndCountsWorktrees() {
        let c = ActionConfirmation.make(for: .remove(RepoRef(id: "r", name: "acme-web", path: "/p", worktreeCount: 5)))
        XCTAssertEqual(c.title, "Remove acme-web from Tadpole?")
        XCTAssertTrue(c.does.contains("5 worktrees stop being tracked."))
        XCTAssertTrue(c.doesNot.contains("Does not delete the repository, any worktree, branch, commit or file on disk."))
        let one = ActionConfirmation.make(for: .remove(RepoRef(id: "r", name: "x", path: "/p", worktreeCount: 1)))
        XCTAssertTrue(one.does.contains("1 worktree stops being tracked."))
        let none = ActionConfirmation.make(for: .remove(RepoRef(id: "r", name: "x", path: "/p", worktreeCount: 0)))
        XCTAssertFalse(none.does.contains { $0.contains("stop being tracked") })
    }

    func testEnrollSaysItWritesOneMarkerAndChangesNoWorkingFile() {
        let c = ActionConfirmation.make(for: .enroll(path: "/Users/dev/code/acme-web"))
        XCTAssertTrue(c.does.contains { $0.contains("/Users/dev/code/acme-web") })
        XCTAssertTrue(c.does.contains { $0.contains("marker file") && $0.contains(".git") })
        XCTAssertTrue(c.doesNot.contains("Does not change, move or delete any file in your working tree."))
    }

    func testResultWordingFromTheGoldenResults() throws {
        let enroll: EnrollResult = try golden("repos.enroll")
        XCTAssertEqual(RepoActionWording.success(enroll),
                       "That folder belongs to acme-web, which is already enrolled. Nothing new was added.")
        let resume: ResumeResult = try golden("repos.resume")
        XCTAssertTrue(RepoActionWording.success(resume).hasSuffix("is managed again. Its worktrees are being checked.")
                      || RepoActionWording.success(resume).hasSuffix("is managed again."))
        let removed: RepoRemoveResult = try golden("repos.remove")
        XCTAssertEqual(RepoActionWording.success(removed, name: "acme-web"),
                       "acme-web was removed from Tadpole. 3 worktrees are no longer tracked. No file was deleted.")
    }

    func testEditingAPickSwitchesToPastedPathRules() {
        XCTAssertFalse(EnrollPath.typed("relative").canSubmit)
        XCTAssertTrue(EnrollPath.typed("  ~/repo  ").canSubmit)
        XCTAssertFalse(EnrollPath.picked("~/repo").canSubmit)
        var input = EnrollPath.picked("/fixture/app ")
        XCTAssertTrue(input.canSubmit)
        input.text = "/fixture/app "
        XCTAssertEqual(input.action, .enroll(path: "/fixture/app ", picked: true))
        input.text = "  /fixture/app \n"
        XCTAssertEqual(input.action, .enroll(path: "/fixture/app"))
        input.text = "/fixture/app "
        XCTAssertEqual(input.action, .enroll(path: "/fixture/app"))
        XCTAssertEqual(EnrollPath.picked("/fixture/ lead").action, .enroll(path: "/fixture/ lead", picked: true))
    }

    func testInlineEnrollmentRejectsAMissingPickOnConfirm() async throws {
        let performer = FakePerformer()
        let model = try await loadedModel(performer)
        let missing = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString).path
        model.request(try XCTUnwrap(EnrollPath.picked(missing).action))
        await model.confirmPending()
        XCTAssertTrue(performer.calls.isEmpty)
        XCTAssertEqual(model.outcome?.isFailure, true)
        XCTAssertFalse(model.isPerforming)
    }

    func testEnrollPathNormalizing() {
        XCTAssertEqual(EnrollPath.normalized("  /a/b/../c  ", home: "/h"), "/a/c")
        XCTAssertEqual(EnrollPath.normalized("~/code/x", home: "/h"), "/h/code/x")
        XCTAssertEqual(EnrollPath.normalized("~", home: "/h"), "/h")
        XCTAssertNil(EnrollPath.normalized("relative/path", home: "/h"))
        XCTAssertNil(EnrollPath.normalized("   ", home: "/h"))
        XCTAssertNil(EnrollPath.normalized("/", home: "/h"))
    }

    func testTheNewViewsRender() throws {
        let (list, attention) = try stubList()
        let rows = ReposListView(
            presentation: ReposPresentation.make(list: list, attention: attention), onSelect: { _ in },
            onRowAction: { _, _ in })
        let confirm = ActionConfirmationView(
            confirmation: .make(for: .remove(RepoRef(id: "r", name: "acme-web", path: "/p", worktreeCount: 5))),
            onConfirm: {}, onCancel: {})
        let done = ActionOutcomeView(outcome: .failed("The path is not inside a Git repository."), onDismiss: {})
        for view in [AnyView(rows), AnyView(confirm), AnyView(done)] {
            let renderer = ImageRenderer(content: view.frame(width: 320))
            renderer.scale = 1
            XCTAssertGreaterThan(try XCTUnwrap(renderer.cgImage).height, 10)
        }
    }
}

/// Characterization of the shared removal sentences. The three removal screens (remove, force
/// remove, cleanup) used to carry identical private copies; the wording must not drift.
final class RemovalReasonWordingTests: XCTestCase {
    func testEveryReasonKeepsItsSentence() {
        let expected: [(RemovalReason?, String)] = [
            (.protected, "It is the main checkout or is locked."),
            (.busy, "A program is using it."),
            (.changed, "It changed since it was reviewed. Review it again."),
            (.unavailable, "It could not be reached."),
            (.gitRefused, "Git refused to remove it."),
            (.error, "Something went wrong."),
            (nil, "Something went wrong."),
        ]
        for (reason, text) in expected {
            XCTAssertEqual(RepoActionWording.removalReason(reason), text)
        }
    }
}
