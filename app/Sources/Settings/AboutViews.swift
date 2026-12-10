import SwiftUI
import TadpoleUI

/// About as a sheet: version, license, credit, links and the update button. No logic: the words come from
/// `AboutPresentation` and the buttons call the model.
public struct AboutSheetView: View {
    let model: AboutModel
    public init(model: AboutModel) { self.model = model }

    public var body: some View {
        let p = model.presentation
        UISheet(model.spec, width: 460, perform: { model.perform($0) }) {
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    Text(AboutStrings.tagline.text).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                    Text(p.versionLine).font(UIType.font(.body).weight(.semibold)).uiWrapping().textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    if let installed = p.installedLine { Text(installed).uiExplanation() }
                    Text(p.licenseLine).uiExplanation()
                    Text(p.creditLine).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                }
                // Links come before Updates: the sheet is capped at 500 pt and scrolls, and the long Updates text would push the
                // links below the fold (#297).
                UISection(AboutStrings.linksTitle.text) {
                    ForEach(p.links) { link in
                        Button(link.title) { model.openLink(id: link.id) }
                            .buttonStyle(.link)
                            .accessibilityLabel(link.accessibilityLabel)
                    }
                }
                UISection(AboutStrings.updateTitle.text) {
                    Text(p.updateNote).uiExplanation()
                    if p.updatesInApp {
                        Toggle(AboutStrings.dailyCheck.text, isOn: Binding(get: { model.dailyCheckOn }, set: { model.setDailyCheck($0) }))
                            .help(AboutStrings.dailyCheckHelp.text)
                        HStack(spacing: UISpacing.betweenRows) {
                            Button(AboutStrings.checkNow.text) { model.checkNow() }
                                .help(AboutStrings.checkNowHelp.text)
                                .accessibilityLabel(AboutStrings.a11yCheckNow.text)
                        }
                    } else {
                        HStack(spacing: UISpacing.betweenRows) {
                            Button(AboutStrings.openReleases.text) { model.checkNow() }
                                .help(AboutStrings.openReleasesHelp.text)
                                .accessibilityLabel(AboutStrings.a11yOpensBrowser.filled(["title": AboutStrings.openReleases.text]))
                        }
                    }
                    if p.offersFinishUpdating {
                        Text(AboutStrings.finishUpdatingNote.text).font(UIType.font(.callout)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                        Button(AboutStrings.finishUpdating.text) { model.finishUpdating() }
                    }
                }
            }
        }
    }
}
