import AppKit
import SwiftUI
import TreepoolApp
import TreepoolClient

@main
struct TreepoolMenuBarMain: App {
    @State private var model: AppModel
    @State private var lifecycle: WindowLifecycle

    init() {
        // Menu bar only: no Dock icon. The window switches this to .regular while it is open and
        // back to .accessory when it closes (WindowLifecycle).
        NSApplication.shared.setActivationPolicy(.accessory)
        // The only place the real launchd registrar is constructed. It registers
        // nothing until the user clicks "Start service".
        let model = AppModel(
            client: DaemonClient(socketPath: SocketLocator.defaultPath()),
            registrar: ServiceManagementLaunchAgentRegistrar()
        )
        model.start()
        _model = State(initialValue: model)
        _lifecycle = State(initialValue: WindowLifecycle(activation: NSAppActivation()))
    }

    // Menu bar scene first, then the one main window (docs/design/app-ui.md 4.11 item 1).
    var body: some Scene {
        TreepoolMenuBarScene(model: model, lifecycle: lifecycle)
        TreepoolMainWindowScene(model: model, lifecycle: lifecycle)
    }
}
