import Foundation
import RashyCore

/// Exact names published by the application, including those for locales
/// other than the current user's. No substring or frontmost-app fallback.
enum ApplicationNames {
    /// How a name matched a bundle. `identity`: its filename, bundle
    /// identifier, or a name in its own Info.plist. `localized`: only a
    /// translated name from one of its InfoPlist.strings.
    enum Match: Equatable { case identity, localized }

    private static let nameKeys = ["CFBundleDisplayName", "CFBundleName"]

    private static func equal(_ candidate: String?, _ query: String) -> Bool {
        candidate?.caseInsensitiveCompare(query) == .orderedSame
    }

    private static func filenameMatch(_ query: String, url: URL) -> Bool {
        equal(url.lastPathComponent, query) || equal(url.deletingPathExtension().lastPathComponent, query)
    }

    private static func identityMatch(_ query: String, bundle: Bundle) -> Bool {
        if equal(bundle.bundleIdentifier, query) { return true }
        return nameKeys.contains { equal(bundle.infoDictionary?[$0] as? String, query) }
    }

    /// True when the bundle carries an InfoPlist.strings for `tag`: without it
    /// the localized lookup can only return the key, and probing every
    /// localization of every app is the slow part of an `open` resolution.
    private static func hasInfoPlistStrings(_ bundle: Bundle, tag: String) -> Bool {
        bundle.url(forResource: "InfoPlist", withExtension: "strings", subdirectory: "\(tag).lproj") != nil
    }

    private static func localizedMatch(_ query: String, bundle: Bundle) -> Bool {
        let tags = bundle.localizations.filter { hasInfoPlistStrings(bundle, tag: $0) }
        guard !tags.isEmpty else { return false }
        for key in nameKeys {
            for tag in tags {
                let value: String?
                if #available(macOS 15.4, *), tag != "Base" {
                    value = bundle.localizedString(forKey: key, value: nil, table: "InfoPlist",
                                                   localizations: [Locale.Language(identifier: tag)])
                } else {
                    value = bundle.url(forResource: tag, withExtension: "lproj")
                        .flatMap { Bundle(url: $0) }?.localizedString(forKey: key, value: nil, table: "InfoPlist")
                }
                if value != key, equal(value, query) { return true }
            }
        }
        return false
    }

    static func match(_ query: String, url: URL) -> Match? {
        if filenameMatch(query, url: url) { return .identity }
        guard let bundle = Bundle(url: url) else { return nil }
        if identityMatch(query, bundle: bundle) { return .identity }
        return localizedMatch(query, bundle: bundle) ? .localized : nil
    }

    static func matches(_ query: String, url: URL) -> Bool { match(query, url: url) != nil }

    /// Spoken names that resolve by exact bundle identifier (bundle-id aware
    /// `open` for known apps whose filename or display name differs).
    static let aliases: [String: String] = [
        "apple music": "com.apple.Music",
        "zoom": "us.zoom.xos",
        "whatsapp": "net.whatsapp.WhatsApp",
        "telegram": "ru.keepcoder.Telegram",
        "discord": "com.hnc.Discord",
        "visual studio code": "com.microsoft.VSCode",
        "spotify": "com.spotify.client",
        "slack": "com.tinyspeck.slackmacgap",
        "vlc": "org.videolan.vlc",
        "obsidian": "md.obsidian",
    ]

    /// Fallback when the ordinary filename and running-app lookups miss.
    /// A localized name never wins over another app's identity: when any
    /// bundle matches by filename, bundle identifier or Info.plist name, only
    /// those count. Two matches at the deciding level resolve to nothing.
    /// Browser names (`brave`) and spoken aliases (`Apple Music`) match their
    /// bundle identifier at the identity level.
    static func installed(_ name: String, directories: [String] = OpenTarget.appDirectories(
        home: FileManager.default.homeDirectoryForCurrentUser.path
    )) -> OpenTarget? {
        let fm = FileManager.default
        let query = name.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty, !query.contains("/"), !query.hasPrefix("~") else { return nil }
        var identity: [URL] = [], alias: [URL] = []
        var candidates: [(url: URL, bundle: Bundle)] = []
        let bare = query.lowercased().hasSuffix(".app") ? String(query.dropLast(4)) : query
        let aliasBundleID = WebBrowser.allCases.first { $0.rawValue.caseInsensitiveCompare(bare) == .orderedSame }?.bundleIdentifier
            ?? aliases[bare.lowercased()]
        for dir in directories {
            let urls = (try? fm.contentsOfDirectory(at: URL(fileURLWithPath: dir), includingPropertiesForKeys: nil)) ?? []
            for url in urls where url.pathExtension.lowercased() == "app" {
                if filenameMatch(query, url: url) {
                    identity.append(url)
                    continue
                }
                guard let bundle = Bundle(url: url) else { continue }
                if identityMatch(query, bundle: bundle) { identity.append(url) }
                if let id = aliasBundleID, bundle.bundleIdentifier?.caseInsensitiveCompare(id) == .orderedSame,
                   !alias.contains(url) {
                    alias.append(url)
                }
                if identity.isEmpty && alias.isEmpty { candidates.append((url, bundle)) }
            }
        }
        let hits: [URL]
        if !identity.isEmpty { hits = identity }
        else if !alias.isEmpty { hits = alias }
        else { hits = candidates.filter { localizedMatch(query, bundle: $0.bundle) }.map(\.url) }
        guard hits.count == 1, let url = hits.first else { return nil }
        return .app(path: url.path)
    }

    /// Resolve an `open` name the way the client wants: an installed app
    /// wins over a same-named home folder (`Music` opens Music.app when it is
    /// installed), explicit paths stay folders or refuse, and "<name> folder"
    /// still means the well-known folder (`Music folder` -> ~/Music).
    static func resolve(_ name: String, home: String, isFolder: (String) -> Bool, list: (String) -> [String],
                        directories: [String]? = nil) -> OpenTarget? {
        let query = name.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty, !query.contains("\0") else { return nil }
        if query.hasPrefix("/") || query == "~" || query.hasPrefix("~/") {
            return OpenTarget.resolve(name, home: home, isFolder: isFolder, list: list)
        }
        // "<name> folder" is an explicit folder query: resolve it without
        // scanning app bundles first.
        if query.lowercased().hasSuffix(" folder") {
            return OpenTarget.resolve(name, home: home, isFolder: isFolder, list: list)
        }
        if !query.contains("/"),
           let app = installed(query, directories: directories ?? OpenTarget.appDirectories(home: home)) {
            return app
        }
        return OpenTarget.resolve(name, home: home, isFolder: isFolder, list: list)
    }
}
