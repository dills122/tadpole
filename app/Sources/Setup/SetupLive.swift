import AppKit
import Foundation
import TadpoleCore

/// The real folder chooser: the system's open panel.
@MainActor
struct SystemFolderPicker: FolderPicking {
    func chooseFolders() -> [String] {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = true
        panel.prompt = SetupStrings.reposPickerPrompt.text
        panel.message = SetupStrings.reposPickerMessage.text
        return panel.runModal() == .OK ? panel.urls.map(\.path) : []
    }
}

/// The real clipboard. Written only when the person presses a Copy button.
@MainActor
struct SystemClipboard: ClipboardWriting {
    func write(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}

extension SetupModel {
    /// The only place the real runner, picker and clipboard are built. It reads the install record to decide whether
    /// to offer itself, and starts nothing: the program runs only when a screen's button asks for it.
    /// NO TEST may call it (it looks at the real home folder); tests build `SetupModel` with fakes.
    public static func live(bundle: Bundle = .main, home: String = NSHomeDirectory()) -> SetupModel {
        let bundleURL = bundle.bundleURL
        let isApp = bundleURL.pathExtension == "app"
        let bundled = bundleURL.appendingPathComponent("Contents/Helpers/tadpole")
        let hasBundled = isApp && FileManager.default.isExecutableFile(atPath: bundled.path)
        let program = SetupProgramLocator.locate(bundleURL: bundleURL, home: home) ?? bundled
        let record = InstallRecord.read(home: home)
        let version = bundle.infoDictionary?["CFBundleShortVersionString"] as? String
        return SetupModel(
            runner: ProcessSetupRunner(program: program, home: home),
            picker: SystemFolderPicker(), clipboard: SystemClipboard(),
            appPath: isApp ? bundleURL.path : nil,
            need: SetupNeed.decide(record: record, bundleVersion: version, hasBundledProgram: hasBundled),
            // A packaged app with a record from an earlier setup may ask the program, read-only, whether an update waits.
            checksForUpdates: hasBundled && { if case .version = record { return true } else { return false } }())
    }
}
