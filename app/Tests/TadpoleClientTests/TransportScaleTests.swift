import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleClient

/// swift-arch WP5, ADR-4: the transport stays linear on big replies, an answer over the cap fails its own request
/// instead of the connection, and a read that is cancelled lets go at once while a removal does not.
/// No test here waits on the clock; every socket is a throwaway one (`TestDaemon`).
final class TransportScaleTests: XCTestCase {
    static let fast = ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))
    private static let mib = 1024 * 1024

    // MARK: Framing is linear

    private func feed(_ framer: inout LineFramer, _ bytes: [UInt8], chunk: Int = 64 * 1024) -> [LineFramer.Frame] {
        var frames: [LineFramer.Frame] = []
        var at = 0
        while at < bytes.count {
            let n = min(chunk, bytes.count - at)
            bytes.withUnsafeBytes { frames += framer.feed(UnsafeRawBufferPointer(rebasing: $0[at..<(at + n)])) }
            at += n
        }
        return frames
    }

    /// One 8 MiB line arriving in 64 KiB chunks. The scan looks at each byte once, so the count of bytes looked at
    /// equals the bytes fed. The old loop searched the held line again for every chunk: 128 times as many bytes here
    /// (an operation count, not a clock, so a slow machine cannot fail it).
    func testAnEightMiBLineIsScannedOnce() {
        let size = 8 * Self.mib
        var framer = LineFramer(maxLineBytes: 16 * Self.mib)
        let line = [UInt8](repeating: 0x61, count: size) + [0x0A]
        let frames = feed(&framer, line)
        XCTAssertEqual(frames.count, 1)
        if case .line(let data)? = frames.first { XCTAssertEqual(data.count, size) } else { XCTFail("\(frames)") }
        XCTAssertEqual(framer.bytesScanned, line.count)
    }

    /// Many short lines in a few chunks: still each byte once, whatever the chunk size.
    func testShortLinesAcrossChunkEdgesComeOutWhole() {
        var framer = LineFramer(maxLineBytes: 1024)
        let text = (0..<500).map { "line-\($0)" }.joined(separator: "\n") + "\n"
        for chunk in [1, 7, 4096] {
            framer = LineFramer(maxLineBytes: 1024)
            let frames = feed(&framer, Array(text.utf8), chunk: chunk)
            XCTAssertEqual(frames.count, 500, "chunk \(chunk)")
            XCTAssertEqual(frames.first, .line(Data("line-0".utf8)))
            XCTAssertEqual(frames.last, .line(Data("line-499".utf8)))
            XCTAssertEqual(framer.bytesScanned, text.utf8.count, "chunk \(chunk)")
        }
    }

    func testEmptyLinesAreDropped() {
        var framer = LineFramer(maxLineBytes: 100)
        XCTAssertEqual(feed(&framer, Array("\n\nab\n\n".utf8)), [.line(Data("ab".utf8))])
    }

    // MARK: A line over the cap

    func testALineOverTheCapIsDroppedAsItArrivesAndTheNextOneIsClean() {
        var framer = LineFramer(maxLineBytes: 100)
        let big = #"{"id":42,"jsonrpc":"2.0","result":""# + String(repeating: "x", count: 5000) + #""}"#
        let frames = feed(&framer, Array((big + "\n" + #"{"id":43}"# + "\n").utf8), chunk: 64)
        XCTAssertEqual(frames.count, 2)
        guard case .tooLarge(let head) = frames[0] else { return XCTFail("\(frames)") }
        XCTAssertEqual(head.count, LineFramer.headBytes)
        XCTAssertEqual(LineFramer.requestId(inHead: head), 42)
        XCTAssertEqual(frames[1], .line(Data(#"{"id":43}"#.utf8)))
    }

    /// The line is exactly the cap: kept. One byte more: dropped.
    func testTheCapIsInclusive() {
        var framer = LineFramer(maxLineBytes: 10)
        XCTAssertEqual(feed(&framer, Array("0123456789\n".utf8)), [.line(Data("0123456789".utf8))])
        framer = LineFramer(maxLineBytes: 10)
        let frames = feed(&framer, Array("0123456789A\n".utf8))
        XCTAssertEqual(frames.count, 1)
        guard case .tooLarge = frames[0] else { return XCTFail("\(frames)") }
    }

    func testTheRequestIdIsReadFromTheHeadOnly() {
        XCTAssertEqual(LineFramer.requestId(inHead: Data(#"{"id":7,"jsonrpc":"2.0"}"#.utf8)), 7)
        XCTAssertEqual(LineFramer.requestId(inHead: Data(#"{"jsonrpc":"2.0","id":12345,"result":{"#.utf8)), 12345)
        XCTAssertNil(LineFramer.requestId(inHead: Data(#"{"jsonrpc":"2.0","method":"events.x"}"#.utf8)))
        XCTAssertNil(LineFramer.requestId(inHead: Data(#"{"id":null}"#.utf8)))
        XCTAssertNil(LineFramer.requestId(inHead: Data()))
    }

    // MARK: Through a real socket

    private func connected(_ client: DaemonClient) async throws -> StatusResult {
        for await state in client.stateUpdates() {
            if case .connected(let s) = state { return s }
        }
        throw ClientError.notConnected
    }

    final class Flag: @unchecked Sendable {
        private let lock = NSLock()
        private var on = false  // Protected by `lock`.
        func set() { lock.withLock { on = true } }
        var value: Bool { lock.withLock { on } }
    }

    final class LogBox: @unchecked Sendable {
        private let lock = NSLock()
        private var entries: [ConnectionLogEntry] = []  // Protected by `lock`.
        func add(_ e: ConnectionLogEntry) { lock.withLock { entries.append(e) } }
        var all: [ConnectionLogEntry] { lock.withLock { entries } }
    }

    /// A reply over the cap fails its own request with the typed error, is logged once, and leaves the link up: the
    /// next call on the same connection is answered. No reconnect, so nothing asks for the same thing again.
    func testAReplyOverTheCapFailsItsRequestAndKeepsTheConnection() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.list" ? .oversize(bytes: UnixSocketConnection.maxLineBytes + 1024) : .golden("\(method).response.json")
        }
        try daemon.start()
        defer { daemon.stop() }
        let box = LogBox()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, log: { box.add($0) })
        await client.start()
        _ = try await connected(client)
        let connectionsBefore = daemon.receivedMethods.filter { $0 == "diagnostics.status" }.count

        do {
            _ = try await client.reposList()
            XCTFail("the answer was over the cap")
        } catch {
            XCTAssertEqual(error as? ClientError, .replyTooLarge)
        }
        XCTAssertTrue(client.state.isConnected, "\(client.state)")
        _ = try await client.status()  // the same connection still answers
        XCTAssertEqual(
            daemon.receivedMethods.filter { $0 == "diagnostics.status" }.count, connectionsBefore + 1,
            "one more status call, and no second handshake: the client did not reconnect")
        XCTAssertEqual(box.all.filter { $0.category == .replyTooLarge }.map(\.text), ["reply_too_large"])
        await client.stop()
    }

    // MARK: Cancel: reads yes, removals no

    /// A cancelled read throws `CancellationError` and its slot is free at once, though the daemon never answered.
    /// The link is still up and the next call is answered.
    func testACancelledReadThrowsCancellationAndFreesItsSlot() async throws {
        let daemon = try TestDaemon { method in method == "repos.list" ? .silence : .golden("\(method).response.json") }
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let read = Task { try await client.reposList() }
        await Wait.finishes("the daemon got the read") { await daemon.waitForRequest("repos.list") }
        let waiting = await client.pendingRequestCount
        XCTAssertEqual(waiting, 1)

        read.cancel()
        let ended = Flag()
        await Wait.finishes("the cancelled read ended") {
            _ = await read.result
            ended.set()
        }
        guard ended.value else { return }  // a hang is already reported; do not wait on the read again
        do {
            _ = try await read.value
            XCTFail("a cancelled read cannot answer")
        } catch {
            XCTAssertTrue(error is CancellationError, "\(error)")
        }
        let after = await client.pendingRequestCount
        XCTAssertEqual(after, 0, "the slot is free")
        XCTAssertTrue(client.state.isConnected)
        _ = try await client.status()
        await client.stop()
    }

    /// A read whose task is cancelled before it starts sends nothing.
    func testAReadCancelledBeforeItStartsSendsNothing() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        defer { daemon.stop() }
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast)
        await client.start()
        _ = try await connected(client)
        let read = Task { () async throws -> ReposListResult in
            while !Task.isCancelled { await Task.yield() }
            return try await client.reposList()
        }
        read.cancel()
        do {
            _ = try await read.value
            XCTFail("cancelled")
        } catch {
            XCTAssertTrue(error is CancellationError, "\(error)")
        }
        XCTAssertFalse(daemon.receivedMethods.contains("repos.list"))
        await client.stop()
    }

    /// A removal ignores cancellation: it keeps its slot, and it ends by its own timeout, worded "may have happened".
    func testACancelledRemovalStaysPendingAndEndsByItsTimeout() async throws {
        let daemon = try TestDaemon { method in method == "worktrees.remove" ? .silence : .golden("\(method).response.json") }
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let removal = Task { try await client.worktreesRemove(worktreeId: "wt_1", dryRun: false) }
        await Wait.finishes("the daemon got the removal") { await daemon.waitForRequest("worktrees.remove") }

        removal.cancel()
        for _ in 0..<50 { await Task.yield() }  // generous: a cancel that reached the request would have by now
        let stillWaiting = await client.pendingRequestCount
        XCTAssertEqual(stillWaiting, 1, "a removal cannot be cancelled")

        await timer.fire(at: armedBefore)
        do {
            _ = try await removal.value
            XCTFail("no answer was sent")
        } catch {
            XCTAssertEqual(error as? ClientError, .timeout)
        }
        await client.stop()
    }

    func testCancellingABlockedReadPreservesAQueuedRemoval() async throws {
        let daemon = try TestDaemon()
        daemon.stallReads(after: "events.subscribe")
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let before = timer.count
        let read = Task { try await client.cleanupCandidates(repoId: String(repeating: "a", count: 600_000)) }
        try await timer.waitForCount(before + 1)
        let removal = Task { try await client.worktreesRemove(worktreeId: "wt_1", dryRun: false) }
        try await timer.waitForCount(before + 2)

        read.cancel()
        do {
            _ = try await read.value
            XCTFail("expected cancellation")
        } catch {
            XCTAssertTrue(error is CancellationError)
        }
        daemon.releaseStall()
        await Wait.finishes("the queued removal gets its own reply") {
            do { _ = try await removal.value }
            catch { XCTFail("cancelling the read interrupted the removal: \(error)") }
        }
        await client.stop()
    }

    /// A read is cancelled while its own write still waits for the daemon (the daemon reads nothing, so the 600 KB request
    /// does not fit the socket buffers). The cancel frees the read and nothing else: the connection, and with it every
    /// other request in flight, stays up. The unfinished write is still bounded: the timer for it closes the connection
    /// only if the write is still stuck when it fires.
    func testCancellingAReadWithAnUnfinishedWriteKeepsTheConnectionUntilItsOwnTimeout() async throws {
        let daemon = try TestDaemon()
        daemon.stallReads(after: "events.subscribe")
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let huge = String(repeating: "a", count: 600_000)
        let read = Task { try await client.cleanupCandidates(repoId: huge) }
        try await timer.waitForCount(armedBefore + 1)  // registered; its write is blocked

        read.cancel()
        let ended = Flag()
        await Wait.finishes("the cancelled read ended") {
            _ = await read.result
            ended.set()
        }
        guard ended.value else { return }
        do {
            _ = try await read.value
            XCTFail("cancelled")
        } catch {
            XCTAssertTrue(error is CancellationError, "\(error)")
        }
        let pending = await client.pendingRequestCount
        XCTAssertEqual(pending, 0)
        XCTAssertTrue(client.state.isConnected, "a cancelled read does not take the connection with it: \(client.state)")

        // The write is still stuck when its own timer fires: only then is the connection given up.
        XCTAssertEqual(timer.count, armedBefore + 2)
        await timer.fire(at: armedBefore + 1)
        await Wait.finishes("the stuck write ended the connection") {
            for await state in client.stateUpdates() where !state.isConnected { break }
        }
        await client.stop()
    }
}
