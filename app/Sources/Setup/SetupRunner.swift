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
    let workingDirectory: URL
    private let environment: [String: String]
    /// Tests give it a runner whose timer they watch.
    let runner: ProgramRunner

    /// `workingDirectory` is where the program starts. It is never a repository: setup reads the folder it starts in
    /// when no repository is named, so the app starts it in an empty temporary folder.
    public init(program: URL, home: String = NSHomeDirectory(), workingDirectory: URL = FileManager.default.temporaryDirectory) {
        self.init(program: program, home: home, workingDirectory: workingDirectory, runner: ProgramRunner())
    }

    init(program: URL, home: String, workingDirectory: URL, runner: ProgramRunner,
         inherited: [String: String] = ProcessInfo.processInfo.environment) {
        self.program = program
        self.workingDirectory = workingDirectory
        self.runner = runner
        // Preserve the signals that tell the helper to leave redirected profiles alone.
        // Use the same restricted environment for discovery, review and apply.
        var environment = ["HOME": home, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
        for key in ["SHELL", "ZDOTDIR", "XDG_CONFIG_HOME"] {
            environment[key] = inherited[key]
        }
        self.environment = environment
    }

    public func run(arguments: [String]) async throws -> SetupRunOutput {
        guard FileManager.default.isExecutableFile(atPath: program.path) else { throw SetupRunError.programMissing }
        // `.leaveRunning`: the helper is never ended by the app, and there is no time limit here: the model owns "stop
        // waiting" (#662, ADR-4.3) and keeps waiting for the helper's real answer behind it. The helper may be between
        // two writes, and a wait that gave up would turn into a false "nothing was changed".
        let request = ProgramRunner.Request(
            program: program, arguments: arguments, environment: environment, limit: .leaveRunning,
            workingDirectory: workingDirectory, stdoutLimit: 8 * 1024 * 1024,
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
