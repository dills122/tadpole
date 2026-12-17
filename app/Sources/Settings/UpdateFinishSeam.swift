import Foundation

// TEMPORARY (#909, PR 3 of 3): the seam types of treepool-554's #911 (`UpdateFinishing.swift`, `UpdateStatus.swift`),
// copied without changes so the finish controller can be built and tested before #911 merges. When this branch is
// rebased on a `main` that has #911, this file is deleted and #911's own definitions are used. Do not add to it.

/// The seam for the automatic finish after an update's relaunch (S7 to S12, #909).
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
}

/// The person's choices on S8 to S12.
public enum UpdateFinishAction: Equatable, Sendable {
    case retryNow
    case tryAgain
    case dismissDone
    case replacePrograms
    case useGit(String)
    case retireOldCopy
    case updateNow
    case goBack
    case copyReport
}

/// Why S8 waits. The finish changed nothing and tries again by itself.
public enum UpdateWaitReason: Equatable, Sendable {
    case worktreeBeingCreated
    case anotherSetup
    case serviceStopping
    case workInApp
    case other
}

/// S10's reason, and what a person can choose.
public struct UpdateAttention: Equatable, Sendable {
    public enum Kind: String, CaseIterable, Sendable {
        case downgrade, bundleCheckFailed, changedOutsideTadpole, pinnedGitMissing, keptVersionBlocks, repeatedFailure, heldAfterRollback
    }

    public let kind: Kind
    public let installed: String?
    public let old: String?
    public let missingGit: String?
    public let gitChoices: [String]
    public let reason: String?

    public init(
        kind: Kind, installed: String? = nil, old: String? = nil, missingGit: String? = nil, gitChoices: [String] = [],
        reason: String? = nil
    ) {
        self.kind = kind
        self.installed = installed
        self.old = old
        self.missingGit = missingGit
        self.gitChoices = gitChoices
        self.reason = reason
    }
}
