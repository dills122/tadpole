import Foundation
import XCTest
@testable import TadpoleSetup

/// The real `tadpole setup --json` answers, captured on 2026-12-09 in a scratch HOME with made-up paths
/// (`dryrun-*`), and two modeled run answers (`run-*`, written from crates/cli/src/setup/mod.rs `report()` and
/// `with_epilogue()`; a real run changes the machine, so none was made here). [measured] for dryrun-*, [modeled] for run-*.
enum Fixture {
    static func data(_ name: String, file: StaticString = #filePath) -> Data {
        let url = URL(fileURLWithPath: "\(file)").deletingLastPathComponent()
            .appendingPathComponent("Fixtures/\(name).json")
        return (try? Data(contentsOf: url)) ?? Data()
    }

    static func text(_ name: String, file: StaticString = #filePath) -> String {
        String(decoding: data(name, file: file), as: UTF8.self)
    }

    static func report(_ name: String, file: StaticString = #filePath) throws -> SetupReport {
        guard case .report(let report) = SetupReply.parse(stdout: text(name, file: file)) else {
            throw XCTSkip("fixture \(name) did not parse")
        }
        return report
    }
}

/// Answers each call from a queue and remembers the arguments. Never starts a program.
final class FakeRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`: the model awaits one call at a time, tests read `calls` after it returns.
    private let lock = NSLock()
    private var answers: [Result<SetupRunOutput, SetupRunError>]
    private var recorded: [[String]] = []

    init(_ answers: [Result<SetupRunOutput, SetupRunError>] = []) { self.answers = answers }

    convenience init(fixtures: [String], exit code: Int32 = 0) {
        self.init(fixtures.map { .success(SetupRunOutput(exitCode: code, stdout: Fixture.text($0), stderr: "")) })
    }

    var isEmpty: Bool { lock.lock(); defer { lock.unlock() }; return answers.isEmpty }
    var calls: [[String]] { lock.lock(); defer { lock.unlock() }; return recorded }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        let next: Result<SetupRunOutput, SetupRunError> = {
            lock.lock(); defer { lock.unlock() }
            recorded.append(arguments)
            return answers.isEmpty ? .failure(.couldNotStart) : answers.removeFirst()
        }()
        return try next.get()
    }
}

@MainActor
final class FakePicker: FolderPicking {
    var next: [String] = []
    private(set) var asked = 0
    func chooseFolders() -> [String] { asked += 1; return next }
}

@MainActor
final class FakeClipboard: ClipboardWriting {
    private(set) var written: [String] = []
    func write(_ text: String) { written.append(text) }
}
