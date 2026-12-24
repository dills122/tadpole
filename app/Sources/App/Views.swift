import SwiftUI
import TadpoleCleanup
import TadpoleClient
import TadpoleEnroll
import TadpoleRemove
import TadpoleRepos
import TadpoleSettings
import TadpoleSpace
import TadpoleUI
import TadpoleWorktrees

public struct ConnectionBannerView: View {
    let banner: ConnectionBanner
    let onAction: (ConnectionBanner.Action) -> Void

    public init(banner: ConnectionBanner, onAction: @escaping (ConnectionBanner.Action) -> Void) {
        self.banner = banner
        self.onAction = onAction
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: symbol).foregroundStyle(tint)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                Text(banner.title).font(UIType.font(.headline)).uiWrapping()
                // Primary, like `InlineBanner`: secondary text on the red or orange tint measured
                // about 3:1 in light offscreen, under the 4.5:1 floor (docs/usability/popover-readability).
                Text(banner.message).font(UIType.font(.callout)).foregroundStyle(.primary).uiWrapping()
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let action = banner.action {
                    Button(label(action)) { onAction(action) }
                }
            }
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint.opacity(UIShape.tintOpacity), in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
        .accessibilityElement(children: .combine)
    }

    private var symbol: String {
        switch banner.severity {
        case .info: return "info.circle"
        case .warning: return "exclamationmark.triangle"
        case .error: return "xmark.octagon"
        }
    }

    private var tint: Color {
        switch banner.severity {
        case .info: return .blue
        case .warning: return .orange
        case .error: return .red
        }
    }

    private func label(_ action: ConnectionBanner.Action) -> String {
        switch action {
        case .startService: return "Start service"
        case .approveInSystemSettings: return "Open Login Items settings"
        }
    }
}

/// The menu bar scene. The executable target owns `@main` and injects the real client
/// and registrar; tests build `AppModel` with fakes and never create a scene.
public struct TadpoleMenuBarScene: Scene {
    let model: AppModel
    let lifecycle: WindowLifecycle?
    let requests: ShowWindowRequests

    /// `lifecycle` is nil in tests that build the scene without a window; the popover then has
    /// no "Open Tadpole" button and the first-launch rule does nothing. `requests` is the one the app's second-launch
    /// and reopen paths post to (`main` passes it).
    public init(model: AppModel, lifecycle: WindowLifecycle? = nil, requests: ShowWindowRequests) {
        self.model = model
        self.lifecycle = lifecycle
        self.requests = requests
    }

    public var body: some Scene {
        MenuBarExtra {
            MenuBarContentView(model: model).environment(\.windowLifecycle, lifecycle)
                // Opening the popover reads its lists once; closed, the service's events read nothing (issue #929).
                .background(PopoverVisibilityReader(
                    changed: { [model] in model.popoverVisibilityChanged($0) },
                    attached: { [model] in model.sawPopover($0) }))
        } label: {
            FirstLaunchWindowHook(model: model, lifecycle: lifecycle, requests: requests) { iconLabel }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Tadpole")
                .accessibilityValue(MenuBarStatus.value(
                    connection: model.connection, attention: model.attentionGroupCount, busy: model.isBusyWithWork,
                    update: model.updateStatus.presentation.menuBarDot ? model.updateStatus.presentation.title : nil))
        }
        .menuBarExtraStyle(.window)
    }

    @ViewBuilder private var iconLabel: some View {
        switch model.connection {
        case .connected, .connecting, .idle:
            // Template image: the system tints it for light, dark and selected states. A small dot when an update waits
            // for the person (owner decision 11, #909). Falls back to the old symbol if the resource cannot be loaded.
            if model.updateStatus.presentation.menuBarDot, let dotted = BrandImages.menuBarTemplateWithDot() {
                Image(nsImage: dotted)
            } else if let mark = BrandImages.menuBarTemplate() {
                Image(nsImage: mark)
            } else {
                Image(systemName: "tree")
            }
        case .registryUnavailable, .incompatible, .daemonDown:
            Image(systemName: "exclamationmark.triangle")
        }
    }
}
