import Foundation

// Hand-written from api/schema.json (version tadpole/0). The golden-file test in
// Tests/TadpoleAPITests decodes and re-encodes every file in api/golden with these
// types, so a drift from the schema fails the build. Keys are snake_case on the wire
// and camelCase here; TadpoleCoding applies the conversion.
//
// The app is thin: these are plain data carriers. Values such as settings.get
// `resolved.*.effective` arrive already computed by the daemon.

// MARK: - Wire compatibility (ADR-1, docs/standards/swift-macos-guide.md section 8)

/// An enum whose unknown value is advisory: a newer service may add values without a version change, and the
/// app must still connect and read everything else (ADR-1.2). A value the app has not heard of decodes as
/// `.unrecognized(name)` and keeps its wire name. It means "do not decide anything from this"; it is never
/// "removable", "clean" or "covered".
///
/// Only advisory or display enums conform: attention kind, delegation and pending reasons, registry and
/// launcher states, resync reason. A value that decides what is safe (cleanup groups and reasons, protections,
/// removal blockers, statuses and reasons, presence, management, availability) stays a plain closed enum, and
/// an unknown one fails the read (ADR-1.3). `WireCompatibilityTests` checks both lists.
public protocol AdvisoryWireEnum: RawRepresentable, Codable, Sendable, Hashable where RawValue == String {
    /// Every value the app knows, in the order the app words them. Not the unrecognized one.
    static var known: [Self] { get }
    /// The value for a wire name the app has not heard of. Its `rawValue` is that name.
    static func unrecognized(_ name: String) -> Self
}

extension AdvisoryWireEnum {
    /// The known value with this wire name, else an unrecognized one that keeps the name.
    static func parse(_ name: String) -> Self { known.first { $0.rawValue == name } ?? .unrecognized(name) }

    public init(rawValue: String) { self = Self.parse(rawValue) }

    /// True for a value the app has not heard of.
    public var isUnrecognized: Bool { !Self.known.contains { $0.rawValue == rawValue } }

    /// The wire name of a value the app has not heard of; nil for a known one.
    public var unrecognizedName: String? { isUnrecognized ? rawValue : nil }

    /// Two values are the same when their wire names are: `unrecognized("x")` is the value `x` names.
    public static func == (lhs: Self, rhs: Self) -> Bool { lhs.rawValue == rhs.rawValue }
    public func hash(into hasher: inout Hasher) { hasher.combine(rawValue) }

    public init(from decoder: Decoder) throws {
        self = Self.parse(try decoder.singleValueContainer().decode(String.self))
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        try c.encode(rawValue)
    }
}

// MARK: - Enums

public enum BackendKind: String, Codable, Sendable { case clone, vfs }
public enum Management: String, Codable, Sendable { case enabled, paused }
public enum Availability: String, Codable, Sendable {
    case available, moved
    case volumeOffline = "volume_offline"
    case unknown
}
/// Advisory (ADR-1.2). `unknown` is what the service says when it cannot tell; `unrecognized` is a state this
/// app has not heard of. Both read as "not covered" wherever the app words coverage.
public enum CoverageState: AdvisoryWireEnum {
    case managed, pending, missed, unmanaged, unknown
    case unrecognized(String)

    public static let known: [CoverageState] = [
        .managed, .pending, .missed, .unmanaged, .unknown,
    ]
    public var rawValue: String {
        switch self {
        case .managed: return "managed"
        case .pending: return "pending"
        case .missed: return "missed"
        case .unmanaged: return "unmanaged"
        case .unknown: return "unknown"
        case .unrecognized(let name): return name
        }
    }
}
/// Advisory (ADR-1.2).
public enum PendingReason: AdvisoryWireEnum {
    case busyProcess, recentChange, awaitingSettle, permissionUnknown
    case unrecognized(String)

    public static let known: [PendingReason] = [
        .busyProcess, .recentChange, .awaitingSettle, .permissionUnknown,
    ]
    public var rawValue: String {
        switch self {
        case .busyProcess: return "busy_process"
        case .recentChange: return "recent_change"
        case .awaitingSettle: return "awaiting_settle"
        case .permissionUnknown: return "permission_unknown"
        case .unrecognized(let name): return name
        }
    }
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
/// Advisory (ADR-1.2): a newer service may add a kind. The app keeps the item and has no words for it yet.
public enum AttentionKind: AdvisoryWireEnum {
    case missedCoverage, daemonTrouble, lowSpace, volumeOffline, repoMoved
    case unrecognized(String)

    public static let known: [AttentionKind] = [
        .missedCoverage, .daemonTrouble, .lowSpace, .volumeOffline, .repoMoved,
    ]
    public var rawValue: String {
        switch self {
        case .missedCoverage: return "missed_coverage"
        case .daemonTrouble: return "daemon_trouble"
        case .lowSpace: return "low_space"
        case .volumeOffline: return "volume_offline"
        case .repoMoved: return "repo_moved"
        case .unrecognized(let name): return name
        }
    }
}
/// Advisory (ADR-1.2).
public enum RegistryState: AdvisoryWireEnum {
    case ok, rebuilding, error
    case unrecognized(String)

    public static let known: [RegistryState] = [
        .ok, .rebuilding, .error,
    ]
    public var rawValue: String {
        switch self {
        case .ok: return "ok"
        case .rebuilding: return "rebuilding"
        case .error: return "error"
        case .unrecognized(let name): return name
        }
    }
}
public enum EventTopic: String, Codable, Sendable { case repos, worktrees, attention, settings }
public enum ChangeKind: String, Codable, Sendable { case added, updated, removed }
public enum WorktreeField: String, Codable, Sendable {
    case presence, coverage
    case localChanges = "local_changes"
    case merge, activity, cleanup, space
}
public enum SettingsScope: String, Codable, Sendable { case app, repo }
/// Advisory (ADR-1.2). Any resync means "read everything again", whatever the reason.
public enum ResyncReason: AdvisoryWireEnum {
    case eventsDropped, daemonRestarted
    case unrecognized(String)

    public static let known: [ResyncReason] = [
        .eventsDropped, .daemonRestarted,
    ]
    public var rawValue: String {
        switch self {
        case .eventsDropped: return "events_dropped"
        case .daemonRestarted: return "daemon_restarted"
        case .unrecognized(let name): return name
        }
    }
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

    /// The service sends `active` for a worktree in use now (no `inactiveDays`) and also for one last used within
    /// the inactivity period (`inactiveDays` says how long ago). The second is not "active now".
    public var isWithinThreshold: Bool { state == .active && inactiveDays != nil }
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

/// Why a request was handed to plain Git (advisory, ADR-1.2). `allCases` lists the reasons the app knows, in the
/// order it words them; an unrecognized reason is counted but has no sentence yet.
public enum DelegateReason: AdvisoryWireEnum, CaseIterable {
    case forceFlag, resetBranchFlag, orphanFlag, noCheckoutFlag, sparseCheckout, partialClone, submodules,
         transformingAttributes, transformingConfig, postCheckoutHook, hooksUnresolved, staleFacts,
         factsUnavailable, startPointMoved, noSource, volumeUnsupported, volumeUnknown
    case unrecognized(String)

    public static let known: [DelegateReason] = [
        .forceFlag, .resetBranchFlag, .orphanFlag, .noCheckoutFlag, .sparseCheckout, .partialClone,
        .submodules, .transformingAttributes, .transformingConfig, .postCheckoutHook, .hooksUnresolved,
        .staleFacts, .factsUnavailable, .startPointMoved, .noSource, .volumeUnsupported, .volumeUnknown,
    ]
    public var rawValue: String {
        switch self {
        case .forceFlag: return "force_flag"
        case .resetBranchFlag: return "reset_branch_flag"
        case .orphanFlag: return "orphan_flag"
        case .noCheckoutFlag: return "no_checkout_flag"
        case .sparseCheckout: return "sparse_checkout"
        case .partialClone: return "partial_clone"
        case .submodules: return "submodules"
        case .transformingAttributes: return "transforming_attributes"
        case .transformingConfig: return "transforming_config"
        case .postCheckoutHook: return "post_checkout_hook"
        case .hooksUnresolved: return "hooks_unresolved"
        case .staleFacts: return "stale_facts"
        case .factsUnavailable: return "facts_unavailable"
        case .startPointMoved: return "start_point_moved"
        case .noSource: return "no_source"
        case .volumeUnsupported: return "volume_unsupported"
        case .volumeUnknown: return "volume_unknown"
        case .unrecognized(let name): return name
        }
    }
    public static var allCases: [DelegateReason] { known }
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
extension CandidatesResult {
    /// The same answer without `ids`, which the service has confirmed as removed (#1003). Their share of the combined
    /// estimate is not known, so there is none.
    package func without(_ ids: Set<String>) -> CandidatesResult {
        CandidatesResult(
            generatedAt: generatedAt, candidates: candidates.filter { !ids.contains($0.worktree.id) },
            combinedEstimateBytes: 0)
    }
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
    /// Optional on purpose (ADR-1.4): added after the first release of the contract, so an older service may not
    /// send it. nil means "not reported by this service", which is not the same as none.
    public let delegations: [DelegationCount]?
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
