import AppKit
import SwiftUI
import TadpoleSettings

/// The main window scene: one `Window`, never a `WindowGroup` (docs/design/app-ui.md 4.11 item 1).
/// Declared after the menu bar scene. The executable owns `@main`.
public struct TadpoleMainWindowScene: Scene {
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func show(_ section: MainSection) {
        let open = openWindow
        Task { await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: section, popover: nil) { open(id: MainWindowMetrics.windowID) } }
    }

    var body: some Commands {
        // Cmd-comma selects Settings in the window (a sidebar item, not a Settings scene).
        CommandGroup(replacing: .appSettings) {
            Button(AppShortcuts.settings.title) { show(.settings) }
                .keyboardShortcut(AppShortcuts.settings.key, modifiers: AppShortcuts.settings.modifiers)
                // Off while any sheet is up, not only a cleanup removal: it would change the screen under the sheet (W1).
                .disabled(!model.mayNavigate)
        }
        // The app menu's Quit (Command-Q) goes through the quit guard: AppKit's own Quit is dropped without a word while a
        // sheet is open, and the guard's refusal sentence would never show (FIX-UPDATE-RELAUNCH).
        CommandGroup(replacing: .appTermination) {
            Button("Quit Tadpole") { QuitRequest.shared.request(source: .menu) }
                .keyboardShortcut("q", modifiers: .command)
        }
        // The app menu's About item: the About sheet (item #348), the standard place people look for the version.
        CommandGroup(replacing: .appInfo) {
            // One sheet at a time (#670, #676): every item that opens a sheet is off while any sheet is up.
            Button(AppShortcuts.aboutTitle) { model.openAbout() }
                .disabled(!model.mayOpen(.about))
        }
        // Tadpole ▸ Check for Updates…, the standard place (owner decision 13, 2026-12-17, #909). Off while a check, a
        // download or the finish runs, and in a copy that cannot update itself.
        CommandGroup(after: .appInfo) {
            Button(UpdatePresentation.Words.checkForUpdatesMenu) { model.updateStatus.perform(.check) }
                .disabled(!model.updateStatus.canCheck)
        }
        CommandGroup(after: .help) {
            HelpLinkButtons(links: model.about.helpInfo.links, open: model.about.openLink)
        }
        // The View menu's sidebar item, with the title that says what it will do.
        CommandGroup(replacing: .sidebar) {
            Button(model.sidebar.menuTitle) {
                withAnimation(SidebarState.animation(reduceMotion: reduceMotion)) { model.sidebar.toggle() }
            }
                .keyboardShortcut(AppShortcuts.sidebar.key, modifiers: AppShortcuts.sidebar.modifiers)
        }
        CommandGroup(after: .newItem) {
            Button(AppShortcuts.enroll.title) { model.startEnroll() }
                .keyboardShortcut(AppShortcuts.enroll.key, modifiers: AppShortcuts.enroll.modifiers)
                .disabled(!model.mayOpen(.repoDialog))
            // The first-run screens again: safe to repeat, finished steps show as already done.
            Button(AppShortcuts.setUpTitle) { model.openSetup() }
                .disabled(!model.mayOpen(.setup))
            Button(AppShortcuts.refresh.title) { Task { await model.refreshAll() } }
                .keyboardShortcut(AppShortcuts.refresh.key, modifiers: AppShortcuts.refresh.modifiers)
                .disabled(model.workspace.navigationLocked || model.isRefreshing)
        }
        // The worktrees screen's own commands: they act on the open repository's table and are off elsewhere.
        CommandMenu("Worktrees") {
            let table = model.section == .worktrees ? model.workspace.worktrees?.table : nil
            Button(AppShortcuts.find.title) { table?.requestSearchFocus() }
                .keyboardShortcut(AppShortcuts.find.key, modifiers: AppShortcuts.find.modifiers)
                .disabled(table == nil)
            Button(AppShortcuts.inspector.title) { table?.toggleInspector() }
                .keyboardShortcut(AppShortcuts.inspector.key, modifiers: AppShortcuts.inspector.modifiers)
                .disabled(table?.canToggleInspector != true)
            // No key equivalent: removal is never one stray keypress away.
            Button(AppShortcuts.removeWorktreeTitle) {
                if let id = table?.selection { Task { await model.requestRemoveWorktree(worktreeId: id) } }
            }
            .disabled(!AppShortcuts.removeWorktreeEnabled(
                selectedRowRemovable: table?.selectedRow.map { $0.removeBlockedReason == nil } ?? false,
                mayOpenSheet: model.mayOpen(.removal)))
        }
        CommandMenu("Go") {
            ForEach(MainSection.sidebar.filter { $0 != .settings }) { section in
                if let key = section.shortcut {
                    Button(section.title) { show(section) }
                        .keyboardShortcut(KeyEquivalent(key), modifiers: .command)
                        .disabled(!model.mayNavigate)
                } else {
                    Button(section.title) { show(section) }
                        .disabled(!model.mayNavigate)
                }
            }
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
    let requests: ShowWindowRequests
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
            // The setup screen offers itself once per launch, only when the record is missing or older than the app.
            // One read-only look by the bundled program, once per launch: is an update waiting to be finished?
            .task { await model.checkSetupForUpdate() }
            // It waits while another sheet is up and is offered when that sheet closes (#670).
            .onChange(of: model.setupLaunchOfferDue, initial: true) { _, due in
                guard due, let lifecycle, model.takeSetupLaunchOffer() else { return }
                let open = openWindow
                Task {
                    await TadpoleWindow.show(model: model, lifecycle: lifecycle, section: .overview, popover: nil) {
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
