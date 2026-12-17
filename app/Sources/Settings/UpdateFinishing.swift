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

/// A stand-in finish for tests and previews, driven by the preview-only reader `UpdateFinishContract`. It runs nothing; it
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

/// PREVIEW-ONLY: a reader for tests and previews (`ScriptedUpdateFinishing`), written from treepool-578's early draft
/// (`update-finish-design.md` section 4.3). It does NOT match the agreed contract (`docs/design/finish-updating.md`
/// section 13). The real parser belongs to the finish controller in #909 PR 3, which replaces this type; the app never uses
/// it (coordination with treepool-578, 2026-12-17).
///
/// - Progress, one per line on stderr: `{"event":"step","n":3,"of":6,"id":"binaries","state":"started|done|failed|skipped"}`
///   and `{"event":"waiting","for":"service_stop","seconds":4}`.
/// - The final report: `{"outcome":"done|refused_retryable|refused_needs_decision|failed_before_replace|failed_after_replace",
///   "needs_attention_kind":"…","to":"0.1.0-alpha.5","from":"0.1.0-alpha.4","reason":"…"}`.
public enum UpdateFinishContract {
    struct Line: Decodable {
        let event: String?
        let n: Int?
        let of: Int?
        let state: String?
        let waitingFor: String?
        let outcome: String?
        let needsAttentionKind: String?
        let to: String?
        let from: String?
        let reason: String?

        enum CodingKeys: String, CodingKey {
            case event, n, of, state, outcome, to, from, reason
            case waitingFor = "for"
            case needsAttentionKind = "needs_attention_kind"
        }
    }

    /// The phase after `line`, or nil when the line changes nothing (unreadable, or an event that moves nothing).
    public static func phase(after current: UpdateFinishPhase?, line: String) -> UpdateFinishPhase? {
        guard let data = line.data(using: .utf8), let l = try? JSONDecoder().decode(Line.self, from: data) else { return nil }
        if let outcome = l.outcome { return report(outcome, l) }
        switch l.event {
        case "step":
            guard let n = l.n, let of = l.of, of > 0 else { return nil }
            return .finishing(step: n, of: of)
        case "waiting":
            return .waiting(waitReason(l.waitingFor))
        default:
            return nil
        }
    }

    static func report(_ outcome: String, _ l: Line) -> UpdateFinishPhase? {
        let reason = l.reason ?? "The update did not finish."
        switch outcome {
        case "done": return .done(version: l.to ?? "")
        case "refused_retryable": return .waiting(waitReason(l.waitingFor))
        case "refused_needs_decision":
            guard let kind = l.needsAttentionKind.flatMap(attentionKind) else { return nil }
            return .needsAttention(UpdateAttention(kind: kind, installed: l.from, old: l.from, reason: l.reason))
        case "failed_before_replace": return .failedRolledBack(reason: reason, old: l.from)
        case "failed_after_replace": return .failedStuck(reason: reason, old: l.from)
        default: return nil
        }
    }

    /// The CLI's snake_case kinds (`changed_outside_tadpole`) and this app's names.
    static func attentionKind(_ raw: String) -> UpdateAttention.Kind? {
        let camel = raw.split(separator: "_").enumerated()
            .map { $0.offset == 0 ? String($0.element) : $0.element.prefix(1).uppercased() + $0.element.dropFirst() }.joined()
        return UpdateAttention.Kind(rawValue: camel)
    }

    static func waitReason(_ raw: String?) -> UpdateWaitReason {
        switch raw {
        case "worktree_creation", "freeze": return .worktreeBeingCreated
        case "lock": return .anotherSetup
        case "service_stop": return .serviceStopping
        case "work_in_app": return .workInApp
        default: return .other
        }
    }
}
