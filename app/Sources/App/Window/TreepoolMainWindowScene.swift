import AppKit
import SwiftUI

/// The main window scene: one `Window`, never a `WindowGroup` (docs/design/app-ui.md 4.11 item 1).
/// Declared after the menu bar scene. The executable owns `@main`.
public struct TreepoolMainWindowScene: Scene {
    let model: AppModel
    let lifecycle: WindowLifecycle

    public init(model: AppModel, lifecycle: WindowLifecycle) {
        self.model = model
        self.lifecycle = lifecycle
    }

    // No macOS 15 launch modifier: `defaultLaunchBehavior(.suppressed)` would need two guarded
    // scenes (a scene builder has no else branch) and the Swift 6.3 compiler fails on that
    // shape. On every macOS version `WindowLifecycle.windowAppeared` closes a window nobody
    // asked for during the first seconds after launch instead. [unverified on a real Mac]
    public var body: some Scene {
        Window("Tadpole", id: MainWindowMetrics.windowID) {
            MainWindowView(model: model).environment(\.windowLifecycle, lifecycle)
        }
        .defaultSize(width: MainWindowMetrics.defaultWidth, height: MainWindowMetrics.defaultHeight)
        .windowResizability(.contentMinSize)
        .commands { TadpoleCommands(model: model, lifecycle: lifecycle) }
    }
}

/// Menu commands and the shortcuts of docs/design/app-ui.md 4.8. They show only while a Tadpole
/// window is the front app (a menu bar app has no menu bar otherwise). Force remove has none.
struct TadpoleCommands: Commands {
    let model: AppModel
    let lifecycle: WindowLifecycle
    @Environment(\.openWindow) private var openWindow

    private func show(_ section: MainSection) {
        let open = openWindow
        Task { await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: section, popover: nil) { open(id: MainWindowMetrics.windowID) } }
    }

    var body: some Commands {
        // Cmd-comma selects Settings in the window (a sidebar item, not a Settings scene).
        CommandGroup(replacing: .appSettings) {
            Button("Settings…") { show(.settings) }
                .keyboardShortcut(",", modifiers: .command)
                .disabled(model.workspace.navigationLocked)
        }
        CommandGroup(after: .newItem) {
            Button("Enroll Repository…") { model.startEnroll(from: .window) }
                .keyboardShortcut("e", modifiers: [.command, .shift])
                .disabled(model.repoDialog.isOpen)
            Button("Refresh") { Task { await model.refreshAll() } }
                .keyboardShortcut("r", modifiers: .command)
                .disabled(model.workspace.navigationLocked)
        }
        CommandMenu("Go") {
            ForEach(MainSection.sidebar.filter { $0 != .settings }) { section in
                if let key = section.shortcut {
                    Button(section.title) { show(section) }
                        .keyboardShortcut(KeyEquivalent(key), modifiers: .command)
                        .disabled(model.workspace.navigationLocked)
                } else {
                    Button(section.title) { show(section) }
                        .disabled(model.workspace.navigationLocked)
                }
            }
        }
    }
}

/// The popover's "Open Tadpole" action. Absent when no window scene is installed (tests).
struct OpenTadpoleButton: View {
    let model: AppModel
    @Environment(\.windowLifecycle) private var lifecycle
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        if let lifecycle {
            Button {
                // The popover is the key window now; remember it so it can be hidden.
                let popover = NSApp.keyWindow
                let open = openWindow
                Task {
                    await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: nil, popover: popover) {
                        open(id: MainWindowMetrics.windowID)
                    }
                }
            } label: {
                Label("Open Tadpole", systemImage: "macwindow").frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent).controlSize(.large)
        }
    }
}

/// Opens the window in two cases, from the menu bar icon, the one view that exists from launch:
/// once at first launch when no repository is enrolled, and whenever something outside the
/// window asks for it (`ShowWindowRequests`: a second launch, `--show-window`, a reopen), so
/// the window stays reachable when the icon itself is hidden by a full menu bar (issue #263).
struct FirstLaunchWindowHook<Content: View>: View {
    let model: AppModel
    let lifecycle: WindowLifecycle?
    var requests: ShowWindowRequests = .shared
    @ViewBuilder let content: () -> Content
    @Environment(\.openWindow) private var openWindow

    /// The repository list has answered, loaded or failed.
    private var loadFinished: Bool { model.repos.hasLoaded || model.repos.loadError != nil }

    var body: some View {
        content()
            .onChange(of: requests.isDue(loadFinished: loadFinished), initial: true) { _, due in
                guard due, let lifecycle, requests.take(loadFinished: loadFinished) else { return }
                let open = openWindow
                Task {
                    // Keeps the section the window was on; opens on Overview the first time.
                    await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: nil, popover: nil) {
                        open(id: MainWindowMetrics.windowID)
                    }
                }
            }
            .onChange(of: model.firstLaunchWindowDue, initial: true) { _, due in
                guard due, let lifecycle, model.takeFirstLaunchWindowDecision() else { return }
                let open = openWindow
                Task {
                    await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: .overview, popover: nil) {
                        open(id: MainWindowMetrics.windowID)
                    }
                }
            }
    }
}
