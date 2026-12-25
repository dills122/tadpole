import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleUI

/// What a worktree's space column says. A worktree the daemon has not measured yet (the first look
/// is capped at one second, so a cold cache returns zeros) is "Measuring…", never `0 B` and never a
/// blank (issue #260; `WorktreesPresentation.isUnmeasured` is the rule, alpha gap 3).
public enum SpaceDisplay: Equatable, Sendable {
    case measured(privateBytes: Int, sharedBytes: Int, reclaimableBytes: Int, unmeasurableFiles: Int)
    /// All zeros and no files that could not be measured: not measured yet.
    case measuring
    /// All zeros and nothing more will come: some files could not be measured (the daemon looked and could
    /// not tell), or the app has stopped asking. Worded "Unknown", with the reason on hover.
    case notMeasured(files: Int)

    public static func make(_ s: WorktreeSpace, gaveUp: Bool = false) -> SpaceDisplay {
        if WorktreesPresentation.isUnmeasured(s) {
            return s.unmeasurable.files > 0 || gaveUp ? .notMeasured(files: s.unmeasurable.files) : .measuring
        }
        return .measured(
            privateBytes: s.privateBytes, sharedBytes: s.sharedBytes, reclaimableBytes: s.estimatedReclaimableBytes,
            unmeasurableFiles: s.unmeasurable.files)
    }

    public static let measuringWords = PlainWords.measuringWords

    /// The private size for the space column. Never blank, never "0 B" for a worktree not measured.
    public var cellText: String {
        switch self {
        case .measured(let p, _, _, _): return ByteFormat.string(p)
        case .measuring: return Self.measuringWords
        case .notMeasured: return "Unknown"
        }
    }

    /// The hover sentence of the size cell.
    public var help: String {
        switch self {
        case .measured(_, _, _, let unmeasurableFiles):
            return PlainWords.measuredHelp + PlainWords.unmeasuredFilesSentence(unmeasurableFiles)
        case .measuring: return "The Tadpole service is measuring this worktree."
        case .notMeasured(let files):
            return files > 0
                ? "\(files) file\(files == 1 ? "" : "s") could not be measured."
                : "The Tadpole service has not measured this worktree's size."
        }
    }

    /// The hover sentence of the Shared column.
    var sharedHelp: String {
        hover(measured: "Disk space this worktree shares with other worktrees. Removing it does not free files another one still uses.")
    }

    /// The hover sentence of the Reclaimable column.
    var reclaimableHelp: String {
        hover(measured: "The service's estimate of the space removing this worktree would free. Files other worktrees still share are not counted.")
    }

    /// `help`, with `words` about another number where there is one to speak of.
    private func hover(measured words: String) -> String {
        guard case .measured(_, _, _, let files) = self else { return help }
        return words + PlainWords.unmeasuredFilesSentence(files)
    }

    public var reclaimableText: String {
        switch self {
        case .measured(_, _, let r, _): return r > 0 ? ByteFormat.string(r) : "None"
        case .measuring: return Self.measuringWords
        case .notMeasured: return "Unknown"
        }
    }

    public var sharedText: String {
        switch self {
        case .measured(_, let s, _, _): return ByteFormat.string(s)
        case .measuring: return Self.measuringWords
        case .notMeasured: return "Unknown"
        }
    }

    /// Still waiting for the daemon's first measurement: the model asks again until it arrives.
    public var isMeasuring: Bool { self == .measuring }

    public var privateBytes: Int? {
        if case .measured(let p, _, _, _) = self { return p }
        return nil
    }

    public var reclaimableBytes: Int? {
        if case .measured(_, _, let r, _) = self { return r }
        return nil
    }
}

/// One row of the worktrees table: the daemon's facts for a worktree with the words and sort keys the
/// table needs. A pure function of one `Worktree`; no view and no model in it.
public struct WorktreeTableRow: Equatable, Identifiable, Sendable {
    public let id: String
    /// The branch, or for a detached HEAD the folder's name (issue #261: the row says which worktree it is).
    public private(set) var title: String
    /// The worktree's folder name, in bold in the Worktree column.
    public private(set) var folder: String
    /// "detached 4f2a91c" for a detached HEAD, otherwise nil.
    public let detachedNote: String?
    public let branch: String?
    public let path: String
    /// The path with the home directory as `~`, for display.
    public let shortPath: String
    public let head: String
    public let shortHead: String
    public let kind: WorktreeKind
    public let protections: [Protection]
    public let presence: Presence
    public let coverage: Coverage
    public let changes: ChangeState
    public let cleanup: CleanupGroup
    public let merge: MergeStatus
    public let activity: Activity
    public let lastActive: Date?
    public let space: SpaceDisplay
    /// The service's own words (`WorktreesPresentation.Detail`, unchanged): the inspector keeps them behind its Details line.
    public let details: [WorktreesPresentation.Detail]
    /// What the inspector shows first: the same facts in the words of the table and its chips (issue #598).
    public private(set) var inspectorLines: [WorktreesPresentation.Detail]

    /// The inspector uses the same tick as Last active and never makes a present-tense claim on stale data.
    func inspected(current: Bool, now: Date?) -> WorktreeTableRow {
        guard now != nil || (!current && activity.state == .active) else { return self }
        let value = InspectorWords.activity(activity, current: current, now: now)
        var copy = self
        copy.inspectorLines = inspectorLines.map {
            $0.label == "activity" ? .init(label: $0.label, value: value) : $0
        }
        return copy
    }

    /// The Branch column: the branch, or "detached 4f2a91c".
    public var branchText: String? { branch ?? detachedNote }

    /// What the Reclaimable column says: never a figure for the main checkout (#604).
    public var reclaimableCellText: String { isMainCheckout ? PlainWords.notRemovableWords : space.reclaimableText }

    /// Checkouts with no branch at one commit are titled by enough of their folders to tell them apart (#986).
    static func namingDetachedFolders(_ rows: [WorktreeTableRow]) -> [WorktreeTableRow] {
        let folders = DetachedFolders.endings(
            rows.filter { $0.branch == nil }.map { (id: $0.id, commit: $0.shortHead, path: $0.path) })
        guard !folders.isEmpty else { return rows }
        return rows.map { row in
            guard let folder = folders[row.id] else { return row }
            var named = row
            named.title = folder
            named.folder = folder
            return named
        }
    }

    public var isProtected: Bool { !protections.isEmpty }
    public var isMainCheckout: Bool { kind == .main }

    /// Why Remove is unavailable from here, or nil. The main checkout is never removable, and missing
    /// and offline folders cannot be removed (docs/design/app-ui.md 4.6.3); everything else goes to the
    /// review sheet, which decides.
    public var removeBlockedReason: String? {
        if isMainCheckout { return "This is the main checkout. It cannot be removed." }
        switch presence {
        case .missing: return "The folder is missing, so there is nothing to remove here."
        case .volumeOffline: return "The disk is offline. Reconnect it to remove this worktree."
        case .present, .unknown: return nil
        }
    }

    /// Dimmed in the table: the folder is not there or not reachable.
    public var isDimmed: Bool { presence == .missing || presence == .volumeOffline }

    /// What VoiceOver reads for the name cell: what only that cell says. The coverage, changes,
    /// cleanup and space columns read their own words.
    public var spokenName: String {
        var parts = [title]
        if let detachedNote { parts.append(detachedNote) }
        parts.append(kind == .main ? "primary" : "linked")
        if isProtected { parts.append("Protected") }
        if let presence = StatusMapping.presence(presence) { parts.append(presence.accessibilityLabel) }
        return parts.joined(separator: ", ")
    }

    /// Lower-cased text the search box matches: branch, folder name, path and short sha.
    public let searchText: String

    /// `measuringGivenUp`: the app has stopped asking for sizes, so an unmeasured one is "Unknown".
    public static func make(
        _ w: Worktree, home: String = NSHomeDirectory(), measuringGivenUp: Bool = false,
        presentation: WorktreesPresentation.Row? = nil
    ) -> WorktreeTableRow {
        let short = String(w.head.prefix(7))
        let folder = URL(fileURLWithPath: w.path).lastPathComponent
        let presentation = presentation ?? WorktreesPresentation.row(w)
        return WorktreeTableRow(
            id: w.id,
            title: w.branch ?? (folder.isEmpty ? w.path : folder),
            folder: folder.isEmpty ? w.path : folder,
            detachedNote: w.branch == nil ? "detached \(short)" : nil,
            branch: w.branch, path: w.path, shortPath: Self.shorten(w.path, home: home),
            head: w.head, shortHead: short, kind: w.kind, protections: w.protections, presence: w.presence,
            coverage: w.coverage, changes: w.localChanges.state, cleanup: w.cleanup.group, merge: w.merge,
            activity: w.activity, lastActive: Self.date(w.activity.lastObserved), space: .make(w.space, gaveUp: measuringGivenUp),
            details: presentation.details,
            inspectorLines: InspectorWords.lines(w, raw: presentation.details),
            searchText: [w.branch, w.branch ?? (folder.isEmpty ? w.path : folder), w.path, short]
                .compactMap { $0 }.joined(separator: "\n").lowercased())
    }

    /// `/Users/me/repos/x` as `~/repos/x`.
    static func shorten(_ path: String, home: String) -> String {
        guard !home.isEmpty, home != "/" else { return path }
        if path == home { return "~" }
        if path.hasPrefix(home + "/") { return "~" + path.dropFirst(home.count) }
        return path
    }

    static func date(_ iso: String?) -> Date? {
        iso.flatMap(PlainWords.date)
    }
}
