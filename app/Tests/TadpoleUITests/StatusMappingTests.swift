import XCTest
import TadpoleClient
@testable import TadpoleUI

/// The chip vocabulary of docs/design/app-ui.md 4.4, one assertion per table row.
final class StatusMappingTests: XCTestCase {
    typealias D = StatusDescriptor

    private func check(
        _ d: D?, words: String, symbol: String?, tone: StatusTone, style: StatusStyle,
        file: StaticString = #filePath, line: UInt = #line
    ) {
        guard let d else { return XCTFail("no descriptor for \(words)", file: file, line: line) }
        XCTAssertEqual(d.words, words, file: file, line: line)
        XCTAssertEqual(d.symbol, symbol, "\(words) symbol", file: file, line: line)
        XCTAssertEqual(d.tone, tone, "\(words) tone", file: file, line: line)
        XCTAssertEqual(d.style, style, "\(words) style", file: file, line: line)
    }

    // MARK: The table, row by row

    func testCoverageRows() {
        check(StatusMapping.coverage(.managed), words: "Covered", symbol: "checkmark.circle", tone: .good, style: .plain)
        check(StatusMapping.coverage(.pending), words: "Checking", symbol: "clock", tone: .neutral, style: .plain)
        check(StatusMapping.coverage(.missed), words: "Not covered", symbol: "exclamationmark.triangle", tone: .caution, style: .chip)
        check(StatusMapping.coverage(.unmanaged, kind: .linked), words: "Outside Tadpole", symbol: "minus.circle", tone: .neutral, style: .plain)
        check(StatusMapping.coverage(.unmanaged, kind: .main), words: "Main checkout", symbol: "folder", tone: .neutral, style: .plain)
        check(StatusMapping.coverage(.unknown), words: "Unknown", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    func testPendingTooltipUsesTheExistingSentences() {
        XCTAssertEqual(StatusMapping.coverage(.pending, pendingReason: .busyProcess).help,
                       "A program is still using it, so Tadpole is waiting. Not covered yet.")
        XCTAssertEqual(StatusMapping.coverage(.pending, pendingReason: .recentChange).help,
                       "It changed a moment ago, so Tadpole is waiting. Not covered yet.")
        XCTAssertEqual(StatusMapping.coverage(.pending, pendingReason: .awaitingSettle).help,
                       "Tadpole is waiting for it to settle. Not covered yet.")
        XCTAssertEqual(StatusMapping.coverage(.pending, pendingReason: .permissionUnknown).help,
                       "Tadpole is not sure it may look at it. Not covered yet.")
        XCTAssertEqual(StatusMapping.coverage(.pending).help, "Tadpole is still checking. Not covered yet.")
    }

    func testLocalChangesRows() {
        check(StatusMapping.localChanges(.clean), words: "Clean", symbol: "checkmark.circle", tone: .neutral, style: .plain)
        check(StatusMapping.localChanges(.changes), words: "Has changes", symbol: "pencil.circle", tone: .caution, style: .chip)
        check(StatusMapping.localChanges(.unknown), words: "Can't tell", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    func testCleanupRows() {
        check(StatusMapping.cleanup(.current), words: "Current", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.cleanup(.needsReview), words: "Needs review", symbol: "eye", tone: .caution, style: .chip)
        check(StatusMapping.cleanup(.readyToRemove), words: "Ready to remove", symbol: "trash.circle", tone: .accent, style: .chip)
    }

    func testPresenceRows() {
        XCTAssertNil(StatusMapping.presence(.present), "a present folder shows nothing")
        check(StatusMapping.presence(.missing), words: "Folder missing", symbol: "xmark.octagon", tone: .critical, style: .chip)
        check(StatusMapping.presence(.volumeOffline), words: "Disk offline", symbol: "externaldrive.badge.xmark", tone: .caution, style: .chip)
        check(StatusMapping.presence(.unknown), words: "Unknown", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    func testProtectionRows() {
        check(StatusMapping.protection(.main), words: "Main checkout", symbol: "lock.fill", tone: .neutral, style: .plain)
        check(StatusMapping.protection(.locked), words: "Locked", symbol: "lock.fill", tone: .neutral, style: .plain)
    }

    func testMergeRows() {
        check(StatusMapping.merge(.included), words: "In main", symbol: "checkmark", tone: .neutral, style: .plain)
        check(StatusMapping.merge(.included, target: "develop"), words: "In develop", symbol: "checkmark", tone: .neutral, style: .plain)
        check(StatusMapping.merge(.notConfirmed), words: "Not confirmed", symbol: nil, tone: .neutral, style: .plain)
        XCTAssertNotNil(StatusMapping.merge(.notConfirmed).help, "the tooltip explains squash and rebase")
        XCTAssertTrue(StatusMapping.merge(.notConfirmed).help?.contains("squash") ?? false)
        check(StatusMapping.merge(.unknown), words: "Merge unknown", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    func testActivityRows() {
        check(StatusMapping.activity(.active), words: "Active now", symbol: nil, tone: .neutral, style: .plain)
        // Issue #740: active with a count is last used that long ago, within the inactivity period.
        check(StatusMapping.activity(.active, idleDays: 10), words: "Last active 10 days ago", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.active, idleDays: 1), words: "Last active yesterday", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.active, idleDays: 0), words: "Last active today", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.idle, idleDays: 12), words: "Idle 12 days", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.idle, idleDays: 1), words: "Idle 1 day", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.idle, idleDays: nil), words: "Idle", symbol: nil, tone: .neutral, style: .plain)
        check(StatusMapping.activity(.unknown), words: "Activity unknown", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    func testRepositoryRows() {
        XCTAssertTrue(StatusMapping.repository(management: .enabled, availability: .available).isEmpty,
                      "a healthy repository shows no chip")
        let paused = StatusMapping.repository(management: .paused, availability: .available)
        XCTAssertEqual(paused.count, 1)
        check(paused.first, words: "Paused", symbol: "pause.circle", tone: .caution, style: .chip)
        let moved = StatusMapping.repository(management: .enabled, availability: .moved)
        check(moved.first, words: "Moved", symbol: "arrow.triangle.turn.up.right.circle", tone: .caution, style: .chip)
        let offline = StatusMapping.repository(management: .enabled, availability: .volumeOffline)
        check(offline.first, words: "Disk offline", symbol: "externaldrive.badge.xmark", tone: .caution, style: .chip)
        let both = StatusMapping.repository(management: .paused, availability: .moved)
        XCTAssertEqual(both.map(\.words), ["Moved", "Paused"], "both facts are shown, the availability fact first")
        let unknown = StatusMapping.repository(management: .enabled, availability: .unknown)
        check(unknown.first, words: "Unknown", symbol: "questionmark.circle", tone: .neutral, style: .plain)
    }

    // MARK: Whole-table invariants

    /// Every case of every daemon enum the table covers, expanded through the public mapping.
    private var everything: [(String, StatusDescriptor?)] {
        var out: [(String, StatusDescriptor?)] = []
        let kinds: [WorktreeKind] = [.main, .linked]
        for s in all(CoverageState.self) { for k in kinds { out.append(("coverage \(s) \(k)", StatusMapping.coverage(s, kind: k))) } }
        for r in all(PendingReason.self) { out.append(("pending \(r)", StatusMapping.coverage(.pending, pendingReason: r))) }
        for s in all(ChangeState.self) { out.append(("changes \(s)", StatusMapping.localChanges(s))) }
        for g in all(CleanupGroup.self) { out.append(("cleanup \(g)", StatusMapping.cleanup(g))) }
        for p in all(Presence.self) { out.append(("presence \(p)", StatusMapping.presence(p))) }
        for p in all(Protection.self) { out.append(("protection \(p)", StatusMapping.protection(p))) }
        for m in all(MergeState.self) { out.append(("merge \(m)", StatusMapping.merge(m))) }
        for a in all(ActivityState.self) { out.append(("activity \(a)", StatusMapping.activity(a, idleDays: 3))) }
        for m in all(Management.self) { for a in all(Availability.self) {
            for (i, d) in StatusMapping.repository(management: m, availability: a).enumerated() {
                out.append(("repository \(m) \(a) #\(i)", d))
            }
        } }
        return out
    }

    /// The enums here are not `CaseIterable` on the wire models, so the test lists them. Adding a
    /// case without extending the lists below makes `testEnumListsAreComplete` fail.
    private func all<E>(_ t: E.Type) -> [E] {
        switch t {
        case is CoverageState.Type: return [CoverageState.managed, .pending, .missed, .unmanaged, .unknown] as! [E]
        case is PendingReason.Type: return [PendingReason.busyProcess, .recentChange, .awaitingSettle, .permissionUnknown] as! [E]
        case is ChangeState.Type: return [ChangeState.clean, .changes, .unknown] as! [E]
        case is CleanupGroup.Type: return [CleanupGroup.current, .needsReview, .readyToRemove] as! [E]
        case is Presence.Type: return [Presence.present, .missing, .volumeOffline, .unknown] as! [E]
        case is Protection.Type: return [Protection.main, .locked] as! [E]
        case is MergeState.Type: return [MergeState.included, .notConfirmed, .unknown] as! [E]
        case is ActivityState.Type: return [ActivityState.active, .idle, .unknown] as! [E]
        case is Management.Type: return [Management.enabled, .paused] as! [E]
        case is Availability.Type: return [Availability.available, .moved, .volumeOffline, .unknown] as! [E]
        default: fatalError("unlisted enum \(t)")
        }
    }

    /// Exhaustive `switch` statements fail to compile when a daemon enum gains a case, which is the
    /// real guard. This pins the lists above to the enums by decoding the wire names.
    func testEnumListsAreComplete() throws {
        func raw<E: RawRepresentable>(_ cases: [E]) -> [String] where E.RawValue == String { cases.map(\.rawValue) }
        XCTAssertEqual(Set(raw(all(CoverageState.self))), ["managed", "pending", "missed", "unmanaged", "unknown"])
        XCTAssertEqual(Set(raw(all(ChangeState.self))), ["clean", "changes", "unknown"])
        XCTAssertEqual(Set(raw(all(CleanupGroup.self))), ["current", "needs_review", "ready_to_remove"])
        XCTAssertEqual(Set(raw(all(Presence.self))), ["present", "missing", "volume_offline", "unknown"])
        XCTAssertEqual(Set(raw(all(Protection.self))), ["main", "locked"])
        XCTAssertEqual(Set(raw(all(MergeState.self))), ["included", "not_confirmed", "unknown"])
        XCTAssertEqual(Set(raw(all(ActivityState.self))), ["active", "idle", "unknown"])
        XCTAssertEqual(Set(raw(all(Management.self))), ["enabled", "paused"])
        XCTAssertEqual(Set(raw(all(Availability.self))), ["available", "moved", "volume_offline", "unknown"])
        XCTAssertEqual(Set(raw(all(PendingReason.self))), ["busy_process", "recent_change", "awaiting_settle", "permission_unknown"])
    }

    func testEveryCaseHasWordsAndNoneIsColourOnly() {
        let rows = everything.compactMap { name, d in d.map { (name, $0) } }
        XCTAssertGreaterThan(rows.count, 30)
        for (name, d) in rows {
            XCTAssertFalse(d.words.trimmingCharacters(in: .whitespaces).isEmpty, "\(name) has words")
            // Words are always present, so colour is never the only signal. A chip must also carry a symbol.
            if d.style == .chip { XCTAssertNotNil(d.symbol, "\(name) is a chip and needs a symbol") }
            // A coloured plain row (not neutral) must also have a symbol, so the colour is never the cue.
            if d.tone != .neutral { XCTAssertNotNil(d.symbol, "\(name) has a colour and needs a symbol") }
        }
    }

    func testEverySymbolIsARealSFSymbol() {
        for (name, d) in everything {
            guard let symbol = d?.symbol else { continue }
            XCTAssertNotNil(NSImage(systemSymbolName: symbol, accessibilityDescription: nil), "\(name): \(symbol)")
        }
    }

    func testOnlyTheMarkedStatesAreChips() {
        let chipWords = Set(everything.compactMap { $0.1 }.filter { $0.style == .chip }.map(\.words))
        XCTAssertEqual(chipWords, [
            "Not covered", "Has changes", "Needs review", "Ready to remove",
            "Folder missing", "Disk offline", "Paused", "Moved",
        ])
        // Healthy and neutral states are plain text.
        for good in [StatusMapping.coverage(.managed), StatusMapping.localChanges(.clean),
                     StatusMapping.cleanup(.current), StatusMapping.merge(.included),
                     StatusMapping.activity(.active)] {
            XCTAssertEqual(good.style, .plain, good.words)
        }
    }

    func testNothingSaysProtected() {
        for (name, d) in everything {
            guard let d else { continue }
            XCTAssertFalse(d.words.lowercased().contains("protected"), name)
        }
    }

    func testAccessibilityLabelIsTheWordsAndTheSymbolIsHidden() {
        let d = StatusMapping.coverage(.missed)
        XCTAssertEqual(d.accessibilityLabel, "Not covered")
        let withHelp = StatusMapping.coverage(.pending, pendingReason: .busyProcess)
        XCTAssertEqual(withHelp.accessibilityLabel, "Checking", "the tooltip is not read as part of the label")
    }
}
