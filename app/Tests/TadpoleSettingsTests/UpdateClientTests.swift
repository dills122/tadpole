import Foundation
import XCTest
@testable import TadpoleSettings

/// A stand-in for Sparkle's updater: records what the client asks of it and talks to nothing.
@MainActor
final class FakeEngine: UpdaterEngine {
    var automaticallyChecksForUpdates: Bool {
        didSet { sets.append(automaticallyChecksForUpdates) }
    }
    private(set) var sets: [Bool] = []
    private(set) var starts = 0
    private(set) var checks = 0
    var startFails = false

    init(dailyOn: Bool = false) { automaticallyChecksForUpdates = dailyOn }

    func start() throws {
        starts += 1
        if startFails { throw CocoaError(.featureUnsupported) }
    }

    func checkForUpdates() { checks += 1 }
}

/// The opt-in rule of the update client (tenet 10, #549 F6): building it asks nothing, starts nothing and turns nothing
/// on. Only the person's own action, or a daily check they turned on in an earlier run, starts it. Each test fails if the
/// client turned the daily check on, started, or checked by itself.
@MainActor
final class UpdateClientTests: XCTestCase {
    func testBuildingTheClientStartsNothingChecksNothingAndTurnsNothingOn() {
        let engine = FakeEngine()
        let client = UpdateClient(engine: engine)
        XCTAssertEqual(engine.starts, 0, "not started")
        XCTAssertEqual(engine.checks, 0, "no check")
        XCTAssertEqual(engine.sets, [], "the daily check was not touched")
        XCTAssertFalse(client.dailyCheckEnabled)
        XCTAssertTrue(client.isAvailable)
    }

    func testADailyCheckTurnedOnInAnEarlierRunStartsTheClientButChecksNothingNow() {
        let engine = FakeEngine(dailyOn: true)
        let client = UpdateClient(engine: engine)
        XCTAssertEqual(engine.starts, 1, "its schedule needs the client running")
        XCTAssertEqual(engine.checks, 0, "the schedule decides when; nothing is asked at launch by the client")
        XCTAssertEqual(engine.sets, [])
        XCTAssertTrue(client.dailyCheckEnabled)
    }

    func testTurningTheSwitchOnStartsItOnceAndOffStartsNothing() {
        let engine = FakeEngine()
        let client = UpdateClient(engine: engine)
        client.setDailyCheck(false)
        XCTAssertEqual(engine.sets, [false])
        XCTAssertEqual(engine.starts, 0)
        client.setDailyCheck(true)
        client.setDailyCheck(true)
        XCTAssertEqual(engine.sets, [false, true, true])
        XCTAssertEqual(engine.starts, 1, "started once")
        XCTAssertEqual(engine.checks, 0, "the switch does not check by itself")
    }

    func testCheckNowStartsOnceAndChecksEachTimeItIsPressed() {
        let engine = FakeEngine()
        let client = UpdateClient(engine: engine)
        client.checkNow()
        client.checkNow()
        XCTAssertEqual(engine.starts, 1)
        XCTAssertEqual(engine.checks, 2)
        XCTAssertEqual(engine.sets, [])
    }

    func testAClientThatCannotStartNeverChecks() {
        let engine = FakeEngine()
        engine.startFails = true
        let client = UpdateClient(engine: engine)
        client.checkNow()
        XCTAssertEqual(engine.checks, 0)
    }
}
