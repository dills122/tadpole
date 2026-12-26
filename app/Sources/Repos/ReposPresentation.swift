import Foundation
import TadpoleClient
import TadpoleCore

/// What the All repositories view shows, derived from `repos.list` and the attention
/// list in `diagnostics.status`. Display only: it regroups and formats what the daemon
/// reported. It decides nothing about coverage, cleanup or space.
public struct ReposPresentation: Equatable, Sendable {
    public struct VolumeGroup: Equatable, Sendable, Identifiable {
        public let id: String
        /// Mount path, or "unknown volume" when a repo names a volume the daemon did not list.
        public let title: String
        public let online: Bool
        /// "182.4 GB free", "free space unknown" or "offline".
        public let freeSpace: String
        /// "not APFS" when the daemon says the volume is not APFS.
        public let note: String?
        /// An attention item names this volume.
        public let hasAttention: Bool
        public let rows: [RepoRow]
    }

    public struct RepoRow: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
        public let path: String
        public let management: Management
        /// "enabled" or "paused".
        public let managementLabel: String
        /// The daemon's availability, for the chip that says a repository moved or is offline.
        public let availability: Availability
        /// Set when the repo is not plainly available: "moved", "volume offline".
        public let availabilityNote: String?
        /// "5 worktrees, 2 covered".
        public let worktreesText: String
        public let worktreeCount: Int
        /// Non-zero pending, missed, unmanaged and unknown counts in the words of the table and its filter chips
        /// (design 4.4, issue #601): "1 checking", "1 not covered", "1 outside Tadpole", "1 unknown".
        public let coverageChips: [String]
        /// Non-zero cleanup counts, for example "1 ready to remove".
        public let cleanupChips: [String]
        public let hasMissed: Bool
        public let hasAttention: Bool
        /// Worktrees the daemon calls ready to remove (the popover's "Review cleanup (N ready)").
        public let readyToRemoveCount: Int

        /// What a confirmation names.
        public var ref: RepoRef { RepoRef(id: id, name: name, path: path, worktreeCount: worktreeCount) }
    }

    /// The group of repositories whose volume the list does not name. Its `online` says nothing.
    public static let unknownVolumeId = "unknown"

    public let groups: [VolumeGroup]
    /// Number of attention items the daemon reported, for the menu bar indicator.
    public let attentionCount: Int

    public var isEmpty: Bool { groups.isEmpty }

    /// Worktrees ready to remove across every repository, as the daemon counts them.
    public var readyToRemoveTotal: Int { groups.flatMap(\.rows).reduce(0) { $0 + $1.readyToRemoveCount } }

    public static let empty = ReposPresentation(groups: [], attentionCount: 0)

    public static func make(list: ReposListResult, attention allAttention: [AttentionItem]) -> ReposPresentation {
        // A kind this app has not heard of has no line on the Attention page, so it marks no row (ADR-1.2).
        let attention = allAttention.filter { !$0.kind.isUnrecognized }
        let attentionRepos = Set(attention.compactMap(\.repoId))
        let attentionVolumes = Set(attention.compactMap(\.volumeId))
        let rows = list.repos.map { row($0, hasAttention: attentionRepos.contains($0.id)) }

        var groups: [VolumeGroup] = []
        for volume in list.volumes {
            let mine = zip(list.repos, rows).filter { $0.0.volumeId == volume.id }.map(\.1)
            guard !mine.isEmpty else { continue }
            groups.append(VolumeGroup(
                id: volume.id, title: volume.mountPath, online: volume.online,
                freeSpace: freeSpace(volume), note: volume.apfs == false ? "not APFS" : nil,
                hasAttention: attentionVolumes.contains(volume.id), rows: mine))
        }
        let known = Set(list.volumes.map(\.id))
        let orphans = zip(list.repos, rows).filter { !known.contains($0.0.volumeId) }.map(\.1)
        if !orphans.isEmpty {
            groups.append(VolumeGroup(
                id: unknownVolumeId, title: "unknown volume", online: false,
                freeSpace: "free space unknown", note: nil, hasAttention: false, rows: orphans))
        }
        return ReposPresentation(groups: groups, attentionCount: attention.count)
    }

    private static func freeSpace(_ v: Volume) -> String {
        guard v.online else { return "offline" }
        guard let free = v.freeBytes else { return "free space unknown" }
        return "\(ByteFormat.string(free)) free"
    }

    private static func row(_ r: Repo, hasAttention: Bool) -> RepoRow {
        let c = r.counts
        var worktrees = plural(c.worktrees, "worktree")
        if c.worktrees > 0 { worktrees += ", \(c.managed) covered" }
        let coverage = [("checking", c.pending), ("not covered", c.missed), ("outside Tadpole", c.unmanaged), ("unknown", c.unknown)]
            .filter { $0.1 > 0 }.map { "\($0.1) \($0.0)" }
        let cleanup = [("ready to remove", c.readyToRemove), ("needs review", c.needsReview)]
            .filter { $0.1 > 0 }.map { "\($0.1) \($0.0)" }
        let note: String?
        switch r.availability {
        case .available: note = nil
        case .moved: note = "moved"
        case .volumeOffline: note = "volume offline"
        case .unknown: note = "availability unknown"
        }
        return RepoRow(
            id: r.id, name: r.displayName, path: r.primaryPath, management: r.management,
            managementLabel: r.management == .enabled ? "enabled" : "paused",
            availability: r.availability, availabilityNote: note, worktreesText: worktrees, worktreeCount: c.worktrees,
            coverageChips: coverage, cleanupChips: cleanup,
            hasMissed: c.missed > 0, hasAttention: hasAttention, readyToRemoveCount: c.readyToRemove)
    }

    private static func plural(_ n: Int, _ noun: String) -> String {
        "\(n) \(noun)\(n == 1 ? "" : "s")"
    }
}
