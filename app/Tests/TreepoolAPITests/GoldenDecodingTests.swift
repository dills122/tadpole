import Foundation
import XCTest

// Backlog item 0.3. Decodes the same golden files the Rust schema test validates
// (api/golden/*.json), re-encodes them, and requires the result to equal the file.
// A field the models do not know, or a value they cannot represent, fails the test.
// The models below are test-local. Item 3.1 replaces them with the app's client models.

// MARK: - Envelopes

enum RequestId: Codable, Equatable {
    case int(Int)
    case string(String)

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let i = try? c.decode(Int.self) { self = .int(i) }
        else { self = .string(try c.decode(String.self)) }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .int(let i): try c.encode(i)
        case .string(let s): try c.encode(s)
        }
    }
}

struct Request<P: Codable>: Codable {
    let jsonrpc: String
    let treepool: String
    let id: RequestId
    let method: String
    let params: P
    let stubError: String?
}

struct Response<R: Codable>: Codable {
    let jsonrpc: String
    let id: RequestId
    let result: R
}

struct Notification<P: Codable>: Codable {
    let jsonrpc: String
    let method: String
    let params: P
}

struct ErrorDetails: Codable {
    let supported: [String]?
    let requested: String?
    let field: String?
    let repoId: String?
    let worktreeIds: [String]?
    let volumeId: String?
    let path: String?
    let neededBytes: Int?
    let availableBytes: Int?
}

struct ErrorData: Codable {
    let kind: String
    let details: ErrorDetails?
}

struct RPCError: Codable {
    let code: Int
    let message: String
    let data: ErrorData
}

struct ErrorResponse: Codable {
    let jsonrpc: String
    let id: RequestId?
    let error: RPCError
}

// MARK: - Domain

enum Backend: String, Codable { case clone, vfs }
enum Management: String, Codable { case enabled, paused }
enum Availability: String, Codable { case available, moved, volume_offline, unknown }
enum CoverageState: String, Codable { case managed, pending, missed, unmanaged, unknown }
enum PendingReason: String, Codable { case busy_process, recent_change, awaiting_settle, permission_unknown }
enum WorktreeKind: String, Codable { case main, linked }
enum Presence: String, Codable { case present, missing, volume_offline, unknown }
enum ChangeState: String, Codable { case clean, changes, unknown }
enum MergeState: String, Codable { case included, not_confirmed, unknown }
enum ActivityState: String, Codable { case active, idle, unknown }
enum CleanupGroup: String, Codable { case current, needs_review, ready_to_remove }
enum CleanupReason: String, Codable {
    case recently_active, idle_beyond_threshold, integration_confirmed, integration_unconfirmed
    case integration_unknown, local_data, commits_at_risk, activity_unknown, busy, unavailable
    case new_branch_at_old_commit, protected
}
enum Protection: String, Codable { case main, locked }
enum RemovalBlocker: String, Codable { case main, locked, busy, changing, unavailable }
enum RemovalStatus: String, Codable { case removed, skipped, failed }
enum RemovalReason: String, Codable { case protected, busy, changed, unavailable, git_refused, error }
enum LowSpaceMode: String, Codable { case warn, decline }
enum AttentionKind: String, Codable { case missed_coverage, daemon_trouble, low_space, volume_offline, repo_moved }
enum RegistryState: String, Codable { case ok, rebuilding, error }
enum Topic: String, Codable { case repos, worktrees, attention, settings }
enum Change: String, Codable { case added, updated, removed }
enum WorktreeField: String, Codable { case presence, coverage, local_changes, merge, activity, cleanup, space }
enum Scope: String, Codable { case app, repo }
enum ResyncReason: String, Codable { case events_dropped, daemon_restarted }

struct Volume: Codable {
    let id: String
    let mountPath: String
    let online: Bool
    let apfs: Bool?
    let freeBytes: Int?
}

struct RepoCounts: Codable {
    let worktrees, managed, pending, missed, unmanaged, unknown, needsReview, readyToRemove: Int
}

struct Repo: Codable {
    let id, displayName, commonDir, primaryPath, volumeId: String
    let backend: Backend
    let management: Management
    let availability: Availability
    let counts: RepoCounts
    let mergeTarget: String?
    let inactivityDaysOverride: Int?
}

struct Coverage: Codable {
    let state: CoverageState
    let reason: PendingReason?
}

struct LocalChanges: Codable {
    let state: ChangeState
    let staged, unstaged, untracked, ignored: Bool?
}

struct MergeStatus: Codable {
    let state: MergeState
    let target: String?
    let checkedAt: String?
    let stale: Bool
}

struct Activity: Codable {
    let state: ActivityState
    let lastObserved: String?
    let inactiveDays: Int?
}

struct Cleanup: Codable {
    let group: CleanupGroup
    let reasons: [CleanupReason]
}

struct WorktreeSpace: Codable {
    let sharedBytes, privateBytes, estimatedReclaimableBytes: Int
}

struct Worktree: Codable {
    let id, repoId, path: String
    let kind: WorktreeKind
    let branch: String?
    let head: String
    let detached: Bool
    let presence: Presence
    let coverage: Coverage
    let localChanges: LocalChanges
    let merge: MergeStatus
    let activity: Activity
    let protections: [Protection]
    let cleanup: Cleanup
    let space: WorktreeSpace
}

struct LocalData: Codable {
    let stagedFiles, unstagedFiles, untrackedFiles, ignoredFiles: Int?
}

struct WorktreeDetails: Codable {
    let adminId: String
    let locked: Bool
    let lockReason: String?
    let nestedRepositories: [String]
    let commitsAtRisk: Int?
    let localData: LocalData
}

struct RemovalPreview: Codable {
    let worktreeId, path: String
    let localData: LocalData
    let commitsAtRisk: Int?
    let blockers: [RemovalBlocker]
    let nestedRepositories: [String]
    let estimatedReclaimableBytes: Int
}

struct RemovalResult: Codable {
    let worktreeId, path: String
    let status: RemovalStatus
    let reason: RemovalReason?
    let estimatedBytes: Int
    let measuredReclaimedBytes: Int?
    let pendingFreeBytes: Int
}

struct CleanupCandidate: Codable {
    let worktree: Worktree
    let selectable: Bool
}

struct VolumeMinimum: Codable { let volumeId: String; let minimumFreeBytes: Int }
struct NotificationPrefs: Codable { let attention, cleanup: Bool }
struct LowSpace: Codable { let mode: LowSpaceMode; let volumeMinimums: [VolumeMinimum] }

struct AppSettings: Codable {
    let inactivityDays: Int
    let launchAtLogin: Bool
    let notifications: NotificationPrefs
    let lowSpace: LowSpace
}

struct AppSettingsPatch: Codable {
    let inactivityDays: Int?
    let launchAtLogin: Bool?
    let notifications: NotificationPrefs?
    let lowSpace: LowSpace?
}

struct RepoOverride: Codable {
    let repoId: String
    let inactivityDays: Int?
    let mergeTarget: String?
}

struct SettingsView: Codable {
    let app: AppSettings
    let repoOverrides: [RepoOverride]
}

/// One setting that supports a per-repo override. `repoOverride` is nil (JSON null)
/// when the repository inherits, or when settings.get had no repo_id.
struct ResolvedSetting<V: Codable>: Codable {
    let effective: V?
    let appDefault: V?
    let repoOverride: V?
}

struct ResolvedSettings: Codable {
    let inactivityDays: ResolvedSetting<Int>
    let mergeTarget: ResolvedSetting<String>
}

struct SettingsGetResult: Codable {
    let app: AppSettings
    let repoOverrides: [RepoOverride]
    let repoId: String?
    let resolved: ResolvedSettings
}

struct AttentionItem: Codable {
    let kind: AttentionKind
    let repoId, worktreeId, volumeId: String?
}

struct DaemonInfo: Codable { let version: String; let pid: Int; let startedAt: String; let uptimeSeconds: Int }
struct RegistryInfo: Codable { let state: RegistryState; let schemaVersion: Int }
struct StatusCounts: Codable { let repos, worktrees, managed, pending, missed, unmanaged, unknown: Int }
struct LauncherCoverage: Codable { let launcher: String; let coverage: Coverage }

// MARK: - Params and results

struct Empty: Codable {}
struct SettingsGetParams: Codable { let repoId: String? }
struct ReposListParams: Codable { let volumeId: String? }
struct ReposListResult: Codable { let repos: [Repo]; let volumes: [Volume] }
struct RepoIdParams: Codable { let repoId: String }
struct EnrollParams: Codable { let path: String }
struct EnrollResult: Codable { let repo: Repo; let alreadyEnrolled: Bool; let resolvedFrom: String? }
struct RepoResult: Codable { let repo: Repo }
struct ResumeResult: Codable { let repo: Repo; let reconcileStarted: Bool }
struct RepoRemoveResult: Codable { let repoId: String; let releasedWorktrees: Int }
struct WorktreesListParams: Codable { let repoId: String? }
struct WorktreesListResult: Codable { let worktrees: [Worktree] }
struct WorktreeIdParams: Codable { let worktreeId: String }
struct InspectResult: Codable { let worktree: Worktree; let details: WorktreeDetails }
struct WorktreeRemoveParams: Codable { let worktreeId: String; let dryRun: Bool? }
struct WorktreeRemoveResult: Codable { let dryRun: Bool; let preview: RemovalPreview; let result: RemovalResult? }
struct ForceRemoveParams: Codable { let worktreeId: String; let confirmPath: String }
struct ForceRemoveResult: Codable { let result: RemovalResult }
struct CandidatesParams: Codable { let repoId: String?; let groups: [CleanupGroup]? }
struct CandidatesResult: Codable { let generatedAt: String; let candidates: [CleanupCandidate]; let combinedEstimateBytes: Int }
struct CleanupRemoveParams: Codable { let worktreeIds: [String]; let dryRun: Bool? }
struct CleanupRemoveResult: Codable {
    let dryRun: Bool
    let removed, skipped, failed: [RemovalResult]
    let combinedEstimateBytes, measuredReclaimedBytes: Int
}
struct SettingsSetParams: Codable { let app: AppSettingsPatch?; let repoOverride: RepoOverridePatch? }
struct RepoOverridePatch: Codable { let repoId: String; let inactivityDays: Int?; let mergeTarget: String? }
struct StatusResult: Codable {
    let apiVersion: String
    let daemon: DaemonInfo
    let socketPath: String
    let registry: RegistryInfo
    let volumes: [Volume]
    let counts: StatusCounts
    let launchers: [LauncherCoverage]
    let attention: [AttentionItem]
}
struct SubscribeParams: Codable { let topics: [Topic] }
struct SubscribeResult: Codable { let subscriptionId: String; let topics: [Topic]; let seq: Int }

struct RepoChanged: Codable { let subscriptionId: String; let seq: Int; let change: Change; let repoId: String }
struct WorktreeChanged: Codable {
    let subscriptionId: String; let seq: Int; let change: Change
    let repoId, worktreeId: String
    let fields: [WorktreeField]
}
struct AttentionChanged: Codable { let subscriptionId: String; let seq: Int; let attention: [AttentionItem] }
struct SettingsChanged: Codable { let subscriptionId: String; let seq: Int; let scope: Scope; let repoId: String? }
struct Resync: Codable { let subscriptionId: String; let seq: Int; let reason: ResyncReason }

// MARK: - Test

final class GoldenDecodingTests: XCTestCase {
    typealias RoundTrip = @Sendable (Data) throws -> Data

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()
    static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        return e
    }()

    static func rt<T: Codable>(_ type: T.Type) -> RoundTrip {
        { data in try encoder.encode(try decoder.decode(T.self, from: data)) }
    }

    static func pair<P: Codable, R: Codable>(_ p: P.Type, _ r: R.Type) -> (request: RoundTrip, response: RoundTrip) {
        (rt(Request<P>.self), rt(Response<R>.self))
    }

    /// One typed decoder pair per method. Keys must equal x-methods in api/schema.json.
    static let methods: [String: (request: RoundTrip, response: RoundTrip)] = [
        "repos.list": pair(ReposListParams.self, ReposListResult.self),
        "repos.enroll": pair(EnrollParams.self, EnrollResult.self),
        "repos.pause": pair(RepoIdParams.self, RepoResult.self),
        "repos.resume": pair(RepoIdParams.self, ResumeResult.self),
        "repos.remove": pair(RepoIdParams.self, RepoRemoveResult.self),
        "worktrees.list": pair(WorktreesListParams.self, WorktreesListResult.self),
        "worktrees.inspect": pair(WorktreeIdParams.self, InspectResult.self),
        "worktrees.remove": pair(WorktreeRemoveParams.self, WorktreeRemoveResult.self),
        "worktrees.forceRemove": pair(ForceRemoveParams.self, ForceRemoveResult.self),
        "cleanup.candidates": pair(CandidatesParams.self, CandidatesResult.self),
        "cleanup.remove": pair(CleanupRemoveParams.self, CleanupRemoveResult.self),
        "settings.get": pair(SettingsGetParams.self, SettingsGetResult.self),
        "settings.set": pair(SettingsSetParams.self, SettingsView.self),
        "diagnostics.status": pair(Empty.self, StatusResult.self),
        "events.subscribe": pair(SubscribeParams.self, SubscribeResult.self),
    ]

    static let notifications: [String: RoundTrip] = [
        "events.repoChanged": rt(Notification<RepoChanged>.self),
        "events.worktreeChanged": rt(Notification<WorktreeChanged>.self),
        "events.attentionChanged": rt(Notification<AttentionChanged>.self),
        "events.settingsChanged": rt(Notification<SettingsChanged>.self),
        "events.resync": rt(Notification<Resync>.self),
    ]

    var root: URL {
        // app/Tests/TreepoolAPITests/<this file> -> repository root
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }
        return url
    }
    var goldenDir: URL { root.appendingPathComponent("api/golden") }

    func json(_ url: URL) throws -> Any {
        try JSONSerialization.jsonObject(with: Data(contentsOf: url), options: [.fragmentsAllowed])
    }

    /// Drop nulls so an explicit `null` equals an omitted optional.
    func stripNulls(_ value: Any) -> Any {
        if let dict = value as? [String: Any] {
            return dict.filter { !($0.value is NSNull) }.mapValues(stripNulls)
        }
        if let array = value as? [Any] { return array.map(stripNulls) }
        return value
    }

    /// `<method>.request|response|notification.json` or `<method>.error.<kind>.json`.
    func parse(_ file: String) -> (method: String, kind: String)? {
        guard file.hasSuffix(".json") else { return nil }
        let stem = String(file.dropLast(5))
        for kind in ["request", "response", "notification"] where stem.hasSuffix("." + kind) {
            return (String(stem.dropLast(kind.count + 1)), kind)
        }
        if let range = stem.range(of: ".error.") { return (String(stem[..<range.lowerBound]), "error") }
        // Variants: `<method>.request.<variant>.json` and `<method>.response.<variant>.json`.
        for kind in ["request", "response"] {
            if let range = stem.range(of: "." + kind + ".", options: .backwards) {
                return (String(stem[..<range.lowerBound]), kind)
            }
        }
        return nil
    }

    func testSchemaMethodsMatchTheTypedDecoders() throws {
        let schema = try json(root.appendingPathComponent("api/schema.json")) as! [String: Any]
        XCTAssertEqual(schema["x-version"] as? String, "treepool/0")
        XCTAssertEqual(Set((schema["x-methods"] as! [String: Any]).keys), Set(Self.methods.keys))
        XCTAssertEqual(Set((schema["x-notifications"] as! [String: Any]).keys), Set(Self.notifications.keys))
    }

    func testEveryGoldenFileDecodesAndRoundTrips() throws {
        let files = try FileManager.default.contentsOfDirectory(atPath: goldenDir.path).sorted()
        XCTAssertGreaterThan(files.count, 40)
        var seen = 0
        for file in files {
            guard let (method, kind) = parse(file) else { return XCTFail("unexpected golden file \(file)") }
            let url = goldenDir.appendingPathComponent(file)
            let data = try Data(contentsOf: url)
            let roundTrip: RoundTrip
            switch kind {
            case "request": roundTrip = try XCTUnwrap(Self.methods[method]?.request, "no decoder for \(file)")
            case "response": roundTrip = try XCTUnwrap(Self.methods[method]?.response, "no decoder for \(file)")
            case "notification": roundTrip = try XCTUnwrap(Self.notifications[method], "no decoder for \(file)")
            default: roundTrip = Self.rt(ErrorResponse.self)
            }
            let again = try roundTrip(data)
            let want = stripNulls(try json(url)) as! NSDictionary
            let got = stripNulls(try JSONSerialization.jsonObject(with: again)) as! NSDictionary
            XCTAssertEqual(got, want, "\(file) did not survive decode and encode")
            seen += 1
        }
        XCTAssertEqual(seen, files.count)
    }

    func testEveryMethodHasRequestResponseAndErrorGoldens() throws {
        let files = Set(try FileManager.default.contentsOfDirectory(atPath: goldenDir.path))
        for method in Self.methods.keys {
            XCTAssertTrue(files.contains("\(method).request.json"), method)
            XCTAssertTrue(files.contains("\(method).response.json"), method)
            XCTAssertTrue(files.contains { $0.hasPrefix("\(method).error.") }, "\(method) has no error golden")
        }
        for name in Self.notifications.keys {
            XCTAssertTrue(files.contains("\(name).notification.json"), name)
        }
    }

    func settingsGet(_ name: String) throws -> Response<SettingsGetResult> {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent(name))
        return try Self.decoder.decode(Response<SettingsGetResult>.self, from: data)
    }

    func testSettingsGetWithoutRepoIdHasNoOverride() throws {
        let request = try Self.decoder.decode(
            Request<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.json")))
        XCTAssertNil(request.params.repoId)
        let r = try settingsGet("settings.get.response.json").result
        XCTAssertNil(r.repoId)
        XCTAssertEqual(r.resolved.inactivityDays.effective, 30)
        XCTAssertEqual(r.resolved.inactivityDays.appDefault, 30)
        XCTAssertNil(r.resolved.inactivityDays.repoOverride)
        XCTAssertNil(r.resolved.mergeTarget.repoOverride)
    }

    func testSettingsGetForRepoWithOverrideCarriesEffectiveDefaultAndOverride() throws {
        let request = try Self.decoder.decode(
            Request<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.repo_override.json")))
        XCTAssertEqual(request.params.repoId, "repo_d4e5f6")
        let r = try settingsGet("settings.get.response.repo_override.json").result
        XCTAssertEqual(r.repoId, "repo_d4e5f6")
        XCTAssertEqual(r.resolved.inactivityDays.effective, 14)
        XCTAssertEqual(r.resolved.inactivityDays.appDefault, 30)
        XCTAssertEqual(r.resolved.inactivityDays.repoOverride, 14)
        XCTAssertEqual(r.resolved.mergeTarget.effective, "origin/develop")
        XCTAssertNil(r.resolved.mergeTarget.appDefault)
        XCTAssertEqual(r.resolved.mergeTarget.repoOverride, "origin/develop")
    }

    func testSettingsGetForRepoInheritingTheDefaultHasNullOverrides() throws {
        let r = try settingsGet("settings.get.response.repo_inherits.json").result
        XCTAssertEqual(r.repoId, "repo_a1b2c3")
        XCTAssertEqual(r.resolved.inactivityDays.effective, r.resolved.inactivityDays.appDefault)
        XCTAssertNil(r.resolved.inactivityDays.repoOverride)
        XCTAssertNil(r.resolved.mergeTarget.repoOverride)
        // The override must be an explicit null on the wire, not an omitted key.
        let doc = try json(goldenDir.appendingPathComponent("settings.get.response.repo_inherits.json")) as! [String: Any]
        let resolved = (doc["result"] as! [String: Any])["resolved"] as! [String: Any]
        for name in ["inactivity_days", "merge_target"] {
            let setting = resolved[name] as! [String: Any]
            XCTAssertTrue(setting["repo_override"] is NSNull, name)
        }
    }

    func testSettingsGetUnknownRepoIdIsTheTypedRepoNotFoundError() throws {
        let data = try Data(contentsOf: goldenDir.appendingPathComponent("settings.get.error.repo_not_found.json"))
        let e = try Self.decoder.decode(ErrorResponse.self, from: data)
        XCTAssertEqual(e.error.code, -32003)
        XCTAssertEqual(e.error.data.kind, "repo_not_found")
        XCTAssertEqual(e.error.data.details?.repoId, "repo_zzzzzz")
        XCTAssertEqual(e.error.data.details?.field, "repo_id")
        let request = try Self.decoder.decode(
            Request<SettingsGetParams>.self,
            from: Data(contentsOf: goldenDir.appendingPathComponent("settings.get.request.repo_not_found.json")))
        XCTAssertEqual(request.params.repoId, "repo_zzzzzz")
    }

    func testDecodingRejectsAnUnknownEnumValue() throws {
        let url = goldenDir.appendingPathComponent("repos.list.response.json")
        var doc = try json(url) as! [String: Any]
        var result = doc["result"] as! [String: Any]
        var repos = result["repos"] as! [[String: Any]]
        repos[0]["management"] = "sleeping"
        result["repos"] = repos
        doc["result"] = result
        let data = try JSONSerialization.data(withJSONObject: doc)
        XCTAssertThrowsError(try Self.methods["repos.list"]!.response(data))
    }
}
