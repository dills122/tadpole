import Foundation
import TadpoleCore
import TadpoleUI

public struct SetupRunOutput: Equatable, Sendable {
    public let exitCode: Int32
    public let stdout: String
    public let stderr: String
    public init(exitCode: Int32, stdout: String, stderr: String) {
        self.exitCode = exitCode
        self.stdout = stdout
        self.stderr = stderr
    }
}

public enum SetupRunError: Error, Equatable, Sendable {
    /// There is no program to run, or the file is not a program.
    case programMissing
    case couldNotStart
}

/// Runs `tadpole` with arguments and returns what it printed. The real one starts a program; tests use a fake.
/// The final JSON reply does not identify safe interruption points. An app-side wait may end,
/// but callers must leave a mutating helper alone when they cannot prove it is between writes.
public protocol SetupRunner: Sendable {
    func run(arguments: [String]) async throws -> SetupRunOutput
}

/// Where the `tadpole` program is: inside the app first (it is the newest, and `setup` copies programs from the folder
/// it runs from), then the copy a earlier setup installed.
public enum SetupProgramLocator {
    public static func locate(bundleURL: URL, home: String, fileManager: FileManager = .default) -> URL? {
        let bundled = bundleURL.appendingPathComponent("Contents/Helpers/tadpole")
        if fileManager.isExecutableFile(atPath: bundled.path) { return bundled }
        let installed = URL(fileURLWithPath: InstallLayout.installedProgramPath(home: home))
        return fileManager.isExecutableFile(atPath: installed.path) ? installed : nil
    }
}

/// Starts the `tadpole` program. It changes nothing by itself: what happens depends on the arguments, and the model
/// sends a real run only after the person presses Set Up. NO TEST may point it at the real program or the real home:
/// tests give it a fake script and a scratch folder.
public struct ProcessSetupRunner: SetupRunner {
    let program: URL
    let home: String
    let workingDirectory: URL
    /// Tests give it a runner whose timer they fire by hand, and a shorter `longestWait` to see.
    let runner: ProgramRunner
    let longestWait: Duration

    /// `workingDirectory` is where the program starts. It is never a repository: setup reads the folder it starts in
    /// when no repository is named, so the app starts it in an empty temporary folder.
    public init(program: URL, home: String = NSHomeDirectory(), workingDirectory: URL = FileManager.default.temporaryDirectory) {
        self.program = program
        self.home = home
        self.workingDirectory = workingDirectory
        self.runner = ProgramRunner()
        self.longestWait = Self.longestWait
    }

    init(program: URL, home: String, workingDirectory: URL, runner: ProgramRunner, longestWait: Duration) {
        self.program = program
        self.home = home
        self.workingDirectory = workingDirectory
        self.runner = runner
        self.longestWait = longestWait
    }

    /// How long the runner waits at most. Far past the model's own five-minute "stop waiting" (#662): that is the
    /// owner-approved limit, and it never ends the helper; this one only keeps the wait from being unbounded.
    static let longestWait: Duration = .seconds(24 * 60 * 60)

    public func run(arguments: [String]) async throws -> SetupRunOutput {
        guard FileManager.default.isExecutableFile(atPath: program.path) else { throw SetupRunError.programMissing }
        // A small, fixed environment: the person's HOME and a plain PATH, so setup reads the same shell and Git
        // a Terminal would, and nothing odd leaks in. SHELL lets it pick the right shell file for the PATH line.
        var environment = ["HOME": home, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
        if let shell = ProcessInfo.processInfo.environment["SHELL"] { environment["SHELL"] = shell }
        // `.stopWaiting`: the helper is never ended by the app, only waited for (ADR-4.3, #662); it may be between two writes.
        let request = ProgramRunner.Request(
            program: program, arguments: arguments, environment: environment, timeout: longestWait,
            workingDirectory: workingDirectory, whenTimedOut: .stopWaiting, stdoutLimit: 8 * 1024 * 1024,
            stderrLimit: 1024 * 1024)
        let output: ProgramRunner.Output
        do {
            // An unstructured task: the helper's wait is never cancelled from here, as before (the model resumes its
            // own wait instead of cancelling this one).
            let runner = self.runner
            output = try await Task { try await runner.run(request) }.value
        } catch is ProgramRunner.StartFailure {
            throw SetupRunError.programMissing
        }
        guard output.outcome == .exited else { throw SetupRunError.couldNotStart }
        return SetupRunOutput(
            exitCode: output.status, stdout: String(decoding: output.stdout, as: UTF8.self),
            stderr: String(decoding: output.stderr, as: UTF8.self))
    }
}
