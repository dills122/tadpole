import Foundation
import TadpoleClient
import TadpoleTestSupport
import XCTest
@testable import TadpoleCleanup

// A state machine for the Cleanup page (issue #1005, Refs #1003). `FuzzOracle` says what the page must show and send
// after each event, written from the safety rules and in literal words; it never asks the app how a row reads or whether
// a button should be on. A seed gives a list of events, the same list every time. A failure is cut down to the shortest
// list of events that still fails the same check and printed so it can be pasted into a regression test.

/// The made-up worktrees of every list.
let fuzzNames = ["ash", "birch", "cedar", "elm", "fir"]

func fuzzID(_ name: String) -> String { "wt_\(name)" }

/// The repository of the golden rows; the page under test shows that one.
let fuzzRepo = "repo_a1b2c3"

/// What a failed read says, in literal words.
let fuzzReadFailure = "The Tadpole service did not answer in time. Check the list before trying again."

/// What a review held for the list to be read says.
let fuzzRecheck = "Checking the list again before anything can be removed."

/// What a review that can no longer be confirmed says (treepool-671's candidate wording for #1003).
let fuzzStaleReview =
    "The list changed or could not be read again, so nothing can be removed from this check. Cancel, then review again."

/// An event that may mean anything on the list changed. `otherRepository` is one that must not.
enum FuzzHint: CaseIterable, Sendable { case repository, otherRepository, settings, resync, connected }

private func fuzzDecoded<P: Decodable>(_ type: P.Type, _ params: [String: Any]) throws -> P {
    var full: [String: Any] = ["subscription_id": "made-up", "seq": 1]
    full.merge(params) { $1 }
    return try TadpoleCoding.makeDecoder().decode(P.self, from: JSONSerialization.data(withJSONObject: full))
}

func fuzzWorktreeEvent(_ id: String, fields: [String]) throws -> ClientEvent {
    .notification(.worktreeChanged(try fuzzDecoded(WorktreeChanged.self, [
        "change": "updated", "repo_id": fuzzRepo, "worktree_id": id, "fields": fields,
    ])))
}

func fuzzEvent(_ hint: FuzzHint) throws -> ClientEvent {
    switch hint {
    case .repository, .otherRepository:
        let repo = hint == .repository ? fuzzRepo : "repo_other"
        return .notification(.repoChanged(try fuzzDecoded(RepoChanged.self, ["change": "updated", "repo_id": repo])))
    case .settings:
        return .notification(.settingsChanged(try fuzzDecoded(SettingsChanged.self, ["scope": "app"])))
    case .resync:
        return .notification(.resync(try fuzzDecoded(Resync.self, ["reason": "events_dropped"])))
    case .connected:
        return .connected
    }
}

/// What the service says about one worktree.
enum FuzzKind: CaseIterable, Sendable {
    /// Ready to remove, and may be picked.
    case ready
    /// Needs review, and may still be picked.
    case pickable
    /// Needs review, and may not be picked.
    case blocked
    /// In use: listed only under "Show current", never picked.
    case current
    /// Not listed.
    case gone
}

/// One row as the service answered it.
struct FuzzCard: Hashable, Sendable {
    let name: String
    let kind: FuzzKind
    /// The repository was paused, or a policy now refuses everything.
    let paused: Bool
    var id: String { fuzzID(name) }
    var group: CleanupGroup {
        switch kind {
        case .ready: .readyToRemove
        case .current: .current
        default: .needsReview
        }
    }
    var selectable: Bool { !paused && (kind == .ready || kind == .pickable) }
    /// Why it cannot be picked, in the words on screen. Nil when it can.
    var note: String? {
        if selectable { return nil }
        switch kind {
        case .ready: return "Not ready to remove"
        case .current: return "Used recently"
        default: return "Merge not confirmed against main"
        }
    }
    /// The one line under the row: the note, or why it is listed.
    var sentence: String {
        if let note { return note }
        return kind == .ready
            ? "Merged into main, clean, idle 46 days" : "Merge not confirmed against main, clean, idle 46 days"
    }
}

/// The service's truth. The page learns it only from a read.
struct FuzzWorld: Equatable {
    var kinds: [FuzzKind] = [.ready, .ready, .pickable, .blocked, .current]
    var paused = false
    var cards: [FuzzCard] {
        zip(fuzzNames, kinds).filter { $0.1 != .gone }.map { FuzzCard(name: $0.0, kind: $0.1, paused: paused) }
    }
}

func fuzzResult(_ cards: [FuzzCard]) throws -> CandidatesResult {
    try golden("cleanup.candidates") { r in
        let base = (r["candidates"] as! [[String: Any]])[0]
        r["candidates"] = cards.map { card -> [String: Any] in
            var candidate = base
            var w = candidate["worktree"] as! [String: Any]
            w["id"] = card.id
            w["branch"] = "feature/\(card.name)"
            w["path"] = "/Users/dev/code/acme-worktrees/\(card.name)"
            var merge = w["merge"] as! [String: Any]
            merge["state"] = card.kind == .ready ? "included" : "not_confirmed"
            w["merge"] = merge
            let reasons: [String] =
                switch card.kind {
                case .ready: ["idle_beyond_threshold", "integration_confirmed"]
                case .current: ["recently_active"]
                default: ["integration_unconfirmed"]
                }
            let group =
                switch card.group {
                case .readyToRemove: "ready_to_remove"
                case .needsReview: "needs_review"
                case .current: "current"
                }
            w["cleanup"] = ["group": group, "reasons": reasons]
            candidate["worktree"] = w
            candidate["selectable"] = card.selectable
            return candidate
        }
    }
}

enum FuzzPreview: CaseIterable, Sendable { case all, skipFirst, nothing, notADryRun, error }
enum FuzzRemoval: CaseIterable, Sendable { case ok, skipFirst, lostAfter, lostBefore, notSent }

/// One event. Indexes wrap around whatever is there when the event runs, and an event with nothing to act on does
/// nothing, so any sublist of a sequence is itself a sequence.
enum FuzzStep: Equatable, Sendable, CustomStringConvertible {
    case serviceRow(Int, FuzzKind)
    case servicePause(Bool)
    /// A read starts; its answer is what the service holds now.
    case ask
    /// One held read is answered, in any order; a negative number is the newest.
    case answer(Int)
    case failRead(Int)
    case disconnect
    case reconnect
    /// The list from the last time is painted, before the service has answered.
    case seed
    /// The service says one worktree changed.
    case changed(Int)
    /// The service says only one worktree's size changed.
    case measured(Int)
    case hint(FuzzHint)
    /// The window is hidden or the section left.
    case hidden
    /// The page is observed again, with no read of its own.
    case shown
    case tick(Int)
    case selectAll
    case clear
    case showCurrent
    case review
    case cancel
    case confirm
    case done
    case preview(Int, FuzzPreview)
    case removal(FuzzRemoval)
    /// In a hand-written list: this event is meant to change nothing here.
    indirect case ignored(FuzzStep)

    var description: String {
        switch self {
        case .serviceRow(let i, let k): ".serviceRow(\(i), .\(k))"
        case .servicePause(let on): ".servicePause(\(on))"
        case .ask: ".ask"
        case .answer(let k): ".answer(\(k))"
        case .failRead(let k): ".failRead(\(k))"
        case .disconnect: ".disconnect"
        case .reconnect: ".reconnect"
        case .seed: ".seed"
        case .changed(let i): ".changed(\(i))"
        case .measured(let i): ".measured(\(i))"
        case .hint(let h): ".hint(.\(h))"
        case .hidden: ".hidden"
        case .shown: ".shown"
        case .tick(let i): ".tick(\(i))"
        case .selectAll: ".selectAll"
        case .clear: ".clear"
        case .showCurrent: ".showCurrent"
        case .review: ".review"
        case .cancel: ".cancel"
        case .confirm: ".confirm"
        case .done: ".done"
        case .preview(let k, let r): ".preview(\(k), .\(r))"
        case .removal(let r): ".removal(.\(r))"
        case .ignored(let step): ".ignored(\(step))"
        }
    }
}

extension FuzzStep {
    /// One event of each kind. Cutting a failure down can put any of them first, before anything was read.
    static let oneOfEach: [FuzzStep] = [
        .serviceRow(0, .gone), .servicePause(true), .ask, .ignored(.answer(0)), .ignored(.failRead(0)), .disconnect,
        .ignored(.reconnect), .seed, .changed(0), .ignored(.measured(0)), .hint(.resync), .hidden, .ignored(.shown),
        .ignored(.tick(0)), .ignored(.selectAll), .ignored(.clear), .showCurrent, .ignored(.review), .ignored(.cancel),
        .ignored(.confirm), .ignored(.done), .ignored(.preview(0, .all)), .ignored(.removal(.ok)),
    ]
}

/// SplitMix64: a seed gives the same events on every Mac.
struct FuzzRandom: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}

enum FuzzSequence {
    /// Single events, plus short gestures (a review and its reply, a confirm and its reply) so that a random walk
    /// reaches the removal often enough. Anything may still arrive between or during them.
    static func make(seed: UInt64, count: Int) -> [FuzzStep] {
        var rng = FuzzRandom(state: seed)
        let newest = -1
        func below(_ n: Int) -> Int { Int.random(in: 0..<n, using: &rng) }
        // Some sequences start from the list of the last time, before any answer.
        var out: [FuzzStep] = below(5) == 0 ? [.seed, .tick(0), .selectAll, .ask, .answer(newest)] : [.ask, .answer(newest)]
        while out.count < count {
            switch below(126) {
            case 0..<16: out.append(.tick(below(fuzzNames.count)))
            case 16..<20: out.append(.selectAll)
            case 20..<23: out.append(.clear)
            case 23..<26: out.append(.showCurrent)
            case 26..<30: out.append(.review)
            case 30..<37: out += [.tick(below(fuzzNames.count)), .review, .preview(0, .all)]
            case 37..<41: out.append(.preview(below(3), FuzzPreview.allCases[below(FuzzPreview.allCases.count)]))
            case 41..<44: out.append(.cancel)
            case 44..<49: out.append(.confirm)
            case 49..<53: out += [.confirm, .removal(FuzzRemoval.allCases[below(FuzzRemoval.allCases.count)])]
            case 53..<56: out.append(.removal(FuzzRemoval.allCases[below(FuzzRemoval.allCases.count)]))
            case 56..<61: out += [.done, .answer(newest)]
            case 61..<72: out.append(.serviceRow(below(fuzzNames.count), FuzzKind.allCases[below(FuzzKind.allCases.count)]))
            case 72..<74: out.append(.servicePause(below(2) == 0))
            case 74..<80: out.append(.ask)
            case 80..<88: out.append(.answer(below(3)))
            case 88..<93: out += [.ask, .answer(newest)]
            case 93..<96: out.append(.failRead(below(3)))
            case 96..<98: out.append(.disconnect)
            case 98..<100: out.append(.reconnect)
            case 100..<103: out.append(.changed(below(fuzzNames.count)))
            case 103..<105: out.append(.measured(below(fuzzNames.count)))
            case 105..<107: out.append(.hint(FuzzHint.allCases[below(FuzzHint.allCases.count)]))
            case 107..<108: out += [.hidden, .answer(newest), .shown]
            case 108..<109: out.append(.seed)
            // A preview cancelled while it is on its way, then answered.
            case 109..<112: out += [.tick(below(fuzzNames.count)), .review, .cancel, .preview(0, .all)]
            // A ticked row that the next answer puts in another group (issue #966).
            case 118..<126:
                let row = below(fuzzNames.count)
                // One kind from each group. Back to the list first, since a sheet or a result takes no tick.
                let kind = [FuzzKind.ready, .blocked, .current][below(3)]
                out += [.cancel, .done, .ask, .answer(newest), .tick(row), .serviceRow(row, kind), .ask, .answer(newest)]
            // A whole removal from a freshly read list, so that each kind of reply is reached often.
            case 112..<117:
                out += [
                    .ask, .answer(newest), .tick(below(fuzzNames.count)), .review, .preview(0, .all), .confirm,
                    .removal(FuzzRemoval.allCases[below(FuzzRemoval.allCases.count)]),
                ]
            default: out += [.ask, .answer(newest), .tick(below(fuzzNames.count))]
            }
        }
        return out
    }
}

/// A service whose every answer the test releases by hand. It lives on the main actor, so a call is recorded in the
/// order the page made it and no test waits on a clock.
@MainActor
final class HeldCleanupService: CleanupPerformer {
    struct Send: Equatable, Sendable {
        let ids: [String]
        let dryRun: Bool
    }

    private(set) var readsAsked = 0
    /// Every `cleanup.remove` the page made, dry runs included.
    private(set) var sends: [Send] = []
    /// Calls that have come back to the model. The model is on the same actor, so it has run on to its next wait by
    /// the time another turn sees a call here.
    private(set) var returnedReads: Set<Int> = []
    private(set) var returnedSends: Set<Int> = []
    private var reads: [Int: CheckedContinuation<CandidatesResult, Error>] = [:]
    private var replies: [Int: CheckedContinuation<CleanupRemoveResult, Error>] = [:]

    func candidates(repoId: String?) async throws -> CandidatesResult {
        let call = readsAsked
        readsAsked += 1
        defer { returnedReads.insert(call) }
        return try await withCheckedThrowingContinuation { reads[call] = $0 }
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        let call = sends.count
        sends.append(Send(ids: worktreeIds, dryRun: dryRun))
        defer { returnedSends.insert(call) }
        return try await withCheckedThrowingContinuation { replies[call] = $0 }
    }

    func answer(read call: Int, _ result: Result<CandidatesResult, Error>) { reads.removeValue(forKey: call)?.resume(with: result) }
    func answer(send call: Int, _ result: Result<CleanupRemoveResult, Error>) { replies.removeValue(forKey: call)?.resume(with: result) }

    /// Ends every held call, at the end of a run.
    func abandon() {
        for c in reads.values { c.resume(throwing: CancellationError()) }
        for c in replies.values { c.resume(throwing: CancellationError()) }
        reads = [:]
        replies = [:]
    }
}

/// What the page must show and send. The rules, from #1003 (its owner comment of 2026-12-25, decision B of #992) and
/// treepool-671's candidate contract for it:
///
/// - Only a selectable row of an answered list can be ticked; a list from the last time takes no tick. A newer answer
///   drops the ticks it no longer allows. An older answer that lands late changes nothing.
/// - Review needs a current list. A failed refresh, a lost connection, a list-wide event, a hidden page or a finished
///   removal ends that until an answer asked for afterwards.
/// - A read that begins while another is open does the same, so only a read that ran alone makes the list current. The
///   last of the overlapped reads asks once more, unless the page is hidden or the newest read failed. A change to one ticked row does the same for that row.
///   Ticks, checkboxes, Select all and Clear stay usable.
/// - A repository change ends Review and Confirm the same way but leaves an open review standing (issue #1044): the
///   next current answer brings Confirm back, unless it shows a reviewed row differently or without it.
/// - An open preview or review goes stale on any list-wide one of those, or when a row it lists as to be removed is
///   reported changed, dropped or answered differently. A row the preview skipped does not count. It stays stale: only
///   a new review can be confirmed.
/// - Confirm sends exactly the ids the open review listed, once. A removal that was sent is never cancelled or replayed.
///   Lists asked for before it was sent or ended are discarded. Confirmed rows leave at once; any failed removal unticks
///   what was sent.
struct FuzzOracle: Equatable {
    enum Phase: Equatable {
        case list
        case previewing(token: Int, ids: [String])
        case reviewing([String])
        case removing([String])
        case finished
    }

    private(set) var shown: [FuzzCard] = []
    private(set) var hasList = false
    /// The list on screen is the one from the last time; the service has not answered yet.
    private(set) var cached = false
    /// The last read failed, and the page says so.
    private(set) var readError = false
    private(set) var isCurrent = false
    private(set) var ticks: Set<String> = []
    private(set) var showsCurrent = false
    private(set) var phase = Phase.list
    private(set) var sends: [HeldCleanupService.Send] = []
    private(set) var readsAsked = 0
    /// The last removal may or may not have happened, and the result must say so.
    private(set) var outcomeUnknown = false
    /// The open review can no longer be confirmed.
    var reviewStale: Bool {
        if listMoved { return true }
        guard case .reviewing(let ids) = phase else { return false }
        return !moved.isDisjoint(with: ids)
    }
    /// Something that concerns the whole list happened since Review was pressed.
    private var listMoved = false
    /// Rows reported or answered differently since Review was pressed.
    private var moved: Set<String> = []
    /// Successful answers to reads up to this token are dropped: a removal was sent or ended after they were asked.
    private var discardedUpTo = 0
    private var openReads = 0
    private var overlapped = false
    private var paused = false
    /// The open review's rows as they were when it was asked for.
    private var reviewed: [FuzzCard] = []
    /// Counts events; a read asked at a count answers for everything up to it.
    private var events = 0
    private var listChangedAt = 0
    private var rowChangedAt: [String: Int] = [:]
    private var newestRead = 0
    private var tokens = 0
    /// How often each thing worth testing happened, so a run in which nothing was possible cannot pass.
    private(set) var reached: [String: Int] = [:]

    /// What an event can change that matters: not the coverage counts, and not how many reads are still held.
    var effects: FuzzOracle {
        var copy = self
        copy.reached = [:]
        copy.openReads = 0
        copy.overlapped = false
        return copy
    }

    var visible: [FuzzCard] { shown.filter { showsCurrent || $0.group != .current } }
    func boxEnabled(_ card: FuzzCard) -> Bool { !cached && card.selectable }
    var canReview: Bool {
        phase == .list && !cached && isCurrent && !ticks.isEmpty && ticks.isDisjoint(with: rowChangedAt.keys)
    }
    var canClear: Bool { phase == .list && !ticks.isEmpty }
    var canConfirm: Bool {
        guard case .reviewing(let ids) = phase else { return false }
        return !reviewStale && !ids.isEmpty && isCurrent
    }
    var offersSelectAll: Bool { !cached && shown.contains { $0.group == .readyToRemove && $0.selectable } }
    var summary: String { ticks.isEmpty ? "Nothing selected" : "\(ticks.count) selected" }

    private var underReview: [String] {
        switch phase {
        case .previewing(_, let ids), .reviewing(let ids): ids
        default: []
        }
    }

    private func pickable(_ id: String) -> Bool { !cached && shown.contains { $0.id == id && $0.selectable } }
    private mutating func count(_ what: String) { reached[what, default: 0] += 1 }

    /// Returns the read's token and what it is asked after.
    mutating func asked() -> (token: Int, after: Int) {
        tokens += 1
        newestRead = tokens
        readsAsked += 1
        let after = events
        openReads += 1
        overlapped = openReads > 1
        if overlapped {
            count("reads overlapped")
            listChanged()
        }
        return (tokens, after)
    }

    /// A held read ended, answered, failed or dropped. Returns the follow-up read when one is asked.
    mutating func ended() -> (token: Int, after: Int)? {
        openReads -= 1
        guard overlapped, openReads == 0, !paused, !readError else { return nil }
        overlapped = false
        count("read again after an overlap")
        return asked()
    }

    mutating func answered(token: Int, after: Int, cards: [FuzzCard]) {
        guard token == newestRead, token > discardedUpTo else { return count("late read ignored") }
        if shown.contains(where: { before in ticks.contains(before.id) && cards.contains { $0.id == before.id && $0.group != before.group } }) {
            count("ticked row changed group")
        }
        shown = cards
        hasList = true
        cached = false
        readError = false
        isCurrent = listChangedAt <= after
        rowChangedAt = rowChangedAt.filter { $0.value > after }
        let kept = ticks.filter { id in cards.contains { $0.id == id && $0.selectable } }
        if kept != ticks { count("tick dropped by an answer") }
        ticks = kept
        for id in underReview where reviewed.first(where: { $0.id == id }) != cards.first(where: { $0.id == id }) {
            rowMoved(id)
        }
    }

    mutating func seeded(_ cards: [FuzzCard]) {
        // As the app: a list is painted from the last time only while there is none, whether an answer or an earlier
        // paint brought it.
        guard !hasList else { return }
        shown = cards
        hasList = true
        cached = true
        isCurrent = false
        count("painted from the last time")
    }

    private mutating func listMovedUnderReview() {
        switch phase {
        case .previewing, .reviewing:
            if !reviewStale { count("review went stale") }
            listMoved = true
        case .list, .removing, .finished:
            break
        }
    }

    private mutating func rowMoved(_ id: String) {
        let before = reviewStale
        moved.insert(id)
        if !before, reviewStale { count("review went stale") }
    }

    mutating func readFailed(token: Int) {
        guard token == newestRead else { return count("late read ignored") }
        isCurrent = false
        readError = true
        count("read failed")
        listMovedUnderReview()
    }

    /// Only a read asked from now on makes the list current again.
    private mutating func hold() {
        events += 1
        listChangedAt = events
        isCurrent = false
    }

    /// A commit anywhere in the repository, or a pause. An open review waits for the next answer, which is compared
    /// with it row by row.
    mutating func repositoryChanged() {
        hold()
        count("repository changed")
    }

    /// A lost connection, or an event that may concern every row.
    mutating func listChanged() {
        hold()
        count("whole list invalidated")
        listMovedUnderReview()
    }

    mutating func rowChanged(_ id: String) {
        events += 1
        rowChangedAt[id] = events
        if ticks.contains(id) { count("ticked row reported changed") }
        if underReview.contains(id) { rowMoved(id) }
    }

    mutating func observedAgain() { paused = false }

    mutating func hidden() {
        paused = true
        newestRead = 0
        count("page hidden")
        listChanged()
    }

    mutating func tick(_ id: String) {
        guard phase == .list, pickable(id) else { return count("tick refused") }
        if ticks.remove(id) == nil { ticks.insert(id) }
        count("ticked or unticked")
    }

    mutating func selectAll() {
        guard phase == .list, offersSelectAll else { return }
        let ready = shown.filter { $0.group == .readyToRemove && $0.selectable }.map(\.id)
        guard !ticks.isSuperset(of: ready) else { return }
        ticks.formUnion(ready)
        count("select all")
    }

    mutating func clear() {
        guard canClear else { return }
        ticks = []
        count("cleared")
    }

    mutating func toggleShowCurrent() { showsCurrent.toggle() }

    /// The preview's token when one is asked for.
    mutating func review() -> (token: Int, ids: [String])? {
        guard canReview else {
            if phase == .list, !ticks.isEmpty { count("review refused on a stale list") }
            return nil
        }
        tokens += 1
        let ids = ticks.sorted()
        listMoved = false
        moved = []
        reviewed = shown.filter { ticks.contains($0.id) }
        phase = .previewing(token: tokens, ids: ids)
        sends.append(.init(ids: ids, dryRun: true))
        count("previewed")
        return (tokens, ids)
    }

    mutating func previewed(token: Int, _ reply: FuzzPreview) {
        guard case .previewing(token, let ids) = phase else { return count("late preview ignored") }
        switch reply {
        case .all: phase = .reviewing(ids)
        case .skipFirst: phase = .reviewing(Array(ids.dropFirst()))
        case .nothing: phase = .reviewing([])
        case .notADryRun, .error: phase = .finished
        }
        if case .reviewing = phase, reviewStale { count("review went stale") }
        outcomeUnknown = false
    }

    mutating func cancel() {
        switch phase {
        case .previewing, .reviewing:
            phase = .list
            count("review cancelled")
        case .removing:
            count("cancel refused during removal")
        case .list, .finished:
            break
        }
    }

    /// The ids sent for real, when they are.
    mutating func confirm() -> [String]? {
        guard canConfirm, case .reviewing(let ids) = phase else {
            if case .reviewing = phase { count("confirm refused") }
            return nil
        }
        phase = .removing(ids)
        discardedUpTo = tokens
        sends.append(.init(ids: ids, dryRun: false))
        count("removal sent")
        return ids
    }

    /// The ids the service removed.
    mutating func removalAnswered(_ reply: FuzzRemoval) -> [String] {
        guard case .removing(let ids) = phase else { return [] }
        phase = .finished
        outcomeUnknown = reply == .lostAfter || reply == .lostBefore
        discardedUpTo = tokens
        isCurrent = false
        switch reply {
        case .ok, .skipFirst:
            let removed = reply == .ok ? ids : Array(ids.dropFirst())
            ticks = []
            shown.removeAll { removed.contains($0.id) }
            count("removed")
            return removed
        case .lostAfter, .lostBefore:
            ticks.subtract(ids)
            count("outcome lost")
            return reply == .lostAfter ? ids : []
        case .notSent:
            ticks.subtract(ids)
            count("removal not sent")
            return []
        }
    }

    /// Done on a result: back to the list, which reads again. Returns that read.
    mutating func done() -> (token: Int, after: Int)? {
        guard phase == .finished else { return nil }
        phase = .list
        return asked()
    }
}

/// The page under test. The person's events go through this, so one layer calls the model and another presses controls.
/// An event only starts its work. The run sees it end at the fake service, which every read and removal goes through.
@MainActor
protocol FuzzSubject: AnyObject {
    var service: HeldCleanupService { get }
    var model: CleanupModel { get }
    func tick(_ id: String)
    func selectAll()
    func clear()
    func showCurrent()
    func review()
    func cancel()
    func confirm()
    func done()
    /// Lays out and draws whatever changed.
    func draw()
    /// Nil when what this layer can see is what `oracle` says. Otherwise the check that failed and what was found.
    func mismatch(_ oracle: FuzzOracle) -> FuzzMismatch?
    func close()
}

struct FuzzMismatch: Equatable {
    let check: String
    let detail: String
}

struct FuzzFailure {
    /// The index of the first event after which the page was wrong.
    let step: Int
    let mismatch: FuzzMismatch
}

/// The checks that need no rendering, for every layer.
@MainActor
func fuzzModelMismatch(_ subject: FuzzSubject, _ oracle: FuzzOracle) -> FuzzMismatch? {
    let model = subject.model
    func wrong(_ check: String, _ expected: Any, _ found: Any) -> FuzzMismatch {
        FuzzMismatch(check: check, detail: "expected \(expected), found \(found)")
    }
    // First the calls: they are what can remove something.
    if subject.service.sends != oracle.sends { return wrong("cleanup.remove calls", oracle.sends, subject.service.sends) }
    if subject.service.readsAsked != oracle.readsAsked { return wrong("reads asked", oracle.readsAsked, subject.service.readsAsked) }
    if model.selection != oracle.ticks { return wrong("ticks", oracle.ticks.sorted(), model.selection.sorted()) }
    let samePhase =
        switch (oracle.phase, model.phase) {
        case (.list, .list), (.previewing, .previewing), (.removing, .removing), (.finished, .finished): true
        case (.reviewing(let ids), .reviewing(let review)): review.willRemove.map(\.id) == ids
        default: false
        }
    if !samePhase { return wrong("phase", oracle.phase, model.phase) }
    if oracle.outcomeUnknown, case .finished(let outcome) = model.phase, !outcome.message.contains("may be partly or fully deleted") {
        return wrong("lost outcome wording", "may be partly or fully deleted", outcome.message)
    }
    if model.hasLoaded != oracle.hasList { return wrong("has a list", oracle.hasList, model.hasLoaded) }
    if model.isFromLastTime != oracle.cached { return wrong("list from the last time", oracle.cached, model.isFromLastTime) }
    if (model.loadError != nil) != oracle.readError { return wrong("read error", oracle.readError, model.loadError ?? "none") }
    if model.canReview != oracle.canReview { return wrong("Review allowed", oracle.canReview, model.canReview) }
    if model.canConfirm != oracle.canConfirm { return wrong("Confirm allowed", oracle.canConfirm, model.canConfirm) }
    let rows = Set(model.presentation.groups.flatMap { g in g.rows.map { "\($0.id) \(g.group) \($0.selectable)" } })
    let expected = Set(oracle.visible.map { "\($0.id) \($0.group) \(oracle.boxEnabled($0))" })
    if rows != expected { return wrong("rows", expected.sorted(), rows.sorted()) }
    if model.presentation.selectionText != oracle.summary { return wrong("summary", oracle.summary, model.presentation.selectionText) }
    return nil
}

extension FuzzStep {
    /// A review of one row is open when its repository is reported changed (issue #1044). A `.confirm` that is not
    /// marked ignored sends the removal, so each list says whether Confirm came back.
    static let repositoryChanges: [(name: String, steps: [FuzzStep])] = {
        let open: [FuzzStep] = [
            .ask, .answer(0), .tick(0), .review, .preview(0, .all), .hint(.repository), .ignored(.confirm),
        ]
        let read: [FuzzStep] = [.ask, .answer(0)]
        let stays: [FuzzStep] = [.ignored(.confirm)]
        let back: [FuzzStep] = [.serviceRow(0, .ready)] + read + stays
        return [
            ("unrelated commit", open + read + [.confirm]),
            ("reviewed row changed", open + [.serviceRow(0, .pickable)] + read + stays + back),
            ("reviewed row missing", open + [.serviceRow(0, .gone)] + read + stays + back),
            // An answer asked for before the latest change, or overtaken by a newer read, brings nothing back.
            ("second change during the read",
             open + [.ask, .hint(.repository), .ignored(.answer(0))] + stays + read + [.confirm]),
            // A busy repository: every read is answered and matches, and is already behind. Confirm is back after a
            // quiet one.
            ("change after change",
             open + Array(repeating: [.ask, .hint(.repository), .ignored(.answer(0)), .ignored(.confirm)], count: 3)
                 .flatMap { $0 } + read + [.confirm]),
            ("failed read", open + [.ask, .failRead(0)] + read + stays),
            ("overlapped read", open + [.ask, .ask, .ignored(.answer(0)), .answer(0), .answer(0)] + stays),
            ("hidden window", open + [.hidden, .shown] + read + stays),
            // The service never answers, and the client gives the read up after its time limit.
            ("read never answered", open + [.ask] + stays + [.failRead(0)] + stays),
        ]
    }()
}

/// A held call was answered and the page had not finished with it when the time limit ran out.
struct FuzzUnfinished: Error, CustomStringConvertible {
    let call: String
    let limit: Duration
    var description: String { "reply not finished: \(call) after \(limit)" }
}

/// Set when a piece of work has ended.
@MainActor
final class FuzzFlag {
    private(set) var isSet = false

    static func after(_ work: @escaping @MainActor () async -> Void) -> FuzzFlag {
        let flag = FuzzFlag()
        Task {
            await work()
            flag.isSet = true
        }
        return flag
    }

    func wait(for limit: Duration = .seconds(10)) async {
        let ended = await FuzzRun.wait(limit) { isSet }
        XCTAssertTrue(ended, "the work did not end in \(limit)")
    }
}

/// Runs one list of events against one fresh page.
@MainActor
struct FuzzRun {
    let subject: FuzzSubject
    private(set) var oracle = FuzzOracle()
    private var world = FuzzWorld()
    /// Held reads. One asked while the service is away cannot be answered, only failed.
    private var reads: [(call: Int, token: Int, after: Int, cards: [FuzzCard], offline: Bool)] = []
    private var offline = false
    private var previews: [(call: Int, token: Int, ids: [String])] = []
    private var sentRemoval: Int?
    private var patience = Duration.zero

    init(_ subject: FuzzSubject) { self.subject = subject }

    /// Runs the events until the page is wrong. `patience` is only the hang guard for a state that never comes: a right
    /// page passes as soon as it is right, however slow the Mac is.
    mutating func run(_ steps: [FuzzStep], patience: Duration, scripted: Bool) async -> FuzzFailure? {
        self.patience = patience
        defer {
            subject.service.abandon()
            subject.close()
        }
        for (index, step) in steps.enumerated() {
            let before = (oracle.effects, world, offline)
            do { try await apply(step) } catch {
                return FuzzFailure(step: index, mismatch: FuzzMismatch(check: "harness", detail: "\(error)"))
            }
            await Self.turns()
            subject.draw()
            if let mismatch = await settled(patience) { return FuzzFailure(step: index, mismatch: mismatch) }
            // A hand-written list that stops doing what it says would pass for nothing. Generated ones may skip.
            let marked = if case .ignored = step { true } else { false }
            if scripted, (before == (oracle.effects, world, offline)) != marked {
                let detail = marked ? "\(step) is marked ignored and acted" : "\(step) changed nothing and is not marked ignored"
                return FuzzFailure(step: index, mismatch: FuzzMismatch(check: "script", detail: detail))
            }
        }
        return nil
    }

    /// Lets the work already queued on the main actor run first.
    static func turns() async {
        for _ in 0..<4 { await Task { @MainActor in }.value }
    }

    /// Waits for `done`, never longer than `limit`. False when the limit ran out first.
    static func wait(_ limit: Duration, until done: () -> Bool) async -> Bool {
        let start = ContinuousClock.now
        while !done() {
            if ContinuousClock.now - start >= limit { return false }
            await turns()
        }
        return true
    }

    /// The one way a held read is answered, whoever asked it: an event, Done, Cancel or the page itself. Returns when
    /// the page has finished with the answer. The newest read goes on to build its rows off the main actor, and the
    /// feed says when that ends, or the read asks again. An older one is dropped as it arrives.
    private func release(read call: Int, _ result: Result<CandidatesResult, Error>) async throws {
        let service = subject.service
        let model = subject.model
        let asked = service.readsAsked
        let newest = call == asked - 1 ? FuzzFlag.after { await model.feed.untilNewestReadEnds() } : nil
        service.answer(read: call, result)
        let finished = await Self.wait(patience) {
            service.returnedReads.contains(call) && (newest?.isSet ?? true || service.readsAsked > asked)
        }
        guard finished else { throw FuzzUnfinished(call: "cleanup.candidates \(call)", limit: patience) }
    }

    /// The same for a preview or a removal. The page handles the reply with no further wait.
    private func release(send call: Int, _ result: Result<CleanupRemoveResult, Error>) async throws {
        let service = subject.service
        service.answer(send: call, result)
        let finished = await Self.wait(patience) { service.returnedSends.contains(call) }
        guard finished else { throw FuzzUnfinished(call: "cleanup.remove \(call)", limit: patience) }
    }

    private func settled(_ patience: Duration) async -> FuzzMismatch? {
        let start = ContinuousClock.now
        while let mismatch = subject.mismatch(oracle) {
            if ContinuousClock.now - start > patience { return mismatch }
            await Self.turns()
            subject.draw()
        }
        return nil
    }

    private mutating func apply(_ step: FuzzStep) async throws {
        let service = subject.service
        switch step {
        case .ignored(let step): try await apply(step)
        case .serviceRow(let i, let kind): world.kinds[i % fuzzNames.count] = kind
        case .servicePause(let on): world.paused = on
        case .ask:
            let call = service.readsAsked
            let model = subject.model
            let read = oracle.asked()
            reads.append((call, read.token, read.after, world.cards, offline))
            Task { await model.refresh() }
        case .answer(let k), .failRead(let k):
            guard !reads.isEmpty else { return }
            let read = reads.remove(at: k < 0 ? reads.count - 1 : k % reads.count)
            let call = service.readsAsked
            let result: Result<CandidatesResult, Error>
            if case .answer = step, !read.offline {
                oracle.answered(token: read.token, after: read.after, cards: read.cards)
                result = .success(try fuzzResult(read.cards))
            } else {
                oracle.readFailed(token: read.token)
                result = .failure(ClientError.timeout)
            }
            if let next = oracle.ended() { reads.append((call, next.token, next.after, world.cards, offline)) }
            try await release(read: read.call, result)
        case .disconnect:
            offline = true
            oracle.listChanged()
            subject.model.setConnected(false)
        case .reconnect:
            offline = false
            subject.model.setConnected(true)
        case .seed:
            oracle.seeded(world.cards)
            subject.model.seed(try fuzzResult(world.cards))
        case .changed(let i):
            let id = fuzzID(fuzzNames[i % fuzzNames.count])
            oracle.rowChanged(id)
            _ = subject.model.hear(try fuzzWorktreeEvent(id, fields: ["local_changes"]))
        case .measured(let i):
            _ = subject.model.hear(try fuzzWorktreeEvent(fuzzID(fuzzNames[i % fuzzNames.count]), fields: ["space"]))
        case .hint(let hint):
            switch hint {
            case .repository: oracle.repositoryChanged()
            case .otherRepository: break
            case .settings, .resync, .connected: oracle.listChanged()
            }
            _ = subject.model.hear(try fuzzEvent(hint))
        case .hidden:
            oracle.hidden()
            subject.model.pause()
        case .shown:
            oracle.observedAgain()
            subject.model.observe(AsyncStream { $0.finish() }, refreshNow: false)
        case .tick(let i):
            // Also rows that are gone or hidden: a stray call for one must do nothing. A rendered layer has no box then.
            let id = fuzzID(fuzzNames[i % fuzzNames.count])
            oracle.tick(id)
            subject.tick(id)
        case .selectAll:
            oracle.selectAll()
            subject.selectAll()
        case .clear:
            oracle.clear()
            subject.clear()
        case .showCurrent:
            oracle.toggleShowCurrent()
            // The page draws this box only with a list, and the model takes the call without one. So before a list no
            // layer looks for the box. Every other event a page cannot offer yet is one the model refuses too.
            if oracle.hasList { subject.showCurrent() } else { subject.model.setShowCurrent(!subject.model.showCurrent) }
        case .review:
            let call = service.sends.count
            let preview = oracle.review()
            subject.review()
            if let preview { previews.append((call, preview.token, preview.ids)) }
        case .cancel:
            // A result has a Done button and no Cancel.
            guard oracle.phase != .finished else { return }
            oracle.cancel()
            subject.cancel()
        case .confirm:
            let call = service.sends.count
            let sent = oracle.confirm()
            subject.confirm()
            if sent != nil { sentRemoval = call }
        case .done:
            let call = service.readsAsked
            let read = oracle.done()
            subject.done()
            if let read { reads.append((call, read.token, read.after, world.cards, offline)) }
        case .preview(let k, let reply):
            guard !previews.isEmpty else { return }
            let preview = previews.remove(at: k % previews.count)
            oracle.previewed(token: preview.token, reply)
            try await release(send: preview.call, try Self.previewResult(reply, preview.ids))
        case .removal(let reply):
            guard let sent = sentRemoval else { return }
            sentRemoval = nil
            let ids = service.sends[sent].ids
            for id in oracle.removalAnswered(reply) {
                if let i = fuzzNames.firstIndex(where: { fuzzID($0) == id }) { world.kinds[i] = .gone }
            }
            try await release(send: sent, try Self.removalResult(reply, ids))
        }
    }

    private static func previewResult(_ reply: FuzzPreview, _ ids: [String]) throws -> Result<CleanupRemoveResult, Error> {
        let all = ids.map { removal($0, status: "removed") }
        let skipped = ids.map { removal($0, status: "skipped", reason: "busy") }
        switch reply {
        case .all: return .success(try removeResult(dryRun: true, removed: all))
        case .skipFirst:
            return .success(try removeResult(dryRun: true, removed: Array(all.dropFirst()), skipped: Array(skipped.prefix(1))))
        case .nothing: return .success(try removeResult(dryRun: true, skipped: skipped))
        case .notADryRun: return .success(try removeResult(dryRun: false, removed: all))
        case .error: return .failure(ClientError.timeout)
        }
    }

    private static func removalResult(_ reply: FuzzRemoval, _ ids: [String]) throws -> Result<CleanupRemoveResult, Error> {
        let all = ids.map { removal($0, status: "removed") }
        switch reply {
        case .ok: return .success(try removeResult(dryRun: false, removed: all))
        case .skipFirst:
            let skipped = ids.prefix(1).map { removal($0, status: "skipped", reason: "busy") }
            return .success(try removeResult(dryRun: false, removed: Array(all.dropFirst()), skipped: skipped))
        case .lostAfter, .lostBefore: return .failure(ClientError.connectionLost)
        case .notSent: return .failure(ClientError.notConnected)
        }
    }
}

/// Runs seeds and event lists against one layer, and reports a failure in a form that can be rerun.
@MainActor
struct CleanupFuzz {
    let layer: String
    /// How long cutting a failure down may take. A rendered list costs seconds, so there the report may be a few events
    /// longer than it could be. It never changes whether a run passes.
    var shrinkBudget = Duration.seconds(30)
    let make: () -> FuzzSubject

    /// Runs the events on a fresh page.
    /// `scripted` is for hand-written lists: an event that changes nothing fails unless it is marked `.ignored`.
    func run(_ steps: [FuzzStep], patience: Duration = .seconds(10), scripted: Bool = false) async -> (
        failure: FuzzFailure?, oracle: FuzzOracle
    ) {
        var run = FuzzRun(make())
        let failure = await run.run(steps, patience: patience, scripted: scripted)
        return (failure, run.oracle)
    }

    /// The shortest sublist of `steps` this finds that still fails the same check.
    func shrink(_ steps: [FuzzStep], failing check: String) async -> [FuzzStep] {
        // A wait that ran out proves nothing at 100 ms, so such a failure is not cut down, and no shorter list that
        // runs out of time counts as any other failure.
        guard check != "harness" else { return steps }
        var best = steps
        var size = max(best.count / 2, 1)
        let deadline = ContinuousClock.now + shrinkBudget
        var tries = 0
        while tries < 300, ContinuousClock.now < deadline {
            var i = 0
            var cut = false
            while i < best.count, tries < 300, ContinuousClock.now < deadline {
                var candidate = best
                candidate.removeSubrange(i..<min(i + size, candidate.count))
                tries += 1
                if let failure = await run(candidate, patience: .milliseconds(100)).failure, failure.mismatch.check == check {
                    best = Array(candidate.prefix(failure.step + 1))
                    cut = true
                } else {
                    i += size
                }
            }
            if size == 1, !cut { break }
            size = max(size / 2, 1)
        }
        return best
    }

    /// Nil when the events pass; otherwise the report, with the shortest failing list.
    func report(_ steps: [FuzzStep], seed: UInt64?, patience: Duration = .seconds(10)) async -> String? {
        guard let failure = await run(steps, patience: patience).failure else { return nil }
        let whole = Array(steps.prefix(failure.step + 1))
        var shortest = await shrink(whole, failing: failure.mismatch.check)
        // At 100 ms a page that is only slow can read as a wrong one: a cut list must fail the same way with the full wait.
        if shortest != whole, await run(shortest, patience: patience).failure?.mismatch.check != failure.mismatch.check {
            shortest = whole
        }
        let source = seed.map { "seed \($0)" } ?? "a fixed list"
        var lines = [
            "CLEANUP-FUZZ \(layer) failed: \(source), first wrong after step \(failure.step + 1) of \(steps.count) (\(steps[failure.step])).",
            "Check \"\(failure.mismatch.check)\": \(failure.mismatch.detail)",
            "Shortest failing list (\(shortest.count) steps): [\(shortest.map(\.description).joined(separator: ", "))]",
        ]
        if let seed {
            lines.append(
                "Rerun: TADPOLE_FUZZ_SEED=\(seed) scripts/heavy.sh swift test --jobs 2 --package-path app --filter \(layer)")
        }
        return lines.joined(separator: "\n")
    }

    /// Runs each seed, or only `TADPOLE_FUZZ_SEED`, and stops at the first failure. Returns what was reached, or nil
    /// after a failure, when the counts stop short and say nothing.
    func check(seeds: [UInt64], steps: Int, file: StaticString = #filePath, line: UInt = #line) async -> [String: Int]? {
        let only = ProcessInfo.processInfo.environment["TADPOLE_FUZZ_SEED"].flatMap(UInt64.init)
        var reached: [String: Int] = [:]
        for seed in only.map({ [$0] }) ?? seeds {
            let events = FuzzSequence.make(seed: seed, count: steps)
            let outcome = await run(events)
            reached.merge(outcome.oracle.reached, uniquingKeysWith: +)
            guard outcome.failure != nil else { continue }
            let report = await report(events, seed: seed) ?? "seed \(seed) failed once and then passed: the harness is not deterministic"
            print(report)
            XCTFail(report, file: file, line: line)
            return nil
        }
        print("CLEANUP-FUZZ \(layer) reached: \(reached.sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value)" }.joined(separator: ", "))")
        return reached
    }

    /// Fails when any of `floors` was not reached often enough: a page with everything off would otherwise pass. A run of
    /// one chosen seed is not held to them.
    static func assertReached(_ reached: [String: Int]?, atLeast floors: [String: Int], file: StaticString = #filePath, line: UInt = #line) {
        guard let reached, ProcessInfo.processInfo.environment["TADPOLE_FUZZ_SEED"] == nil else { return }
        for (what, floor) in floors {
            XCTAssertGreaterThanOrEqual(reached[what] ?? 0, floor, "the events did not exercise \"\(what)\"", file: file, line: line)
        }
    }
}
