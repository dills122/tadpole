import Foundation

/// Where an update stands, as one value every surface reads: the sidebar footer, its popovers, the toolbar pill, the menu bar
/// dot and popover line, and Settings (owner decisions 2026-12-17, #909; the state model of treepool-578's
/// `update-finish-design.md` section 4, S0 to S12). Two sources feed it: Sparkle for the app bundle (S0 to S6) and the
/// helper refresh after the relaunch (S7 to S12, `UpdateFinishing`). Only one state shows at a time; `resolve` picks it.
public enum UpdateStatus: Equatable, Sendable {
    /// S0: this copy cannot update itself (not packaged as Tadpole.app, or no update key).
    case unavailable(version: String?)
    /// S1: nothing to do. `lastChecked` nil means no check has run yet, so nothing is claimed ("Check for Updates").
    case upToDate(version: String?, lastChecked: Date?)
    /// S2.
    case checking
    /// S3: offline, the feed did not verify, or the download failed. Nothing changed.
    case checkFailed
    /// S4: a newer version was found.
    case available(version: String)
    /// S5: downloading (`fraction` nil while the size is not known), then preparing (verify and unpack).
    case downloading(version: String?, fraction: Double?, preparing: Bool)
    /// S6: downloaded and verified. `heldBy` names the work a relaunch waits for (`RelaunchGate`).
    case readyToRelaunch(version: String?, heldBy: String?)
    /// S7: the helpers move to the new version by themselves after the relaunch. Cannot be stopped half way.
    case finishing(step: Int, of: Int)
    /// S8: the finish was refused and changed nothing; it retries by itself.
    case waiting(UpdateWaitReason)
    /// S9: finished.
    case done(version: String)
    /// S10: a person has to decide something. Nothing runs until they do.
    case needsAttention(UpdateAttention)
    /// S11: the finish failed before replacing anything, and the previous programs run again.
    case failedRolledBack(reason: String, old: String?)
    /// S12: the finish failed after replacing, and the one automatic retry failed too. Git still works.
    case failedStuck(reason: String, old: String?)

    /// The state's number in the design (S0 to S12).
    public var number: Int {
        switch self {
        case .unavailable: return 0
        case .upToDate: return 1
        case .checking: return 2
        case .checkFailed: return 3
        case .available: return 4
        case .downloading: return 5
        case .readyToRelaunch: return 6
        case .finishing: return 7
        case .waiting: return 8
        case .done: return 9
        case .needsAttention: return 10
        case .failedRolledBack: return 11
        case .failedStuck: return 12
        }
    }

    /// What changes the VoiceOver announcement (treepool-578 rule 4: one per state change). Download progress is left out,
    /// so a download is not announced per chunk; S7 keeps its step, and preparing and a held relaunch count as changes.
    public var announcementKey: String {
        switch self {
        case .downloading(_, _, let preparing): return "5-\(preparing)"
        case .readyToRelaunch(_, let heldBy): return "6-\(heldBy != nil)"
        case .finishing(let step, let of): return "7-\(step)-\(of)"
        case .needsAttention(let a): return "10-\(a.kind.rawValue)"
        default: return "\(number)"
        }
    }

    /// The order that decides which state shows when two apply, first wins (treepool-578 section 4.1):
    /// S12 > S7 > S11 > S10 > S8 > S9 > S6 > S5 > S4 > S2 > S3 > S1 > S0.
    public static let priority: [Int] = [12, 7, 11, 10, 8, 9, 6, 5, 4, 2, 3, 1, 0]

    /// The one state to show of the ones that apply. Nil only when none applies.
    public static func resolve(_ candidates: [UpdateStatus]) -> UpdateStatus? {
        candidates.min { rank($0) < rank($1) }
    }

    static func rank(_ state: UpdateStatus) -> Int { priority.firstIndex(of: state.number) ?? priority.count }
}

/// Why S8 waits. The finish changed nothing and tries again by itself.
public enum UpdateWaitReason: Equatable, Sendable {
    /// A worktree is being created: the update would change Git under it.
    case worktreeBeingCreated
    /// Another setup holds the lock.
    case anotherSetup
    /// The service takes a while to stop.
    case serviceStopping
    /// A setup, removal or enrolment runs in the app (`WorkGuard`).
    case workInApp
    /// A reason this app has no words for yet.
    case other
}

/// S10's reason, and what a person can choose. Each kind has its own sentence (treepool-578 section 3.2).
public struct UpdateAttention: Equatable, Sendable {
    public enum Kind: String, CaseIterable, Sendable {
        case downgrade, bundleCheckFailed, changedOutsideTadpole, pinnedGitMissing, keptVersionBlocks, repeatedFailure, heldAfterRollback
    }

    public let kind: Kind
    /// The installed programs' version (`downgrade`).
    public let installed: String?
    /// The previous version (`keptVersionBlocks`, `heldAfterRollback`).
    public let old: String?
    /// The pinned Git that is gone (`pinnedGitMissing`).
    public let missingGit: String?
    /// The Gits found that the person may choose from (`pinnedGitMissing`).
    public let gitChoices: [String]
    /// Why the tries failed, in plain words (`repeatedFailure`).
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

/// Versions as the footer shows them: "0.1.0-alpha.5" is "alpha.5" (the release line is the same for every alpha). The full
/// version is kept in help text and VoiceOver.
public enum UpdateVersionText {
    public static func short(_ version: String?) -> String {
        guard let version, !version.isEmpty else { return "" }
        let parts = version.split(separator: "-", maxSplits: 1)
        guard parts.count == 2, parts[0].split(separator: ".").count == 3,
              parts[0].split(separator: ".").allSatisfy({ Int($0) != nil }) else { return version }
        return String(parts[1])
    }

    /// False for the three releases `tadpole setup --rollback` refuses (S147), a rehearsal (`-rc<N>`) or build of them
    /// included: the same rule as `early_alpha` in the command line's `setup/upgrade.rs`, and the same test cases.
    static func setupGoesBack(to version: String) -> Bool {
        let release = version.prefix { $0 != "+" }
        return !["0.1.0-alpha.1", "0.1.0-alpha.2", "0.1.0-alpha.3"].contains { early in
            guard release.hasPrefix(early) else { return false }
            let rest = release.dropFirst(early.count)
            let rehearsal = rest.dropFirst(3)
            return rest.isEmpty
                || (rest.hasPrefix("-rc") && !rehearsal.isEmpty && rehearsal.allSatisfy { $0.isASCII && $0.isNumber })
        }
    }
}
