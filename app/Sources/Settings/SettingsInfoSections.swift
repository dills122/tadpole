import SwiftUI
import TadpoleUI

/// Settings' Updates section (moved from the About sheet, owner 2026-12-11): the opt-in daily switch (off until turned
/// on), Check now, and what a check asks and sends. A section of its own so it composes with any page layout.
public struct UpdatesSectionView: View {
    let model: UpdatesModel
    public init(model: UpdatesModel) { self.model = model }

    public var body: some View {
        let p = model.presentation
        UISection(AboutStrings.updateTitle.text) {
            if p.updatesInApp {
                HStack(spacing: UISpacing.betweenRows) {
                    Toggle(AboutStrings.dailyCheck.text, isOn: Binding(get: { model.dailyCheckOn }, set: { model.setDailyCheck($0) }))
                        .toggleStyle(.switch)
                        .help(AboutStrings.dailyCheckHelp.text)
                    Spacer(minLength: 0)
                }
                HStack(spacing: UISpacing.betweenRows) {
                    Button(AboutStrings.checkNow.text) { model.checkNow() }
                        .help(AboutStrings.checkNowHelp.text)
                        .accessibilityLabel(AboutStrings.a11yCheckNow.text)
                    Spacer(minLength: 0)
                }
            } else {
                HStack(spacing: UISpacing.betweenRows) {
                    Button(AboutStrings.openReleases.text) { model.checkNow() }
                        .help(AboutStrings.openReleasesHelp.text)
                        .accessibilityLabel(AboutStrings.a11yOpensBrowser.filled(["title": AboutStrings.openReleases.text]))
                    Spacer(minLength: 0)
                }
            }
            Text(p.updateNote).uiExplanation().textSelection(.enabled)
            if let installed = p.installedLine { Text(installed).uiExplanation() }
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

/// Settings' Help and information: the facts About no longer shows (owner, 2026-12-11): how much slower a worktree is to
/// make, the license, where to report a problem and the maker's links. Plain bordered buttons: accent-coloured link text
/// measured under 4.5:1 in light (#600).
public struct HelpInfoSectionView: View {
    let presentation: HelpInfoPresentation
    let open: (String) -> Void
    public init(presentation: HelpInfoPresentation, open: @escaping (String) -> Void) {
        self.presentation = presentation
        self.open = open
    }

    public var body: some View {
        UISection(AboutStrings.helpTitle.text) {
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
        ForEach(links) { link in
            Button(link.title) { open(link.id) }
                .help(link.url.absoluteString)
                .accessibilityLabel(link.accessibilityLabel)
        }
    }
}
