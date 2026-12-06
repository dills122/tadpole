import AppKit
import SwiftUI
import TreepoolApp
import TreepoolClient

@main
struct TreepoolMenuBarMain: App {
    @State private var model: AppModel

    init() {
        // Menu bar only: no Dock icon.
        NSApplication.shared.setActivationPolicy(.accessory)
        // The only place the real launchd registrar is constructed. It registers
        // nothing until the user clicks "Start service".
        let model = AppModel(
            client: DaemonClient(socketPath: SocketLocator.defaultPath()),
            registrar: ServiceManagementLaunchAgentRegistrar()
        )
        model.start()
        _model = State(initialValue: model)
    }

    var body: some Scene {
        TreepoolMenuBarScene(model: model)
    }
}
