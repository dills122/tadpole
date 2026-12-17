import AppKit
import SwiftUI

/// Tadpole brand images (docs/brand.md), loaded from plain PNG resources.
///
/// Why not an asset catalog: `swift build` copies an `.xcassets` folder into the resource
/// bundle without compiling it, so `Image("name", bundle: .module)` finds nothing outside
/// an Xcode build. Plain PNGs load the same way everywhere. Every lookup can fail and the
/// callers fall back to an SF Symbol, so a missing resource never leaves a blank slot.
@MainActor
enum BrandImages {
    private static let menuImage: NSImage? = {
        let image = load("brand-menubar-template", points: 18)
        image?.isTemplate = true
        return image
    }()
    private static let lightMark = load("brand-mark-light", points: 24)
    private static let darkMark = load("brand-mark-dark", points: 24)
    /// Black template artwork, 36 px for an 18 pt menu bar slot. Template rendering lets
    /// the system tint it for light, dark and highlighted menu bars.
    static func menuBarTemplate() -> NSImage? {
        menuImage
    }

    /// The same template mark with a small dot at its top right: an update waits for the person (owner decision 11,
    /// 2026-12-17: S4, S6, S10 to S12). Still a template, so the system tints it like the plain mark; the icon itself does not
    /// change, and the status item's spoken value says the words ("Update available"). Built once.
    static func menuBarTemplateWithDot() -> NSImage? { dottedMenuImage }

    private static let dottedMenuImage: NSImage? = menuImage.map { withDot($0) }

    /// Draws `image` with a filled dot of a third of its height at the top right, cut out from the mark so it reads at
    /// menu bar size. Pure drawing, tested for size and template.
    static func withDot(_ image: NSImage) -> NSImage {
        let size = image.size
        let dotted = NSImage(size: size, flipped: false) { rect in
            image.draw(in: rect)
            let d = max(4, (rect.height / 3).rounded())
            let dot = NSRect(x: rect.maxX - d, y: rect.maxY - d, width: d, height: d)
            NSGraphicsContext.current?.compositingOperation = .clear
            NSBezierPath(ovalIn: dot.insetBy(dx: -1, dy: -1)).fill()
            NSGraphicsContext.current?.compositingOperation = .sourceOver
            NSColor.black.setFill()
            NSBezierPath(ovalIn: dot).fill()
            return true
        }
        dotted.isTemplate = true
        dotted.accessibilityDescription = "Tadpole, update available"
        return dotted
    }

    /// Full-colour mark, 256 px, shown at 24 pt; pick the variant for the current appearance.
    static func mark(for scheme: ColorScheme, points: CGFloat = 24) -> NSImage? {
        let cached = scheme == .dark ? darkMark : lightMark
        guard points != 24 else { return cached }
        let resized = cached?.copy() as? NSImage
        resized?.size = NSSize(width: points, height: points)
        return resized
    }

    /// SwiftPM's generated `Bundle.module` looks for the resource bundle next to the executable
    /// (inside a `.app`: the `.app` root, where nothing may sit) and then at the absolute build
    /// path baked in at compile time, and it calls `fatalError` if both miss. A packaged
    /// `Tadpole.app` (scripts/make-app-bundle.sh) keeps it in `Contents/Resources`, so look
    /// there first and touch `Bundle.module` only when that misses (`swift run`, tests).
    nonisolated static let resourceBundleName = "Tadpole_TadpoleApp"

    static func appResourceBundle(resourceURL: URL? = Bundle.main.resourceURL) -> Bundle? {
        guard let url = resourceURL?.appendingPathComponent("\(resourceBundleName).bundle", isDirectory: true)
        else { return nil }
        return Bundle(url: url)
    }

    private static func load(_ name: String, points: CGFloat) -> NSImage? {
        let resources = appResourceBundle() ?? Bundle.module
        guard let url = resources.url(forResource: name, withExtension: "png"),
              let image = NSImage(contentsOf: url) else { return nil }
        image.size = NSSize(width: points, height: points)
        return image
    }
}
