import Foundation
import Observation
import TadpoleCore

/// What Sparkle told the app, in this module's words. The Sparkle wrapper (`GuardedUserDriver` and the updater delegate in
/// `TadpoleApp`, the only code that imports Sparkle) sends these; nothing here imports Sparkle.
public enum SparkleUpdateEvent: Equatable, Sendable {
    /// A check the person asked for started.
    case checkStarted
    /// A check found nothing (asked for, or the daily one).
    case noUpdate(at: Date)
    /// A check or a download failed. Nothing changed.
    case failed
    /// An update was found. `stage` is how far an earlier session got (downloaded, installing).
    case found(version: String, stage: UpdateStage)
    /// The person's answer in Sparkle's window, with the stage of the question it answers: at `.installing` (the Ready to
    /// Install window) the wrapper turns "Remind Me Later" and a quit nobody chose into `.skip` (`PreparedUpdatePolicy`),
    /// which is a cancel, not "Skip This Version" (fourth review of #911).
    case answered(UpdateAnswer, stage: UpdateStage)
    case downloadStarted
    case expectedLength(UInt64)
    case received(UInt64)
    case preparing
    case readyToRelaunch
    case installing
    /// Sparkle ended its update session (after an answer, a cancel or an error).
    case sessionEnded
}

/// Which of Sparkle's aborts are failures (second review of #911). Sparkle also aborts its session for a "no update" answer
/// (`SUNoUpdateError`, 1001), a cancelled installation (4007) and "authorize later" (4008): those are not failures. Every
/// other abort is, from any domain (offline, a feed or signature that did not verify, a download error). Codes from Sparkle
/// 2.10.1 `SUErrors.h`; pure, so the rule is tested without Sparkle.
public enum SparkleAbort {
    public static let domain = "SUSparkleErrorDomain"
    static let notFailures: Set<Int> = [1001, 4007, 4008]

    public static func isFailure(domain: String, code: Int) -> Bool {
        !(domain == Self.domain && notFailures.contains(code))
    }
}

/// Sparkle's side of the update, S1 to S6, as a pure reducer of `SparkleUpdateEvent`s (tested without Sparkle).
public struct SparkleUpdateFlow: Equatable, Sendable {
    public enum Stage: Equatable, Sendable {
        case idle
        case checking
        case failed
        case available(String)
        case downloading(String?, expected: UInt64?, received: UInt64, preparing: Bool)
        case ready(String?)
        case installing(String?)
    }

    public private(set) var stage: Stage = .idle
    /// The last check that ran to an answer. Nil until one did: the footer then says "Check for Updates", never
    /// "Up to date" (owner decision 10, 2026-12-17).
    public private(set) var lastChecked: Date?

    public init(lastChecked: Date? = nil) { self.lastChecked = lastChecked }

    var version: String? {
        switch stage {
        case .available(let v): return v
        case .downloading(let v, _, _, _), .ready(let v), .installing(let v): return v
        case .idle, .checking, .failed: return nil
        }
    }

    public mutating func apply(_ event: SparkleUpdateEvent) {
        switch event {
        case .checkStarted:
            if case .installing = stage { return }
            stage = .checking
        case .noUpdate(let at):
            lastChecked = at
            if case .checking = stage { stage = .idle } else if case .failed = stage { stage = .idle }
        case .failed:
            // Only real failures arrive (`SparkleAbort` filters "no update" and cancels at the source). A daily check starts
            // without `.checkStarted`, so its failure can arrive while idle (second review of #911).
            switch stage {
            case .checking, .downloading, .idle, .failed:
                // A real failure leaves no answer: an earlier "no update" is no longer known to hold.
                stage = .failed
                lastChecked = nil
            // An update already offered, prepared or installing stays as it is.
            case .available, .ready, .installing: break
            }
        case .found(let v, let found):
            // A found update, or one in progress, means it is not "up to date" any more.
            lastChecked = nil
            switch found {
            case .notDownloaded: stage = .available(v)
            case .downloaded: stage = .ready(v)
            case .installing: stage = .installing(v)
            }
        case .answered(let answer, let asked):
            switch (answer, stage) {
            case (.install, .available(let v)): stage = .downloading(v, expected: nil, received: 0, preparing: false)
            case (.install, .ready(let v)): stage = .installing(v)
            // At the installing stage (Sparkle's Ready to Install window) `.skip` is the wrapper's cancel: "Remind Me Later"
            // or a quit nobody chose, after `PreparedUpdatePolicy`. Sparkle did not skip the version, so it stays offered
            // (fourth review of #911). Any other skip is the person's "Skip This Version".
            case (.skip, _):
                if asked == .installing, let v = version { stage = .available(v) } else { stage = .idle }
            // Later, or a quit nobody chose while it waited (#546): the update stays offered (578 section 4.2).
            case (.dismiss, .ready(let v)): stage = v.map(Stage.available) ?? .idle
            default: break
            }
        case .downloadStarted:
            stage = .downloading(version, expected: nil, received: 0, preparing: false)
        case .expectedLength(let total):
            if case .downloading(let v, _, let got, let prep) = stage { stage = .downloading(v, expected: total, received: got, preparing: prep) }
        case .received(let length):
            if case .downloading(let v, let total, let got, let prep) = stage {
                stage = .downloading(v, expected: total, received: got + length, preparing: prep)
            }
        case .preparing:
            if case .downloading(let v, let total, let got, _) = stage { stage = .downloading(v, expected: total, received: got, preparing: true) }
        case .readyToRelaunch:
            stage = .ready(version)
        case .installing:
            stage = .installing(version)
        case .sessionEnded:
            switch stage {
            case .checking: stage = .idle
            // A cancelled download leaves the update offered.
            case .downloading(let v, _, _, _): stage = v.map(Stage.available) ?? .idle
            default: break
            }
        }
    }

    /// The flow as a state (S1 to S6). `heldBy` names the work an S6 relaunch waits for.
    public func state(appVersion: String?, heldBy: String?) -> UpdateStatus {
        switch stage {
        case .idle: return .upToDate(version: appVersion, lastChecked: lastChecked)
        case .checking: return .checking
        case .failed: return .checkFailed
        case .available(let v): return .available(version: v)
        case .downloading(let v, let total, let got, let preparing):
            // Whole percent: a chunk under 1% changes nothing, so the footer and the menu bar do not redraw per chunk.
            let fraction = total.flatMap { $0 > 0 ? (min(1, Double(got) / Double($0)) * 100).rounded(.down) / 100 : nil }
            return .downloading(version: v, fraction: fraction, preparing: preparing)
        case .ready(let v), .installing(let v): return .readyToRelaunch(version: v, heldBy: heldBy)
        }
    }
}

/// Where the last check that answered "no update" is kept across launches (review of #911). Sparkle's own last-check date
/// is not used: it is also set by checks that failed or found an update, so it cannot say "Up to date".
@MainActor
public protocol UpdateCheckRecord: AnyObject {
    var lastNoUpdate: Date? { get set }
}

/// In memory: tests, previews, and a copy that cannot update itself.
@MainActor
public final class MemoryUpdateCheckRecord: UpdateCheckRecord {
    public var lastNoUpdate: Date?
    public init(_ lastNoUpdate: Date? = nil) { self.lastNoUpdate = lastNoUpdate }
}

/// Carries Sparkle's events to the status model. Built before the app model (with the update client, `AboutSource.live`);
/// the app model attaches itself. Events before that are applied when it attaches.
@MainActor
public final class UpdateEventRelay {
    private var buffered: [SparkleUpdateEvent] = []
    private var sink: ((SparkleUpdateEvent) -> Void)?

    public init() {}

    public func send(_ event: SparkleUpdateEvent) {
        if let sink { sink(event) } else { buffered.append(event) }
    }

    public func attach(_ sink: @escaping (SparkleUpdateEvent) -> Void) {
        self.sink = sink
        let pending = buffered
        buffered = []
        pending.forEach(sink)
    }
}

/// What a person can do from the footer, its popovers, the toolbar pill, the menu bar line or the app menu.
public enum UpdateAction: Equatable, Sendable {
    /// "Check for Updates", "Try Again" on S3, or a click on "Up to date".
    case check
    /// S4 "Install…" and S6 "Relaunch": brings Sparkle's own window forward (owner decision 14: its release notes stay).
    case showSparkleWindow
    /// S9 "What's new": the release page in the browser.
    case whatsNew
    /// S0's and Settings' "Open the Releases page".
    case openReleases
    /// S10's "Open install guide".
    case openInstallGuide
    /// A choice that belongs to the finish (S8 to S12).
    case finish(UpdateFinishAction)
}

/// The one update model every surface reads (owner decision 9, 2026-12-17). It combines Sparkle's flow (S0 to S6), the
/// finish (S7 to S12, `UpdateFinishing`) and the quit guard's hold, and picks one state by priority.
@MainActor
@Observable
public final class UpdateStatusModel {
    public private(set) var flow: SparkleUpdateFlow
    /// Set when the menu bar's line or the toolbar pill asks for the footer's popover (opened by the footer, then cleared).
    public var popoverRequested = false

    @ObservationIgnored private let updater: UpdateChecking
    @ObservationIgnored private let appVersion: String?
    @ObservationIgnored private let finishing: UpdateFinishing
    @ObservationIgnored private let opener: LinkOpening
    @ObservationIgnored private let heldBy: @MainActor () -> String?
    @ObservationIgnored private let record: UpdateCheckRecord

    public init(
        updater: UpdateChecking, appVersion: String?, finishing: UpdateFinishing = NoUpdateFinishing(),
        opener: LinkOpening = NoLinkOpener(), heldBy: @escaping @MainActor () -> String? = { nil },
        record: UpdateCheckRecord = MemoryUpdateCheckRecord()
    ) {
        self.updater = updater
        self.appVersion = appVersion
        self.finishing = finishing
        self.opener = opener
        self.heldBy = heldBy
        self.record = record
        self.flow = SparkleUpdateFlow(lastChecked: record.lastNoUpdate)
    }

    /// The one state to show now.
    public var state: UpdateStatus {
        var candidates: [UpdateStatus] = []
        if let phase = finishing.phase { candidates.append(phase.state) }
        candidates.append(updater.isAvailable ? flow.state(appVersion: appVersion, heldBy: heldBy()) : .unavailable(version: appVersion))
        return UpdateStatus.resolve(candidates) ?? .unavailable(version: appVersion)
    }

    public var presentation: UpdatePresentation { UpdatePresentation.make(state) }

    /// Whether "Check for Updates" (footer and app menu) can run now: the app can update itself, and no check, download or
    /// finish is under way (578 rule 1: off while S7 runs).
    public var canCheck: Bool {
        guard updater.isAvailable else { return false }
        switch state {
        case .checking, .downloading, .readyToRelaunch, .finishing: return false
        default: return true
        }
    }

    /// The work a held relaunch waits for, as S6 names it ("Updates after the current work finishes").
    public static let heldByWork = "the current work"

    public func apply(_ event: SparkleUpdateEvent) {
        flow.apply(event)
        // The record follows the flow: set by a confirmed "no update" answer, cleared when a later check finds an update or
        // fails (second review of #911), so the next launch never says "Up to date" from a stale answer.
        if record.lastNoUpdate != flow.lastChecked { record.lastNoUpdate = flow.lastChecked }
    }

    public func perform(_ action: UpdateAction) {
        switch action {
        case .check:
            guard canCheck else { return }
            updater.checkNow()
        case .showSparkleWindow:
            // With an update waiting, Sparkle's check brings its own window forward instead of asking the feed again.
            if updater.isAvailable { updater.checkNow() }
        case .whatsNew, .openReleases:
            opener.open(AboutLinks.releasesURL)
        case .openInstallGuide:
            opener.open(AboutLinks.installGuideURL)
        case .finish(let choice):
            finishing.perform(choice)
        }
    }
}
