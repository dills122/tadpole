import CryptoKit
import Foundation
import Security

/// What the check of the app's own bundle found, before the finish runs anything from it (#909; design section 3.4,
/// `docs/design/finish-updating.md` section 5.2).
public enum BundleCheck: Equatable, Sendable {
    /// The app and every helper are signed with a Developer ID of the running app's own team, and pass a strict check.
    /// `helpers` is each helper's SHA-256 (lowercase hex) by file name, for the after-check.
    case verified(helpers: [String: String])
    /// The running app has no team: a developer build signed ad hoc. It never finishes by itself; the Terminal guide stays.
    case unsignedBuild
    /// The bundle does not check out. Nothing was run. `detail` is for the report, never the screen.
    case failed(detail: String)
}

public protocol BundleVerifying: Sendable {
    func check(bundle: URL) -> BundleCheck
}

/// The real check, with the Security framework: no `codesign` process, no network.
///
/// What it proves: the bundle on disk is still the one Apple notarized and Sparkle verified, under a Developer ID of the
/// same team as the app that is running. It catches a damaged or partly copied bundle, a helper replaced after install
/// by anything that cannot sign as that team, and a developer build. It does not defend against software already running
/// as the same user, which can write `~/.tadpole` directly (design section 3.4).
public struct SecurityBundleVerifier: BundleVerifying {
    /// The helpers inside `Contents/Helpers` that setup copies into `~/.tadpole`.
    public static let helperNames = ["tadpole", "tadpoled", "tadpole-git-shim"]

    let runningTeamID: @Sendable () -> String?
    let runningBundleID: @Sendable () -> String?

    public init(
        runningTeamID: @escaping @Sendable () -> String? = SecurityBundleVerifier.ownTeamID,
        runningBundleID: @escaping @Sendable () -> String? = { Bundle.main.bundleIdentifier }
    ) {
        self.runningTeamID = runningTeamID
        self.runningBundleID = runningBundleID
    }

    /// The team identifier the running app is signed with, or nil for an ad hoc or unsigned build.
    public static func ownTeamID() -> String? {
        var code: SecCode?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let code else { return nil }
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let dict = info as? [String: Any] else { return nil }
        return dict[kSecCodeInfoTeamIdentifier as String] as? String
    }

    /// A team identifier is ten upper-case letters or digits. Anything else is refused before it goes into a requirement.
    static func isTeamID(_ text: String) -> Bool {
        text.count == 10 && text.allSatisfy { ($0.isASCII && $0.isUppercase) || ($0.isASCII && $0.isNumber) }
    }

    /// The code requirement: Apple's anchor, a Developer ID intermediate and leaf (the OIDs Apple's own Developer ID
    /// requirement uses), and the team. With `identifier`, also the signing identifier (for the app itself).
    static func requirementText(teamID: String, identifier: String?) -> String {
        var text = "anchor apple generic"
            + " and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
            + " and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
            + " and certificate leaf[subject.OU] = \"\(teamID)\""
        if let identifier { text += " and identifier \"\(identifier)\"" }
        return text
    }

    public func check(bundle: URL) -> BundleCheck {
        guard let team = runningTeamID() else { return .unsignedBuild }
        guard Self.isTeamID(team) else { return .failed(detail: "the running app's team identifier is not well formed") }
        let identifier = runningBundleID().flatMap { $0.isEmpty || $0.contains("\"") ? nil : $0 }
        let strict = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures | kSecCSCheckNestedCode)
        if let problem = Self.validate(bundle, requirement: Self.requirementText(teamID: team, identifier: identifier), flags: strict) {
            return .failed(detail: "the app: \(problem)")
        }
        let helpers = bundle.appendingPathComponent("Contents/Helpers")
        let helperRequirement = Self.requirementText(teamID: team, identifier: nil)
        for name in Self.helperNames {
            let url = helpers.appendingPathComponent(name)
            if let problem = Self.validate(url, requirement: helperRequirement, flags: SecCSFlags(rawValue: kSecCSStrictValidate)) {
                return .failed(detail: "\(name): \(problem)")
            }
        }
        guard let hashes = Self.hashes(helpersIn: helpers) else { return .failed(detail: "a helper could not be read") }
        return .verified(helpers: hashes)
    }

    /// Nil when `url` passes the static check against `requirement`; otherwise what went wrong, for the report.
    static func validate(_ url: URL, requirement: String, flags: SecCSFlags) -> String? {
        var staticCode: SecStaticCode?
        let created = SecStaticCodeCreateWithPath(url as CFURL, [], &staticCode)
        guard created == errSecSuccess, let staticCode else { return "cannot be read as code (\(created))" }
        var req: SecRequirement?
        let parsed = SecRequirementCreateWithString(requirement as CFString, [], &req)
        guard parsed == errSecSuccess, let req else { return "the requirement does not parse (\(parsed))" }
        var error: Unmanaged<CFError>?
        let status = SecStaticCodeCheckValidityWithErrors(staticCode, flags, req, &error)
        guard status == errSecSuccess else {
            let text = error.map { CFErrorCopyDescription($0.takeRetainedValue()) as String } ?? "status \(status)"
            return "the signature does not check out (\(text))"
        }
        return nil
    }

    /// Each helper's SHA-256 by file name, or nil if one cannot be read.
    static func hashes(helpersIn folder: URL) -> [String: String]? {
        var out: [String: String] = [:]
        for name in helperNames {
            guard let digest = sha256(of: folder.appendingPathComponent(name)) else { return nil }
            out[name] = digest
        }
        return out
    }

    static func sha256(of url: URL) -> String? {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else { return nil }
        return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
}

/// The after-check (design section 3.1, step 6): the programs now in `~/.tadpole` and the record of them are exactly the
/// helpers the check computed before the run. That closes the loop: what was checked is what was installed.
public enum InstalledProgramsCheck {
    /// Where each helper is installed, relative to `~/.tadpole`.
    static let places = ["tadpole": "bin/tadpole", "tadpoled": "bin/tadpoled", "tadpole-git-shim": "shimbin/git"]

    private struct Record: Decodable {
        let files: [File]
        struct File: Decodable {
            let path: String
            let sha256: String
        }
    }

    /// Nil when every helper matches on disk and in `install.json`; otherwise what does not, for the report.
    public static func mismatch(home: String, helpers: [String: String]) -> String? {
        let base = URL(fileURLWithPath: home).appendingPathComponent(".tadpole")
        guard let data = try? Data(contentsOf: base.appendingPathComponent("install.json")),
              let record = try? JSONDecoder().decode(Record.self, from: data) else { return "install.json cannot be read" }
        for (name, rel) in places.sorted(by: { $0.key < $1.key }) {
            guard let want = helpers[name] else { return "no checksum for \(name)" }
            let path = base.appendingPathComponent(rel).path
            if SecurityBundleVerifier.sha256(of: URL(fileURLWithPath: path)) != want {
                return "~/.tadpole/\(rel) is not this app's \(name)"
            }
            if record.files.first(where: { $0.path == path })?.sha256 != want {
                return "install.json does not record this app's \(name) for ~/.tadpole/\(rel)"
            }
        }
        return nil
    }
}
