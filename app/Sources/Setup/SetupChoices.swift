import Foundation

/// What the person chose on the screens, and the exact command line each choice becomes. The app never does a setup
/// step itself: it asks the `tadpole setup` program to, with these flags (docs/design/install-and-setup.md 5.4).
public struct SetupChoices: Equatable, Sendable {
    /// Add one line to the shell file. Starts as No: the owner's rule is that a file of the person's own is
    /// changed only after a preview and a Yes (review checklist 2.6).
    public var addPathLine = false
    /// Selections are carried into a separate review. Never translate them into --add-path-line.
    var shellFiles: Set<String> = []
    /// Start the service now. Approved default: yes.
    public var startService = true
    /// Start the service at every login. Approved default: yes.
    public var serviceAtLogin = true
    /// Open the app at every login. Approved default: NO.
    public var appAtLogin = false
    /// Run the throwaway self-test. Approved default: yes.
    public var selfTest = true
    /// Repositories to enrol, by path, in the order they were added.
    public private(set) var repositories: [String] = []

    public init() {}

    /// Adds a path once; blank text is ignored. The path is kept exactly as the folder picker gave it: a folder whose
    /// name ends in a space is a different folder from the one without the space.
    public mutating func add(repository path: String) {
        guard !path.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, !repositories.contains(path) else { return }
        repositories.append(path)
    }

    public mutating func remove(repository path: String) { repositories.removeAll { $0 == path } }

    /// The arguments of `tadpole` for these choices. `--yes` is added only for a real run, because the person has
    /// pressed Set Up by then; the PATH line and the login items still need their own flags, which are present only
    /// when the matching choice is on.
    public func arguments(dryRun: Bool, appPath: String?) -> [String] {
        var args = ["--json", "setup"]
        if dryRun { args.append("--dry-run") }
        if addPathLine { args.append("--add-path-line") }
        if startService, serviceAtLogin { args.append("--login-service") }
        if appAtLogin { args.append("--login-app") }
        if !startService { args.append("--no-service") }
        if selfTest { args.append("--self-test") }
        for repo in repositories { args += ["--repo", repo] }
        if let appPath { args += ["--app", appPath] }
        if !dryRun { args.append("--yes") }
        return args
    }

    /// The look at everything, with every optional step switched on, so the plan can show each step's exact line and
    /// path. It is a dry run: it changes nothing whatever the flags say.
    public static func planArguments(appPath: String?) -> [String] {
        var args = ["--json", "setup", "--dry-run", "--add-path-line", "--login-service", "--login-app", "--self-test"]
        if let appPath { args += ["--app", appPath] }
        return args
    }
}
