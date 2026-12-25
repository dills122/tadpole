import SwiftUI
import TadpoleUI

/// Settings' Updates section (moved from the About sheet, owner 2026-12-11): the opt-in daily switch (off until turned
/// on), what installing an update also changes, and what a check asks and sends. Check now lives in the sidebar footer and
/// the app menu (owner decision 13, 2026-12-17). A section of its own so it composes with any page layout.
public struct UpdatesSectionView: View {
    let model: UpdatesModel
    /// Settings (owner decision 2026-12-15, the default): one short line here; the full note is under "What an update
    /// check sends" (`UpdateNoteView`), and the section has no heading of its own among the everyday controls. False
    /// shows the full note under the "Updates" heading.
    let foldsNote: Bool
    public init(model: UpdatesModel, foldsNote: Bool = true) {
        self.model = model
        self.foldsNote = foldsNote
    }

    public var body: some View {
        let p = model.presentation
        UISection(foldsNote ? nil : AboutStrings.updateTitle.text) {
            if p.updatesInApp {
                // Check now moved to the sidebar footer and Tadpole ▸ Check for Updates… (owner decision 13, 2026-12-17, #909).
                HStack(spacing: UISpacing.betweenRows) {
                    Toggle(AboutStrings.dailyCheck.text, isOn: Binding(get: { model.dailyCheckOn }, set: { model.setDailyCheck($0) }))
                        .toggleStyle(.switch)
                        .help(AboutStrings.dailyCheckHelp.text)
                    Spacer(minLength: 0)
                }
                Text(UpdatePresentation.Words.settingsLine).uiExplanation()
            } else {
                HStack(spacing: UISpacing.betweenRows) {
                    Button(AboutStrings.openReleases.text) { model.openReleases() }
                        .help(AboutStrings.openReleasesHelp.text)
                        .accessibilityLabel(AboutStrings.a11yOpensBrowser.filled(["title": AboutStrings.openReleases.text]))
                    Spacer(minLength: 0)
                }
            }
            // What installing an update also changes, before the person installs one (owner decision 1, 2026-12-17).
            if p.updatesInApp { Text(UpdatePresentation.Words.consent).uiExplanation().textSelection(.enabled) }
            if foldsNote {
                Text(p.updatesInApp ? AboutStrings.updateShortNote.text : AboutStrings.openReleasesHelp.text).uiExplanation()
            } else {
                UpdateNoteView(model: model)
            }
            // Safety: an update waiting to be finished is never folded.
            if p.offersFinishUpdating {
                Text(AboutStrings.finishUpdatingNote.text).uiExplanation()
                HStack(spacing: UISpacing.betweenRows) {
                    Button(AboutStrings.finishUpdating.text) { model.finishUpdating() }
                    Spacer(minLength: 0)
                }
            }
        }
        // The recorded version is a file: read when the section is shown, never while it draws.
        .onAppear { model.refresh() }
    }
}

/// What an update check asks and sends (docs/trust.md), word for word, and the installed programs' version when it
/// differs. Under its own folded line in Settings, in full in the Updates section elsewhere.
public struct UpdateNoteView: View {
    let model: UpdatesModel
    public init(model: UpdatesModel) { self.model = model }

    public var body: some View {
        let p = model.presentation
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text(p.updateNote).uiExplanation().textSelection(.enabled)
            if let installed = p.installedLine { Text(installed).uiExplanation() }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Settings' Help and information: the facts About no longer shows (owner, 2026-12-11): how much slower a worktree is to
/// make, the license, where to report a problem and the maker's links. Plain bordered buttons: accent-coloured link text
/// measured under 4.5:1 in light (#600).
public struct HelpInfoSectionView: View {
    let presentation: HelpInfoPresentation
    let open: (String) -> Void
    /// False under Settings' folded line, which already says "Help and information".
    let showsHeading: Bool
    public init(presentation: HelpInfoPresentation, open: @escaping (String) -> Void, showsHeading: Bool = true) {
        self.presentation = presentation
        self.open = open
        self.showsHeading = showsHeading
    }

    public var body: some View {
        UISection(showsHeading ? AboutStrings.helpTitle.text : nil) {
            Text(presentation.speedLine).uiExplanation().textSelection(.enabled)
            Text(presentation.licenseLine).uiExplanation()
            // One row when it fits, else rows of two (the problem and license links, then the maker's), else a column.
            ViewThatFits(in: .horizontal) {
                row(presentation.links)
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    ForEach(Array(stride(from: 0, to: presentation.links.count, by: 2)), id: \.self) { start in
                        row(Array(presentation.links[start..<min(start + 2, presentation.links.count)]))
                    }
                }
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) { buttons(presentation.links) }
            }
        }
    }

    private func row(_ links: [AboutLink]) -> some View {
        HStack(spacing: UISpacing.betweenRows) { buttons(links); Spacer(minLength: 0) }
    }

    private func buttons(_ links: [AboutLink]) -> some View {
        HelpLinkButtons(links: links, open: open)
    }
}

/// The same named actions in Settings and in the Help menu, even without an open repository.
public struct HelpLinkButtons: View {
    let links: [AboutLink]
    let open: (String) -> Void

    public init(links: [AboutLink], open: @escaping (String) -> Void) {
        self.links = links
        self.open = open
    }

    public var body: some View {
        ForEach(links) { link in
            Button(link.title) { open(link.id) }
                .help(link.url.absoluteString)
                .accessibilityLabel(link.accessibilityLabel)
        }
    }
}
