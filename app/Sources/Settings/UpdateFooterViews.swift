import SwiftUI
import TadpoleUI

/// The bottom of the main window's sidebar: where updates live (owner decision 9, 2026-12-17, #909;
/// `update-footer-design.md` section 3). Most days it is a quiet grey line; a state that concerns the person is a small card
/// with one button. It never pulses or moves, and it opens nothing by itself, except the popover the menu bar or the
/// toolbar pill asked for.
public struct UpdateFooterView: View {
    @Bindable var model: UpdateStatusModel
    @State private var showsPopover = false

    public init(model: UpdateStatusModel) { self.model = model }

    public var body: some View {
        let p = model.presentation
        UpdateFooterContent(presentation: p, perform: perform, openPopover: { if p.popover != nil { showsPopover = true } })
            .padding(.horizontal, UISpacing.betweenRows)
            .padding(.bottom, UISpacing.betweenRows)
            .popover(isPresented: $showsPopover, arrowEdge: .trailing) {
                if let popover = p.popover {
                    UpdatePopoverView(popover: popover) { action in
                        showsPopover = false
                        perform(action)
                    }
                }
            }
            // The menu bar's Review… or the toolbar pill asked for the popover; the window may only now be opening.
            .onAppear { openRequestedPopover() }
            .onChange(of: model.popoverRequested) { _, _ in openRequestedPopover() }
            // One announcement per state change (treepool-578 rule 4).
            .onChange(of: model.state.announcementKey) { _, _ in
                AccessibilityNotification.Announcement(model.presentation.accessibilityLabel).post()
            }
    }

    private func perform(_ action: UpdateAction) { model.perform(action) }

    private func openRequestedPopover() {
        guard model.popoverRequested else { return }
        model.popoverRequested = false
        showsPopover = model.presentation.popover != nil
    }
}

/// The footer's look for one presentation, without the model, so every state draws in a render test.
public struct UpdateFooterContent: View {
    let presentation: UpdatePresentation
    let perform: (UpdateAction) -> Void
    let openPopover: () -> Void

    public init(presentation: UpdatePresentation, perform: @escaping (UpdateAction) -> Void, openPopover: @escaping () -> Void = {}) {
        self.presentation = presentation
        self.perform = perform
        self.openPopover = openPopover
    }

    public var body: some View {
        switch presentation.look {
        case .quiet: quiet
        case .card: card
        }
    }

    // MARK: Quiet line (S0 to S3, S9)

    /// One row, the height of "Up to date": symbol and short words on the left; on the right the grey detail, or the
    /// line's one action as link-coloured words (no capsule), and S9's dismiss.
    private var quiet: some View {
        let p = presentation
        return HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[0]) {
            UpdateSymbol(presentation: p)
            // The widest words that fit whole ("Updated" beside "What's new" at the ideal width); none rather than "…".
            if p.lineTitles.count > 1 {
                ViewThatFits(in: .horizontal) {
                    ForEach(Array(p.lineTitles.enumerated()), id: \.offset) { _, words in quietTitle(words).fixedSize() }
                }
            } else {
                quietTitle(p.title).uiPathLine()
            }
            Spacer(minLength: UISpacing.scale[0])
            if let detail = p.detail { Text(detail).foregroundStyle(UITextColor.hint).uiPathLine() }
            if let button = p.button {
                UpdateFooterLink(title: button.title) { if let a = button.action { perform(a) } else { openPopover() } }
            }
            if p.dismissible {
                Button { perform(.finish(.dismissDone)) } label: { Image(systemName: "xmark") }
                    .buttonStyle(.borderless).foregroundStyle(UITextColor.hint)
                    .help("Dismiss")
                    .accessibilityLabel("Dismiss \(p.title)")
            }
        }
        .font(UIType.font(.subheadline))
        .padding(.horizontal, UISpacing.betweenRows)
        .padding(.vertical, UISpacing.scale[0])
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onTapGesture { if let tap = p.tapAction { perform(tap) } }
        .help(p.help ?? "")
        .accessibilityElement(children: .contain)
        .accessibilityLabel(p.accessibilityLabel)
    }

    private func quietTitle(_ words: String) -> some View {
        Text(words).foregroundStyle(presentation.tone == .good ? UITextColor.content : UITextColor.hint)
    }

    // MARK: Card (S4 to S8, S10 to S12)

    /// A card whose popover has no button of its own (S8) is itself a button, so the keyboard reaches its popover.
    @ViewBuilder private var card: some View {
        if presentation.opensPopover, presentation.button == nil {
            Button { openPopover() } label: { cardBody }.buttonStyle(.plain)
        } else {
            cardBody
        }
    }

    private var cardBody: some View {
        let p = presentation
        return VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[0]) {
                UpdateSymbol(presentation: p)
                Text(p.title).font(UIType.font(.callout).weight(.medium)).uiPathLine()
                Spacer(minLength: 0)
                if let counter = p.counter { Text(counter).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint) }
            }
            if p.detail != nil || p.button != nil {
                HStack(alignment: .center, spacing: UISpacing.scale[0]) {
                    // Wraps rather than being cut: the words beside the button are never shortened by layout.
                    if let detail = p.detail {
                        Text(detail).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint).uiWrapping()
                    }
                    Spacer(minLength: 0)
                    if let button = p.button {
                        Button(button.title) { if let a = button.action { perform(a) } else { openPopover() } }
                            .buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.small)
                            .tint(p.tone == .accent ? Color.accentColor : nil)
                            .accessibilityLabel(button.title)
                    }
                }
            }
            if let progress = p.progress {
                ProgressView(value: progress).progressViewStyle(.linear).controlSize(.small)
                    .accessibilityHidden(true)
            }
        }
        .padding(UISpacing.betweenRows)
        .frame(maxWidth: .infinity, alignment: .leading)
        .modifier(UpdateCardBackground(tone: p.tone))
        .contentShape(RoundedRectangle(cornerRadius: UIShape.cardRadius))
        .onTapGesture { if p.opensPopover { openPopover() } }
        .help(p.help ?? "")
        .accessibilityElement(children: .contain)
        .accessibilityLabel(p.accessibilityLabel)
        .modifier(ShowDetailsAction(enabled: p.opensPopover, open: openPopover))
    }
}

/// A quiet line's one action (S1 before a check, S3, S9): plain words in the system link colour at the end of the row, no
/// bordered capsule, so the line stays the height of "Up to date". Still a real button: Tab reaches it with keyboard
/// navigation on, VoiceOver reads its words as a button, and the pointer becomes a hand. Never cut: the title gives way.
/// No help of its own: its words are whole, and hovering it shows the row's help (the full sentence or version).
struct UpdateFooterLink: View {
    let title: String
    let action: () -> Void

    init(title: String, action: @escaping () -> Void) {
        self.title = title
        self.action = action
    }

    var body: some View {
        Button(action: action) { Text(title).foregroundStyle(UITextColor.link) }
            .buttonStyle(.plain)
            .fixedSize()
            .uiPointer()
            .accessibilityLabel(title)
    }
}

/// "Show details" for VoiceOver, only on a card that has a popover.
struct ShowDetailsAction: ViewModifier {
    let enabled: Bool
    let open: () -> Void

    @ViewBuilder func body(content: Content) -> some View {
        if enabled { content.accessibilityAction(named: Text("Show details"), open) } else { content }
    }
}

/// The state's symbol in its tone's colour, or the system spinner (static with Reduce Motion). Words always beside it.
struct UpdateSymbol: View {
    let presentation: UpdatePresentation
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if presentation.spinner {
            if reduceMotion {
                Image(systemName: "ellipsis.circle").foregroundStyle(UITextColor.hint).accessibilityHidden(true)
            } else {
                ProgressView().controlSize(.mini).accessibilityHidden(true)
            }
        } else if let symbol = presentation.symbol {
            if presentation.tone == .neutral {
                Image(systemName: symbol).foregroundStyle(UITextColor.hint).accessibilityHidden(true)
            } else {
                Image(systemName: symbol).foregroundStyle(presentation.tone.color).accessibilityHidden(true)
            }
        }
    }
}

/// The card's background: a soft rounded fill, tinted only when the state concerns the person (accent, amber; red on S12),
/// with a hairline. Not Liquid Glass: on macOS 26 the sidebar itself is glass, and the HIG keeps glass for the navigation
/// layer, not content inside it (no glass on glass); the same fill reads the same on macOS 14 and 15.
struct UpdateCardBackground: ViewModifier {
    let tone: StatusTone

    private var fill: Color {
        switch tone {
        case .accent, .caution, .critical: return tone.color.opacity(UIShape.tintOpacity)
        case .good, .neutral: return Color.primary.opacity(0.05)
        }
    }

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: UIShape.cardRadius)
        return content
            .background(shape.fill(fill))
            .overlay(shape.strokeBorder(Color.primary.opacity(0.08)))
    }
}

/// The footer's popover (S8, S10, S11, S12): a heading with its symbol, one or two sentences, and the choices. No button
/// answers Return: each one changes the Mac or opens something (checklist 5.4). Escape closes it.
public struct UpdatePopoverView: View {
    let popover: UpdatePresentation.Popover
    let perform: (UpdateAction) -> Void

    public init(popover: UpdatePresentation.Popover, perform: @escaping (UpdateAction) -> Void) {
        self.popover = popover
        self.perform = perform
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Label(popover.title, systemImage: popover.symbol)
                .font(UIType.font(.body).weight(.semibold))
            Text(popover.message).font(UIType.font(.callout)).uiWrapping().textSelection(.enabled)
            UIFlowLayout {
                ForEach(Array(popover.buttons.enumerated()), id: \.offset) { _, button in
                    if let action = button.action {
                        if button.primary {
                            Button(button.title) { perform(action) }.buttonStyle(.borderedProminent)
                        } else {
                            Button(button.title) { perform(action) }.buttonStyle(.bordered)
                        }
                    }
                }
            }
            .controlSize(.regular)
        }
        .padding(UISpacing.scale[3])
        .frame(width: 300, alignment: .leading)
    }
}

/// The toolbar pill: only while the sidebar is hidden, and only for a state that waits for the person (owner decision 12:
/// S4, S6, S10 to S12). Its click does the footer's action, or opens the window's footer popover.
public struct UpdateToolbarPill: View {
    let model: UpdateStatusModel
    /// Shows the sidebar again, so the footer and its popover are in sight.
    let showSidebar: () -> Void

    public init(model: UpdateStatusModel, showSidebar: @escaping () -> Void) {
        self.model = model
        self.showSidebar = showSidebar
    }

    /// Shown only while the sidebar (and so the footer) is hidden, and only for S4, S6 and S10 to S12.
    public static func shows(sidebarVisible: Bool, _ presentation: UpdatePresentation) -> Bool {
        !sidebarVisible && presentation.toolbarPill
    }

    public var body: some View {
        let p = model.presentation
        Button {
            if let action = p.button?.action {
                model.perform(action)
            } else {
                showSidebar()
                model.popoverRequested = true
            }
        } label: {
            Label(p.title, systemImage: p.symbol ?? "arrow.down.circle")
        }
        .labelStyle(.titleAndIcon)
        .help(p.accessibilityLabel)
        .accessibilityLabel(p.accessibilityLabel)
    }
}

/// The menu bar popover's top line: the footer's words and its one button (S4, S6, S7, S9, S10 to S12). S7's line has no
/// button and says why Quit waits.
public struct UpdatePopoverLine: View {
    let model: UpdateStatusModel
    /// Opens the main window with the footer's popover (S10 to S12 "Review…").
    let openInWindow: () -> Void

    public init(model: UpdateStatusModel, openInWindow: @escaping () -> Void) {
        self.model = model
        self.openInWindow = openInWindow
    }

    public var body: some View {
        let p = model.presentation
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            UpdateSymbol(presentation: p)
            VStack(alignment: .leading, spacing: 0) {
                Text(p.title).font(UIType.font(.callout).weight(.medium)).uiWrapping()
                if let detail = p.detail { Text(detail).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint).uiWrapping() }
            }
            Spacer(minLength: UISpacing.betweenRows)
            if let button = p.button {
                Button(button.title) {
                    if let action = button.action {
                        model.perform(action)
                    } else {
                        model.popoverRequested = true
                        openInWindow()
                    }
                }
                .buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.small)
            }
        }
        .padding(UISpacing.betweenRows)
        .modifier(UpdateCardBackground(tone: p.tone))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(p.accessibilityLabel)
    }
}
