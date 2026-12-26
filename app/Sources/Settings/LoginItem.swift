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
    /// The running copy is a packaged app. Only the words for "cannot be turned on" depend on it.
    let runningFromApp: Bool

    public init(home: String = NSHomeDirectory(), bundle: Bundle = .main) {
        self.home = home
        self.runningFromApp = Self.isAppBundle(bundle.bundleURL)
    }

    static let agentLabel = "io.github.dills122.tadpole.app"

    static func plistPath(home: String) -> String { "\(home)/Library/LaunchAgents/\(agentLabel).plist" }
    static func cliPath(home: String) -> String { InstallLayout.installedProgramPath(home: home) }
    /// Where a source build puts the app (`scripts/make-app-bundle.sh`).
    static func defaultBundlePath(home: String) -> String { InstallLayout.sourceBuildAppPath(home: home) }

    /// The app path `tadpole setup` recorded in `~/.tadpole/install.json` (for example
    /// `/Applications/Tadpole.app`), or nil when there is none. The command line reads the same file.
    static func recordedAppPath(home: String) -> String? { InstallRecord.appPath(home: home) }

    /// The app the login item opens: the recorded path, else the source-build place.
    static func bundlePath(home: String) -> String { recordedAppPath(home: home) ?? defaultBundlePath(home: home) }
    static func arguments(enabling on: Bool) -> [String] { ["app", on ? "install-login" : "uninstall-login"] }

    /// What the switch says when setup's program is not there to run. Setup puts it back, and only the packaged app
    /// carries the programs setup copies.
    static func missingProgramMessage(runningFromApp: Bool) -> String {
        "The tadpole command was not found at ~/.tadpole/bin/tadpole. Nothing was changed. "
            + (runningFromApp
                ? "Choose File > Set Up Tadpole… to install it, then try the switch again."
                : "Open Tadpole.app and choose File > Set Up Tadpole… there to install it.")
    }

    /// True when `url` is a packaged app: the signed release or a bundle built from source, not a bare program.
    static func isAppBundle(_ url: URL) -> Bool { url.pathExtension == "app" }

    static func state(home: String, bundleExists: Bool, runningFromApp: Bool = false) -> LoginItemState {
        if FileManager.default.fileExists(atPath: plistPath(home: home)) { return .on }
        if bundleExists { return .off }
        if let recorded = recordedAppPath(home: home) {
            let found = "There is no Tadpole.app at \(recorded), the place Tadpole setup recorded, so there is nothing to open at login. "
            return .unavailable(
                found
                    + (runningFromApp
                        ? "Put it back there, or choose File > Set Up Tadpole… to record where this copy is."
                        : "Put it back there, or open Tadpole.app where it is now and choose File > Set Up Tadpole… there."))
        }
        guard runningFromApp else {
            return .unavailable(
                "Start at login opens Tadpole.app, and this copy of Tadpole is not running from one. Open Tadpole.app and turn it on there.")
        }
        return .unavailable(
            "Start at login is not ready: Tadpole setup has not recorded where the app is. "
                + "Choose File > Set Up Tadpole… and finish setup, then come back to Settings.")
    }

    public func state() -> LoginItemState {
        Self.state(
            home: home, bundleExists: FileManager.default.fileExists(atPath: Self.bundlePath(home: home)),
            runningFromApp: runningFromApp)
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
            throw LoginItemError(Self.missingProgramMessage(runningFromApp: runningFromApp))
        }
        let args = Self.arguments(enabling: on)
        let run = await Self.run(cli: cli, arguments: args)
        if let message = Self.failureMessage(run) { throw LoginItemError(message) }
    }

    /// Runs the command and waits for it to end. Its output (both streams, in the order written) is read to the end.
    /// The command gets the app's own environment, named here on purpose. It ends the command if it takes over a minute
    /// (`uninstall-login` is a launchctl call and a file delete); an ended command reads as a failed one.
    static func run(cli: String, arguments: [String]) async -> CommandRun {
        let request = ProgramRunner.Request(
            program: URL(fileURLWithPath: cli), arguments: arguments, environment: ProcessInfo.processInfo.environment,
            limit: .terminate(after: .seconds(60)), mergeErrorIntoOutput: true)
        do {
            let out = try await ProgramRunner().run(request)
            // A task cancelled before the start never ran the command: nothing was changed, and it must not read as success.
            guard out.didStart else { return .couldNotStart("cancelled before it started") }
            // A command that was ended (timeout, cancel) did not finish its work, whatever status the signal left.
            let status = out.outcome == .exited ? out.status : max(out.status, 1)
            return .exited(status, String(decoding: out.stdout, as: UTF8.self))
        } catch let failure as ProgramRunner.StartFailure {
            return .couldNotStart(failure.reason)
        } catch {
            return .couldNotStart(String(describing: error))
        }
    }
}
