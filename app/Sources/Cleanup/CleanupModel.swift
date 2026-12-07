import Foundation
import Observation
import TreepoolClient
import TreepoolRepos

/// `cleanup.candidates` and `cleanup.remove`. The live one wraps `DaemonClient`; tests use a fake.
public protocol CleanupPerformer: Sendable {
    func candidates(repoId: String?) async throws -> CandidatesResult
    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult
}

public struct DaemonCleanupPerformer: CleanupPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func candidates(repoId: String?) async throws -> CandidatesResult {
        try await client.cleanupCandidates(repoId: repoId)
    }

    public func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        try await client.cleanupRemove(worktreeIds: worktreeIds, dryRun: dryRun)
    }
}

/// The preview of a batch removal, from the daemon's dry run. The daemon decides what
/// would be removed and what would be skipped; the app words it.
public struct CleanupReview: Equatable, Sendable {
    public struct Line: Equatable, Sendable, Identifiable {
        public let id: String
        public let text: String
    }

    /// What a confirm would send, and nothing else: "what is removed is what was shown".
    public let willRemove: [Line]
    public let wontRemove: [Line]
    public let headline: String
    public let estimateText: String?
    public var canConfirm: Bool { !willRemove.isEmpty }

    static func make(_ r: CleanupRemoveResult) -> CleanupReview {
        let n = r.removed.count
        let skippedAndFailed = (r.skipped + r.failed).map { Line(id: $0.worktreeId, text: CleanupWording.line($0)) }
        return CleanupReview(
            willRemove: r.removed.map { Line(id: $0.worktreeId, text: $0.path) },
            wontRemove: skippedAndFailed,
            headline: n == 0
                ? "Nothing would be removed."
                : "Nothing has been deleted yet. Removing \(n) worktree\(n == 1 ? "" : "s"):",
            estimateText: r.combinedEstimateBytes > 0
                ? "About \(ByteFormat.string(r.combinedEstimateBytes)) could be freed for this selection (an estimate)." : nil)
    }
}

enum CleanupWording {
    /// 64 MiB, decided 2026-12-06 [S88]: a measured reclaim is claimed only above it.
    static let noiseFloorBytes = 64 * 1024 * 1024

    static func line(_ r: RemovalResult) -> String {
        "\(r.path): \(r.status.rawValue). \(reason(r.reason))"
    }

    static func reason(_ r: RemovalReason?) -> String {
        switch r {
        case .protected?: return "It is the main checkout or is locked."
        case .busy?: return "A program is using it."
        case .changed?: return "It changed since it was reviewed. Review it again."
        case .unavailable?: return "It could not be reached."
        case .gitRefused?: return "Git refused to remove it."
        case .error?, nil: return "Something went wrong."
        }
    }

    static func outcome(_ r: CleanupRemoveResult) -> RepoActionOutcome {
        let n = r.removed.count
        let extra = (r.skipped + r.failed).map(line)
        guard n > 0 else {
            return .failed((["Nothing was removed."] + extra).joined(separator: " "))
        }
        var head = "Removed \(n) worktree\(n == 1 ? "" : "s")"
        head += (r.skipped.isEmpty && r.failed.isEmpty) ? "." : ", skipped \(r.skipped.count), failed \(r.failed.count)."
        var parts = [head]
        if r.combinedEstimateBytes > 0 {
            parts.append("Estimated before: about \(ByteFormat.string(r.combinedEstimateBytes)).")
        }
        if r.measuredReclaimedBytes >= noiseFloorBytes {
            parts.append("Measured after: \(ByteFormat.string(r.measuredReclaimedBytes)) less disk used (change in free space).")
        } else {
            parts.append("Measured after: the change in free space was under 64 MiB, too small to claim.")
        }
        let pending = r.removed.reduce(0) { $0 + $1.pendingFreeBytes }
        if pending > 0 {
            parts.append("About \(ByteFormat.string(pending)) is not freed yet (still held by another process).")
        }
        parts += extra
        return .done(parts.joined(separator: " "))
    }
}

/// The cleanup screen: pick worktrees the daemon allows, preview (nothing is deleted),
/// confirm. The confirm sends exactly the ids the preview said it would remove.
@MainActor
@Observable
public final class CleanupModel {
    public enum Phase: Equatable, Sendable {
        case list
        case previewing
        case reviewing(CleanupReview)
        case removing
        case finished(RepoActionOutcome)
    }

    public let repoId: String?
    public private(set) var phase: Phase = .list
    public private(set) var selection: Set<String> = []
    public private(set) var hasLoaded = false
    /// Set when the last load failed. The previous list stays on screen.
    public private(set) var loadError: String?
    public private(set) var presentation: CleanupPresentation
    @ObservationIgnored private var candidates: CandidatesResult?
    @ObservationIgnored private let performer: CleanupPerformer
    /// Bumped on every phase change away from the list; a stale answer is dropped.
    @ObservationIgnored private var session = 0

    public init(repoId: String? = nil, performer: CleanupPerformer) {
        self.repoId = repoId
        self.performer = performer
        self.presentation = .empty
    }

    public func refresh() async {
        do {
            candidates = try await performer.candidates(repoId: repoId)
            let selectable = Set((candidates?.candidates ?? []).filter(\.selectable).map(\.worktree.id))
            selection.formIntersection(selectable)
            hasLoaded = true
            loadError = nil
            rebuild()
        } catch {
            loadError = RepoActionWording.failure(error)
        }
    }

    /// Selection is the person's act; nothing is selected for them. A row the daemon
    /// does not mark selectable is ignored.
    public func toggle(_ id: String) {
        guard phase == .list, isSelectable(id) else { return }
        if selection.contains(id) { selection.remove(id) } else { selection.insert(id) }
        rebuild()
    }

    /// Selects every selectable row of one group. An explicit button, never automatic.
    public func selectGroup(_ g: CleanupGroup) {
        guard phase == .list else { return }
        for c in candidates?.candidates ?? [] where c.selectable && c.worktree.cleanup.group == g {
            selection.insert(c.worktree.id)
        }
        rebuild()
    }

    public func clearSelection() {
        guard phase == .list else { return }
        selection = []
        rebuild()
    }

    /// Asks the daemon for a dry run of the selection. Deletes nothing.
    public func review() async {
        guard phase == .list, !selection.isEmpty else { return }
        session += 1
        let mine = session
        phase = .previewing
        let ids = selection.sorted()
        do {
            let r = try await performer.remove(worktreeIds: ids, dryRun: true)
            guard mine == session else { return }
            // A reply that says it was not a dry run means the preview may have deleted
            // something. Do not present it as a preview; send the person to the list.
            guard r.dryRun else {
                phase = .finished(.failed("The service did not treat that as a preview. Check the worktree list before trying again."))
                return
            }
            phase = .reviewing(CleanupReview.make(r))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    public func cancel() {
        guard phase != .removing else { return }
        session += 1
        phase = .list
    }

    /// Sends the real removal, only from a review that has something to remove, and only
    /// for the ids the review listed.
    public func confirm() async {
        guard case .reviewing(let review) = phase, review.canConfirm else { return }
        let ids = review.willRemove.map(\.id)
        phase = .removing
        let mine = session
        do {
            let r = try await performer.remove(worktreeIds: ids, dryRun: false)
            guard mine == session else { return }
            selection = []
            phase = .finished(CleanupWording.outcome(r))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    /// Leaves the result and reloads the list.
    public func dismissOutcome() async {
        guard case .finished = phase else { return }
        session += 1
        phase = .list
        await refresh()
    }

    private func isSelectable(_ id: String) -> Bool {
        candidates?.candidates.contains { $0.worktree.id == id && $0.selectable } ?? false
    }

    private func rebuild() {
        presentation = candidates.map { .make($0, selection: selection) } ?? .empty
    }
}
