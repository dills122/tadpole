import AppKit
import SwiftUI

// The lean row kit of `UILongList` (rule 1 in UILongList.swift): controls drawn by SwiftUI, driven by a gesture and
// reachable by VoiceOver through accessibility traits and actions. None of them creates an AppKit view, so a row that
// scrolls in builds none. They are not keyboard focus stops: the list is the one stop and its keys reach them (Space
// checks, Return and Right/Left open details, Control-Return opens the actions menu).
//
// What only the owner's real Mac can judge [unverified offscreen]: that the drawn checkbox looks like the system one
// in light, dark, Increase Contrast and disabled rows, and that the "…" menu opens where it was clicked.

/// A checkbox drawn to match the system's 14 pt box: a white (dark: translucent) box with a thin border, filled with the
/// accent colour and a white check mark when on. Increase Contrast draws a full-strength border; a disabled box is dimmed
/// and ignores clicks. VoiceOver reads it as a toggle with its label, "checked" or "unchecked" and the hint, and checks
/// it with its default action (VO-Space).
public struct UIListCheckbox: View {
    /// The side of the system's regular checkbox.
    static let box: CGFloat = 14
    static let radius: CGFloat = 3.5

    let isOn: Bool
    let isEnabled: Bool
    let label: String
    let hint: String?
    let toggle: @MainActor () -> Void
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    public init(isOn: Bool, isEnabled: Bool = true, label: String, hint: String? = nil, toggle: @escaping @MainActor () -> Void) {
        self.isOn = isOn
        self.isEnabled = isEnabled
        self.label = label
        self.hint = hint
        self.toggle = toggle
    }

    public var body: some View {
        UIListCheckboxShape(isOn: isOn, style: .resolve(colorScheme: colorScheme, contrast: contrast))
            .frame(width: Self.box, height: Self.box)
            .opacity(isEnabled ? 1 : 0.45)
            // The hit target is the minimum control size, not the 14 pt box.
            .frame(width: UIShape.minimumHitTarget, height: UIShape.minimumHitTarget)
            .contentShape(Rectangle())
            .onTapGesture { if isEnabled { toggle() } }
            .accessibilityElement()
            .accessibilityLabel(label)
            .accessibilityValue(isOn ? "checked" : "unchecked")
            .accessibilityAddTraits(.isToggle)
            .accessibilityHint(hint ?? "")
            .accessibilityAction { if isEnabled { toggle() } }
            .disabled(!isEnabled)
    }
}

/// The colours of the drawn checkbox. Pure, so each appearance is tested.
public struct UIListCheckboxStyle: Equatable, Sendable {
    public let boxFill: Color
    public let border: Color
    public let borderWidth: CGFloat
    public let onFill: Color
    public let mark: Color

    public static func resolve(colorScheme: ColorScheme, contrast: ColorSchemeContrast) -> UIListCheckboxStyle {
        let increased = contrast == .increased
        let dark = colorScheme == .dark
        return UIListCheckboxStyle(
            // `controlColor`: white in light, a translucent white in dark, as the system box.
            boxFill: Color(nsColor: .controlColor),
            border: increased ? (dark ? .white : .black) : (dark ? Color.white.opacity(0.28) : Color.black.opacity(0.28)),
            borderWidth: increased ? 1 : 0.5,
            onFill: .accentColor,
            mark: .white)
    }
}

/// The box and its check mark.
struct UIListCheckboxShape: View {
    let isOn: Bool
    let style: UIListCheckboxStyle

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: UIListCheckbox.radius, style: .continuous)
                .fill(isOn ? style.onFill : style.boxFill)
            RoundedRectangle(cornerRadius: UIListCheckbox.radius, style: .continuous)
                .strokeBorder(isOn ? Color.clear : style.border, lineWidth: style.borderWidth)
            if isOn {
                UIListCheckmark()
                    .stroke(style.mark, style: StrokeStyle(lineWidth: 1.8, lineCap: .round, lineJoin: .round))
                    .padding(3)
            }
        }
        .accessibilityHidden(true)
    }
}

/// The check mark as a path, so its size follows the box and never a font size.
struct UIListCheckmark: Shape {
    func path(in r: CGRect) -> Path {
        var p = Path()
        p.move(to: CGPoint(x: r.minX + r.width * 0.08, y: r.minY + r.height * 0.55))
        p.addLine(to: CGPoint(x: r.minX + r.width * 0.38, y: r.minY + r.height * 0.85))
        p.addLine(to: CGPoint(x: r.minX + r.width * 0.92, y: r.minY + r.height * 0.15))
        return p
    }
}

/// One entry of a row's actions menu; nil in a list of items is a separator.
public struct UIRowMenuItem {
    public let title: String
    public let action: @MainActor () -> Void

    public init(_ title: String, action: @escaping @MainActor () -> Void) {
        self.title = title
        self.action = action
    }
}

/// The row's "…" actions button without a per-row pop-up button: an `ellipsis.circle` symbol whose click builds the
/// `NSMenu` and opens it under the pointer. VoiceOver reads it as a button and opens the same menu with its default
/// action.
public struct UIRowMenuButton: View {
    let label: String
    let help: String
    let items: @MainActor () -> [UIRowMenuItem?]

    public init(label: String, help: String, items: @escaping @MainActor () -> [UIRowMenuItem?]) {
        self.label = label
        self.help = help
        self.items = items
    }

    public var body: some View {
        Image(systemName: "ellipsis.circle")
            .font(UIType.font(.body))
            .foregroundStyle(UITextColor.hint)
            .frame(width: UIShape.iconColumn, height: UIShape.iconColumn)
            .contentShape(Rectangle())
            .onTapGesture { UIRowMenu.popUp(UIRowMenu.make(items())) }
            .help(help)
            .accessibilityElement()
            .accessibilityLabel(label)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { UIRowMenu.popUp(UIRowMenu.make(items())) }
    }
}

/// Builds and opens a row's actions menu. `make` is pure, so the items are tested without opening anything.
@MainActor
public enum UIRowMenu {
    public static func make(_ items: [UIRowMenuItem?]) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for item in items {
            guard let item else { menu.addItem(.separator()); continue }
            menu.addItem(ClosureMenuItem(item.title, item.action))
        }
        return menu
    }

    /// Opens the menu under the pointer, on the screen it is on. Only from a click or a person's VoiceOver action.
    public static func popUp(_ menu: NSMenu) {
        menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)
    }
}

@MainActor
private final class ClosureMenuItem: NSMenuItem {
    private let run: @MainActor () -> Void

    init(_ title: String, _ run: @escaping @MainActor () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
        isEnabled = true
    }

    required init(coder: NSCoder) { fatalError("not used") }

    @objc private func fire() { run() }
}

/// A disclosure chevron (right when closed, down when open) with its title, as one click target. VoiceOver reads the
/// title with "show details" or "hide details" and opens it with its default action.
public struct UIListDisclosure<Label: View>: View {
    let isExpanded: Bool
    let accessibilityLabel: String
    let toggle: @MainActor () -> Void
    let label: Label

    public init(
        isExpanded: Bool, accessibilityLabel: String, toggle: @escaping @MainActor () -> Void, @ViewBuilder label: () -> Label
    ) {
        self.isExpanded = isExpanded
        self.accessibilityLabel = accessibilityLabel
        self.toggle = toggle
        self.label = label()
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                .font(UIType.font(.subheadline)).foregroundStyle(.tertiary)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            label
        }
        // At least the minimum target tall: the name line alone is 16 pt (swift audit A9).
        .frame(minHeight: UIShape.minimumHitTarget)
        .contentShape(Rectangle())
        .onTapGesture { toggle() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { toggle() }
    }
}

/// A button inside a row, drawn: `.plain` is words only (Cleanup's "Details"), `.bordered` is the small bordered push
/// button (Space's "Scan"). It acts on release inside it, dims while pressed or disabled, and VoiceOver reads it as a
/// button with its own label.
public struct UIListRowButton: View {
    public enum Style: Sendable { case plain, bordered }

    let title: String
    let style: Style
    let isEnabled: Bool
    let accessibilityLabel: String?
    let action: @MainActor () -> Void
    @State private var pressed = false
    @State private var size = CGSize.zero

    public init(
        _ title: String, style: Style, isEnabled: Bool = true, accessibilityLabel: String? = nil,
        action: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.style = style
        self.isEnabled = isEnabled
        self.accessibilityLabel = accessibilityLabel
        self.action = action
    }

    public var body: some View {
        styled
            .fixedSize()
            .contentShape(Rectangle())
            .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { _ in if isEnabled { pressed = true } }
                    .onEnded { value in
                        pressed = false
                        if isEnabled, CGRect(origin: .zero, size: size).contains(value.location) { action() }
                    })
            .accessibilityElement()
            .accessibilityLabel(accessibilityLabel ?? title)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { if isEnabled { action() } }
            .disabled(!isEnabled)
    }

    @ViewBuilder private var styled: some View {
        switch style {
        case .plain:
            Text(title).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                .opacity(pressed ? 0.6 : 1)
        case .bordered:
            Text(title).font(UIType.font(.subheadline))
                .foregroundStyle(UITextColor.content)
                .padding(.horizontal, UISpacing.betweenRows)
                .frame(minHeight: UIShape.minimumHitTarget)
                .background(
                    RoundedRectangle(cornerRadius: 5, style: .continuous)
                        .fill(pressed ? Color.primary.opacity(0.16) : Color(nsColor: .controlColor)))
                .overlay(
                    RoundedRectangle(cornerRadius: 5, style: .continuous)
                        .strokeBorder(Color.primary.opacity(0.18), lineWidth: 0.5))
                .opacity(isEnabled ? 1 : 0.45)
        }
    }
}
