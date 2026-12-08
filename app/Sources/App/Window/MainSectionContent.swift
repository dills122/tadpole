import AppKit
import SwiftUI
import TreepoolCleanup
import TreepoolClient
import TreepoolEnroll
import TreepoolRepos
import TreepoolSettings
import TreepoolSpace
import TreepoolUI
import TreepoolWorktrees

extension AppModel {
    /// The service banner's button: the same two actions as the menu bar window's.
    func perform(_ action: ConnectionBanner.Action) {
        switch action {
        case .startService: startService()
        case .approveInSystemSettings:
            if let url = URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension") {
                NSWorkspace.shared.open(url)
            }
        }
    }
}

/// The screen of the selected section. Existing views, wrapped and not rewritten.
struct MainSectionContent: View {
    let model: AppModel

    /// Changes whenever a model this section needs appears or goes away (for example the menu bar
    /// window closed settings), so the section builds it again.
    private var neededModels: String {
        "\(model.section.rawValue) \(model.workspace.settings == nil) \(model.workspace.space == nil) \(model.workspace.cleanup == nil) \(model.workspace.worktrees?.repoId ?? "-")"
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                if let banner = model.banner {
                    ConnectionBannerView(banner: banner) { model.perform($0) }
                }
                if let error = model.actionError {
                    Text(error).font(UIType.font(.callout)).foregroundStyle(.red)
                }
                sectionBody
            }
            .padding(UISpacing.windowInset)
            .frame(maxWidth: .infinity, alignment: .topLeading)
        }
        .task(id: neededModels) { model.navigate(to: model.section) }
    }

    @ViewBuilder private var sectionBody: some View {
        switch model.section {
        case .overview:
            repositories
        case .worktrees:
            if let detail = model.workspace.worktrees {
                repositoryHeader
                WorktreesView(
                    model: detail,
                    onRemove: { id in Task { await model.requestRemoveWorktree(worktreeId: id, from: .window) } },
                    onForceRemove: { id in Task { await model.requestForceRemove(worktreeId: id, from: .window) } })
            } else {
                chooser("Choose a repository to see its worktrees.")
            }
        case .space:
            if let space = model.workspace.space {
                repositoryHeader
                SpaceView(model: space)
            } else if model.workspace.worktrees == nil {
                chooser("Choose a repository to see its disk space.")
            }
        case .cleanup:
            if let cleanup = model.workspace.cleanup {
                repositoryHeader
                CleanupView(model: cleanup)
            } else if model.workspace.worktrees == nil {
                chooser("Choose a repository to clean up.")
            }
        case .attention:
            AttentionList(model: model)
        case .launcherCoverage:
            LauncherCoverageView(explanation: model.coverage)
        case .settings:
            if let settings = model.workspace.settings {
                SettingsScreen(model: settings)
            } else {
                Text("Loading settings").foregroundStyle(.secondary)
            }
        }
    }

    private var repoName: String {
        guard let id = model.workspace.worktrees?.repoId else { return "Repository" }
        return model.repos.presentation.groups.flatMap(\.rows).first { $0.id == id }?.name ?? "Repository"
    }

    private var repositoryHeader: some View {
        Text(repoName).font(UIType.font(.headline))
    }

    private var repositories: some View {
        ReposView(
            model: model.repos, onSelect: { model.navigateToRepository($0) },
            onEnroll: { model.startEnroll(from: .window) },
            onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id, from: .window) } })
    }

    /// A repository section with no repository open: pick one, and it opens on this section.
    private func chooser(_ hint: String) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text(hint).font(UIType.font(.callout)).foregroundStyle(.secondary)
            ReposView(
                model: model.repos, onSelect: { model.navigateToRepository($0, section: model.section) },
                onEnroll: { model.startEnroll(from: .window) },
                onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id, from: .window) } })
        }
    }
}

/// What needs a look, from the settings model's attention lines, until UI-8 groups them.
private struct AttentionList: View {
    let model: AppModel

    var body: some View {
        if let settings = model.workspace.settings, settings.hasLoaded {
            let lines = settings.presentation.attention
            if lines.isEmpty {
                EmptyStateView(symbol: "checkmark.circle", title: "Nothing needs a look.")
            } else {
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    ForEach(lines) { line in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(line.title).font(UIType.font(.body))
                            Text(line.detail).font(UIType.font(.callout)).foregroundStyle(.secondary)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
            }
        } else if let error = model.workspace.settings?.loadError {
            Label(error, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
        } else {
            Text("Loading").foregroundStyle(.secondary)
        }
    }
}
