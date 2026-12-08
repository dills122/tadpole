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

    /// SwiftPM's generated `Bundle.module` looks for the resource bundle next to the executable
    /// (inside a `.app`: the `.app` root, where nothing may sit) and then at the absolute build
    /// path baked in at compile time, and it calls `fatalError` if both miss. A packaged
    /// `Tadpole.app` (scripts/make-app-bundle.sh) keeps it in `Contents/Resources`, so look
    /// there first and touch `Bundle.module` only when that misses (`swift run`, tests).
    static let resourceBundleName = "Treepool_TreepoolApp"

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
