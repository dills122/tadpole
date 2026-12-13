import Darwin
import Foundation
import XCTest

/// One disposable program per test. The shell publishes its PID before doing any work. On
/// macOS Foundation launches it in a private group, so the guard sees grandchildren too.
public struct ProgramFixture: Sendable {
    private let directory: URL

    public init(in directory: URL) throws {
        self.directory = directory
        guard mkfifo(directory.appendingPathComponent("gate").path, 0o600) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }

    public func script(_ body: String) throws -> URL {
        let file = directory.appendingPathComponent("child.sh")
        try """
            #!/bin/bash
            cd "${0%/*}" || exit 1
            echo $$ > pid || exit 1
            \(body)
            """.write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        return file
    }

    /// A blocking read, no polling for a release file and no sleep subprocess. The timeout
    /// only lets the shell notice a crashed test host, even when the shell ignores TERM.
    public var hold: String {
        """
        exec 3<>gate || exit 1
        : > ready
        until read -r -t 1 <&3; do
            kill -0 \(getpid()) 2>/dev/null || exit 1
        done
        """
    }

    public var ready: Bool { FileManager.default.fileExists(atPath: directory.appendingPathComponent("ready").path) }

    public var pid: pid_t? {
        guard let text = try? String(contentsOf: directory.appendingPathComponent("pid"), encoding: .utf8) else { return nil }
        return pid_t(text.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    public func release() throws {
        let fd = open(directory.appendingPathComponent("gate").path, O_RDWR | O_NONBLOCK)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        defer { close(fd) }
        guard write(fd, "\n", 1) == 1 else { throw POSIXError(.EIO) }
    }

    /// Run before removing the directory, even on a thrown assertion or early return.
    public func checkForLeaks(file: StaticString = #filePath, line: UInt = #line) {
        guard let pid, pid > 1, pid != getpgrp(), kill(-pid, 0) == 0 else { return }
        kill(-pid, SIGKILL)
        let deadline = ContinuousClock.now + .seconds(2)
        while kill(-pid, 0) == 0 && ContinuousClock.now < deadline { usleep(10_000) }
        XCTFail("Fixture left a process in group \(pid)", file: file, line: line)
    }
}
