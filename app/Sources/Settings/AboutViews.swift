import AppKit
import SwiftUI
import TadpoleUI

/// About as a small, calm sheet (owner, 2026-12-11: "Icon, build/version, name, then 1-2 links in the footer area, keep it
/// simple"): the app's icon, its name, the version and build, the credit, two links and Close. No paragraphs and no scroll
/// area: it has one fixed size that fits the smallest window. The update controls, the speed line, the license and the
/// other links are in Settings (`UpdatesSectionView`, `HelpInfoSectionView`). No logic: the words come from
/// `AboutPresentation` and the buttons call the model.
public struct AboutSheetView: View {
    /// The sheet's one width. Narrower than the smallest window (860) and fixed, so the sheet never resizes.
    public static let width: CGFloat = 320
    /// The icon's side, the standard large About size.
    public static let iconSide: CGFloat = 96

    let model: AboutModel
    public init(model: AboutModel) { self.model = model }

    /// The running app's icon (the bundle's `AppIcon`), or the system's application icon where there is no app (tests).
    public static func appIcon() -> NSImage? {
        NSApp?.applicationIconImage ?? NSImage(named: NSImage.applicationIconName)
    }

    public var body: some View {
        let p = model.presentation
        VStack(spacing: UISpacing.scale[3]) {
            if let icon = Self.appIcon() {
                Image(nsImage: icon)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: Self.iconSide, height: Self.iconSide)
                    .accessibilityHidden(true)
            }
            VStack(spacing: UISpacing.scale[0]) {
                Text(p.name)
                    .font(UIType.font(.title))
                    .foregroundStyle(UITextColor.content)
                    .accessibilityAddTraits(.isHeader)
                Text(p.versionLine)
                    .font(UIType.font(.callout))
                    .foregroundStyle(UITextColor.content)
                    .uiNumeric()
                    .multilineTextAlignment(.center)
                    .uiWrapping()
                    .textSelection(.enabled)
            }
            if p.offersFinishUpdating {
                Button(AboutStrings.finishUpdating.text) { model.finishUpdating() }
                    .help(AboutStrings.finishUpdatingNote.text)
                    .accessibilityHint(AboutStrings.finishUpdatingNote.text)
            }
            Divider()
            VStack(spacing: UISpacing.scale[1]) {
                HStack(spacing: UISpacing.scale[3]) {
                    ForEach(p.links) { link in
                        Button(link.title) { model.openLink(id: link.id) }
                            .buttonStyle(.link)
                            .help(link.url.absoluteString)
                            .accessibilityLabel(link.accessibilityLabel)
                    }
                }
                Text(p.creditLine)
                    .font(UIType.font(.subheadline))
                    .foregroundStyle(UITextColor.content)
                    .multilineTextAlignment(.center)
                    .uiWrapping()
            }
            if let close = model.spec.buttons.first(where: \.answersEscape) {
                Button(close.title) { model.perform(close.id) }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(UISpacing.windowInset)
        .frame(width: Self.width)
        .fixedSize(horizontal: false, vertical: true)
        // Only Close (or Escape) closes it.
        .interactiveDismissDisabled()
    }
}
