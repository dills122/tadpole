import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// `worktrees.remove`. The live one wraps `DaemonClient`; tests use a fake or the stub.
public protocol WorktreeRemovalPerformer: Sendable {
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult
    /// `worktrees.inspect`: the worktree's cleanup group and activity, used only to word the
    /// preview. Nil when the performer cannot say.
    func inspect(worktreeId: String) async throws -> Worktree?
}

extension WorktreeRemovalPerformer {
    public func inspect(worktreeId: String) async throws -> Worktree? { nil }
}

public struct DaemonWorktreeRemoval: WorktreeRemovalPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    public func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        try await client.worktreesRemove(worktreeId: worktreeId, dryRun: dryRun)
    }

    public func inspect(worktreeId: String) async throws -> Worktree? {
        try await client.worktreesInspect(worktreeId: worktreeId).worktree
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

    /// Set only for a clean, settled worktree the daemon allows to be removed although it could
    /// not check some system processes (FIX-2, #144). The schema has no text for this, so it is
    /// worded here from the preview and the worktree's cleanup group. Nil otherwise, and never
    /// on the force path.
    public var processNote: String?

    /// Set when the worktree holds uncommitted or untracked files: Remove Worktree would leave it
    /// in place, so the sheet offers no such button and says where Force remove is (#1019).
    public var keptNote: String?

    /// The counts this review showed, to tell files that appeared after it from reviewed ones.
    public var localData: LocalData?

    public var canConfirm: Bool { blockers.isEmpty }

    /// Nothing blocks, nothing is at risk, and nothing is unknown: the preview of a clean worktree.
    var isCleanAndUnblocked: Bool { blockers.isEmpty && atRisk.isEmpty && nested.isEmpty }

    /// The wording of the lenient case, or nil when the worktree is not that case. The daemon's
    /// `activity_unknown` reason on a worktree that is not `ready_to_remove` means the strict
    /// check could not tell, so only the clean-and-settled exception allows removal. [inferred]
    /// `idleMinutes` nil is said to be not measured, never worded as zero.
    static func processNote(for w: Worktree?, idleMinutes: Int?) -> String? {
        guard let w, w.cleanup.group != .readyToRemove, w.cleanup.reasons.contains(.activityUnknown) else { return nil }
        let head = "Tadpole could not check some system processes. This worktree is clean"
        guard let idleMinutes, idleMinutes >= 1 else {
            return head + ", but how long it has been idle was not measured. Remove it?"
        }
        // The number is how long Tadpole saw no activity. It may not have been watching all that time,
        // so it does not claim the worktree was idle (issue #526 F10).
        return head + ", and Tadpole has seen no activity in it for \(idleText(minutes: idleMinutes)). Remove it?"
    }

    static func idleText(minutes: Int) -> String {
        func unit(_ n: Int, _ s: String) -> String { "\(n) \(s)\(n == 1 ? "" : "s")" }
        if minutes < 60 { return unit(minutes, "minute") }
        if minutes < 60 * 48 { return unit(minutes / 60, "hour") }
        return unit(minutes / (60 * 24), "day")
    }

    public static func make(_ p: RemovalPreview) -> RemovalReview {
        let d = p.localData
        var risk: [String] = []
        for kind in changeKinds(d) {
            guard let n = kind.count else { risk.append("\(kind.many): not known"); continue }
            if n > 0 { risk.append(counted(n, kind)) }
        }
        // The service counts an ignored folder as one entry (#538 item 2).
        if let n = d.ignoredFiles {
            if n > 0 { risk.append("\(n) ignored item\(n == 1 ? "" : "s") (a folder counts as one)") }
        } else {
            risk.append("ignored items: not known")
        }
        if let n = p.commitsAtRisk {
            if n > 0 { risk.append("\(n) commit\(n == 1 ? "" : "s") only in this worktree's branch") }
        } else if p.nestedRepositories.isEmpty {
            risk.append("commits only in this worktree's branch: could not be checked")
        } else {
            risk.append("commits only in this worktree or a repository inside it: could not be checked")
        }
        // A lock, the main checkout, a program or a recent change already says why. `unavailable`
        // beside one of them is the strict check not finishing, and adds only a false alarm.
        let specific = p.blockers.filter { $0 != .unavailable }
        var review = RemovalReview(
            worktreeId: p.worktreeId, path: p.path, atRisk: risk, nested: p.nestedRepositories,
            blockers: (specific.isEmpty ? p.blockers : specific).map(blockerText),
            reclaimText: p.estimatedReclaimableBytes > 0
                ? "About \(ByteFormat.string(p.estimatedReclaimableBytes)) could be freed (an estimate)." : nil)
        review.localData = d
        if review.blockers.isEmpty, localChanges(d) != nil {
            review.keptNote = "Tadpole will not remove this worktree because it has uncommitted or untracked files. "
                + "To delete it anyway, close this, select the worktree, and use Force remove, under Advanced in the Inspector."
        }
        return review
    }

    private typealias ChangeKind = (count: Int?, one: String, many: String)

    private static func changeKinds(_ d: LocalData) -> [ChangeKind] {
        [
            (d.stagedFiles, "staged file", "staged files"),
            (d.unstagedFiles, "changed file not staged", "changed files not staged"),
            // The service counts an untracked folder once, like an ignored one.
            (d.untrackedFiles, "untracked item", "untracked items"),
        ]
    }

    private static func counted(_ n: Int, _ kind: ChangeKind) -> String {
        "\(n) \(n == 1 ? kind.one : kind.many)" + (kind.one == "untracked item" ? " (a folder counts as one)" : "")
    }

    /// "1 staged file", or nil when none was found. Ignored files do not keep a worktree.
    static func localChanges(_ d: LocalData) -> String? {
        let found = changeKinds(d).compactMap { kind in kind.count.flatMap { $0 > 0 ? counted($0, kind) : nil } }
        guard let last = found.last else { return nil }
        return found.count == 1 ? last : found.dropLast().joined(separator: ", ") + " and " + last
    }

    static func blockerText(_ b: RemovalBlocker) -> String {
        switch b {
        case .main: return "This is the main checkout. It cannot be removed."
        case .locked: return "This worktree is locked in Git. It cannot be removed."
        case .busy: return "A program is using this worktree. Close it first."
        case .changing: return "Files in this worktree changed in the last few minutes. Try again shortly."
        case .unavailable: return "Tadpole could not finish checking this worktree, so it cannot be removed now."
        }
    }
}

/// The dialog for removing one worktree: preview (nothing is deleted), review, confirm.
/// This is the only dialog here whose confirmation deletes files; it says so.
@MainActor
@Observable
public final class RemoveWorktreeModel: MutatingFlow {
    public enum Phase: Equatable, Sendable {
        case closed
        case previewing
        case reviewing(RemovalReview)
        case removing
        case finished(RepoActionOutcome)
    }

    public private(set) var phase: Phase = .closed
    public private(set) var worktreeId: String?
    /// The path of the worktree the person reviewed and confirmed, kept for the result's buttons to name (A5).
    public private(set) var reviewedPath: String?
    /// What to say beside Force Remove…, or nil when it is not suggested. Set only when the service
    /// answered the real removal and the refusal is certain and about work the person can review
    /// (`forceNote(for:)`). Nil after a timeout, a lost connection, an unreadable reply, a reply with
    /// no result, or a failed preview: then the first removal may still be running (issue #525).
    public private(set) var forceNote: String?
    /// The three-way explanation, with this one marked as the one being asked for.
    public let choice = RemovalGuide.choice(.removeWorktree)
    public var otherChoices: [RemovalChoice] { RemovalGuide.alternatives(to: .removeWorktree) }

    @ObservationIgnored private let performer: WorktreeRemovalPerformer
    @ObservationIgnored private let now: @Sendable () -> Date
    /// Bumped on every open and close; an answer from an earlier session is dropped.
    @ObservationIgnored private var session = 0

    public init(performer: WorktreeRemovalPerformer, now: @escaping @Sendable () -> Date = { Date() }) {
        self.performer = performer
        self.now = now
    }

    public var isOpen: Bool { phase != .closed }
    /// `MutatingFlow`: the confirmed removal is running (the preview deletes nothing).
    public var mutationInProgress: Bool { phase == .removing }
    /// `MutatingFlow`: the dialog is up, so the result stays reachable until it is closed.
    public var outcomeNeedsAcknowledgement: Bool { isOpen }

    /// Asks the daemon for a dry-run preview. Deletes nothing.
    public func open(worktreeId: String) async {
        guard !isOpen else { return }
        session += 1
        let mine = session
        self.worktreeId = worktreeId
        forceNote = nil
        phase = .previewing
        do {
            let r = try await performer.remove(worktreeId: worktreeId, dryRun: true)
            guard mine == session else { return }
            // A reply that says it was not a dry run means the preview may have deleted
            // something. Do not present it as a preview (issue #523, as Force and Cleanup do).
            guard r.dryRun else {
                phase = .finished(.failed("The service did not treat that as a preview. Check the worktree list before trying again."))
                return
            }
            var review = RemovalReview.make(r.preview)
            if review.isCleanAndUnblocked {
                // Only here is the extra look needed; a failed lookup leaves the ordinary dialog.
                let w: Worktree?
                do { w = try await performer.inspect(worktreeId: worktreeId) } catch {
                    w = nil
                    AppLog.cleanup.error("Could not look up the worktree: \(AppLog.kind(error), privacy: .public)")
                }
                guard mine == session else { return }
                review.processNote = RemovalReview.processNote(for: w, idleMinutes: idleMinutes(w))
            }
            phase = .reviewing(review)
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    /// Whole minutes since the daemon last saw activity. Nil when it has no time, the time does
    /// not parse, or it is in the future.
    private func idleMinutes(_ w: Worktree?) -> Int? {
        guard let seen = w?.activity.lastObserved else { return nil }
        guard let date = PlainWords.date(seen) else { return nil }
        let minutes = Int(now().timeIntervalSince(date) / 60)
        return minutes >= 1 ? minutes : nil
    }

    /// Refused while the removal runs: closing then would drop its answer and read the lists again
    /// mid-removal (issue #526 F6, as Force and Cleanup do).
    public func cancel() {
        guard phase != .removing else { return }
        reset()
    }

    public func close() { cancel() }

    /// Sends the real removal, only from a review with no blockers.
    public func confirm() async {
        guard case .reviewing(let review) = phase, review.canConfirm else { return }
        phase = .removing
        let mine = session
        do {
            // The id that was reviewed, so what is removed is what was shown.
            reviewedPath = review.path
            let r = try await performer.remove(worktreeId: review.worktreeId, dryRun: false)
            guard mine == session else { return }
            forceNote = Self.forceNote(for: r, reviewed: review.localData)
            phase = .finished(Self.outcome(r, path: review.path, reviewed: review.localData))
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.removalFailure(error)))
        }
    }

    static func outcome(_ r: WorktreeRemoveResult, path: String, reviewed: LocalData? = nil) -> RepoActionOutcome {
        guard let result = r.result else {
            return .failed("The service did not say whether \(path) was removed. Check the list before trying again.")
        }
        switch result.status {
        case .removed:
            return .done("\(path) was removed.")
        case .skipped where result.reason == .error:
            // The only `skipped` with `error`: the service could not write the removal down before it started, so Git
            // never ran (#584 F8, audit G6).
            return .failed("\(path) was not removed: Tadpole could not write down the removal before starting it, so it did not start. Nothing was deleted. Check that the disk has room, then try again.")
        case .skipped:
            return .failed("\(path) was not removed. \(skippedReason(r.preview, result.reason, reviewed: reviewed)) Nothing was deleted.")
        case .failed:
            return .failed("Removing \(path) failed. \(RepoActionWording.removalReason(result.reason)) Check the folder before trying again.")
        }
    }

    /// Why a skipped removal kept the worktree. The reply's preview says more than the reason code:
    /// the service answers `protected` or `unavailable` for a worktree with local files, and `busy`
    /// for one that only changed recently.
    static func skippedReason(_ p: RemovalPreview, _ reason: RemovalReason?, reviewed: LocalData?) -> String {
        if p.blockers.contains(.busy) {
            // No counts at all: the service's own look had not ended (issue #541), so no program is known.
            let d = p.localData
            let looked = [d.stagedFiles, d.unstagedFiles, d.untrackedFiles, d.ignoredFiles].contains { $0 != nil }
            return looked ? "A program is using it." : "It is in use or Tadpole was still checking it. Try again shortly."
        }
        if p.blockers.contains(.changing) { return "Its files changed in the last few minutes. Review it again shortly." }
        if reason != .changed, reason != .error, !p.blockers.contains(.main), !p.blockers.contains(.locked),
           let found = RemovalReview.localChanges(p.localData) {
            // Said apart from the totals: the count that moved may be an ignored one, which they leave out.
            let changed = reviewed.map { $0 != p.localData } ?? false ? " The counts changed since your review." : ""
            // The file count does not replace a check that did not finish: force may still refuse for it.
            let check = reason == .unavailable ? " Tadpole also could not finish a check." : ""
            return "It has \(found), so Git was not asked to remove it.\(changed)\(check)"
        }
        return RepoActionWording.removalReason(reason)
    }

    /// Force is suggested only for a certain refusal: Git itself said no, the service kept a fully
    /// checked worktree for review, or it has local files the review showed. Never for a program, a recent
    /// change, an unfinished check with no such files, a lock, the main checkout or an outcome that may
    /// have deleted something. The inspector's own Force remove is unchanged, and force applies its own
    /// checks either way.
    static func forceNote(for r: WorktreeRemoveResult, reviewed: LocalData?) -> String? {
        // Every blocker but `unavailable` (main, locked, busy, changing) rules force out.
        guard let result = r.result, r.preview.blockers.allSatisfy({ $0 == .unavailable }),
              r.preview.localData == reviewed else { return nil }
        let next = "Force removal is a separate step that deletes the folder. You review it and type the path first."
        switch (result.status, result.reason) {
        case (.skipped, .gitRefused?), (.failed, .gitRefused?):
            return next + " It skips Git's safety check."
        case (.skipped, .protected?):
            return "Tadpole did not ask Git to remove it. " + next
        case (.skipped, .unavailable?) where RemovalReview.localChanges(r.preview.localData) != nil:
            return "Tadpole did not ask Git to remove it. " + next
        default:
            return nil
        }
    }

    private func reset() {
        session += 1
        phase = .closed
        worktreeId = nil
        reviewedPath = nil
        forceNote = nil
    }
}
