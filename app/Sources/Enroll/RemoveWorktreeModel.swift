import Foundation
import Observation
import TreepoolClient
import TreepoolRepos

/// `worktrees.remove`. The live one wraps `DaemonClient`; tests use a fake or the stub.
public protocol WorktreeRemovalPerformer: Sendable {
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult
}

public struct DaemonWorktreeRemoval: WorktreeRemovalPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        try await client.worktreesRemove(worktreeId: worktreeId, dryRun: dryRun)
    }
}

/// What the person is shown before a worktree is removed, in words. Built from the
/// daemon's dry-run preview; the daemon decides what blocks removal, the app only words it.
public struct RemovalReview: Equatable, Sendable {
    public let worktreeId: String
    public let path: String
    /// Local files and commits that removal would lose. An unknown count is said to be
    /// unknown, never worded as zero.
    public let atRisk: [String]
    public let nested: [String]
    /// Plain sentences for each blocker the daemon named. Non-empty means no confirm button.
    public let blockers: [String]
    /// "About 48.0 MB could be freed (an estimate)." Nil when nothing is estimated.
    public let reclaimText: String?

    public var canConfirm: Bool { blockers.isEmpty }

    public static func make(_ p: RemovalPreview) -> RemovalReview {
        let d = p.localData
        var risk: [String] = []
        func count(_ n: Int?, _ noun: String) {
            guard let n else { risk.append("\(noun): not known"); return }
            if n > 0 { risk.append("\(n) \(noun)") }
        }
        count(d.stagedFiles, "staged files")
        count(d.unstagedFiles, "changed files not staged")
        count(d.untrackedFiles, "untracked files")
        count(d.ignoredFiles, "ignored files")
        if let n = p.commitsAtRisk {
            if n > 0 { risk.append("\(n) commit\(n == 1 ? "" : "s") only in this worktree's branch") }
        } else {
            risk.append("commits only in this worktree's branch: could not be checked")
        }
        return RemovalReview(
            worktreeId: p.worktreeId, path: p.path, atRisk: risk, nested: p.nestedRepositories,
            blockers: p.blockers.map(blockerText),
            reclaimText: p.estimatedReclaimableBytes > 0
                ? "About \(ByteFormat.string(p.estimatedReclaimableBytes)) could be freed (an estimate)." : nil)
    }

    static func blockerText(_ b: RemovalBlocker) -> String {
        switch b {
        case .main: return "This is the main checkout. It cannot be removed."
        case .locked: return "This worktree is locked in Git. It cannot be removed."
        case .busy: return "A program is using this worktree. Close it first."
        case .changing: return "This worktree is changing right now. Try again in a moment."
        case .unavailable: return "This worktree cannot be reached right now."
        }
    }
}

/// The dialog for removing one worktree: preview (nothing is deleted), review, confirm.
/// This is the only dialog here whose confirmation deletes files; it says so.
@MainActor
@Observable
public final class RemoveWorktreeModel {
    public enum Phase: Equatable, Sendable {
        case closed
        case previewing
        case reviewing(RemovalReview)
        case removing
        case finished(RepoActionOutcome)
    }

    public private(set) var phase: Phase = .closed
    public private(set) var worktreeId: String?
    /// The three-way explanation, with this one marked as the one being asked for.
    public let choice = RemovalGuide.choice(.removeWorktree)
    public var otherChoices: [RemovalChoice] { RemovalGuide.alternatives(to: .removeWorktree) }

    @ObservationIgnored private let performer: WorktreeRemovalPerformer
    /// Bumped on every open and close; an answer from an earlier session is dropped.
    @ObservationIgnored private var session = 0

    public init(performer: WorktreeRemovalPerformer) { self.performer = performer }

    public var isOpen: Bool { phase != .closed }

    /// Asks the daemon for a dry-run preview. Deletes nothing.
    public func open(worktreeId: String) async {
        guard !isOpen else { return }
        session += 1
        let mine = session
        self.worktreeId = worktreeId
        phase = .previewing
        do {
            let r = try await performer.remove(worktreeId: worktreeId, dryRun: true)
            guard mine == session else { return }
            phase = .reviewing(RemovalReview.make(r.preview))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    public func cancel() { reset() }
    public func close() { reset() }

    /// Sends the real removal, only from a review with no blockers.
    public func confirm() async {
        guard case .reviewing(let review) = phase, review.canConfirm else { return }
        phase = .removing
        let mine = session
        do {
            // The id that was reviewed, so what is removed is what was shown.
            let r = try await performer.remove(worktreeId: review.worktreeId, dryRun: false)
            guard mine == session else { return }
            phase = .finished(Self.outcome(r, path: review.path))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    static func outcome(_ r: WorktreeRemoveResult, path: String) -> RepoActionOutcome {
        guard let result = r.result else {
            return .failed("The service did not say whether \(path) was removed. Check the list before trying again.")
        }
        switch result.status {
        case .removed:
            return .done("\(path) was removed.")
        case .skipped:
            return .failed("\(path) was not removed. \(reasonText(result.reason)) Nothing was deleted.")
        case .failed:
            return .failed("Removing \(path) failed. \(reasonText(result.reason)) Check the folder before trying again.")
        }
    }

    static func reasonText(_ r: RemovalReason?) -> String {
        switch r {
        case .protected?: return "It is the main checkout or is locked."
        case .busy?: return "A program is using it."
        case .changed?: return "It changed since it was reviewed. Review it again."
        case .unavailable?: return "It could not be reached."
        case .gitRefused?: return "Git refused to remove it."
        case .error?, nil: return "Something went wrong."
        }
    }

    private func reset() {
        session += 1
        phase = .closed
        worktreeId = nil
    }
}
