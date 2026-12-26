import Foundation
import TadpoleClient
import TadpoleCore

extension LowSpace {
    /// What the service enforces: a later entry for the same volume replaces an earlier one (`Policy::from_setting`).
    var minimumsByVolume: [String: Int] {
        Dictionary(volumeMinimums.map { ($0.volumeId, $0.minimumFreeBytes) }, uniquingKeysWith: { _, later in later })
    }
}

/// Words for the service guidance. `tadpole service start` is the supported way to run
/// the service; the background program's own name is never shown to the person.
public enum ServiceGuidance {
    /// The service can be down because nothing is installed yet, and then there is no program to run. Only the packaged
    /// app can install it, so the app is named: this copy may be a `swift run` one.
    public static let ifMissing = "If that file is not there, open Tadpole.app and choose File > Set Up Tadpole… to install it."
    public static let start = "Run `~/.tadpole/bin/tadpole service start` in a terminal to start the Tadpole service. " + ifMissing
    public static let stop = "Run `~/.tadpole/bin/tadpole service stop` to stop the service."
}

/// A button on an attention line: a next step that already exists in the app or the shell.
public enum AttentionAction: Equatable, Sendable {
    /// Opens the repository's worktrees with the "Not covered" filter on.
    case showWorktrees(repoId: String)
    case openLaunchers
    case openCleanup
    /// Copies `text` to the clipboard.
    case copy(title: String, text: String)

    public var title: String {
        switch self {
        case .showWorktrees: return "Show worktrees"
        case .openLaunchers: return "Launchers"
        case .openCleanup: return "Open Cleanup"
        case .copy(let title, _): return title
        }
    }
}

/// One thing the person has to act on. Items of the same kind in the same repository are one line
/// (docs/design/app-ui.md 4.6.7), so seven worktrees made without Tadpole are one situation.
public struct AttentionLine: Equatable, Sendable, Identifiable {
    public enum Source: Equatable, Sendable {
        case serviceDown
        case shim
        case daemon(AttentionKind)
    }
    public let id: String
    public let source: Source
    public let title: String
    public let detail: String
    /// A caveat under the detail, in smaller words.
    public let note: String?
    public let actions: [AttentionAction]

    init(id: String, source: Source, title: String, detail: String, note: String? = nil, actions: [AttentionAction] = []) {
        self.id = id
        self.source = source
        self.title = title
        self.detail = detail
        self.note = note
        self.actions = actions
    }
}

/// Launchers can show the local check before Settings has opened, even without a service answer.
package struct LauncherShimInfo: Sendable {
    package let summary: String?
    package let marker: String?
    package let detail: String
    package let copyPath: AttentionAction?

    package static func read(using probe: ShimProbe) async -> Self {
        await BlockingWork.run { Self(probe.check()) }
    }

    private init(_ state: ShimState) {
        let line = SettingsPresentation.shimSummary(state)
        let warns = SettingsPresentation.shimNeedsLook(state)
        summary = warns ? nil : line
        marker = warns ? line : nil
        detail = SettingsPresentation.shimText(state)
        if case .notFirst(let dir, _) = state {
            copyPath = SettingsPresentation.shimPathAction(dir)
        } else {
            copyPath = nil
        }
    }
}

/// Everything the settings screen shows, as plain values. A pure function of what the
/// service reported and of the shim check; nothing here decides policy.
public struct SettingsPresentation: Equatable, Sendable {
    public struct VolumeRow: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
        public let freeText: String
        /// Whole decimal GB, the unit the field edits. Nil: no minimum set, or one set from the command line that is not a
        /// whole number of GB (`minimumFieldText` has it exactly).
        public let minimumGB: Int?
        /// The saved minimum in GB as the field shows it ("20", "1.6"). Nil: no minimum set.
        public let minimumFieldText: String?
        public let minimumText: String
        public let isBelowMinimum: Bool
        public var hasMinimum: Bool { minimumFieldText != nil }
        public var setMinimumLabel: String { "Set minimum free space for \(name)" }
        public var clearMinimumLabel: String { "Clear minimum for \(name)" }
    }

    /// Nil until the service has answered: no number of our own is shown in its place.
    public let inactivityDays: Int?
    public let inactivityText: String
    /// "1 repository uses its own number.", the part of `inactivityText` about per-repository numbers; nil when none.
    public let overridesLine: String?
    public let lowSpaceMode: LowSpaceMode
    public let lowSpaceText: String
    public let volumes: [VolumeRow]
    public let pausedRepos: [String]
    /// The same repositories with their ids, so a row can offer Resume.
    public let pausedRows: [PausedRow]
    public let startup: StartupRow
    public let pausedText: String
    public let shimText: String
    /// The Git shim's folded line: where it is, in a few words ("Installed in ~/.tadpole/shimbin").
    public let shimSummary: String
    /// The shim is not first on PATH, or not installed: the folded line carries a marker (owner decision 2026-12-15).
    public let shimNeedsLook: Bool
    public let attention: [AttentionLine]

    public var attentionCount: Int { attention.count }
    public var isServiceDown: Bool { attention.contains { $0.source == .serviceDown } }

    /// How much is known about which repositories are paused (#976). "None" is said only when the service answered.
    public enum PausedKnowledge: Equatable, Sendable { case loading, notKnown, known }
    public let pausedKnowledge: PausedKnowledge

    public struct PausedRow: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
    }

    /// "Start Tadpole at login": the toggle's state and the sentence under it.
    public struct StartupRow: Equatable, Sendable {
        public let isOn: Bool
        public let canChange: Bool
        public let text: String

        /// The one line under the switch (owner decision 2026-12-15); `text`, word for word, is behind its "?".
        public var shortText: String {
            guard canChange else { return text }
            return isOn ? "Opens when you log in." : "Does not open when you log in."
        }

        static func make(_ s: LoginItemState) -> StartupRow {
            switch s {
            case .on:
                return StartupRow(isOn: true, canChange: true, text: "Tadpole opens when you log in. Turn this off to remove the login item.")
            case .off:
                return StartupRow(
                    isOn: false, canChange: true,
                    text: "Tadpole does not open when you log in. Turn this on to add a login item; it takes effect at your next login.")
            case .unavailable(let why):
                return StartupRow(isOn: false, canChange: false, text: why)
            }
        }
    }

    /// The state before anything has loaded.
    public static let empty = SettingsPresentation(
        inactivityDays: nil, inactivityText: "", overridesLine: nil, lowSpaceMode: .warn, lowSpaceText: "", volumes: [],
        pausedRepos: [], pausedRows: [], startup: .make(.unavailable("")), pausedText: "", shimText: "", shimSummary: "",
        shimNeedsLook: false, attention: [], pausedKnowledge: .loading)

    public static let bytesPerGB = 1_000_000_000

    /// Decimal GB to 0.001 GB, without trailing zeros: 20_000_000_000 is "20", 1_600_000_000 is "1.6".
    static func gigabytesText(_ bytes: Int) -> String {
        let text = String(format: "%.3f", Double(bytes) / Double(bytesPerGB))
        return String(text.reversed().drop { $0 == "0" }.drop { $0 == "." }.reversed())
    }

    /// What is true today (issue #371): the minimum raises a warning on the Attention screen and nothing stops a new
    /// worktree. A stored "decline" is kept for later and says so; the screen offers no way to choose it.
    static func lowSpaceText(_ mode: LowSpaceMode) -> String {
        let truth = "Tadpole shows a warning on the Attention screen when a volume is below the minimum; "
            + "it does not stop new worktrees yet."
        return mode == .warn ? truth
            : truth + " Your saved choice, \"decline new worktrees\", is kept for later and has no effect yet."
    }

    public static func make(
        app: AppSettings?, overrides: [RepoOverride], status: StatusResult?, repos listed: [Repo]?, shim: ShimState,
        serviceDown: Bool, login: LoginItemState = .unavailable("Start at login is not available here.")
    ) -> SettingsPresentation {
        // Nil: no read of the list has succeeded.
        let repos = listed ?? []
        let days = app?.inactivityDays
        let mode = app?.lowSpace.mode ?? .warn
        let minimums = app?.lowSpace.minimumsByVolume ?? [:]

        let volumes = (status?.volumes ?? []).map { v -> VolumeRow in
            let min = minimums[v.id]
            let free = v.online ? (v.freeBytes.map { ByteFormat.string($0) + " free" } ?? "free space not known") : "offline"
            let below = min.map { m in v.freeBytes.map { $0 < m } ?? false } ?? false
            return VolumeRow(
                id: v.id, name: v.mountPath, freeText: free,
                minimumGB: min.flatMap { $0 % bytesPerGB == 0 ? $0 / bytesPerGB : nil },
                minimumFieldText: min.map(gigabytesText),
                minimumText: min.map { "Minimum free space: \(ByteFormat.string($0))" } ?? "No minimum set",
                isBelowMinimum: below)
        }

        let pausedRepos = repos.filter { $0.management == .paused }.sorted { $0.displayName < $1.displayName }
        let paused = pausedRepos.map(\.displayName)
        let overrides = overrides.filter { $0.inactivityDays != nil }.count
        let overridesLine = overrides > 0 ? "\(overrides) repositor\(overrides == 1 ? "y uses its" : "ies use their") own number." : nil
        let inactivityText: String = {
            guard let d = days else { return "" }
            return "A worktree with no activity for \(d) day\(d == 1 ? "" : "s") counts as idle."
                + (overridesLine.map { " " + $0 } ?? "")
                + " " + idleNeverRemoves
        }()

        return SettingsPresentation(
            inactivityDays: days,
            inactivityText: inactivityText,
            overridesLine: days == nil ? nil : overridesLine,
            lowSpaceMode: mode,
            lowSpaceText: lowSpaceText(mode),
            volumes: volumes,
            pausedRepos: paused,
            pausedRows: pausedRepos.map { PausedRow(id: $0.id, name: $0.displayName) },
            startup: .make(login),
            pausedText: listed == nil
                ? "Which repositories are paused is not known until the Tadpole service answers."
                : paused.isEmpty
                    ? "No repository is paused."
                    : "Paused: new worktrees in \(paused.joined(separator: ", ")) use plain Git. Resume them from the repository list.",
            shimText: shimText(shim),
            shimSummary: shimSummary(shim),
            shimNeedsLook: shimNeedsLook(shim),
            attention: attentionLines(status: status, repos: repos, shim: shim, serviceDown: serviceDown),
            pausedKnowledge: listed == nil ? .notKnown : .known)
    }

    /// The days the service accepts for "idle after" (`MAX_INACTIVITY_DAYS` in `crates/core/src/classify/activity.rs`).
    /// A stepper with a lower top would rewrite a saved larger number on the first click.
    static let inactivityDaysRange = 1...10_000

    static func shimText(_ s: ShimState) -> String {
        switch s {
        case .first(let dir):
            return "The Tadpole shim is first on this app's PATH (\(dir)). " + shimCaveat
        case .notFirst(let dir, let first):
            return "A Tadpole shim is in \(dir), but \(first ?? "another git") comes first on this app's PATH. " + shimCaveat
        case .installed(let dir):
            return "The Tadpole shim is installed in \(dir). Whether a program uses it depends on that program's own PATH; the Launchers list shows which ones did."
        case .notFound:
            return "No Tadpole shim is installed, and none is on this app's PATH. " + shimCaveat
        }
    }

    static func shimSummary(_ s: ShimState) -> String {
        switch s {
        case .first: return "First on this app's PATH"
        case .notFirst: return "Not first on this app's PATH"
        case .installed(let dir): return "Installed in \((dir as NSString).abbreviatingWithTildeInPath)"
        case .notFound: return "Not installed"
        }
    }

    static func shimNeedsLook(_ s: ShimState) -> Bool {
        switch s {
        case .first, .installed: return false
        case .notFirst, .notFound: return true
        }
    }

    /// The sentence that stays in sight under the idle-days stepper (owner decision 2026-12-15); `inactivityText`, word
    /// for word, is under "Cleanup details".
    public static let idleNeverRemoves = "Idle alone never makes a worktree ready to remove."

    static let shimCaveat =
        "This app checks its own PATH. A terminal or an agent program can have a different one."

    static func shimPathAction(_ dir: String) -> AttentionAction {
        // Keep the detected directory literal, including any embedded single quotes.
        let literal = dir.replacingOccurrences(of: "'", with: "'\\''")
        return .copy(title: "Copy the PATH line", text: "export PATH='\(literal)':\"$PATH\"")
    }

    static func missedDetail(count: Int) -> String {
        let tail = "If new worktrees keep showing up here, check that the Tadpole shim is first on PATH for the program that makes them."
        return count == 1
            ? "It works normally. It has its own full copy of the files, so it does not save disk space. Nothing is changed or moved in it. " + tail
            : "They work normally. Each has its own full copy of the files, so they do not save disk space. Nothing is changed or moved in them. " + tail
    }

    static func attentionLines(
        status: StatusResult?, repos: [Repo], shim: ShimState, serviceDown: Bool
    ) -> [AttentionLine] {
        var out: [AttentionLine] = []
        if serviceDown {
            out.append(AttentionLine(
                id: "service", source: .serviceDown, title: "The Tadpole service is not running",
                detail: "Worktrees are created with plain Git until it runs. " + ServiceGuidance.start))
        }
        let repoName = { (id: String?) -> String in
            repos.first { $0.id == id }?.displayName ?? id ?? "a repository"
        }
        let volName = { (id: String?) -> String in
            status?.volumes.first { $0.id == id }?.mountPath ?? id ?? "a volume"
        }
        // Missed coverage is one line per repository, at the place of its first item.
        var missedByRepo: [String: Int] = [:]
        for item in status?.attention ?? [] where item.kind == .missedCoverage {
            missedByRepo[item.repoId ?? "", default: 0] += 1
        }
        var missedDone: Set<String> = []
        var seen: Set<String> = []
        for item in status?.attention ?? [] {
            let key = item.groupKey
            // One line per group, the same groups the sidebar badge counts. Missed coverage has its own folding below.
            if item.kind != .missedCoverage, !item.kind.isUnrecognized, !seen.insert(key).inserted { continue }
            let (title, detail): (String, String)
            var actions: [AttentionAction] = []
            switch item.kind {
            case .lowSpace:
                title = "Free space is low on \(volName(item.volumeId))"
                detail = "Remove worktrees you no longer need from the cleanup screen."
                actions = [.openCleanup]
            case .volumeOffline:
                title = "\(volName(item.volumeId)) is offline"
                detail = "Reconnect it. Worktrees on it cannot be read until then."
            case .repoMoved:
                title = "\(repoName(item.repoId)) was moved"
                detail = "Move it back, or enroll its new location."
            case .missedCoverage:
                let repo = item.repoId ?? ""
                guard missedDone.insert(repo).inserted, let n = missedByRepo[repo] else { continue }
                let what = n == 1 ? "1 worktree" : "\(n) worktrees"
                let where_ = item.repoId == nil ? "" : " in \(repoName(item.repoId))"
                out.append(AttentionLine(
                    id: "missed_coverage:\(repo)", source: .daemon(.missedCoverage),
                    title: "\(what)\(where_) \(n == 1 ? "was" : "were") made without Tadpole",
                    detail: missedDetail(count: n),
                    actions: (item.repoId.map { [AttentionAction.showWorktrees(repoId: $0)] } ?? []) + [.openLaunchers]))
                continue
            case .daemonTrouble:
                title = "The Tadpole service reported a problem"
                detail = "If it keeps happening, stop and start it again. " + ServiceGuidance.stop
            case .unrecognized:
                // A kind this app has not heard of (ADR-1.2): kept in the status, no words for it yet.
                continue
            }
            out.append(AttentionLine(id: key, source: .daemon(item.kind), title: title, detail: detail, actions: actions))
        }
        switch shim {
        case .first, .installed: break
        case .notFirst(let dir, let first):
            out.append(AttentionLine(
                id: "shim", source: .shim, title: "The Tadpole shim is not first on PATH",
                detail: "\(first ?? "Another git") runs before the shim in \(dir), so new worktrees will not use Tadpole.",
                note: shimCaveat,
                actions: [shimPathAction(dir)]))
        case .notFound:
            out.append(AttentionLine(
                id: "shim", source: .shim, title: "No Tadpole shim is installed",
                detail: "Nothing was found in ~/.tadpole/shimbin or on this app's PATH. "
                    + "Open Tadpole.app and choose File > Set Up Tadpole… to install it.",
                note: shimCaveat))
        }
        return out
    }
}
