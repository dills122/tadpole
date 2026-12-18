import Foundation
import XCTest
import TadpoleCore
import TadpoleUI
import TadpoleTestSupport
@testable import TadpoleSettings

/// A stand-in update client: no Sparkle, no network. Records the checks asked of it.
@MainActor
final class FakeUpdateChecking: UpdateChecking {
    var isAvailable: Bool
    var dailyCheckEnabled = false
    private(set) var checks = 0
    init(available: Bool = true) { isAvailable = available }
    func setDailyCheck(_ on: Bool) { dailyCheckEnabled = on }
    func checkNow() { checks += 1 }
}

/// The update state model of #909 (owner decisions 2026-12-17; treepool-578 section 4): S0 to S12, one at a time, by
/// priority; Sparkle's side as a reducer; the finish behind `UpdateFinishing`.
@MainActor
final class UpdateStatusTests: XCTestCase {
    nonisolated static let attention = UpdateAttention(kind: .changedOutsideTadpole)

    /// One example of every state, S0 to S12.
    nonisolated static let every: [UpdateStatus] = [
        .unavailable(version: "0.1.0-alpha.4"), .upToDate(version: "0.1.0-alpha.4", lastChecked: nil), .checking, .checkFailed,
        .available(version: "0.1.0-alpha.5"), .downloading(version: "0.1.0-alpha.5", fraction: 0.42, preparing: false),
        .readyToRelaunch(version: "0.1.0-alpha.5", heldBy: nil), .finishing(step: 3, of: 6), .waiting(.worktreeBeingCreated),
        .done(version: "0.1.0-alpha.5"), .needsAttention(attention), .failedRolledBack(reason: "No room.", old: "0.1.0-alpha.4"),
        .failedStuck(reason: "The service did not answer.", old: "0.1.0-alpha.4"),
    ]

    // MARK: Priority

    func testEveryStateHasItsNumberAndThePriorityListsEachOnce() {
        XCTAssertEqual(Self.every.map(\.number), Array(0...12))
        XCTAssertEqual(UpdateStatus.priority, [12, 7, 11, 10, 8, 9, 6, 5, 4, 2, 3, 1, 0])
        XCTAssertEqual(Set(UpdateStatus.priority), Set(0...12))
    }

    func testTheHigherPriorityStateAlwaysWins() {
        for a in Self.every {
            for b in Self.every where a != b {
                let winner = UpdateStatus.resolve([a, b])
                let expected = UpdateStatus.priority.firstIndex(of: a.number)! < UpdateStatus.priority.firstIndex(of: b.number)! ? a : b
                XCTAssertEqual(winner, expected, "S\(a.number) vs S\(b.number)")
            }
        }
        XCTAssertNil(UpdateStatus.resolve([]))
        // The two that matter most: a stuck finish outranks everything, and a running finish outranks a waiting update.
        XCTAssertEqual(UpdateStatus.resolve([.available(version: "x"), .failedStuck(reason: "r", old: nil)])?.number, 12)
        XCTAssertEqual(UpdateStatus.resolve([.readyToRelaunch(version: nil, heldBy: nil), .finishing(step: 1, of: 2)])?.number, 7)
    }

    func testVersionsAreShortInTheFooter() {
        XCTAssertEqual(UpdateVersionText.short("0.1.0-alpha.5"), "alpha.5")
        XCTAssertEqual(UpdateVersionText.short("0.1.0-alpha.5-rc1"), "alpha.5-rc1")
        XCTAssertEqual(UpdateVersionText.short("1.2.3"), "1.2.3")
        XCTAssertEqual(UpdateVersionText.short("dev-build"), "dev-build")
        XCTAssertEqual(UpdateVersionText.short(nil), "")
    }

    // MARK: Sparkle's side (S1 to S6)

    func testACheckThatFindsNothingSaysUpToDateOnlyAfterItRan() {
        var flow = SparkleUpdateFlow()
        XCTAssertEqual(flow.state(appVersion: "v", heldBy: nil), .upToDate(version: "v", lastChecked: nil), "no claim before a check")
        flow.apply(.checkStarted)
        XCTAssertEqual(flow.state(appVersion: "v", heldBy: nil), .checking)
        let at = Date(timeIntervalSince1970: 1_000)
        flow.apply(.noUpdate(at: at))
        XCTAssertEqual(flow.state(appVersion: "v", heldBy: nil), .upToDate(version: "v", lastChecked: at))
    }

    /// Sparkle reports a "no update" answer, a cancel and "authorize later" as aborts too; those are not failures and the
    /// wrapper sends nothing for them. Every other abort is a failure, from any domain (second review of #911).
    func testOnlyRealAbortsAreFailures() {
        let domain = SparkleAbort.domain
        XCTAssertFalse(SparkleAbort.isFailure(domain: domain, code: 1001), "no update")
        XCTAssertFalse(SparkleAbort.isFailure(domain: domain, code: 4007), "installation cancelled")
        XCTAssertFalse(SparkleAbort.isFailure(domain: domain, code: 4008), "authorize later")
        for code in [1000, 1002, 2001, 3001, 4005] { XCTAssertTrue(SparkleAbort.isFailure(domain: domain, code: code), "\(code)") }
        XCTAssertTrue(SparkleAbort.isFailure(domain: NSURLErrorDomain, code: NSURLErrorNotConnectedToInternet), "offline")
    }

    /// Second review of #911 (Codex): a daily check starts without `.checkStarted` (only a person's check shows Sparkle's
    /// window), so its failure arrives while idle. It shows S3 and clears an earlier "no update" answer. An update already
    /// offered stays offered.
    func testAScheduledCheckThatFailsWhileIdleIsS3() {
        let record = MemoryUpdateCheckRecord(Date(timeIntervalSince1970: 1_000))
        let m = UpdateStatusModel(updater: FakeUpdateChecking(), appVersion: "4", record: record)
        XCTAssertEqual(m.state.number, 1)
        m.apply(.failed)
        XCTAssertEqual(m.state, .checkFailed)
        XCTAssertNil(record.lastNoUpdate)
        var offered = SparkleUpdateFlow()
        offered.apply(.found(version: "5", stage: .notDownloaded))
        offered.apply(.failed)
        XCTAssertEqual(offered.state(appVersion: "4", heldBy: nil), .available(version: "5"), "a later failed check keeps the offer")
    }

    func testAFailedCheckIsS3AndTheNextCheckClearsIt() {
        var flow = SparkleUpdateFlow()
        flow.apply(.checkStarted)
        flow.apply(.failed)
        XCTAssertEqual(flow.state(appVersion: "v", heldBy: nil), .checkFailed)
        flow.apply(.checkStarted)
        XCTAssertEqual(flow.state(appVersion: "v", heldBy: nil), .checking)
    }

    func testFoundInstallDownloadPrepareAndReady() {
        var flow = SparkleUpdateFlow()
        flow.apply(.found(version: "0.1.0-alpha.5", stage: .notDownloaded))
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: nil), .available(version: "0.1.0-alpha.5"))
        flow.apply(.answered(.install, stage: .notDownloaded))
        flow.apply(.downloadStarted)
        flow.apply(.expectedLength(200))
        flow.apply(.received(84))
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: nil), .downloading(version: "0.1.0-alpha.5", fraction: 0.42, preparing: false))
        flow.apply(.preparing)
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: nil), .downloading(version: "0.1.0-alpha.5", fraction: 0.42, preparing: true))
        flow.apply(.readyToRelaunch)
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: nil), .readyToRelaunch(version: "0.1.0-alpha.5", heldBy: nil))
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: "the current work"),
                       .readyToRelaunch(version: "0.1.0-alpha.5", heldBy: "the current work"))
    }

    func testLaterKeepsTheUpdateOfferedAndSkipForgetsIt() {
        var later = SparkleUpdateFlow()
        later.apply(.found(version: "5", stage: .notDownloaded))
        later.apply(.answered(.dismiss, stage: .notDownloaded))
        later.apply(.sessionEnded)
        XCTAssertEqual(later.state(appVersion: "4", heldBy: nil), .available(version: "5"))
        var skip = SparkleUpdateFlow()
        skip.apply(.found(version: "5", stage: .notDownloaded))
        skip.apply(.answered(.skip, stage: .notDownloaded))
        XCTAssertEqual(skip.state(appVersion: "4", heldBy: nil), .upToDate(version: "4", lastChecked: nil))
    }

    func testAQuitNobodyChoseOnAWaitingUpdateOffersItAgainAndACancelledDownloadToo() {
        var ready = SparkleUpdateFlow()
        ready.apply(.found(version: "5", stage: .downloaded))
        XCTAssertEqual(ready.state(appVersion: nil, heldBy: nil), .readyToRelaunch(version: "5", heldBy: nil))
        ready.apply(.answered(.dismiss, stage: .downloaded))
        XCTAssertEqual(ready.state(appVersion: nil, heldBy: nil), .available(version: "5"), "578 4.2: a quit nobody chose → S4")
        var download = SparkleUpdateFlow()
        download.apply(.found(version: "5", stage: .notDownloaded))
        download.apply(.answered(.install, stage: .notDownloaded))
        download.apply(.sessionEnded)
        XCTAssertEqual(download.state(appVersion: nil, heldBy: nil), .available(version: "5"))
    }

    /// Review of #911 (Codex P2): the wrapper sends `.skip` for "Remind Me Later" on a prepared update and for a cancel during
    /// an unrelated quit (`PreparedUpdatePolicy`). Sparkle did not skip the version, so it stays offered.
    func testASkipFromAPreparedUpdateKeepsItOffered() {
        // Fourth review of #911: the real wrapper path. Install, download, then Sparkle's Ready to Install window
        // (`showReady` sends `.readyToRelaunch`, then asks at `.installing`); "Remind Me Later" or a quit nobody chose
        // arrives as `.skip` at that stage. Sparkle did not skip the version: it stays offered.
        var flow = SparkleUpdateFlow()
        flow.apply(.found(version: "0.1.0-alpha.5", stage: .notDownloaded))
        flow.apply(.answered(.install, stage: .notDownloaded))
        flow.apply(.downloadStarted)
        flow.apply(.preparing)
        flow.apply(.readyToRelaunch)
        flow.apply(.answered(.skip, stage: .installing))
        flow.apply(.sessionEnded)
        XCTAssertEqual(flow.state(appVersion: "0.1.0-alpha.4", heldBy: nil), .available(version: "0.1.0-alpha.5"))
        // The same from an update found already installing (an earlier session).
        var installing = SparkleUpdateFlow()
        installing.apply(.found(version: "5", stage: .installing))
        installing.apply(.answered(.skip, stage: .installing))
        XCTAssertEqual(installing.state(appVersion: "4", heldBy: nil), .available(version: "5"))
        // A downloaded offer's "Skip This Version" is a real skip (the policy turns dismiss into skip only while installing).
        var ready = SparkleUpdateFlow()
        ready.apply(.found(version: "5", stage: .downloaded))
        ready.apply(.answered(.skip, stage: .downloaded))
        XCTAssertEqual(ready.state(appVersion: "4", heldBy: nil), .upToDate(version: "4", lastChecked: nil))
    }

    /// Third review of #911: VoiceOver hears one announcement per state, not one per download chunk; S7 still announces each
    /// step, and preparing and a held relaunch are their own announcements.
    func testDownloadProgressDoesNotChangeTheAnnouncement() {
        let a = UpdateStatus.downloading(version: "5", fraction: 0.03, preparing: false)
        let b = UpdateStatus.downloading(version: "5", fraction: 0.04, preparing: false)
        XCTAssertEqual(a.announcementKey, b.announcementKey)
        XCTAssertNotEqual(a.announcementKey, UpdateStatus.downloading(version: "5", fraction: nil, preparing: true).announcementKey)
        XCTAssertNotEqual(UpdateStatus.finishing(step: 1, of: 6).announcementKey, UpdateStatus.finishing(step: 2, of: 6).announcementKey)
        XCTAssertNotEqual(UpdateStatus.readyToRelaunch(version: "5", heldBy: nil).announcementKey,
                          UpdateStatus.readyToRelaunch(version: "5", heldBy: "the current work").announcementKey)
        // The progress itself moves in whole percent, so a chunk smaller than 1% does not redraw the menu bar either.
        var flow = SparkleUpdateFlow()
        flow.apply(.found(version: "5", stage: .notDownloaded))
        flow.apply(.answered(.install, stage: .notDownloaded))
        flow.apply(.expectedLength(10_000_000))
        flow.apply(.received(16_000))
        let first = flow.state(appVersion: nil, heldBy: nil)
        flow.apply(.received(16_000))
        XCTAssertEqual(flow.state(appVersion: nil, heldBy: nil), first)
    }

    // MARK: The model

    private func model(
        _ updater: FakeUpdateChecking = FakeUpdateChecking(), finishing: UpdateFinishing = NoUpdateFinishing(),
        opener: RecordingOpener = RecordingOpener(), held: String? = nil
    ) -> UpdateStatusModel {
        UpdateStatusModel(updater: updater, appVersion: "0.1.0-alpha.4", finishing: finishing, opener: opener, heldBy: { held })
    }

    func testACopyThatCannotUpdateItselfIsS0AndChecksNothing() {
        let updater = FakeUpdateChecking(available: false)
        let m = model(updater)
        XCTAssertEqual(m.state, .unavailable(version: "0.1.0-alpha.4"))
        XCTAssertFalse(m.canCheck)
        m.perform(.check)
        XCTAssertEqual(updater.checks, 0)
    }

    /// Review of #911 (Codex P2): only a check that answered "no update" counts, and it is kept across launches in its own
    /// record. Sparkle's own last-check date is also set by failed checks and by checks that found an update, so it is not
    /// used: the footer says "Check for Updates" until a confirmed answer exists.
    func testOnlyAConfirmedNoUpdateAnswerIsKeptAcrossLaunches() {
        let record = MemoryUpdateCheckRecord()
        let first = UpdateStatusModel(updater: FakeUpdateChecking(), appVersion: "4", record: record)
        XCTAssertEqual(first.state, .upToDate(version: "4", lastChecked: nil))
        first.apply(.checkStarted)
        first.apply(.failed)
        XCTAssertNil(record.lastNoUpdate, "a failed check is no answer")
        first.apply(.checkStarted)
        first.apply(.found(version: "5", stage: .notDownloaded))
        XCTAssertNil(record.lastNoUpdate, "a check that found an update is not \"up to date\"")
        let at = Date(timeIntervalSince1970: 5_000)
        first.apply(.noUpdate(at: at))
        XCTAssertEqual(record.lastNoUpdate, at)
        // The next launch reads the record, not Sparkle's date.
        let next = UpdateStatusModel(updater: FakeUpdateChecking(), appVersion: "4", record: record)
        XCTAssertEqual(next.state, .upToDate(version: "4", lastChecked: at))
        let fresh = UpdateStatusModel(updater: FakeUpdateChecking(), appVersion: "4", record: MemoryUpdateCheckRecord())
        XCTAssertEqual(fresh.state, .upToDate(version: "4", lastChecked: nil))
    }

    func testEventsFromTheRelayReachTheModelEvenBeforeItListens() {
        let relay = UpdateEventRelay()
        relay.send(.found(version: "0.1.0-alpha.5", stage: .notDownloaded))
        let m = model()
        relay.attach { m.apply($0) }
        XCTAssertEqual(m.state, .available(version: "0.1.0-alpha.5"), "a daily check's find reaches the footer (no window opens)")
        relay.send(.answered(.install, stage: .notDownloaded))
        relay.send(.downloadStarted)
        XCTAssertEqual(m.state.number, 5)
    }

    func testTheFinishOutranksSparkleAndAHeldRelaunchIsNamed() {
        let finishing = ScriptedUpdateFinishing()
        let m = model(finishing: finishing, held: UpdateStatusModel.heldByWork)
        m.apply(.found(version: "5", stage: .downloaded))
        XCTAssertEqual(m.state, .readyToRelaunch(version: "5", heldBy: "the current work"))
        finishing.phase = .finishing(step: 1, of: 6)
        XCTAssertEqual(m.state, .finishing(step: 1, of: 6))
        XCTAssertFalse(m.canCheck, "578 rule 1: Check for Updates is off while the finish runs")
        finishing.phase = .failedStuck(reason: "r", old: "4")
        XCTAssertEqual(m.state.number, 12)
    }

    func testEachActionGoesWhereItBelongs() {
        let updater = FakeUpdateChecking(), finishing = ScriptedUpdateFinishing(), opener = RecordingOpener()
        let m = model(updater, finishing: finishing, opener: opener)
        m.perform(.check)
        XCTAssertEqual(updater.checks, 1)
        m.perform(.showSparkleWindow)
        XCTAssertEqual(updater.checks, 2, "Install… and Relaunch bring Sparkle's own window forward (owner decision 14)")
        m.perform(.whatsNew)
        m.perform(.openInstallGuide)
        XCTAssertEqual(opener.opened, [AboutLinks.releasesURL, AboutLinks.installGuideURL])
        for choice: UpdateFinishAction in [.retryNow, .tryAgain, .replacePrograms, .useGit("/usr/bin/git"), .retireOldCopy, .updateNow,
                                          .goBack, .copyReport] {
            m.perform(.finish(choice))
        }
        XCTAssertEqual(finishing.performed, [.retryNow, .tryAgain, .replacePrograms, .useGit("/usr/bin/git"), .retireOldCopy, .updateNow,
                                             .goBack, .copyReport])
        XCTAssertEqual(updater.checks, 2, "no finish choice checks for updates")
    }

    func testCheckIsRefusedWhileACheckOrDownloadRuns() {
        let updater = FakeUpdateChecking()
        let m = model(updater)
        m.apply(.checkStarted)
        m.perform(.check)
        m.apply(.noUpdate(at: Date()))
        m.perform(.check)
        XCTAssertEqual(updater.checks, 1)
    }

    // MARK: The finish contract (docs/design/finish-updating.md section 13)

    func testTheFinishRunsLinesDriveS7ToS12() {
        let f = ScriptedUpdateFinishing()
        f.apply(line: #"{"event":"plan","of":6,"ids":["manifest","upgrade-prep","binaries","shim","service","upgrade-verify"]}"#)
        XCTAssertEqual(f.phase, .finishing(step: 0, of: 6))
        f.apply(line: #"{"event":"step","n":3,"of":6,"id":"binaries","state":"started"}"#)
        XCTAssertEqual(f.phase, .finishing(step: 3, of: 6))
        f.apply(line: #"{"event":"waiting","id":"upgrade-prep","for":"service_stop"}"#)
        XCTAssertEqual(f.phase, .finishing(step: 3, of: 6), "a wait inside the run is still S7")
        f.apply(line: "not json")
        XCTAssertEqual(f.phase, .finishing(step: 3, of: 6), "an unreadable line changes nothing")
        func report(_ finish: String) -> String { #"{"outcome":"x","finish":{"#
            + finish + #","service_restarted":false,"from":"0.1.0-alpha.4","to":"0.1.0-alpha.5"}}"# }
        f.apply(line: report(#""result":"refused_retryable","retry_reason":"another_setup_running""#))
        XCTAssertEqual(f.phase, .waiting(.anotherSetup))
        f.apply(line: report(#""result":"refused_needs_decision","needs_attention_kind":"changed_outside_tadpole","reason":"R.""#))
        XCTAssertEqual(f.phase, .needsAttention(UpdateAttention(kind: .changedOutsideTadpole, reason: "R.")))
        f.apply(line: #"{"finish":{"result":"failed_before_replace","service_restarted":true,"reason":"No room.","from":"0.1.0-alpha.4","to":"0.1.0-alpha.5"}}"#)
        XCTAssertEqual(f.phase, .failedRolledBack(reason: "No room.", old: "0.1.0-alpha.4"))
        f.apply(line: report(#""result":"failed_after_replace","reason":"The new service did not answer.""#))
        XCTAssertEqual(f.phase, .failedStuck(reason: "The new service did not answer.", old: "0.1.0-alpha.4"))
        f.apply(line: report(#""result":"done""#))
        XCTAssertEqual(f.phase, .done(version: "0.1.0-alpha.5"))
        f.perform(.dismissDone)
        XCTAssertNil(f.phase, "S9 stays until dismissed")
    }

    func testEveryAttentionKindIsReadFromItsSnakeCaseName() {
        for kind in UpdateAttention.Kind.allCases {
            let snake = kind.rawValue.reduce(into: "") { $0 += $1.isUppercase ? "_" + $1.lowercased() : String($1) }
            XCTAssertEqual(UpdateFinishContract.attentionKind(snake), kind, snake)
        }
        XCTAssertNil(UpdateFinishContract.attentionKind("something_new"))
    }
}
