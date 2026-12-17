import Foundation
import Observation

/// The seam for the automatic finish after an update's relaunch (S7 to S12, #909). The real controller (treepool-578's PR 3)
/// runs `tadpole --json setup --yes --keep-app --upgrade-only --events` from the running bundle and implements this
/// protocol. This layer only reads `phase` and passes the person's choices to `perform`; it never runs anything itself.
///
/// An implementation is `@MainActor` and `@Observable`, so the footer redraws when `phase` changes.
@MainActor
public protocol UpdateFinishing: AnyObject {
    /// The finish's state, or nil when there is nothing to finish or show (the helpers match the app).
    var phase: UpdateFinishPhase? { get }
    /// A choice the person made in the footer or one of its popovers.
    func perform(_ action: UpdateFinishAction)
}

/// The states the finish owns: S7 to S12 of `UpdateStatus`.
public enum UpdateFinishPhase: Equatable, Sendable {
    case finishing(step: Int, of: Int)
    case waiting(UpdateWaitReason)
    case done(version: String)
    case needsAttention(UpdateAttention)
    case failedRolledBack(reason: String, old: String?)
    case failedStuck(reason: String, old: String?)

    public var state: UpdateStatus {
        switch self {
        case .finishing(let step, let of): return .finishing(step: step, of: of)
        case .waiting(let reason): return .waiting(reason)
        case .done(let version): return .done(version: version)
        case .needsAttention(let attention): return .needsAttention(attention)
        case .failedRolledBack(let reason, let old): return .failedRolledBack(reason: reason, old: old)
        case .failedStuck(let reason, let old): return .failedStuck(reason: reason, old: old)
        }
    }
}

/// The person's choices on S8 to S12 (treepool-578 section 3.2). The finish controller decides what each one runs.
public enum UpdateFinishAction: Equatable, Sendable {
    /// S8: try now instead of waiting for the timer.
    case retryNow
    /// S10 `repeatedFailure`, S11 and S12.
    case tryAgain
    /// S9: hide "Updated to {v}".
    case dismissDone
    /// S10 `changedOutsideTadpole`.
    case replacePrograms
    /// S10 `pinnedGitMissing`: the Git the person picked (`--repin --git <path>`, owner decision 6, 2026-12-17).
    case useGit(String)
    /// S10 `keptVersionBlocks`: retire the kept previous copy (its own consent).
    case retireOldCopy
    /// S10 `heldAfterRollback`.
    case updateNow
    /// S12: go back to the previous version (owner decision 4, 2026-12-17). Never automatic.
    case goBack
    /// S10 to S12: copy the report to the clipboard.
    case copyReport
}

/// Nothing to finish: the default until the finish controller is wired (treepool-578's PR 3).
@MainActor
public final class NoUpdateFinishing: UpdateFinishing {
    public init() {}
    public var phase: UpdateFinishPhase? { nil }
    public func perform(_ action: UpdateFinishAction) {}
}

/// A stand-in finish for tests and previews, driven by `UpdateFinishContract` (the real contract). It runs nothing; it
/// records the choices it was given. Never used by the app itself.
@MainActor
@Observable
public final class ScriptedUpdateFinishing: UpdateFinishing {
    public var phase: UpdateFinishPhase?
    public private(set) var performed: [UpdateFinishAction] = []

    public init(phase: UpdateFinishPhase? = nil) { self.phase = phase }

    /// Applies one line of the finish run's output (an event or the final report). A line it cannot read changes nothing.
    public func apply(line: String) {
        if let next = UpdateFinishContract.phase(after: phase, line: line) { phase = next }
    }

    public func perform(_ action: UpdateFinishAction) {
        performed.append(action)
        if action == .dismissDone, case .done = phase { phase = nil }
    }
}

/// How the finish run's output becomes a phase: the command-line contract of `docs/design/finish-updating.md` section 13,
/// read with `FinishEvent` and `SetupReplyDocument` (`UpdateFinishRun.swift`). `UpdateFinishController` uses the same
/// mapping for the results it does not retry itself, and `ScriptedUpdateFinishing` replays lines with it.
public enum UpdateFinishContract {
    /// The phase after one line of output: a progress event (stderr) or the final report (stdout). Nil when the line
    /// changes nothing (unreadable, an event that moves nothing, or a result with nothing to show).
    public static func phase(after current: UpdateFinishPhase?, line: String) -> UpdateFinishPhase? {
        if let event = FinishEvent.parse(line) {
            switch event {
            case .plan(let of): return .finishing(step: 0, of: of)
            case .step(let n, let of, _, let state) where state == "started": return .finishing(step: n, of: of)
            case .step, .waiting: return nil
            }
        }
        guard let finish = SetupReplyDocument.parse(line)?.finish else { return nil }
        return phase(for: finish)
    }

    /// The phase a finished run's result means, before any automatic retry (the controller owns those).
    /// `pinned_git_missing` carries the Gits a person may choose from and the one that is gone.
    public static func phase(for finish: FinishResult, gitChoices: [String] = [], missingGit: String? = nil) -> UpdateFinishPhase? {
        let reason = finish.reason ?? "The update did not finish."
        switch finish.result {
        case .done: return .done(version: finish.to)
        case .upToDate: return nil
        case .refusedRetryable: return .waiting(waitReason(finish.retryReason))
        case .failedBeforeReplace:
            // Nothing was replaced; the old service runs again only when setup could start it.
            return finish.serviceRestarted
                ? .failedRolledBack(reason: reason, old: finish.from) : .failedStuck(reason: reason, old: finish.from)
        case .failedAfterReplace: return .failedStuck(reason: reason, old: finish.from)
        case .refusedNeedsDecision:
            switch finish.needsAttentionKind.flatMap(attentionKind) {
            case .changedOutsideTadpole?: return .needsAttention(UpdateAttention(kind: .changedOutsideTadpole, reason: reason))
            case .heldAfterRollback?: return .needsAttention(UpdateAttention(kind: .heldAfterRollback, old: finish.from))
            case .downgrade?: return .needsAttention(UpdateAttention(kind: .downgrade, installed: finish.from))
            case .keptVersionBlocks?:
                return .needsAttention(UpdateAttention(kind: .keptVersionBlocks, old: finish.from, reason: reason))
            case .pinnedGitMissing?:
                return .needsAttention(UpdateAttention(
                    kind: .pinnedGitMissing, missingGit: missingGit, gitChoices: gitChoices, reason: reason))
            case .bundleCheckFailed?, .repeatedFailure?:
                // The app's own kinds; the command line never sends them.
                return .failedRolledBack(reason: reason, old: finish.from)
            case nil:
                // `not_set_up`: first setup is the Set Up screen's job (the record is missing), not an update state.
                if finish.needsAttentionKind == "not_set_up" { return nil }
                // `other` (a refusal with nothing changed, such as preflight): the previous programs still run (S11).
                return .failedRolledBack(reason: reason, old: finish.from)
            }
        }
    }

    /// The command line's snake_case kinds (`changed_outside_tadpole`) and this app's names. `not_set_up` and `other`
    /// have none.
    static func attentionKind(_ raw: String) -> UpdateAttention.Kind? {
        let camel = raw.split(separator: "_").enumerated()
            .map { $0.offset == 0 ? String($0.element) : $0.element.prefix(1).uppercased() + $0.element.dropFirst() }.joined()
        return UpdateAttention.Kind(rawValue: camel)
    }

    /// The command line's `retry_reason` (section 13.3).
    static func waitReason(_ raw: String?) -> UpdateWaitReason {
        switch raw {
        case "worktree_being_created": return .worktreeBeingCreated
        case "another_setup_running": return .anotherSetup
        case "service_did_not_stop": return .serviceStopping
        default: return .other
        }
    }
}
