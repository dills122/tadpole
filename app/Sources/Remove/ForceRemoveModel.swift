import Foundation
import Observation
import TadpoleClient
import TadpoleCore
import TadpoleEnroll

/// `worktrees.remove` (dry run only, for the preview) and `worktrees.forceRemove`.
/// The live one wraps `DaemonClient`; tests use a fake. Force takes one worktree id: there
/// is no bulk force, here or in the schema.
public protocol ForceRemovalPerformer: Sendable {
    func preview(worktreeId: String) async throws -> WorktreeRemoveResult
    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult
}

public struct DaemonForceRemoval: ForceRemovalPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func preview(worktreeId: String) async throws -> WorktreeRemoveResult {
        try await client.worktreesRemove(worktreeId: worktreeId, dryRun: true)
    }

    public func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        try await client.worktreesForceRemove(worktreeId: worktreeId, confirmPath: confirmPath).result
    }
}

/// The words of the force confirmation: the path, what is at risk, and what force skips.
/// The risks come from the daemon's preview; this only words them.
public struct ForceWarning: Equatable, Sendable {
    public let headline: String
    public let lines: [String]
    public let typePrompt: String

    public static func make(_ r: RemovalReview) -> ForceWarning {
        // Something blocks force too: nothing will be deleted, so no deletion is described. The sheet lists why.
        guard r.canConfirm else {
            return ForceWarning(headline: "Cannot force remove \(r.path)", lines: ["Nothing was deleted."], typePrompt: "")
        }
        var lines = [
            "This deletes the folder and everything in it, including files Git does not track.",
            "Git's own safety check is skipped. Anything in this worktree that is not saved elsewhere is lost, and this cannot be undone.",
        ]
        if r.atRisk.isEmpty {
            lines.append("The service found no uncommitted files or unique commits.")
        } else {
            lines.append("Found in this worktree:")
            lines += r.atRisk.map { "• \($0)" }
        }
        lines += r.nested.map { "Contains another repository, which is deleted too: \($0)" }
        lines.append("The branch is kept.")
        return ForceWarning(
            headline: "Force remove \(r.path)?", lines: lines, typePrompt: "Type the full path to confirm: \(r.path)")
    }
}

/// The separate force flow for one worktree: preview (nothing is deleted), a warning
/// that names the path and the risks, and a confirm that needs the exact path typed.
/// Never started by anything but an explicit call, never bulk.
@MainActor
@Observable
public final class ForceRemoveModel: MutatingFlow {
    public enum Phase: Equatable, Sendable {
        case closed
        case previewing
        case reviewing(RemovalReview)
        case removing
        case finished(RepoActionOutcome)
    }

    public private(set) var phase: Phase = .closed
    /// What the person has typed. Must equal the reviewed path exactly to confirm.
    public var typed = ""
    @ObservationIgnored private let performer: ForceRemovalPerformer
    @ObservationIgnored private var session = 0

    public init(performer: ForceRemovalPerformer) { self.performer = performer }

    public var isOpen: Bool { phase != .closed }
    /// `MutatingFlow`: the confirmed force removal is running (the preview deletes nothing).
    public var mutationInProgress: Bool { phase == .removing }
    /// `MutatingFlow`: the dialog is up, so the result stays reachable until it is closed.
    public var outcomeNeedsAcknowledgement: Bool { isOpen }

    /// True only in a review with no blockers and the exact reviewed path typed.
    public var canConfirm: Bool {
        guard case .reviewing(let r) = phase else { return false }
        return r.canConfirm && typed == r.path
    }

    /// Asks the daemon for a dry-run preview. Deletes nothing.
    public func open(worktreeId: String) async {
        guard !isOpen else { return }
        session += 1
        let mine = session
        typed = ""
        phase = .previewing
        do {
            let r = try await performer.preview(worktreeId: worktreeId)
            guard mine == session else { return }
            // A reply that says it was not a dry run means the preview may have deleted
            // something. Do not present it as a preview.
            guard r.dryRun else {
                phase = .finished(.failed("The service did not treat that as a preview. Check the worktree list before trying again."))
                return
            }
            phase = .reviewing(RemovalReview.make(r.preview))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    public func cancel() {
        guard phase != .removing else { return }
        reset()
    }

    public func close() { cancel() }

    /// Sends the force removal for the reviewed id and path, only when `canConfirm`.
    public func confirm() async {
        guard canConfirm, case .reviewing(let review) = phase else { return }
        phase = .removing
        let mine = session
        do {
            let r = try await performer.forceRemove(worktreeId: review.worktreeId, confirmPath: review.path)
            guard mine == session else { return }
            phase = .finished(Self.outcome(r, path: review.path))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(Self.failure(error)))
        }
    }

    static func failure(_ error: Error) -> String {
        if case ClientError.rpc(let e) = error, e.data.kind == "confirmation_mismatch" {
            return "The path you typed did not match the worktree path. Nothing was deleted."
        }
        // The request may have reached the service before the connection dropped or the
        // reply became unreadable, so the folder may be partly or fully deleted.
        return RepoActionWording.removalFailure(error)
    }

    static func outcome(_ r: RemovalResult, path: String) -> RepoActionOutcome {
        switch r.status {
        case .removed:
            return .done("\(path) was force removed. Its branch was kept.")
        case .skipped:
            return .failed("\(path) was not removed. \(RepoActionWording.removalReason(r.reason)) Nothing was deleted.")
        case .failed:
            return .failed("Removing \(path) failed. \(RepoActionWording.removalReason(r.reason)) Check the folder before trying again.")
        }
    }

    private func reset() {
        session += 1
        phase = .closed
        typed = ""
    }
}

/// One worktree's removal screen state: the normal flow, and force only as a separate,
/// explicit second step after a normal removal failed. Only one is open at a time.
@MainActor
@Observable
public final class RemoveFlowModel {
    public let normal: RemoveWorktreeModel
    public let force: ForceRemoveModel

    public init(normal: RemoveWorktreeModel, force: ForceRemoveModel) {
        self.normal = normal
        self.force = force
    }

    public var isOpen: Bool { normal.isOpen || force.isOpen }

    /// Whether the list on screen still allows force for this worktree (#999). The app sets it.
    @ObservationIgnored public var listAllowsForce: @MainActor (_ worktreeId: String) -> Bool = { _ in true }

    /// Force is offered only once the service answered a normal removal with a certain refusal
    /// (`RemoveWorktreeModel.forceNote`). Never after a timeout, a lost connection, an unreadable reply
    /// or a failed preview: the first removal may still be running (issue #525). Nor while the list is out of date.
    public var canEscalate: Bool {
        guard case .finished(.failed) = normal.phase, normal.forceNote != nil, let id = normal.worktreeId,
              !force.isOpen
        else { return false }
        return listAllowsForce(id)
    }

    public func openNormal(worktreeId: String) async {
        guard !isOpen else { return }
        await normal.open(worktreeId: worktreeId)
    }

    /// Opens the force preview directly. Nothing is deleted until the path is typed and confirmed.
    public func openForce(worktreeId: String) async {
        guard !isOpen else { return }
        await force.open(worktreeId: worktreeId)
    }

    /// The person chose "Force remove" after a failed normal removal. Previews only.
    public func escalateToForce() async {
        guard canEscalate, let id = normal.worktreeId else { return }
        normal.close()
        await force.open(worktreeId: id)
    }
}
