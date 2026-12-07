import AppKit
import SwiftUI

/// Tadpole brand images (docs/brand.md), loaded from plain PNG resources.
///
/// Why not an asset catalog: `swift build` copies an `.xcassets` folder into the resource
/// bundle without compiling it, so `Image("name", bundle: .module)` finds nothing outside
/// an Xcode build. Plain PNGs load the same way everywhere. Every lookup can fail and the
/// callers fall back to an SF Symbol, so a missing resource never leaves a blank slot.
enum BrandImages {
    /// Black template artwork, 36 px for an 18 pt menu bar slot. Template rendering lets
    /// the system tint it for light, dark and highlighted menu bars.
    static func menuBarTemplate() -> NSImage? {
        guard let image = load("brand-menubar-template", points: 18) else { return nil }
        image.isTemplate = true
        return image
    }

    /// Full-colour mark, 256 px, shown at 24 pt; pick the variant for the current appearance.
    static func mark(for scheme: ColorScheme, points: CGFloat = 24) -> NSImage? {
        load(scheme == .dark ? "brand-mark-dark" : "brand-mark-light", points: points)
    }

    private static func load(_ name: String, points: CGFloat) -> NSImage? {
        guard let url = Bundle.module.url(forResource: name, withExtension: "png"),
              let image = NSImage(contentsOf: url) else { return nil }
        image.size = NSSize(width: points, height: points)
        return image
    }
}
