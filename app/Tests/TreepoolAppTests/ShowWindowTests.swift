import AppKit
import Foundation
import XCTest
@testable import TreepoolApp

/// Reaching the window when the menu bar icon is hidden (issue #263): launch arguments, the
/// single-instance lock, the second-launch handshake, and the "open the window now?" decision.
/// Nothing here posts a real distributed notification or touches `~/Library`: the channel is
/// an in-process fake and the lock lives in a disposable temp directory.

// MARK: Launch arguments

final class LaunchArgumentsTests: XCTestCase {
    func testNoArgumentsRunsNormally() {
        XCTAssertEqual(LaunchArguments.parse([]), .run(showWindow: false))
    }

    func testShowWindowFlag() {
        XCTAssertEqual(LaunchArguments.parse(["--show-window"]), .run(showWindow: true))
    }

    func testHelpWinsOverEverythingElse() {
        XCTAssertEqual(LaunchArguments.parse(["--help"]), .help)
        XCTAssertEqual(LaunchArguments.parse(["-h"]), .help)
        XCTAssertEqual(LaunchArguments.parse(["--show-window", "--help"]), .help)
        XCTAssertEqual(LaunchArguments.parse(["--bogus", "--help"]), .help)
    }

    func testAnUnknownLongFlagIsRefusedNotIgnored() {
        XCTAssertEqual(LaunchArguments.parse(["--shw-window"]), .invalid("--shw-window"))
    }

    func testAppKitStyleSingleDashArgumentsAreIgnored() {
        // macOS and Xcode add things like `-NSDocumentRevisionsDebugMode YES` or `-psn_0_123`.
        XCTAssertEqual(LaunchArguments.parse(["-NSDocumentRevisionsDebugMode", "YES"]), .run(showWindow: false))
        XCTAssertEqual(LaunchArguments.parse(["-psn_0_12345", "--show-window"]), .run(showWindow: true))
    }

    func testUsageNamesTheFlagsAndTheHiddenIconCase() {
        let text = LaunchArguments.usage(program: "TreepoolMenuBar")
        XCTAssertTrue(text.hasPrefix("Usage: TreepoolMenuBar"))
        XCTAssertTrue(text.contains("--show-window"))
        XCTAssertTrue(text.contains("--help"))
        XCTAssertTrue(text.localizedCaseInsensitiveContains("menu bar"))
    }
}

// MARK: Lock

final class InstanceLockTests: XCTestCase {
    private func tempLockURL() throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("tadpole-lock-test-\(UUID().uuidString)", isDirectory: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        // The parent does not exist yet: acquiring must create it.
        return dir.appendingPathComponent("nested/tray.lock")
    }

    func testTheFirstTakerGetsTheLockAndCreatesTheDirectory() throws {
        let url = try tempLockURL()
        guard case .acquired = InstanceLock.acquire(at: url) else { return XCTFail("expected the lock") }
        XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
    }

    func testASecondTakerSeesItHeldAndGetsItBackOnceTheFirstLetsGo() throws {
        let url = try tempLockURL()
        var first: InstanceLock.Outcome? = InstanceLock.acquire(at: url)
        guard case .acquired = first! else { return XCTFail("expected the lock") }
        guard case .alreadyHeld = InstanceLock.acquire(at: url) else { return XCTFail("expected alreadyHeld") }
        first = nil  // the process that held it ends: the lock is released, never stale
        guard case .acquired = InstanceLock.acquire(at: url) else { return XCTFail("expected the lock again") }
    }

    func testAPathThatCannotBeCreatedIsUnavailableNotAnError() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-notadir-\(UUID().uuidString)")
        FileManager.default.createFile(atPath: file.path, contents: Data())
        addTeardownBlock { try? FileManager.default.removeItem(at: file) }
        // A file where the directory should be.
        guard case .unavailable = InstanceLock.acquire(at: file.appendingPathComponent("tray.lock")) else {
            return XCTFail("expected unavailable")
        }
    }

    func testTheDefaultPathIsUnderApplicationSupportTreepool() {
        let path = InstanceLock.defaultURL().path
        XCTAssertTrue(path.hasSuffix("/Library/Application Support/Treepool/tray.lock"), path)
    }
}

// MARK: Handshake

/// An in-process stand-in for the distributed notification channel.
final class FakeChannel: ShowWindowChannel, @unchecked Sendable {
    private let lock = NSLock()
    private var handlers: [UUID: @Sendable (ShowWindowMessage) -> Void] = [:]
    private var _sent: [ShowWindowMessage] = []
    var sent: [ShowWindowMessage] { lock.withLock { _sent } }

    func send(_ message: ShowWindowMessage) {
        let hs = lock.withLock { () -> [@Sendable (ShowWindowMessage) -> Void] in
            _sent.append(message)
            return Array(handlers.values)
        }
        hs.forEach { $0(message) }
    }

    func listen(_ handler: @escaping @Sendable (ShowWindowMessage) -> Void) -> ChannelSubscription {
        let id = UUID()
        lock.withLock { handlers[id] = handler }
        return ChannelSubscription { [weak self] in self?.lock.withLock { self?.handlers[id] = nil } }
    }
}

final class ShowWindowHandshakeTests: XCTestCase {
    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var n = 0
        func bump() { lock.withLock { n += 1 } }
        var value: Int { lock.withLock { n } }
    }

    func testARunningHostAcknowledgesAndOpensTheWindow() {
        let channel = FakeChannel()
        let opened = Counter()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        withExtendedLifetime(host) {
            let answered = ShowWindowClient.signal(channel: channel, nonce: "n1", timeout: 1, interval: 0.1, wait: { _ in })
            XCTAssertTrue(answered)
            XCTAssertEqual(opened.value, 1)
            XCTAssertTrue(channel.sent.contains(.ack(nonce: "n1")))
        }
    }

    func testNoHostMeansNoAnswerAndTheClientGivesUpAfterTheTimeout() {
        let channel = FakeChannel()
        var waited: TimeInterval = 0
        let answered = ShowWindowClient.signal(
            channel: channel, nonce: "n2", timeout: 1, interval: 0.25, wait: { waited += $0 })
        XCTAssertFalse(answered)
        XCTAssertEqual(waited, 1, accuracy: 0.001)
        // It kept asking while it waited (a host may only just have started listening).
        XCTAssertEqual(channel.sent.filter { $0 == .request(nonce: "n2") }.count, 4)
    }

    func testAnAckForAnotherLaunchIsNotMine() {
        let channel = FakeChannel()
        // A host that answers the wrong nonce.
        let sub = channel.listen { if case .request = $0 { channel.send(.ack(nonce: "someone-else")) } }
        withExtendedLifetime(sub) {
            XCTAssertFalse(ShowWindowClient.signal(channel: channel, nonce: "mine", timeout: 0.5, interval: 0.25, wait: { _ in }))
        }
    }

    func testTheClientStopsAskingOnceAnswered() {
        let channel = FakeChannel()
        let opened = Counter()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        withExtendedLifetime(host) {
            _ = ShowWindowClient.signal(channel: channel, nonce: "n3", timeout: 5, interval: 0.1, wait: { _ in })
            XCTAssertEqual(channel.sent.filter { $0 == .request(nonce: "n3") }.count, 1)
        }
    }

    func testTheSameRequestTwiceOpensTheWindowOnce() {
        let channel = FakeChannel()
        let opened = Counter()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        withExtendedLifetime(host) {
            channel.send(.request(nonce: "dup"))
            channel.send(.request(nonce: "dup"))
            XCTAssertEqual(opened.value, 1)
            channel.send(.request(nonce: "another"))
            XCTAssertEqual(opened.value, 2)
        }
    }

    func testAHostThatStoppedListeningNoLongerOpensAnything() {
        let channel = FakeChannel()
        let opened = Counter()
        var host: ShowWindowHost? = ShowWindowHost(channel: channel) { opened.bump() }
        host = nil
        channel.send(.request(nonce: "late"))
        XCTAssertEqual(opened.value, 0)
        _ = host
    }
}

/// The real distributed-notification channel, in one process, on a name nothing else uses.
/// Proves the wiring (names, `object` as nonce, delivery while the run loop turns); that two
/// processes see each other, and that an accessory app receives while inactive, is [unverified].
final class DistributedChannelTests: XCTestCase {
    func testARequestIsAnsweredThroughTheRealNotificationCenter() {
        let channel = DistributedShowWindowChannel(namespace: "dev.treepool.tadpole.test.\(UUID().uuidString)")
        let opened = HandshakeOpened()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        withExtendedLifetime(host) {
            let answered = ShowWindowClient.signal(
                channel: channel, nonce: UUID().uuidString, timeout: 3, interval: 0.1,
                wait: { RunLoop.current.run(until: Date().addingTimeInterval($0)) })
            XCTAssertTrue(answered)
            XCTAssertEqual(opened.value, 1)
        }
    }
}

// MARK: Startup decision

final class StartupTests: XCTestCase {
    private final class Sink: @unchecked Sendable {
        var out = "", err = ""
    }

    private func run(
        _ args: [String], lock: InstanceLock.Outcome, channel: FakeChannel = FakeChannel(), sink: Sink = Sink()
    ) -> StartupResult {
        let env = StartupEnvironment(
            program: "TreepoolMenuBar", acquireLock: { lock }, channel: channel,
            out: { sink.out += $0 }, err: { sink.err += $0 },
            wait: { _ in }, nonce: { "nonce" }, timeout: 1, interval: 0.25)
        return Startup.run(arguments: args, environment: env)
    }

    private func tempLock() throws -> InstanceLock {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-startup-\(UUID().uuidString).lock")
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        guard case .acquired(let lock) = InstanceLock.acquire(at: url) else { throw XCTSkip("no temp lock") }
        return lock
    }

    func testHelpPrintsUsageAndExitsZeroWithoutTouchingTheLock() {
        let sink = Sink()
        var lockTouched = false
        let env = StartupEnvironment(
            program: "TreepoolMenuBar", acquireLock: { lockTouched = true; return .alreadyHeld },
            channel: FakeChannel(), out: { sink.out += $0 }, err: { sink.err += $0 },
            wait: { _ in }, nonce: { "n" }, timeout: 1, interval: 0.25)
        guard case .exit(let code) = Startup.run(arguments: ["--help"], environment: env) else { return XCTFail() }
        XCTAssertEqual(code, 0)
        XCTAssertTrue(sink.out.contains("Usage: TreepoolMenuBar"))
        XCTAssertFalse(lockTouched)
    }

    func testAnUnknownFlagPrintsUsageToStderrAndExitsTwo() {
        let sink = Sink()
        guard case .exit(let code) = run(["--nope"], lock: .alreadyHeld, sink: sink) else { return XCTFail() }
        XCTAssertEqual(code, 2)
        XCTAssertTrue(sink.err.contains("--nope"))
        XCTAssertTrue(sink.err.contains("Usage:"))
        XCTAssertEqual(sink.out, "")
    }

    func testAFirstLaunchRunsAndHoldsTheLock() throws {
        let lock = try tempLock()
        guard case .proceed(let session) = run([], lock: .acquired(lock)) else { return XCTFail() }
        XCTAssertFalse(session.showWindow)
        XCTAssertNotNil(session.lock)
    }

    func testAFirstLaunchWithShowWindowRunsAndWantsTheWindow() throws {
        let lock = try tempLock()
        guard case .proceed(let session) = run(["--show-window"], lock: .acquired(lock)) else { return XCTFail() }
        XCTAssertTrue(session.showWindow)
    }

    func testASecondLaunchSignalsTheRunningCopyAndExitsZero() {
        let channel = FakeChannel()
        let opened = HandshakeOpened()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        let sink = Sink()
        withExtendedLifetime(host) {
            guard case .exit(let code) = run([], lock: .alreadyHeld, channel: channel, sink: sink) else { return XCTFail() }
            XCTAssertEqual(code, 0)
            XCTAssertEqual(opened.value, 1)
            XCTAssertTrue(sink.out.contains("already running"))
        }
    }

    func testASecondLaunchWithShowWindowDoesTheSame() {
        let channel = FakeChannel()
        let opened = HandshakeOpened()
        let host = ShowWindowHost(channel: channel) { opened.bump() }
        withExtendedLifetime(host) {
            guard case .exit(let code) = run(["--show-window"], lock: .alreadyHeld, channel: channel) else { return XCTFail() }
            XCTAssertEqual(code, 0)
            XCTAssertEqual(opened.value, 1)
        }
    }

    func testARunningCopyThatDoesNotAnswerIsAnErrorNotASilentExit() {
        let sink = Sink()
        guard case .exit(let code) = run([], lock: .alreadyHeld, sink: sink) else { return XCTFail() }
        XCTAssertEqual(code, 1)
        XCTAssertTrue(sink.err.contains("did not answer"))
    }

    func testAnUnavailableLockStillStartsTheApp() {
        let sink = Sink()
        guard case .proceed(let session) = run(["--show-window"], lock: .unavailable("denied"), sink: sink) else {
            return XCTFail()
        }
        XCTAssertTrue(session.showWindow)
        XCTAssertNil(session.lock)
        XCTAssertTrue(sink.err.contains("denied"))
    }
}

private final class HandshakeOpened: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var value: Int { lock.withLock { n } }
}

// MARK: When to open

@MainActor
final class ShowWindowRequestsTests: XCTestCase {
    private func make() -> ShowWindowRequests { ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in try? await Task.sleep(for: .seconds(60)) }) }

    func testNothingRequestedNothingDue() {
        let r = make()
        XCTAssertFalse(r.isDue(loadFinished: true))
        XCTAssertFalse(r.take(loadFinished: true))
    }

    func testALiveRequestIsDueAtOnceEvenBeforeAnythingLoaded() {
        let r = make()
        r.request(.now)
        XCTAssertTrue(r.isDue(loadFinished: false))
        XCTAssertTrue(r.take(loadFinished: false))
        XCTAssertFalse(r.take(loadFinished: false), "taken once")
    }

    func testALaunchRequestWaitsForTheFirstLoad() {
        let r = make()
        r.request(.afterFirstLoad)
        XCTAssertFalse(r.isDue(loadFinished: false))
        XCTAssertFalse(r.take(loadFinished: false))
        XCTAssertTrue(r.isDue(loadFinished: true), "even with a repository enrolled")
        XCTAssertTrue(r.take(loadFinished: true))
        XCTAssertFalse(r.isDue(loadFinished: true))
    }

    func testALiveRequestUpgradesAWaitingLaunchRequest() {
        let r = make()
        r.request(.afterFirstLoad)
        r.request(.now)
        XCTAssertTrue(r.isDue(loadFinished: false))
    }

    func testALaunchRequestNeverDowngradesALiveOne() {
        let r = make()
        r.request(.now)
        r.request(.afterFirstLoad)
        XCTAssertTrue(r.isDue(loadFinished: false))
    }

    func testAServiceThatNeverAnswersDoesNotKeepTheWindowClosedForever() async {
        // The person asked for the window; with the service down no list ever loads.
        let r = ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in })
        r.request(.afterFirstLoad)
        for _ in 0..<50 where !r.isDue(loadFinished: false) { await Task.yield() }
        XCTAssertTrue(r.isDue(loadFinished: false))
    }

    func testReopenFromTheDockOrSpotlightRequestsTheWindowAtOnce() {
        let r = make()
        let delegate = TadpoleAppDelegate(requests: r)
        // False: our own opening (activation policy, openWindow, activate) replaces the default.
        XCTAssertFalse(delegate.applicationShouldHandleReopen(NSApplication.shared, hasVisibleWindows: false))
        XCTAssertTrue(r.isDue(loadFinished: false))
        let r2 = make()
        _ = TadpoleAppDelegate(requests: r2).applicationShouldHandleReopen(NSApplication.shared, hasVisibleWindows: true)
        XCTAssertTrue(r2.isDue(loadFinished: false), "also when a window is already up: it comes to the front")
    }
}
