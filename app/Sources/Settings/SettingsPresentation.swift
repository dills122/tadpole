import Foundation
import TadpoleClient
import TadpoleRepos

/// Words for the service guidance. `tadpole service start` is the supported way to run
/// the service; the background program's own name is never shown to the person.
public enum ServiceGuidance {
    public static let start = "Run `tadpole service start` in a terminal to start the Tadpole service."
    public static let stop = "Run `tadpole service stop` to stop it."
}

/// One thing the person has to act on.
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
}

/// Everything the settings screen shows, as plain values. A pure function of what the
/// service reported and of the shim check; nothing here decides policy.
public struct SettingsPresentation: Equatable, Sendable {
    public struct VolumeRow: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
        public let freeText: String
        /// Whole decimal GB, the unit the field edits. Nil: no minimum set.
        public let minimumGB: Int?
        public let minimumText: String
        public let isBelowMinimum: Bool
    }

    /// Nil until the service has answered: no number of our own is shown in its place.
    public let inactivityDays: Int?
    public let inactivityText: String
    public let lowSpaceMode: LowSpaceMode
    public let lowSpaceText: String
    public let volumes: [VolumeRow]
    public let pausedRepos: [String]
    /// The same repositories with their ids, so a row can offer Resume.
    public let pausedRows: [PausedRow]
    public let startup: StartupRow
    public let pausedText: String
    public let shimText: String
    public let attention: [AttentionLine]

    public var attentionCount: Int { attention.count }
    public var isServiceDown: Bool { attention.contains { $0.source == .serviceDown } }

    public struct PausedRow: Equatable, Sendable, Identifiable {
        public let id: String
        public let name: String
    }

    /// "Start Tadpole at login": the toggle's state and the sentence under it.
    public struct StartupRow: Equatable, Sendable {
        public let isOn: Bool
        public let canChange: Bool
        public let text: String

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
        inactivityDays: nil, inactivityText: "", lowSpaceMode: .warn, lowSpaceText: "", volumes: [],
        pausedRepos: [], pausedRows: [], startup: .make(.unavailable("")), pausedText: "", shimText: "", attention: [])

    public static let bytesPerGB = 1_000_000_000

    public static func make(
        app: AppSettings?, overrides: [RepoOverride], status: StatusResult?, repos: [Repo], shim: ShimState,
        serviceDown: Bool, login: LoginItemState = .unavailable("Start at login is not available here.")
    ) -> SettingsPresentation {
        let days = app?.inactivityDays
        let mode = app?.lowSpace.mode ?? .warn
        let minimums = Dictionary(
            (app?.lowSpace.volumeMinimums ?? []).map { ($0.volumeId, $0.minimumFreeBytes) }, uniquingKeysWith: { a, _ in a })

        let volumes = (status?.volumes ?? []).map { v -> VolumeRow in
            let min = minimums[v.id]
            let free = v.online ? (v.freeBytes.map { ByteFormat.string($0) + " free" } ?? "free space not known") : "offline"
            let below = min.map { m in v.freeBytes.map { $0 < m } ?? false } ?? false
            return VolumeRow(
                id: v.id, name: v.mountPath, freeText: free,
                minimumGB: min.map { Int((Double($0) / Double(bytesPerGB)).rounded()) },
                minimumText: min.map { "Minimum free space: \(ByteFormat.string($0))" } ?? "No minimum set",
                isBelowMinimum: below)
        }

        let pausedRepos = repos.filter { $0.management == .paused }.sorted { $0.displayName < $1.displayName }
        let paused = pausedRepos.map(\.displayName)
        let overrides = overrides.filter { $0.inactivityDays != nil }.count
        let inactivityText: String = {
            guard let d = days else { return "" }
            return "A worktree with no activity for \(d) day\(d == 1 ? "" : "s") counts as idle."
                + (overrides > 0 ? " \(overrides) repositor\(overrides == 1 ? "y uses its" : "ies use their") own number." : "")
                + " Idle alone never makes a worktree ready to remove."
        }()

        return SettingsPresentation(
            inactivityDays: days,
            inactivityText: inactivityText,
            lowSpaceMode: mode,
            lowSpaceText: mode == .warn
                ? "Warn only: low free space shows a warning and nothing is blocked."
                : "Decline: below a volume's minimum, Tadpole declines new managed worktrees on it with a clear message. "
                    + "Running tasks and existing worktrees are untouched. A volume with no minimum set only warns.",
            volumes: volumes,
            pausedRepos: paused,
            pausedRows: pausedRepos.map { PausedRow(id: $0.id, name: $0.displayName) },
            startup: .make(login),
            pausedText: paused.isEmpty
                ? "No repository is paused."
                : "Paused: new worktrees in \(paused.joined(separator: ", ")) use plain Git. Resume them from the repository list.",
            shimText: shimText(shim),
            attention: attentionLines(status: status, repos: repos, shim: shim, serviceDown: serviceDown))
    }

    static func shimText(_ s: ShimState) -> String {
        switch s {
        case .first(let dir):
            return "The Tadpole shim is first on this app's PATH (\(dir))."
        case .notFirst(let dir, let first):
            return "A Tadpole shim is in \(dir), but \(first ?? "another git") comes first on this app's PATH."
        case .notFound:
            return "No Tadpole shim directory was found on this app's PATH."
        }
    }

    static let shimCaveat =
        "This app checks its own PATH. A terminal or an agent program can have a different one."

    static func attentionLines(
        status: StatusResult?, repos: [Repo], shim: ShimState, serviceDown: Bool
    ) -> [AttentionLine] {
        var out: [AttentionLine] = []
        if serviceDown {
            out.append(AttentionLine(
                id: "service", source: .serviceDown, title: "The Tadpole service is not running.",
                detail: "Worktrees are created with plain Git until it runs. " + ServiceGuidance.start))
        }
        let repoName = { (id: String?) -> String in
            repos.first { $0.id == id }?.displayName ?? id ?? "a repository"
        }
        let volName = { (id: String?) -> String in
            status?.volumes.first { $0.id == id }?.mountPath ?? id ?? "a volume"
        }
        for item in status?.attention ?? [] {
            let key = [item.kind.rawValue, item.repoId, item.worktreeId, item.volumeId].compactMap { $0 }.joined(separator: ":")
            let (title, detail): (String, String)
            switch item.kind {
            case .lowSpace:
                title = "Free space is low on \(volName(item.volumeId))."
                detail = "Remove worktrees you no longer need from the cleanup screen."
            case .volumeOffline:
                title = "\(volName(item.volumeId)) is offline."
                detail = "Reconnect it. Worktrees on it cannot be read until then."
            case .repoMoved:
                title = "\(repoName(item.repoId)) was moved."
                detail = "Move it back, or enroll its new location."
            case .missedCoverage:
                title = "A worktree in \(repoName(item.repoId)) was not created through Tadpole."
                detail = "Check that the Tadpole shim is first on PATH for the program that made it."
            case .daemonTrouble:
                title = "The Tadpole service reported a problem."
                detail = "If it keeps happening, stop and start it again. " + ServiceGuidance.stop
            }
            out.append(AttentionLine(id: key, source: .daemon(item.kind), title: title, detail: detail))
        }
        switch shim {
        case .first: break
        case .notFirst(let dir, let first):
            out.append(AttentionLine(
                id: "shim", source: .shim, title: "The Tadpole shim is not first on PATH.",
                detail: "\(first ?? "Another git") runs before the shim in \(dir), so new worktrees will not use Tadpole. "
                    + "Put \(dir) first on PATH. " + shimCaveat))
        case .notFound:
            out.append(AttentionLine(
                id: "shim", source: .shim, title: "No Tadpole shim was found on PATH.",
                detail: "Install it with `tadpole shim install --dir <dir>` and put that directory first on PATH. " + shimCaveat))
        }
        return out
    }
}
