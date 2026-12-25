import Foundation
import Observation
import TadpoleClient

/// The words of the worktree and cleanup tables, in plain language (owner feedback 2026-12-08, issue
/// #330). Pure. Each fact gives its text for the cell and a sentence for the hover: "Unknown" always
/// says why there, and a size is "Measuring…" only while the app is actually still waiting for one.
public enum PlainWords {
    public static func folderName(_ path: String) -> String {
        let name = URL(fileURLWithPath: path).lastPathComponent
        return name.isEmpty ? path : name
    }

    // MARK: Cleanup reasons

    /// A cleanup reason as the Cleanup and Worktrees screens list it. One copy, so the two never differ.
    /// `mergeTarget` is the service's full name for the branch the worktree was checked against ("origin/main"),
    /// the same text the Worktrees screen shows. Without one the label says only "not confirmed".
    public static func cleanupReason(_ r: CleanupReason, mergeTarget: String? = nil) -> String {
        switch r {
        case .recentlyActive: return "recently active"
        case .idleBeyondThreshold: return "idle beyond threshold"
        case .integrationConfirmed: return "integration confirmed"
        case .integrationUnconfirmed:
            return mergeTarget.map { "integration not confirmed against \($0)" } ?? "integration not confirmed"
        case .integrationUnknown: return "integration unknown"
        case .localData: return "local data"
        case .commitsAtRisk: return "commits at risk"
        case .activityUnknown: return "activity unknown"
        case .busy: return "busy"
        case .unavailable: return "unavailable"
        case .newBranchAtOldCommit: return "new branch at an old commit"
        case .protected: return "protected"
        }
    }

    // MARK: Last active

    public struct LastActive: Equatable, Sendable {
        public let text: String
        public let help: String
        /// When the service last saw it in use, for sorting. Nil when it gave no date.
        public let date: Date?
    }

    /// "3 days ago". A time a little in the future (clocks differ) is "Just now".
    /// "Yesterday" is the calendar day before today (issue #744 D15): 36 hours ago on the day before yesterday is
    /// "2 days ago". `calendar` is the person's; tests pass a fixed one.
    public static func relativeAge(from date: Date, now: Date = Date(), calendar: Calendar = .current) -> String {
        let s = max(0, now.timeIntervalSince(date))
        let minutes = Int(s / 60), hours = Int(s / 3600), days = Int(s / 86_400)
        func unit(_ n: Int, _ one: String) -> String { n == 1 ? "1 \(one) ago" : "\(n) \(one)s ago" }
        if s < 60 { return "Just now" }
        if hours < 1 { return unit(minutes, "minute") }
        // A local day may last 23 or 25 hours. Near "Yesterday", compare calendar days
        // so that a long day never counts as two and a short one still counts as one.
        if (23..<49).contains(hours) {
            let calendarDays = calendar.dateComponents(
                [.day], from: calendar.startOfDay(for: date), to: calendar.startOfDay(for: now)).day
            if calendarDays == 0 { return unit(hours, "hour") }
            if calendarDays == 1 { return "Yesterday" }
            // Beyond yesterday keep the elapsed-day rule, with a floor of two. Three
            // midnights can pass in 48½ hours, before three whole days have elapsed.
            if let calendarDays, calendarDays > 1 { return "2 days ago" }
        }
        if days < 1 { return unit(hours, "hour") }
        if days < 60 { return "\(days) days ago" }
        if days < 365 { return unit(days / 30, "month") }
        return unit(days / 365, "year")
    }

    /// `now` is the time the cell is drawn at; a view that ticks passes its tick (issue #526 F7). `current` is
    /// false for a list that may be out of date (kept from the last time, or a refresh failed): then "Active now",
    /// a present-tense claim, becomes what Tadpole saw when it last looked (checklist 4.3).
    ///
    /// The service says `active` for two different things: a program is using the worktree now (no `inactiveDays`), or
    /// it was last used within the inactivity period (`inactiveDays` is the age). Only the first is "Active now"; the
    /// second shows its real age like an idle one (issue #740, checklist 4.3).
    public static func lastActive(_ a: Activity, now: Date = Date(), current: Bool = true) -> LastActive {
        if a.state == .active, !a.isWithinThreshold {
            guard current else {
                return LastActive(
                    text: "Active at last look",
                    help: "Tadpole saw activity in this worktree when it last looked. This list may be out of date.",
                    date: a.lastObserved.flatMap(date))
            }
            return LastActive(text: "Active now", help: "Tadpole sees recent activity in this worktree.", date: a.lastObserved.flatMap(date))
        }
        if let observed = a.lastObserved, let d = date(observed) {
            return LastActive(text: relativeAge(from: d, now: now), help: "Last seen in use \(utc(d)).", date: d)
        }
        if let days = a.inactiveDays {
            return LastActive(
                text: days == 0 ? "Today" : days == 1 ? "Yesterday" : "\(days) days ago",
                help: "Counted by Tadpole from its last look at this worktree.", date: nil)
        }
        return LastActive(text: "Unknown", help: "Tadpole could not tell when this worktree was last used.", date: nil)
    }

    // MARK: Size

    public struct Size: Equatable, Sendable {
        public let text: String
        public let help: String
        /// The worktree's own bytes, for sorting. Nil when unknown or still being measured.
        public let bytes: Int?
    }

    /// The one word for space the service has not measured yet (issue #260): the Worktrees table, the inspector,
    /// the Space screen and Cleanup all say exactly this, never `0 B` and never a blank.
    /// What the Reclaimable column says for the main checkout. Tadpole never removes it, so a figure there, even
    /// "about 0 B", would read as a measured estimate of something that can be freed (issue #604).
    public static let notRemovableWords = "Not removable"

    /// Under the storage numbers. The owner's decision of 2026-12-08 on issue #210: the real-snapshot check has not
    /// run, so "freed" is not promised.
    public static let snapshotCaveat =
        "On a Mac with Time Machine local snapshots, the space actually freed by a removal can be lower than these numbers."

    public static let measuringWords = "Measuring…"

    /// All three numbers zero: the service has not measured this worktree (it is not "0 B").
    public static func isUnmeasured(_ s: WorktreeSpace) -> Bool {
        s.sharedBytes == 0 && s.privateBytes == 0 && s.estimatedReclaimableBytes == 0
    }

    public static let measuredHelp = "Disk space used by only this worktree. Files shared with other worktrees are not counted here."

    /// Said beside a measured size when some files could not be measured: the figure leaves them out (issue #743 D21,
    /// checklist 4.3). Empty when every file was measured.
    public static func unmeasuredFilesSentence(_ files: Int) -> String {
        files > 0 ? " \(files) file\(files == 1 ? "" : "s") could not be measured and \(files == 1 ? "is" : "are") not counted, so the real size may be larger." : ""
    }

    /// The worktree's own size. `measuring` is true only while the app is still asking the service again
    /// for it; once it has stopped, or when the service says files could not be measured, it is "Unknown"
    /// with the reason on hover.
    public static func size(_ s: WorktreeSpace, measuring: Bool) -> Size {
        guard isUnmeasured(s) else {
            return Size(
                text: ByteFormat.string(s.privateBytes),
                help: measuredHelp + unmeasuredFilesSentence(s.unmeasurable.files),
                bytes: s.privateBytes)
        }
        let n = s.unmeasurable.files
        if n > 0 {
            return Size(text: "Unknown", help: "\(n) file\(n == 1 ? "" : "s") could not be measured.", bytes: nil)
        }
        return measuring
            ? Size(text: measuringWords, help: "The Tadpole service is measuring this worktree.", bytes: nil)
            : Size(text: "Unknown", help: "The Tadpole service has not measured this worktree's size.", bytes: nil)
    }

    // MARK: Dates

    private static let secondsParser = Date.ISO8601FormatStyle()
    private static let fractionalParser = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
    // DateFormatter supports concurrent formatting; configure once and never mutate it.
    private static let utcFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateFormat = "yyyy-MM-dd HH:mm 'UTC'"
        return formatter
    }()

    public static func date(_ iso: String) -> Date? {
        (try? secondsParser.parse(iso)) ?? (try? fractionalParser.parse(iso))
    }

    /// "2026-12-05 14:30 UTC": fixed, so it does not change with the person's locale or zone.
    public static func utc(_ d: Date) -> String {
        utcFormatter.string(from: d)
    }
}

/// The time a screen's relative times ("Just now", "3 days ago") are worded at, moved on once a minute while
/// the screen's model runs (issue #526 F7). One per model, never a timer per cell. The sleeper is injected so a
/// test moves time by hand.
@MainActor
@Observable
public final class MinuteClock {
    public typealias Sleeper = @MainActor (Duration) async -> Void

    public private(set) var now: Date
    @ObservationIgnored private let read: @MainActor () -> Date
    @ObservationIgnored private let sleeper: Sleeper
    @ObservationIgnored private var task: Task<Void, Never>?

    public init(
        now: @escaping @MainActor () -> Date = { Date() },
        sleeper: @escaping Sleeper = { try? await Task.sleep(for: $0) }
    ) {
        self.read = now
        self.sleeper = sleeper
        self.now = now()
    }

    public var isRunning: Bool { task != nil }

    /// Starts the minute tick. Does nothing when it is already running.
    public func start() {
        guard task == nil else { return }
        now = read()
        let sleeper = self.sleeper
        task = Task { [weak self] in
            while !Task.isCancelled {
                await sleeper(.seconds(60))
                guard !Task.isCancelled, let self else { return }
                self.now = self.read()
            }
        }
    }

    public func stop() {
        task?.cancel()
        task = nil
    }
}
