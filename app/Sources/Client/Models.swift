import Foundation

// Hand-written from api/schema.json (version treepool/0). The golden-file test in
// Tests/TreepoolAPITests decodes and re-encodes every file in api/golden with these
// types, so a drift from the schema fails the build. Keys are snake_case on the wire
// and camelCase here; TreepoolCoding applies the conversion.
//
// The app is thin: these are plain data carriers. Values such as settings.get
// `resolved.*.effective` arrive already computed by the daemon.

// MARK: - Enums

public enum BackendKind: String, Codable, Sendable { case clone, vfs }
public enum Management: String, Codable, Sendable { case enabled, paused }
public enum Availability: String, Codable, Sendable {
    case available, moved
    case volumeOffline = "volume_offline"
    case unknown
}
public enum CoverageState: String, Codable, Sendable { case managed, pending, missed, unmanaged, unknown }
public enum PendingReason: String, Codable, Sendable {
    case busyProcess = "busy_process"
    case recentChange = "recent_change"
    case awaitingSettle = "awaiting_settle"
    case permissionUnknown = "permission_unknown"
}
public enum WorktreeKind: String, Codable, Sendable { case main, linked }
public enum Presence: String, Codable, Sendable {
    case present, missing
    case volumeOffline = "volume_offline"
    case unknown
}
public enum ChangeState: String, Codable, Sendable { case clean, changes, unknown }
public enum MergeState: String, Codable, Sendable {
    case included
    case notConfirmed = "not_confirmed"
    case unknown
}
public enum ActivityState: String, Codable, Sendable { case active, idle, unknown }
public enum CleanupGroup: String, Codable, Sendable {
    case current
    case needsReview = "needs_review"
    case readyToRemove = "ready_to_remove"
}
public enum CleanupReason: String, Codable, Sendable {
    case recentlyActive = "recently_active"
    case idleBeyondThreshold = "idle_beyond_threshold"
    case integrationConfirmed = "integration_confirmed"
    case integrationUnconfirmed = "integration_unconfirmed"
    case integrationUnknown = "integration_unknown"
    case localData = "local_data"
    case commitsAtRisk = "commits_at_risk"
    case activityUnknown = "activity_unknown"
    case busy, unavailable
    case newBranchAtOldCommit = "new_branch_at_old_commit"
    case protected
}
public enum Protection: String, Codable, Sendable { case main, locked }
public enum RemovalBlocker: String, Codable, Sendable { case main, locked, busy, changing, unavailable }
public enum RemovalStatus: String, Codable, Sendable { case removed, skipped, failed }
public enum RemovalReason: String, Codable, Sendable {
    case protected, busy, changed, unavailable
    case gitRefused = "git_refused"
    case error
}
public enum LowSpaceMode: String, Codable, Sendable { case warn, decline }
public enum AttentionKind: String, Codable, Sendable {
    case missedCoverage = "missed_coverage"
    case daemonTrouble = "daemon_trouble"
    case lowSpace = "low_space"
    case volumeOffline = "volume_offline"
    case repoMoved = "repo_moved"
}
public enum RegistryState: String, Codable, Sendable { case ok, rebuilding, error }
public enum EventTopic: String, Codable, Sendable { case repos, worktrees, attention, settings }
public enum ChangeKind: String, Codable, Sendable { case added, updated, removed }
public enum WorktreeField: String, Codable, Sendable {
    case presence, coverage
    case localChanges = "local_changes"
    case merge, activity, cleanup, space
}
public enum SettingsScope: String, Codable, Sendable { case app, repo }
public enum ResyncReason: String, Codable, Sendable {
    case eventsDropped = "events_dropped"
    case daemonRestarted = "daemon_restarted"
}

// MARK: - Domain

public struct Volume: Codable, Sendable, Equatable {
    public let id: String
    public let mountPath: String
    public let online: Bool
    public let apfs: Bool?
    public let freeBytes: Int?
}

public struct RepoCounts: Codable, Sendable, Equatable {
    public let worktrees, managed, pending, missed, unmanaged, unknown, needsReview, readyToRemove: Int
}

public struct Repo: Codable, Sendable, Equatable {
    public let id, displayName, commonDir, primaryPath, volumeId: String
    public let backend: BackendKind
    public let management: Management
    public let availability: Availability
    public let counts: RepoCounts
    public let mergeTarget: String?
    public let inactivityDaysOverride: Int?
}

public struct Coverage: Codable, Sendable, Equatable {
    public let state: CoverageState
    public let reason: PendingReason?
}

public struct LocalChanges: Codable, Sendable, Equatable {
    public let state: ChangeState
    public let staged, unstaged, untracked, ignored: Bool?
}

public struct MergeStatus: Codable, Sendable, Equatable {
    public let state: MergeState
    public let target: String?
    public let checkedAt: String?
    public let stale: Bool
}

public struct Activity: Codable, Sendable, Equatable {
    public let state: ActivityState
    public let lastObserved: String?
    public let inactiveDays: Int?
}

public struct CleanupInfo: Codable, Sendable, Equatable {
    public let group: CleanupGroup
    public let reasons: [CleanupReason]
}

/// Files with no trustworthy physical extents. They are in none of the other
/// byte fields; `allocatedUpperBoundBytes` is an upper bound for display only.
public struct Unmeasurable: Codable, Sendable, Equatable {
    public let files: Int
    public let allocatedUpperBoundBytes: Int
}

public struct WorktreeSpace: Codable, Sendable, Equatable {
    public let sharedBytes, privateBytes, estimatedReclaimableBytes: Int
    public let unmeasurable: Unmeasurable
}

/// Why a request was handed to plain Git. Raw values are the wire names.
public enum DelegateReason: String, Codable, Sendable, CaseIterable {
    case forceFlag = "force_flag", resetBranchFlag = "reset_branch_flag", orphanFlag = "orphan_flag",
         noCheckoutFlag = "no_checkout_flag", sparseCheckout = "sparse_checkout",
         partialClone = "partial_clone", submodules, transformingAttributes = "transforming_attributes",
         transformingConfig = "transforming_config", postCheckoutHook = "post_checkout_hook",
         hooksUnresolved = "hooks_unresolved", staleFacts = "stale_facts",
         factsUnavailable = "facts_unavailable", startPointMoved = "start_point_moved",
         noSource = "no_source", volumeUnsupported = "volume_unsupported", volumeUnknown = "volume_unknown"
}

public struct DelegationCount: Codable, Sendable, Equatable {
    public let repoId: String
    public let reason: DelegateReason
    public let count: Int
}

public struct Worktree: Codable, Sendable, Equatable {
    public let id, repoId, path: String
    public let kind: WorktreeKind
    public let branch: String?
    public let head: String
    public let detached: Bool
    public let presence: Presence
    public let coverage: Coverage
    public let localChanges: LocalChanges
    public let merge: MergeStatus
    public let activity: Activity
    public let protections: [Protection]
    public let cleanup: CleanupInfo
    public let space: WorktreeSpace
}

public struct LocalData: Codable, Sendable, Equatable {
    public let stagedFiles, unstagedFiles, untrackedFiles, ignoredFiles: Int?
}

public struct WorktreeDetails: Codable, Sendable, Equatable {
    public let adminId: String
    public let locked: Bool
    public let lockReason: String?
    public let nestedRepositories: [String]
    public let commitsAtRisk: Int?
    public let localData: LocalData
}

public struct RemovalPreview: Codable, Sendable, Equatable {
    public let worktreeId, path: String
    public let localData: LocalData
    public let commitsAtRisk: Int?
    public let blockers: [RemovalBlocker]
    public let nestedRepositories: [String]
    public let estimatedReclaimableBytes: Int
}

public struct RemovalResult: Codable, Sendable, Equatable {
    public let worktreeId, path: String
    public let status: RemovalStatus
    public let reason: RemovalReason?
    public let estimatedBytes: Int
    public let measuredReclaimedBytes: Int?
    public let pendingFreeBytes: Int
}

public struct CleanupCandidate: Codable, Sendable, Equatable {
    public let worktree: Worktree
    public let selectable: Bool
}

public struct VolumeMinimum: Codable, Sendable, Equatable {
    public let volumeId: String
    public let minimumFreeBytes: Int
}
public struct NotificationPrefs: Codable, Sendable, Equatable { public let attention, cleanup: Bool }
public struct LowSpace: Codable, Sendable, Equatable {
    public let mode: LowSpaceMode
    public let volumeMinimums: [VolumeMinimum]
}

public struct AppSettings: Codable, Sendable, Equatable {
    public let inactivityDays: Int
    public let launchAtLogin: Bool
    public let notifications: NotificationPrefs
    public let lowSpace: LowSpace
}

public struct AppSettingsPatch: Codable, Sendable, Equatable {
    public let inactivityDays: Int?
    public let launchAtLogin: Bool?
    public let notifications: NotificationPrefs?
    public let lowSpace: LowSpace?

    public init(
        inactivityDays: Int? = nil, launchAtLogin: Bool? = nil,
        notifications: NotificationPrefs? = nil, lowSpace: LowSpace? = nil
    ) {
        self.inactivityDays = inactivityDays
        self.launchAtLogin = launchAtLogin
        self.notifications = notifications
        self.lowSpace = lowSpace
    }
}

public struct RepoOverride: Codable, Sendable, Equatable {
    public let repoId: String
    public let inactivityDays: Int?
    public let mergeTarget: String?
}

public struct SettingsView: Codable, Sendable, Equatable {
    public let app: AppSettings
    public let repoOverrides: [RepoOverride]
}

/// One setting that supports a per-repo override. `repoOverride` is nil (JSON null)
/// when the repository inherits, or when settings.get had no repo_id.
public struct ResolvedSetting<V: Codable & Sendable & Equatable>: Codable, Sendable, Equatable {
    public let effective: V?
    public let appDefault: V?
    public let repoOverride: V?
}

public struct ResolvedSettings: Codable, Sendable, Equatable {
    public let inactivityDays: ResolvedSetting<Int>
    public let mergeTarget: ResolvedSetting<String>
}

public struct SettingsGetResult: Codable, Sendable, Equatable {
    public let app: AppSettings
    public let repoOverrides: [RepoOverride]
    public let repoId: String?
    public let resolved: ResolvedSettings
}

public struct AttentionItem: Codable, Sendable, Equatable {
    public let kind: AttentionKind
    public let repoId, worktreeId, volumeId: String?
}

public struct DaemonInfo: Codable, Sendable, Equatable {
    public let version: String
    public let pid: Int
    public let startedAt: String
    public let uptimeSeconds: Int
}
public struct RegistryInfo: Codable, Sendable, Equatable {
    public let state: RegistryState
    public let schemaVersion: Int
}
public struct StatusCounts: Codable, Sendable, Equatable {
    public let repos, worktrees, managed, pending, missed, unmanaged, unknown: Int
}
public struct LauncherCoverage: Codable, Sendable, Equatable {
    public let launcher: String
    public let coverage: Coverage
}

// MARK: - Params and results

public struct NoParams: Codable, Sendable, Equatable {
    public init() {}
}
public struct SettingsGetParams: Codable, Sendable, Equatable {
    public let repoId: String?
    public init(repoId: String? = nil) { self.repoId = repoId }
}
public struct ReposListParams: Codable, Sendable, Equatable {
    public let volumeId: String?
    public init(volumeId: String? = nil) { self.volumeId = volumeId }
}
public struct ReposListResult: Codable, Sendable, Equatable {
    public let repos: [Repo]
    public let volumes: [Volume]
}
public struct RepoIdParams: Codable, Sendable, Equatable {
    public let repoId: String
    public init(repoId: String) { self.repoId = repoId }
}
public struct EnrollParams: Codable, Sendable, Equatable {
    public let path: String
    public init(path: String) { self.path = path }
}
public struct EnrollResult: Codable, Sendable, Equatable {
    public let repo: Repo
    public let alreadyEnrolled: Bool
    public let resolvedFrom: String?
}
public struct RepoResult: Codable, Sendable, Equatable { public let repo: Repo }
public struct ResumeResult: Codable, Sendable, Equatable {
    public let repo: Repo
    public let reconcileStarted: Bool
}
public struct RepoRemoveResult: Codable, Sendable, Equatable {
    public let repoId: String
    public let releasedWorktrees: Int
}
public struct WorktreesListParams: Codable, Sendable, Equatable {
    public let repoId: String?
    public init(repoId: String? = nil) { self.repoId = repoId }
}
public struct WorktreesListResult: Codable, Sendable, Equatable { public let worktrees: [Worktree] }
public struct WorktreeIdParams: Codable, Sendable, Equatable {
    public let worktreeId: String
    public init(worktreeId: String) { self.worktreeId = worktreeId }
}
public struct InspectResult: Codable, Sendable, Equatable {
    public let worktree: Worktree
    public let details: WorktreeDetails
}
public struct WorktreeRemoveParams: Codable, Sendable, Equatable {
    public let worktreeId: String
    public let dryRun: Bool?
    public init(worktreeId: String, dryRun: Bool? = nil) {
        self.worktreeId = worktreeId
        self.dryRun = dryRun
    }
}
public struct WorktreeRemoveResult: Codable, Sendable, Equatable {
    public let dryRun: Bool
    public let preview: RemovalPreview
    public let result: RemovalResult?
}
public struct ForceRemoveParams: Codable, Sendable, Equatable {
    public let worktreeId: String
    public let confirmPath: String
    public init(worktreeId: String, confirmPath: String) {
        self.worktreeId = worktreeId
        self.confirmPath = confirmPath
    }
}
public struct ForceRemoveResult: Codable, Sendable, Equatable { public let result: RemovalResult }
public struct CandidatesParams: Codable, Sendable, Equatable {
    public let repoId: String?
    public let groups: [CleanupGroup]?
    public init(repoId: String? = nil, groups: [CleanupGroup]? = nil) {
        self.repoId = repoId
        self.groups = groups
    }
}
public struct CandidatesResult: Codable, Sendable, Equatable {
    public let generatedAt: String
    public let candidates: [CleanupCandidate]
    public let combinedEstimateBytes: Int
}
public struct CleanupRemoveParams: Codable, Sendable, Equatable {
    public let worktreeIds: [String]
    public let dryRun: Bool?
    public init(worktreeIds: [String], dryRun: Bool? = nil) {
        self.worktreeIds = worktreeIds
        self.dryRun = dryRun
    }
}
public struct CleanupRemoveResult: Codable, Sendable, Equatable {
    public let dryRun: Bool
    public let removed, skipped, failed: [RemovalResult]
    public let combinedEstimateBytes, measuredReclaimedBytes: Int
}

/// One field of a repo override patch. The wire has three states: absent (leave the
/// stored value alone), null (clear the override so the repo inherits), a value.
public enum OverridePatch<V: Codable & Sendable & Equatable>: Sendable, Equatable {
    case keep
    case clear
    case set(V)
}

public struct RepoOverridePatch: Codable, Sendable, Equatable {
    public let repoId: String
    public let inactivityDays: OverridePatch<Int>
    public let mergeTarget: OverridePatch<String>

    public init(
        repoId: String,
        inactivityDays: OverridePatch<Int> = .keep,
        mergeTarget: OverridePatch<String> = .keep
    ) {
        self.repoId = repoId
        self.inactivityDays = inactivityDays
        self.mergeTarget = mergeTarget
    }

    private enum CodingKeys: String, CodingKey { case repoId, inactivityDays, mergeTarget }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        repoId = try c.decode(String.self, forKey: .repoId)
        inactivityDays = try Self.decodePatch(c, .inactivityDays)
        mergeTarget = try Self.decodePatch(c, .mergeTarget)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(repoId, forKey: .repoId)
        try Self.encodePatch(inactivityDays, &c, .inactivityDays)
        try Self.encodePatch(mergeTarget, &c, .mergeTarget)
    }

    private static func decodePatch<V: Codable & Sendable & Equatable>(
        _ c: KeyedDecodingContainer<CodingKeys>, _ key: CodingKeys
    ) throws -> OverridePatch<V> {
        guard c.contains(key) else { return .keep }
        if try c.decodeNil(forKey: key) { return .clear }
        return .set(try c.decode(V.self, forKey: key))
    }

    private static func encodePatch<V: Codable & Sendable & Equatable>(
        _ patch: OverridePatch<V>, _ c: inout KeyedEncodingContainer<CodingKeys>, _ key: CodingKeys
    ) throws {
        switch patch {
        case .keep: break
        case .clear: try c.encodeNil(forKey: key)
        case .set(let v): try c.encode(v, forKey: key)
        }
    }
}

public struct SettingsSetParams: Codable, Sendable, Equatable {
    public let app: AppSettingsPatch?
    public let repoOverride: RepoOverridePatch?
    public init(app: AppSettingsPatch? = nil, repoOverride: RepoOverridePatch? = nil) {
        self.app = app
        self.repoOverride = repoOverride
    }
}
public struct StatusResult: Codable, Sendable, Equatable {
    public let apiVersion: String
    public let daemon: DaemonInfo
    public let socketPath: String
    public let registry: RegistryInfo
    public let volumes: [Volume]
    public let counts: StatusCounts
    public let launchers: [LauncherCoverage]
    public let delegations: [DelegationCount]
    public let attention: [AttentionItem]
}
public struct SubscribeParams: Codable, Sendable, Equatable {
    public let topics: [EventTopic]
    public init(topics: [EventTopic]) { self.topics = topics }
}
public struct SubscribeResult: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let topics: [EventTopic]
    public let seq: Int
}

// MARK: - Notification params (hints: ids only, never state)

public struct RepoChanged: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let seq: Int
    public let change: ChangeKind
    public let repoId: String
}
public struct WorktreeChanged: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let seq: Int
    public let change: ChangeKind
    public let repoId, worktreeId: String
    public let fields: [WorktreeField]
}
public struct AttentionChanged: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let seq: Int
    public let attention: [AttentionItem]
}
public struct SettingsChanged: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let seq: Int
    public let scope: SettingsScope
    public let repoId: String?
}
public struct Resync: Codable, Sendable, Equatable {
    public let subscriptionId: String
    public let seq: Int
    public let reason: ResyncReason
}
