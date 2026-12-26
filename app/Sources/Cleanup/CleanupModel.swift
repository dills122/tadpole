import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// `cleanup.candidates` and `cleanup.remove`. The live one wraps `DaemonClient`; tests use a fake.
public protocol CleanupPerformer: Sendable {
    func candidates(repoId: String?) async throws -> CandidatesResult
    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult
    /// The idle days the service applies to one repository (its own setting, or the app's).
    func idleDays(repoId: String) async throws -> Int?
    /// Sets that repository's own idle days (`settings.set` with a repository override).
    func setIdleDays(repoId: String, days: Int) async throws
}

extension CleanupPerformer {
    public func idleDays(repoId: String) async throws -> Int? { nil }
    public func setIdleDays(repoId: String, days: Int) async throws {}
}

public struct DaemonCleanupPerformer: CleanupPerformer {
    let client: DaemonClient
    public init(client: DaemonClient) { self.client = client }

    /// Every group is asked for, because the service leaves `current` out by default. The page hides those rows until
    /// "Show current" is on, and counts them while it does (issue #968). The service never marks one selectable.
    public func candidates(repoId: String?) async throws -> CandidatesResult {
        try await client.cleanupCandidates(repoId: repoId, groups: [.readyToRemove, .needsReview, .current])
    }

    public func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        try await client.cleanupRemove(worktreeIds: worktreeIds, dryRun: dryRun)
    }

    public func idleDays(repoId: String) async throws -> Int? {
        try await client.settingsGet(repoId: repoId).resolved.inactivityDays.effective
    }

    public func setIdleDays(repoId: String, days: Int) async throws {
        _ = try await client.settingsSet(SettingsSetParams(
            repoOverride: RepoOverridePatch(repoId: repoId, inactivityDays: .set(days))))
    }
}

/// The preview of a batch removal, from the daemon's dry run. The daemon decides what
/// would be removed and what would be skipped; the app words it.
public struct CleanupReview: Equatable, Sendable {
    public struct Line: Equatable, Sendable, Identifiable {
        public let id: String
        public let text: String
    }

    /// What a confirm would send, and nothing else: "what is removed is what was shown".
    public let willRemove: [Line]
    public let wontRemove: [Line]
    public let headline: String
    public let estimateText: String?
    public var canConfirm: Bool { !willRemove.isEmpty && !isStale }
    /// The list moved, or could not be read again, after this check began (#1003). It never goes back to false.
    var isStale = false
    /// Which press of Review made it, so a press from an earlier sheet confirms nothing.
    var ticket = 0

    static let staleText =
        "The list changed or could not be read again, so nothing can be removed from this check. Cancel, then review again."
    /// Shown while a check that could be confirmed is held for the list to be read (issue #1044). Remove is never off
    /// without words.
    static let recheckText = "Checking the list again before anything can be removed."

    static func make(_ r: CleanupRemoveResult) -> CleanupReview {
        let n = r.removed.count
        let skippedAndFailed = (r.skipped + r.failed).map { Line(id: $0.worktreeId, text: CleanupWording.line($0)) }
        return CleanupReview(
            willRemove: r.removed.map { Line(id: $0.worktreeId, text: $0.path) },
            wontRemove: skippedAndFailed,
            headline: n == 0
                ? "Nothing would be removed."
                : "Nothing has been deleted yet. Removing \(n) worktree\(n == 1 ? "" : "s"):",
            estimateText: r.combinedEstimateBytes > 0
                ? "About \(ByteFormat.string(r.combinedEstimateBytes)) could be freed for this selection (an estimate)." : nil)
    }
}

/// A finished removal as three lists, so removed, skipped and failed are never one paragraph.
public struct CleanupResultLists: Equatable, Sendable {
    public struct Line: Equatable, Sendable, Identifiable {
        public let id: String
        public let text: String
    }

    public let summary: String
    public let removed: [Line]
    public let skipped: [Line]
    public let failed: [Line]

    static func make(_ r: CleanupRemoveResult) -> CleanupResultLists {
        func lines(_ list: [RemovalResult], _ text: (RemovalResult) -> String) -> [Line] {
            list.map { Line(id: $0.worktreeId, text: text($0)) }
        }
        return CleanupResultLists(
            summary: CleanupWording.summary(r), removed: lines(r.removed, \.path),
            skipped: lines(r.skipped, CleanupWording.line), failed: lines(r.failed, CleanupWording.line))
    }
}

enum CleanupWording {
    /// 64 MiB, decided 2026-12-06 [S88]: a measured reclaim is claimed only above it.
    static let noiseFloorBytes = 64 * 1024 * 1024

    static func line(_ r: RemovalResult) -> String {
        "\(r.path): \(r.status.rawValue). \(RepoActionWording.removalReason(r.reason))"
    }

    static func outcome(_ r: CleanupRemoveResult) -> RepoActionOutcome {
        let n = r.removed.count
        let extra = (r.skipped + r.failed).map(line)
        guard n > 0 else {
            return .failed((["Nothing was removed."] + extra).joined(separator: " "))
        }
        return .done((summaryParts(r) + extra).joined(separator: " "))
    }

    /// The headline of a result without the per-worktree lines: how many, and what was measured.
    static func summary(_ r: CleanupRemoveResult) -> String {
        r.removed.isEmpty ? "Nothing was removed." : summaryParts(r).joined(separator: " ")
    }

    private static func summaryParts(_ r: CleanupRemoveResult) -> [String] {
        let n = r.removed.count
        var head = "Removed \(n) worktree\(n == 1 ? "" : "s")"
        head += (r.skipped.isEmpty && r.failed.isEmpty) ? "." : ", skipped \(r.skipped.count), failed \(r.failed.count)."
        var parts = [head]
        if r.combinedEstimateBytes > 0 {
            parts.append("Estimated before: about \(ByteFormat.string(r.combinedEstimateBytes)).")
        }
        if r.measuredReclaimedBytes >= noiseFloorBytes {
            parts.append("Measured after: \(ByteFormat.string(r.measuredReclaimedBytes)) less disk used (change in free space).")
        } else if r.measuredReclaimedBytes == 0 {
            // The service sends 0 when it could not read free space, and also when free space did
            // not go up (crates/daemon/src/server/removal.rs module docs). Neither is a measurement
            // of a small change, so say it is not known (issue #522, tenet 7).
            parts.append("Measured after: not known. Free space could not be read, or it did not go up.")
        } else {
            parts.append("Measured after: the change in free space was under 64 MiB, too small to claim.")
        }
        let pending = r.removed.reduce(0) { $0 + $1.pendingFreeBytes }
        if pending > 0 {
            parts.append("About \(ByteFormat.string(pending)) is not freed yet (still held by another process).")
        }
        return parts
    }
}

/// What a review was made from, for one worktree. Sizes and times are not in it: they move without changing whether the
/// worktree may go.
struct ReviewedFacts: Equatable, Sendable {
    let repoId, path, head: String
    let branch: String?
    let detached: Bool
    let kind: WorktreeKind
    let presence: Presence
    let coverage: Coverage
    let localChanges: LocalChanges
    let mergeState: MergeState
    let mergeTarget: String?
    let mergeStale: Bool
    let activity: ActivityState
    let protections: [Protection]
    let cleanup: CleanupInfo

    /// What `list` says may be removed, by worktree.
    static func byId(_ list: CandidatesResult?) -> [String: ReviewedFacts] {
        let rows = (list?.candidates ?? []).compactMap { row in ReviewedFacts(row).map { (row.worktree.id, $0) } }
        return Dictionary(rows, uniquingKeysWith: { first, _ in first })
    }

    /// Nil when there is no such row, or it may not be selected.
    init?(_ candidate: CleanupCandidate?) {
        guard let candidate, candidate.selectable else { return nil }
        let w = candidate.worktree
        repoId = w.repoId
        path = w.path
        head = w.head
        branch = w.branch
        detached = w.detached
        kind = w.kind
        presence = w.presence
        coverage = w.coverage
        localChanges = w.localChanges
        mergeState = w.merge.state
        mergeTarget = w.merge.target
        mergeStale = w.merge.stale
        activity = w.activity.state
        protections = w.protections
        cleanup = w.cleanup
    }
}

/// The cleanup screen: pick worktrees the daemon allows, preview (nothing is deleted),
/// confirm. The confirm sends exactly the ids the preview said it would remove.
@MainActor
@Observable
public final class CleanupModel: MutatingFlow, SectionHost {
    public enum Phase: Equatable, Sendable {
        case list
        case previewing
        case reviewing(CleanupReview)
        case removing
        case finished(RepoActionOutcome)
    }

    public let repoId: String?
    public private(set) var phase: Phase = .list
    /// `MutatingFlow`: the confirmed cleanup removal is running (the preview and review delete nothing).
    public var mutationInProgress: Bool { phase == .removing }
    /// `MutatingFlow`: the preview, review, removal or result sheet is up over the list.
    public var outcomeNeedsAcknowledgement: Bool { phase != .list }
    public private(set) var selection: Set<String> = []
    /// The candidates, how far to trust them, and the tasks that keep them fresh (ADR-2, ADR-3).
    @ObservationIgnored let feed: ScreenFeed<CandidatesResult>
    /// There is a list to show: from the service, or painted from the last time.
    public var hasLoaded: Bool { feed.state.hasValue }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// A timed read fell due while the list was covered, and nothing has read it since.
    @ObservationIgnored public private(set) var owesListRead = false
    /// Set when the last load failed. The previous list stays on screen.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }
    public private(set) var presentation: CleanupPresentation
    /// Current worktrees are listed only when asked for (docs/design/app-ui.md 4.6.5).
    public private(set) var showCurrent = false
    /// How the rows of each group are ordered. Oldest activity first until the person picks a column.
    public private(set) var sort = CleanupSort()
    /// The idle days the service applies to this repository, nil for all repositories or when unknown.
    public private(set) var idleDays: Int?
    public private(set) var idleError: String?
    /// The last removal as three lists, until its result is dismissed.
    public private(set) var resultLists: CleanupResultLists?
    /// The window can discard what it kept from before a removal that was confirmed, or sent with an unknown outcome,
    /// even if the next list fails.
    @ObservationIgnored package var didRemoveWorktrees: (@MainActor () -> Void)?
    /// The time the Last active words are worked out at; moved on each minute once the list is loaded (issue #526 F7).
    public let clock: MinuteClock
    private var candidates: CandidatesResult? { feed.state.value }
    @ObservationIgnored private let performer: CleanupPerformer
    /// Bumped on every phase change away from the list; a stale answer is dropped.
    @ObservationIgnored private var session = 0
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    var pollSleeper: PollSleeper {
        get { feed.pollSleeper }
        set { feed.pollSleeper = newValue }
    }
    @ObservationIgnored private let fromLastTimeNotice: FromLastTimeNotice
    /// Bumped by every build of the rows; a build that finished after a newer one started is dropped (issue #698).
    @ObservationIgnored private var buildGeneration = 0
    /// The inputs of the rows on screen, so an unchanged answer is not worded again.
    @ObservationIgnored private var builtInputs: CleanupBuildInputs?
    /// Words the rows. Tests replace it to see where it runs and to hold it.
    @ObservationIgnored var presentationBuilder: @Sendable (CleanupBuildInputs) -> CleanupPresentation = { $0.make() }

    /// `pollInterval` and `maxPolls` bound how long the model keeps asking for sizes the service has not
    /// measured yet; after that the size is said to be unknown.
    public init(
        repoId: String? = nil, performer: CleanupPerformer, pollInterval: Duration = .seconds(3), maxPolls: Int = 10,
        clock: MinuteClock = MinuteClock(), fromLastTimeNotice: FromLastTimeNotice = .standard
    ) {
        self.fromLastTimeNotice = fromLastTimeNotice
        self.clock = clock
        self.repoId = repoId
        self.performer = performer
        self.feed = ScreenFeed(pollInterval: pollInterval, maxPolls: maxPolls)
        self.presentation = .empty
    }

    /// The list on screen is the one from the last time, painted before the service has answered (or the refresh
    /// failed). It is marked as such, and nothing can be selected or reviewed from it.
    public var isFromLastTime: Bool { feed.state.origin == .cached }
    /// The screen says the list is from the last time: only once the service has not answered for a short while
    /// (`FromLastTimeNotice`), or at once when the refresh failed, so a quick answer shows no note that comes and goes
    /// (FIX-SECTION-SWAP). Selection stays off for the whole of `isFromLastTime` either way.
    public private(set) var showsFromLastTimeNotice = false
    // MARK: What makes the list unfit to act on (#1003). Counted in the app; nothing is added to the wire.

    /// The list in hand answers for what the service holds now, as far as the app can know: it was asked for after the
    /// last change that concerns the whole list. A removal is reviewed and confirmed only from such a list.
    public private(set) var listIsCurrent = false
    /// Rows an event named after the list in hand was asked for.
    public private(set) var changedRows: Set<String> = []
    /// Goes up with everything that can make a list or a review wrong.
    @ObservationIgnored private var changes = 0
    /// `changes` at the last one that concerns the whole list.
    @ObservationIgnored private var listChangedAt = 0
    /// `changes` at the last of those that no later answer can put right for a review asked before it.
    @ObservationIgnored private var reviewsSpoiledAt = 0
    /// `changes` at the last event that named each row.
    @ObservationIgnored private var rowChangedAt: [String: Int] = [:]
    /// Removals sent and ended. A list asked for before one can name what it removed, so it is dropped.
    @ObservationIgnored private var removals = 0
    /// What the review on its way, or on screen, was made from.
    @ObservationIgnored private var underReview: UnderReview?

    /// Candidate reads asked and not yet shown, dropped or failed.
    @ObservationIgnored private var openReads = 0
    /// Reads have overlapped. Their replies can come in any order and disagree, so none of them makes the list fit to act
    /// on; one asked after they have all ended does.
    @ObservationIgnored private var readsOverlapped = false

    /// The screen is hidden or discarded: nothing is read until it is observed again.
    @ObservationIgnored private var isPaused = false

    private struct UnderReview {
        /// `changes` when Review was pressed.
        let askedAt: Int
        let facts: [String: ReviewedFacts]
        /// Rows a later answer left out or showed differently.
        var answeredDifferently: Set<String> = []
    }

    /// A review may start: something is ticked, the list is current, and nothing has named a ticked row since it was
    /// asked for.
    public var canReview: Bool {
        phase == .list && !selection.isEmpty && !isFromLastTime && listIsCurrent && selection.isDisjoint(with: changedRows)
    }
    /// The review on screen may be confirmed. The sheet's button and `confirm` both read this, so they cannot disagree.
    public var canConfirm: Bool {
        guard case .reviewing(let review) = phase else { return false }
        return review.canConfirm && listIsCurrent && !movedUnderReview(review.willRemove.map(\.id))
    }
    /// The connection to the service was lost after the list in hand was read. Cleared by the next answer, not by the
    /// connection coming back: until then the list is still the one from before the outage.
    @ObservationIgnored private var connectionLost = false
    /// Counts the losses, so an answer read before one is not taken for fresh when it lands after.
    @ObservationIgnored private var connectionLosses = 0

    /// The last list for the window to keep for the next open, only when the service has just answered and no
    /// removal has happened since. A list from the cache, from a failed refresh, or from before a removal is not kept.
    public var candidatesSnapshot: CandidatesResult? { listIsCurrent && !isFromLastTime ? candidates : nil }

    /// First paint from an earlier result; `refresh()` then replaces it. Marked as from the last time, with
    /// selection and review off until the first refresh lands.
    public func seed(_ result: CandidatesResult) {
        guard feed.seeded(result) else { return }  // never over a list the service has already answered
        listIsCurrent = false  // not the service's word
        rebuild()
        feed.startNotice(after: fromLastTimeNotice.wait) { [weak self] in
            guard let self, self.isFromLastTime else { return }
            self.showsFromLastTimeNotice = true
        }
    }

    private func endNoticeWait(show: Bool) {
        feed.cancelNotice()
        showsFromLastTimeNotice = show
    }

    public func refresh() async {
        owesListRead = false  // any read settles it
        clock.start()
        let mine = feed.begin()
        defer { feed.ended(mine) }  // a read that events asked for waits for this one
        let changesAtStart = changes
        openReads += 1
        readsOverlapped = openReads > 1
        if readsOverlapped { listChanged() }
        let settled = await readList(for: mine, askedAt: changesAtStart)
        openReads -= 1
        if settled { await refreshIdleDays(for: mine) }
        // The last of overlapped reads asks once more, alone. A failed newest read does not: no retry loop.
        guard readsOverlapped, openReads == 0, !isPaused, loadError == nil else { return }
        readsOverlapped = false
        feed.ended(mine)
        await feed.readAgain { [weak self] in await self?.refresh() }
    }

    /// Asks for the list and shows the reply. False when the read is dropped: nothing more follows from it.
    private func readList(for mine: Int, askedAt changesAtStart: Int) async -> Bool {
        let lossesAtStart = connectionLosses
        let removalsAtStart = removals
        do {
            let answer = try await performer.candidates(repoId: repoId)
            // A later refresh owns the outcome; this answer is older than the one it will apply. One asked for before a
            // removal was sent or ended is dropped too: it could put a removed row back.
            guard feed.accepts(mine), removals == removalsAtStart else { return false }
            // Wording the rows takes a while (below), and Confirm can be pressed meanwhile: a reply in hand that says
            // something else about what may go stops the list on screen being acted on now.
            if listIsCurrent, ReviewedFacts.byId(answer) != ReviewedFacts.byId(candidates) { listIsCurrent = false }
            compareUnderReview(with: answer)
            // The rows are worded off the main actor (issue #698): a poll every 3 s while sizes are measured rebuilt
            // every row on it (50 ms at 200 rows, 150 ms at 2,000 [measured, release]). An answer equal to the one
            // on screen is not worded again, and the view is not told anything changed.
            guard let built = await presentationFor(answer, losses: lossesAtStart, refresh: mine),
                  removals == removalsAtStart
            else { return false }
            feed.succeeded(answer, at: refreshDate())
            let selectable = Set(answer.candidates.filter(\.selectable).map(\.worktree.id))
            // Observed values are set only when they change: an unchanged poll then redraws nothing.
            let kept = selection.intersection(selectable)
            if kept != selection { selection = kept }
            if feed.isWaitingForNotice || showsFromLastTimeNotice { endNoticeWait(show: false) }
            // An answer read before a loss that landed after it is the list from before the outage.
            if lossesAtStart == connectionLosses { connectionLost = false }
            note(answer, askedAt: changesAtStart)
            if let fresh = built.presentation {
                presentation = fresh.with(selection: selection)
                builtInputs = built.inputs
            } else if presentation.selectionText != CleanupPresentation.selectionText(selection) {
                selectionChanged()
            }
            scheduleMeasuringPoll()
        } catch is CancellationError {
            return false  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard feed.accepts(mine) else { return false }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
            // What is on screen may be old now; it is not acted on, nor kept for next time.
            listChanged()
            // A list from the last time that could not be refreshed: the screen says so now.
            if isFromLastTime { endNoticeWait(show: true) }
            rebuild()  // so the rows stop saying "Active now" (issue #526 F7)
        }
        return true
    }

    /// What wording `answer` gives, built off the main actor. `presentation` is nil when the inputs are the ones on
    /// screen (nothing to do). Nil altogether when a newer refresh started meanwhile. When the person sorted or showed
    /// the current worktrees while it was being built, it is built again with their choice (generation token).
    private func presentationFor(
        _ answer: CandidatesResult, losses: Int, refresh: Int
    ) async -> (presentation: CleanupPresentation?, inputs: CleanupBuildInputs)? {
        while true {
            let inputs = CleanupBuildInputs(
                candidates: answer, showCurrent: showCurrent, sort: sort, measuring: !feed.pollsExhausted,
                selectionOff: false, current: losses == connectionLosses)
            if inputs == builtInputs { return (nil, inputs) }
            buildGeneration += 1
            let build = buildGeneration
            let made = await Self.build(inputs, with: presentationBuilder)
            guard feed.accepts(refresh) else { return nil }
            if build == buildGeneration { return (made, inputs) }
        }
    }

    /// Runs the builder off the main actor: a `nonisolated` async function runs on the global executor
    /// (Swift 6 language mode), never on the caller's actor.
    nonisolated private static func build(
        _ inputs: CleanupBuildInputs, with builder: @Sendable (CleanupBuildInputs) -> CleanupPresentation
    ) async -> CleanupPresentation {
        builder(inputs)
    }

    private var hasRowsMeasuring: Bool {
        (candidates?.candidates ?? []).contains { PlainWords.isUnmeasured($0.worktree.space) && $0.worktree.space.unmeasurable.files == 0 }
    }

    /// While a size is not measured yet, asks again after a short wait, a bounded number of times. The list on
    /// screen is replaced only by an answer, never cleared.
    private func scheduleMeasuringPoll() {
        feed.schedulePoll(awaiting: hasRowsMeasuring) { [weak self] in await self?.refresh() }
    }

    /// Events are hints; a burst becomes one refresh and, at most, one trailing refresh.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        follow(
            events, refreshNow: refreshNow, spacing: RefreshPolicy.Timing.standard.eventWindow,
            sleeper: { try? await Task.sleep(for: $0) })
    }

    /// As `observe`, with the reads spaced by the caller's clock. `events` must be the service's own, unmerged: every one
    /// is heard here before any read is made of them.
    package func follow(
        _ events: AsyncStream<ClientEvent>, refreshNow: Bool, spacing: Duration, sleeper: @escaping RefreshPolicy.Sleeper
    ) {
        isPaused = false
        feed.follow(
            events, refreshNow: refreshNow, spacing: spacing, sleeper: sleeper,
            demand: { [weak self] in self?.hear($0) },
            read: { [weak self] in await self?.refresh() })
    }

    /// What one event makes unfit to act on, at once. Nil: it cannot change this list.
    func hear(_ event: ClientEvent) -> ReadDemand? {
        guard event.affects(.cleanup(repoId: repoId)) else { return nil }
        switch event {
        case .connected:
            listChanged()
            return .now
        case .notification(let notification):
            switch notification {
            case .resync:
                listChanged()
                return .now
            case .worktreeChanged(let change):
                // A size alone changes nothing about what may go.
                let sizeOnly = change.change == .updated && !change.fields.isEmpty && change.fields.allSatisfy { $0 == .space }
                if !sizeOnly { rowChanged(change.worktreeId) }
            // A commit anywhere in the repository publishes only the repository, and so do pause and resume. The next
            // answer says whether the rows under review still stand (issue #1044).
            case .repoChanged:
                holdList()
            // The idle period and merge target are settings.
            case .settingsChanged:
                listChanged()
            case .attentionChanged:
                break
            }
            return .spaced
        }
    }

    /// Nothing is acted on until an answer asked for from now on. An open review stays, to be compared with it.
    private func holdList() {
        changes += 1
        listChangedAt = changes
        if listIsCurrent { listIsCurrent = false }
    }

    /// As `holdList`, and a review asked for before this is stale for good.
    private func listChanged() {
        holdList()
        reviewsSpoiledAt = changes
        checkReview()
    }

    private func rowChanged(_ id: String) {
        changes += 1
        rowChangedAt[id] = changes
        if !changedRows.contains(id) { changedRows.insert(id) }
        checkReview()
    }

    /// An answer asked for at `askedAt` is in: what it was asked after is settled, and the review is compared with it.
    private func note(_ answer: CandidatesResult, askedAt: Int) {
        let current = askedAt >= listChangedAt
        if current != listIsCurrent { listIsCurrent = current }
        let still = changedRows.filter { (rowChangedAt[$0] ?? 0) > askedAt }
        if still != changedRows { changedRows = still }
        compareUnderReview(with: answer)
    }

    /// Rows the review was made from that `answer` leaves out or shows differently make it stale, for good.
    private func compareUnderReview(with answer: CandidatesResult) {
        guard var under = underReview else { return }
        let rows = ReviewedFacts.byId(answer)
        for (id, facts) in under.facts where rows[id] != facts { under.answeredDifferently.insert(id) }
        underReview = under
        checkReview()
    }

    /// Something happened since Review was pressed that concerns the whole list or one of `ids`.
    private func movedUnderReview(_ ids: [String]) -> Bool {
        guard let under = underReview else { return true }
        return reviewsSpoiledAt > under.askedAt
            || ids.contains { (rowChangedAt[$0] ?? 0) > under.askedAt || under.answeredDifferently.contains($0) }
    }

    private func checkReview() {
        guard case .reviewing(var review) = phase, !review.isStale, movedUnderReview(review.willRemove.map(\.id)) else {
            return
        }
        review.isStale = true
        phase = .reviewing(review)
    }

    /// The window's word on the connection to the service. A loss makes every row stop saying "Active now" at once, with
    /// no read running (issue #526 F7 did this for a failed read). Coming back changes nothing here: the list is
    /// current again when the next read is answered, which the reconnect's own event asks for.
    public func setConnected(_ connected: Bool) {
        guard !connected else { return }
        connectionLosses += 1
        listChanged()
        guard !connectionLost else { return }
        connectionLost = true
        rebuild()
    }

    public func stop() {
        isPaused = true
        // Events are not heard from here on, so what is in hand is not acted on until it is read again.
        listChanged()
        // A closed screen must not publish a late answer or restart its measuring poll.
        buildGeneration += 1
        // Answers on the way are dropped; a read started later without `observe` still applies (`refresh()` after a stop).
        feed.stop(refusingLaterReads: false)
        clock.stop()
    }

    /// The window is hidden or the section is not on screen: no reads until `observe` is called again.
    public func pause() { stop() }

    /// The screen is discarded: a preview that waits for the service is dropped (it deletes nothing), then it stops.
    /// A running removal is not touched (`cancel()` refuses it): its result stays reachable.
    public func dispose() {
        leaveReview()
        stop()
    }

    /// A header was clicked: that column leads. Clicking it again reverses it. A first click on Size shows the
    /// largest first, on Last active the oldest first.
    public func sortBy(_ column: CleanupColumn) {
        if sort.column == column {
            sort.ascending.toggle()
        } else {
            sort = CleanupSort(column, ascending: column != .size)
        }
        rebuild()
    }

    private func refreshIdleDays(for refresh: Int) async {
        guard let repoId else { return }
        // The stepper is an extra: when the read fails it is left out and the list still works.
        do {
            let days = try await performer.idleDays(repoId: repoId)
            // A newer refresh (or `stop()`) came while this was read: its answer is the one that counts.
            guard feed.accepts(refresh) else { return }
            idleDays = days
        } catch is CancellationError {
            return  // a cancelled read is not a failure: nothing to show (ADR-4)
        } catch {
            guard feed.accepts(refresh) else { return }
            idleDays = nil
            AppLog.cleanup.error("Could not read the idle days: \(AppLog.kind(error), privacy: .public)")
        }
    }

    /// Changes this repository's idle days, then reads the list again: the service decides which
    /// worktrees are idle, so the groups can move.
    public func setIdleDays(_ days: Int) async {
        guard let repoId, phase == .list else { return }
        guard days >= 1 else {
            idleError = "Enter a whole number of days, 1 or more."
            return
        }
        listChanged()  // the service is asked to judge differently
        do {
            try await performer.setIdleDays(repoId: repoId, days: days)
            idleError = nil
        } catch {
            idleError = RepoActionWording.failure(error)
        }
        // Closed while the service was asked: the next observation reads.
        guard !isPaused else { return }
        await refresh()  // also after a failure: whether it was applied is not known
    }

    public func setShowCurrent(_ on: Bool) {
        showCurrent = on
        rebuild()
    }

    /// Selection is the person's act; nothing is selected for them. A row the daemon
    /// does not mark selectable is ignored.
    public func toggle(_ id: String) {
        guard phase == .list, !isFromLastTime, isSelectable(id) else { return }
        if selection.contains(id) { selection.remove(id) } else { selection.insert(id) }
        selectionChanged()
    }

    /// Selects every selectable row of one group. An explicit button, never automatic.
    public func selectGroup(_ g: CleanupGroup) {
        guard phase == .list, !isFromLastTime else { return }
        for c in candidates?.candidates ?? [] where c.selectable && c.worktree.cleanup.group == g {
            selection.insert(c.worktree.id)
        }
        selectionChanged()
    }

    public func clearSelection() {
        guard phase == .list else { return }
        selection = []
        selectionChanged()
    }

    /// Asks the daemon for a dry run of the selection. Deletes nothing.
    public func review() async {
        guard canReview else { return }
        session += 1
        let mine = session
        let ids = selection.sorted()
        let rows = ReviewedFacts.byId(candidates)
        underReview = UnderReview(askedAt: changes, facts: rows.filter { selection.contains($0.key) })
        phase = .previewing
        do {
            let r = try await performer.remove(worktreeIds: ids, dryRun: true)
            guard mine == session else { return }
            // A reply that says it was not a dry run means the preview may have deleted
            // something. Do not present it as a preview; send the person to the list.
            guard r.dryRun else {
                phase = .finished(.failed("The service did not treat that as a preview. Check the worktree list before trying again."))
                return
            }
            var review = CleanupReview.make(r)
            review.ticket = mine
            // The reply to a check the list moved under authorizes nothing.
            review.isStale = movedUnderReview(review.willRemove.map(\.id))
            phase = .reviewing(review)
        } catch {
            guard mine == session else { return }
            phase = .finished(.failed(RepoActionWording.failure(error)))
        }
    }

    /// The person closes a preview or a review. A timed read that fell due under it is made now.
    public func cancel() {
        leaveReview()
        guard owesListRead, phase == .list else { return }
        owesListRead = false
        Task { [weak self] in await self?.refresh() }
    }

    /// Closes a preview or a review and reads nothing: the screen is being left or discarded.
    public func leaveReview() {
        guard phase != .removing else { return }
        session += 1
        underReview = nil
        phase = .list
    }

    /// A read for the list being on screen. Under a preview, a review, a removal or its result the list is owed
    /// instead: the list behind the sheet is read when it is back.
    public func readListWhenShown() async {
        guard !oweReadIfCovered() else { return }
        await refresh()
    }

    /// True when the list is covered, after noting that it is owed a read: `cancel()` or leaving the result makes it.
    public func oweReadIfCovered() -> Bool {
        guard phase != .list else { return false }
        owesListRead = true
        return true
    }

    /// Sends the real removal, only from a review that has something to remove, and only
    /// for the ids the review listed.
    /// `shown` is the review on the sheet whose button was pressed: a press from an earlier sheet does nothing. Once the
    /// request is sent it is never cancelled or sent again, whatever happens to the list.
    public func confirm(_ shown: CleanupReview? = nil) async {
        guard case .reviewing(let review) = phase, shown.map({ $0.ticket == review.ticket }) ?? true, canConfirm
        else { return }
        let ids = review.willRemove.map(\.id)
        underReview = nil
        removals += 1
        phase = .removing
        let mine = session
        do {
            let r = try await performer.remove(worktreeIds: ids, dryRun: false)
            removals += 1
            guard mine == session else { return }
            selection = []
            selectionChanged()  // also when nothing was removed, so no row below is taken out
            listChanged()  // the list in hand is from before this removal
            if !r.dryRun { drop(Set(r.removed.map(\.worktreeId))) }
            resultLists = .make(r)
            if !r.dryRun, !r.removed.isEmpty { didRemoveWorktrees?() }
            phase = .finished(CleanupWording.outcome(r))
        } catch {
            removals += 1
            guard mine == session else { return }
            // What was sent may be gone or not: it is unticked, and nothing from before is acted on or kept.
            selection.subtract(ids)
            selectionChanged()
            listChanged()
            didRemoveWorktrees?()
            phase = .finished(.failed(RepoActionWording.removalFailure(error, several: true)))
        }
    }

    /// Takes rows the service confirmed as removed out of the list at once, so a failed read cannot leave them on it.
    private func drop(_ ids: Set<String>) {
        guard !ids.isEmpty, let list = candidates else { return }
        let remaining = list.without(ids)
        feed.replaceValue(remaining)
        // The rows that stay are not worded again here: at 2,000 rows that held up the result (see `presentationFor`).
        builtInputs?.candidates = remaining
        presentation = presentation.without(ids).with(selection: selection)
    }

    /// Leaves the result and reloads the list.
    public func dismissOutcome() async {
        guard case .finished = phase else { return }
        session += 1
        resultLists = nil
        phase = .list
        await refresh()
    }

    private func isSelectable(_ id: String) -> Bool {
        candidates?.candidates.contains { $0.worktree.id == id && $0.selectable } ?? false
    }

    /// A checkbox changes the count and the review button only: the rows read the selection themselves (issue #680).
    private func selectionChanged() {
        presentation = presentation.with(selection: selection)
    }

    /// Words the rows again on the main actor, for the person's own changes (sort, Show current) and for a seed or a
    /// failed refresh. It supersedes any build still running off the main actor.
    private func rebuild() {
        buildGeneration += 1
        guard let candidates else {
            presentation = .empty
            builtInputs = nil
            return
        }
        let inputs = CleanupBuildInputs(
            candidates: candidates, showCurrent: showCurrent, sort: sort, measuring: !feed.pollsExhausted,
            selectionOff: isFromLastTime, current: !isFromLastTime && loadError == nil && !connectionLost)
        presentation = presentationBuilder(inputs).with(selection: selection)
        builtInputs = inputs
    }
}

/// Everything the rows' words depend on. The selection is not in it: a row reads its checkbox from the selection, and
/// the count beside "Review removal…" is set on the main actor (`with(selection:)`).
struct CleanupBuildInputs: Equatable, Sendable {
    var candidates: CandidatesResult
    let showCurrent: Bool
    let sort: CleanupSort
    let measuring: Bool
    let selectionOff: Bool
    let current: Bool

    func make() -> CleanupPresentation {
        .make(
            candidates, selection: [], showCurrent: showCurrent, sort: sort, measuring: measuring,
            selectionOff: selectionOff, current: current)
    }
}
