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
        let installed = URL(fileURLWithPath: home).appendingPathComponent(".tadpole/bin/tadpole")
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

    /// `workingDirectory` is where the program starts. It is never a repository: setup reads the folder it starts in
    /// when no repository is named, so the app starts it in an empty temporary folder.
    public init(program: URL, home: String = NSHomeDirectory(), workingDirectory: URL = FileManager.default.temporaryDirectory) {
        self.program = program
        self.home = home
        self.workingDirectory = workingDirectory
    }

    public func run(arguments: [String]) async throws -> SetupRunOutput {
        guard FileManager.default.isExecutableFile(atPath: program.path) else { throw SetupRunError.programMissing }
        let program = program, home = home, directory = workingDirectory
        return try await BlockingWork.runThrowing { () throws -> SetupRunOutput in
            let process = Process()
            process.executableURL = program
            process.arguments = arguments
            process.currentDirectoryURL = directory
            // A small, fixed environment: the person's HOME and a plain PATH, so setup reads the same shell and Git
            // a Terminal would, and nothing odd leaks in. SHELL lets it pick the right shell file for the PATH line.
            var environment = ["HOME": home, "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
            if let shell = ProcessInfo.processInfo.environment["SHELL"] { environment["SHELL"] = shell }
            process.environment = environment
            // Standard output comes through a pipe that is read to the end; standard error goes to a temporary file, so
            // neither can fill up and stall the program, and no second reader thread is needed.
            let out = Pipe()
            let errFile = FileManager.default.temporaryDirectory.appendingPathComponent("tadpole-setup-\(UUID().uuidString).err")
            guard FileManager.default.createFile(atPath: errFile.path, contents: nil),
                  let errHandle = try? FileHandle(forWritingTo: errFile)
            else { throw SetupRunError.couldNotStart }
            defer { try? FileManager.default.removeItem(at: errFile) }
            process.standardOutput = out
            process.standardError = errHandle
            do { try process.run() } catch {
                try? errHandle.close()
                throw SetupRunError.programMissing
            }
            let data = out.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            try? errHandle.close()
            let errText = (try? Data(contentsOf: errFile)).map { String(decoding: $0, as: UTF8.self) } ?? ""
            return SetupRunOutput(exitCode: process.terminationStatus, stdout: String(decoding: data, as: UTF8.self), stderr: errText)
        }
    }
}
