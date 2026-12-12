import Foundation
import TadpoleClient
import TadpoleRepos
import TadpoleUI

/// What the summary popover shows (docs/design/app-ui.md 4.6.1), as plain values. A pure function
/// of what the daemon reported and the screen's height; no view and no model in it, so the grouped
/// attention lines, the row cap and the empty and service-down variants are tested without UI.
public struct PopoverSummary: Equatable, Sendable {
    public struct AttentionCard: Equatable, Sendable {
        /// One line per kind of attention item, at most three.
        public let lines: [String]
        /// The reassurance, only when worktrees were made without Tadpole.
        public let note: String?

        /// The line the note explains, so it is drawn under that line and not under the whole card
        /// (the note is about copies, not about low space or a moved repository). The missed line is
        /// always first, by the fixed order of `attentionCard`.
        public var noteFollowsLine: Int? { note == nil ? nil : 0 }
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
        /// "14 worktrees".
        public let worktreesText: String
        /// The one fact about the repository that needs a look, or nil.
        public let chip: StatusDescriptor?
        /// The second line, always shown in full: "14 worktrees · 182.4 GB free".
        public let facts: String
        /// The second line with the disk added, drawn only when it fits in full:
        /// "14 worktrees · 182.4 GB free on /System/Volumes/Data".
        public let factsWithDisk: String

        /// The hover text: the full name and every fact, the disk included.
        public var tooltip: String { "\(name)\n\(factsWithDisk)" }

        /// What VoiceOver reads after the name: the chip first (what needs a look), then every fact,
        /// the disk included even when the line had no room for it.
        public var accessibilityValue: String {
            ([chip?.accessibilityLabel] + factsWithDisk.components(separatedBy: " · ").map(Optional.some))
                .compactMap { $0 }.joined(separator: ", ")
        }
    }

    public enum Body: Equatable, Sendable {
        /// The service has not answered: nothing is shown until it does.
        case serviceDown
        /// The repository list has not loaded yet.
        case loading
        /// The load failed and there is no older list.
        case failed(String)
        case empty
        case rows(shown: [Row], more: Int)
    }

    /// "Running" while the service answers, otherwise nil (the banner explains).
    public let serviceState: String?
    public let attention: AttentionCard?
    public let body: Body
    /// Worktrees ready to remove, across repositories.
    public let readyCount: Int
    /// A refresh that failed while an older list is still shown.
    public let refreshError: String?

    public static let maxAttentionLines = 3
    public static let missedNote = "They work, but each is a full copy."
    public static let serviceDownNote = "Showing nothing until the service answers."

    public var reviewCleanupTitle: String {
        readyCount > 0 ? "Review cleanup (\(readyCount) ready)" : "Review cleanup"
    }

    public static func make(
        connected: Bool, status: StatusResult?, repos: ReposPresentation, hasLoaded: Bool, loadError: String?,
        usableScreenHeight: CGFloat = .infinity, repositoryLimit: Int? = nil
    ) -> PopoverSummary {
        let card = connected ? attentionCard(status?.attention ?? [], repos: repos, volumes: status?.volumes ?? []) : nil
        guard connected else {
            return PopoverSummary(serviceState: nil, attention: nil, body: .serviceDown, readyCount: 0, refreshError: nil)
        }
        let body: Body
        var refreshError: String?
        if !hasLoaded {
            body = loadError.map(Body.failed) ?? .loading
        } else if repos.isEmpty {
            body = .empty
            refreshError = loadError
        } else {
            let all = rows(repos)
            let cut = PopoverLayout.rows(
                total: all.count, cardHeight: PopoverLayout.cardHeight(lines: card?.lines ?? []),
                usableScreenHeight: usableScreenHeight)
            let count = min(all.count, max(0, repositoryLimit ?? cut.shown))
            body = .rows(shown: Array(all.prefix(count)), more: all.count - count)
            refreshError = loadError
        }
        return PopoverSummary(
            serviceState: "Running", attention: card, body: body, readyCount: repos.readyToRemoveTotal,
            refreshError: refreshError)
    }

    /// The view fits real rows at its current width, keeping the omitted count in the More row.
    func repositoryPrefix(_ count: Int) -> PopoverSummary {
        guard case .rows(let shown, let more) = body else { return self }
        let prefix = Array(shown.prefix(max(0, count)))
        return PopoverSummary(serviceState: serviceState, attention: attention,
                              body: .rows(shown: prefix, more: more + shown.count - prefix.count),
                              readyCount: readyCount, refreshError: refreshError)
    }

    // MARK: Rows

    static func rows(_ repos: ReposPresentation) -> [Row] {
        repos.groups.flatMap { group in
            group.rows.map { row in
                let worktrees = row.worktreeCount == 1 ? "1 worktree" : "\(row.worktreeCount) worktrees"
                return Row(
                    id: row.id, name: row.name, worktreesText: worktrees,
                    chip: chip(for: row),
                    facts: "\(worktrees) · \(group.online ? group.freeSpace : "disk offline")",
                    factsWithDisk: group.online
                        ? "\(worktrees) · \(group.freeSpace) on \(group.title)"
                        : "\(worktrees) · \(group.title) is offline")
            }
        }
    }

    /// Moved, offline or paused first (they stop work); otherwise "Not covered" when something was
    /// made without Tadpole. Healthy and neutral states show nothing (4.4).
    static func chip(for row: ReposPresentation.RepoRow) -> StatusDescriptor? {
        if let first = StatusMapping.repository(management: row.management, availability: row.availability).first {
            return first
        }
        return row.hasMissed ? StatusMapping.coverage(.missed) : nil
    }

    // MARK: Attention

    /// One line per kind, in a fixed order, at most three. A line says how many things and where;
    /// the words for the missed-coverage line are the approved ones (docs/design/app-ui.md 4.6.7).
    static func attentionCard(_ items: [AttentionItem], repos: ReposPresentation, volumes: [Volume]) -> AttentionCard? {
        guard !items.isEmpty else { return nil }
        let repoNames = Dictionary(
            repos.groups.flatMap(\.rows).map { ($0.id, $0.name) }, uniquingKeysWith: { a, _ in a })
        let volumeNames = Dictionary(volumes.map { ($0.id, $0.mountPath) }, uniquingKeysWith: { a, _ in a })
        var lines: [String] = []
        for kind in [AttentionKind.missedCoverage, .lowSpace, .volumeOffline, .repoMoved, .daemonTrouble] {
            let mine = items.filter { $0.kind == kind }
            guard !mine.isEmpty else { continue }
            lines.append(line(kind, mine, repoNames: repoNames, volumeNames: volumeNames))
        }
        // Only kinds this app has not heard of (ADR-1.2): no line to show, so no card.
        guard !lines.isEmpty else { return nil }
        let missed = items.contains { $0.kind == .missedCoverage }
        return AttentionCard(lines: Array(lines.prefix(maxAttentionLines)), note: missed ? missedNote : nil)
    }

    private static func plural(_ n: Int, _ one: String, _ many: String) -> String { n == 1 ? "1 \(one)" : "\(n) \(many)" }

    private static func line(_ kind: AttentionKind, _ items: [AttentionItem], repoNames: [String: String],
                             volumeNames: [String: String]) -> String {
        let repos = Set(items.compactMap(\.repoId))
        let volumes = Set(items.compactMap(\.volumeId))
        let repoName = { (id: String) in repoNames[id] ?? "a repository" }
        let volName = { (id: String) in volumeNames[id] ?? "a volume" }
        switch kind {
        case .missedCoverage:
            let n = items.count
            let verb = n == 1 ? "was" : "were"
            if repos.count == 1, let r = repos.first {
                return "\(plural(n, "worktree", "worktrees")) in \(repoName(r)) \(verb) made without Tadpole"
            }
            return "\(plural(n, "worktree", "worktrees")) \(verb) made without Tadpole"
        case .lowSpace:
            if volumes.count == 1, let v = volumes.first { return "Free space is low on \(volName(v))" }
            return "Free space is low on \(volumes.count) disks"
        case .volumeOffline:
            if volumes.count == 1, let v = volumes.first { return "\(volName(v)) is offline" }
            return "\(volumes.count) disks are offline"
        case .repoMoved:
            if repos.count == 1, let r = repos.first { return "\(repoName(r)) was moved" }
            return "\(repos.count) repositories were moved"
        case .daemonTrouble:
            return "The Tadpole service reported a problem"
        case .unrecognized:
            return ""  // never asked: the loop above lists the kinds this app knows (ADR-1.2)
        }
    }
}
