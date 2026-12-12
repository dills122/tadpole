import Foundation
import TadpoleCore
import TadpoleUI

/// Whether the Tadpole app opens when the person logs in.
public enum LoginItemState: Equatable, Sendable {
    case on
    case off
    /// It cannot be changed from here; the text says why in words.
    case unavailable(String)
}

public struct LoginItemError: Error, Equatable, Sendable {
    public let message: String
    public init(_ message: String) { self.message = message }
}

/// Turns "open Tadpole at login" on and off. It changes the person's login items, so it is called only
/// from the toggle in Settings, never at startup. The real one is `CLILoginItem`; tests use a fake and
/// no test builds the real one (a guard test checks).
public protocol LoginItemControl: Sendable {
    func state() -> LoginItemState
    func setEnabled(_ on: Bool) async throws
}

/// The default where nothing real is wired (tests, previews): the toggle says it is not available.
public struct UnavailableLoginItem: LoginItemControl {
    public init() {}
    public func state() -> LoginItemState { .unavailable("Start at login is not available here.") }
    public func setEnabled(_ on: Bool) async throws {}
}

/// Does what the command line does: runs `tadpole app install-login` or `app uninstall-login`, which write
/// or delete one launchd user agent file (`~/Library/LaunchAgents`, opt in, no network, nothing started or
/// quit). Reading the state is a file check. NO TEST may construct this: it edits the person's login items.
public struct CLILoginItem: LoginItemControl {
    let home: String

    public init(home: String = NSHomeDirectory()) { self.home = home }

    static let agentLabel = "io.github.dills122.tadpole.app"

    static func plistPath(home: String) -> String { "\(home)/Library/LaunchAgents/\(agentLabel).plist" }
    static func cliPath(home: String) -> String { "\(home)/.tadpole/bin/tadpole" }
    /// Where a source build puts the app (`scripts/make-app-bundle.sh`).
    static func defaultBundlePath(home: String) -> String { "\(home)/.tadpole/Tadpole.app" }

    /// The app path `tadpole setup` recorded in `~/.tadpole/install.json` (for example
    /// `/Applications/Tadpole.app`), or nil when there is none. The command line reads the same file.
    static func recordedAppPath(home: String) -> String? {
        let url = URL(fileURLWithPath: "\(home)/.tadpole/install.json")
        guard let data = try? Data(contentsOf: url),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let path = object["app_path"] as? String, !path.isEmpty
        else { return nil }
        return path
    }

    /// The app the login item opens: the recorded path, else the source-build place.
    static func bundlePath(home: String) -> String { recordedAppPath(home: home) ?? defaultBundlePath(home: home) }
    static func arguments(enabling on: Bool) -> [String] { ["app", on ? "install-login" : "uninstall-login"] }

    static func state(home: String, bundleExists: Bool) -> LoginItemState {
        if FileManager.default.fileExists(atPath: plistPath(home: home)) { return .on }
        if bundleExists { return .off }
        if let recorded = recordedAppPath(home: home) {
            return .unavailable(
                "There is no Tadpole.app at \(recorded), the place Tadpole setup recorded, so there is nothing to open at login. "
                    + "Put it back there, or run `tadpole setup --app <path to Tadpole.app>` to record where it is now.")
        }
        return .unavailable("There is no Tadpole.app in ~/.tadpole, so there is nothing to open at login. Build it with scripts/make-app-bundle.sh first.")
    }

    public func state() -> LoginItemState {
        Self.state(home: home, bundleExists: FileManager.default.fileExists(atPath: Self.bundlePath(home: home)))
    }

    /// How one run of the command ended. The system's own error text is kept off the screen (checklist 5.1).
    enum CommandRun: Equatable, Sendable {
        case couldNotStart(String)
        case exited(Int32, String)
    }

    /// The words for a run that did not succeed, or nil when it did. A command that ran and failed may
    /// have changed something: `uninstall-login` boots the agent out before it deletes the file (issue
    /// #526 F9). So only a command that never started says nothing was changed.
    static func failureMessage(_ run: CommandRun) -> String? {
        switch run {
        case .couldNotStart:
            return "The tadpole command could not be started, so nothing was changed."
        case .exited(let status, let output):
            guard status != 0 else { return nil }
            let first = output.split(separator: "\n").first.map(String.init) ?? "The tadpole command failed."
            return "\(first) Check the switch before trying again."
        }
    }

    public func setEnabled(_ on: Bool) async throws {
        let cli = Self.cliPath(home: home)
        guard FileManager.default.isExecutableFile(atPath: cli) else {
            throw LoginItemError(
                "The tadpole command was not found at ~/.tadpole/bin/tadpole. Nothing was changed. "
                    + "In a terminal, run `tadpole app \(on ? "install-login" : "uninstall-login")`.")
        }
        let args = Self.arguments(enabling: on)
        let run = await Self.run(cli: cli, arguments: args)
        if let message = Self.failureMessage(run) { throw LoginItemError(message) }
    }

    /// Runs the command and waits for it to end. Its output (both streams) is read to the end first.
    static func run(cli: String, arguments: [String]) async -> CommandRun {
        await BlockingWork.run { () -> CommandRun in
            let p = Process()
            p.executableURL = URL(fileURLWithPath: cli)
            p.arguments = arguments
            let pipe = Pipe()
            p.standardOutput = pipe
            p.standardError = pipe
            do { try p.run() } catch { return .couldNotStart(String(describing: error)) }
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
            return .exited(p.terminationStatus, String(decoding: data, as: UTF8.self))
        }
    }
}
