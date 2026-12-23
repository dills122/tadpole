import AppKit
import SwiftUI
import TadpoleApp
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import TadpoleSetup

@main
struct TadpoleMenuBarMain: App {
    @State private var model: AppModel
    @State private var lifecycle: WindowLifecycle
    // The reopen hook (a Dock, Spotlight or Finder reopen once this is a bundle).
    @NSApplicationDelegateAdaptor(TadpoleAppDelegate.self) private var appDelegate
    // Held for the life of the process: the single-instance lock and the listener for a second
    // launch's "open your window" (issue #263).
    private let instanceLock: InstanceLock?
    private let showWindowHost: ShowWindowHost
    private let requests: ShowWindowRequests

    init() {
        // A second copy, --help and bad options end here, before anything else starts.
        let session: StartupSession
        switch Startup.run(arguments: Array(CommandLine.arguments.dropFirst()), environment: .real()) {
        case .exit(let code): exit(code)
        case .proceed(let started): session = started
        }
        instanceLock = session.lock
        // The one place the app's process-wide singletons are named (the delegate, which SwiftUI builds without arguments,
        // reads the same ones); everything else receives them (swift-arch WP4, ADR-6.5).
        let requests = ShowWindowRequests.shared
        let workGuard = WorkGuard.shared
        self.requests = requests
        showWindowHost = ShowWindowHost(channel: DistributedShowWindowChannel()) {
            Task { @MainActor in requests.request(.now) }
        }
        if session.showWindow { requests.request(.afterFirstLoad) }
        // Menu bar only: no Dock icon. The window switches this to .regular while it is open and
        // back to .accessory when it closes (WindowLifecycle).
        NSApplication.shared.setActivationPolicy(.accessory)
        // The only place the real launchd registrar is constructed. It registers
        // nothing until the user clicks "Start service".
        let environment = AppEnvironment.daemonBacked(
            client: DaemonClient(socketPath: SocketLocator.defaultPath()),
            registrar: ServiceManagementLaunchAgentRegistrar(),
            firstLaunch: UserDefaultsFirstLaunchStore(),
            workGuard: workGuard,
            // The only place the real "open at login" control is constructed; it does nothing until the
            // person turns the toggle in Settings on or off.
            loginItem: CLILoginItem(),
            // The only place the real setup runner is built. It starts the bundled `tadpole` program only after the
            // person presses a button on a setup screen; building it reads the install record and nothing else.
            setup: SetupModel.live(),
            // The only place About's real browser opener is built; it opens an address only when a button is pressed.
            aboutSource: AboutSource.live(workGuard: workGuard),
            // The only place the Launchers section's real runner is built. It runs `tadpole launchers list` and dry runs
            // when the section is shown, and a real set up or undo only after a sheet's confirm button.
            launchers: LaunchersModel.live()
        )
        let model = AppModel(environment: environment)
        model.start()
        _model = State(initialValue: model)
        // The window's reads start unpaused (nothing is open yet, so nothing is read) and pause only when a counted
        // window closes: a window AppKit reopens without telling the lifecycle never shows a list that never loads
        // (FIX-WINDOW-REOPEN).
        _lifecycle = State(initialValue: WindowLifecycle(
            activation: NSAppActivation(), visibilityChanged: { model.windowVisibilityChanged($0) },
            windowSeen: { model.sawMainWindow($0) }))
    }

    // Menu bar scene first, then the one main window (docs/design/app-ui.md 4.11 item 1).
    var body: some Scene {
        TadpoleMenuBarScene(model: model, lifecycle: lifecycle, requests: requests)
        TadpoleMainWindowScene(model: model, lifecycle: lifecycle)
    }
}
