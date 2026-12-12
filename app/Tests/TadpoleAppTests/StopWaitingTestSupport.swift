import Foundation
import XCTest
import TadpoleClient
import TadpoleSettings
import TadpoleSetup
@testable import TadpoleApp

@MainActor
final class GuardWaitingRunner: SetupRunner {
    var entered = false
    var runs = 0
    private var reply: CheckedContinuation<SetupRunOutput, Never>?
    private func fixture(_ name: String) throws -> String {
        let dir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        return try String(contentsOf: dir.appendingPathComponent("TadpoleSetupTests/Fixtures/\(name).json"), encoding: .utf8)
    }
    func run(arguments: [String]) async throws -> SetupRunOutput {
        if arguments.contains("--dry-run") { return SetupRunOutput(exitCode: 0, stdout: try fixture("dryrun-default"), stderr: "") }
        runs += 1
        return await withCheckedContinuation { reply = $0; entered = true }
    }
    func finish(_ fixtureName: String = "run-stopped") throws {
        let output = SetupRunOutput(exitCode: fixtureName == "run-done" ? 0 : 5, stdout: try fixture(fixtureName), stderr: "")
        let answer = reply; reply = nil; answer?.resume(returning: output)
    }
}

@MainActor
final class GuardWaitClock { var instant = ContinuousClock.now }
@MainActor
final class GuardWaitFolders: FolderPicking { func chooseFolders() -> [String] { [] } }
@MainActor
final class GuardWaitClipboard: ClipboardWriting { func write(_ text: String) {} }
@MainActor
final class GuardWaitSheets: AttachedSheets { var closes = 0; func closeAll() { closes += 1 } }
@MainActor
final class GuardWaitNotice: QuitNotice { func tellStillWorking(_ sentence: String) {} }
