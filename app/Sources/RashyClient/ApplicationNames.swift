import Foundation
import RashyCore

/// Exact names published by the application, including those for locales
/// other than the current user's. No substring or frontmost-app fallback.
enum ApplicationNames {
    /// How a name matched a bundle. `identity`: its filename, bundle
    /// identifier, or a name in its own Info.plist. `localized`: only a
    /// translated name from one of its InfoPlist.strings.
    enum Match: Equatable { case identity, localized }

    static func match(_ query: String, url: URL) -> Match? {
        func equal(_ candidate: String?) -> Bool {
            candidate?.caseInsensitiveCompare(query) == .orderedSame
        }
        if equal(url.lastPathComponent) || equal(url.deletingPathExtension().lastPathComponent) { return .identity }
        guard let bundle = Bundle(url: url) else { return nil }
        if equal(bundle.bundleIdentifier) { return .identity }
        let keys = ["CFBundleDisplayName", "CFBundleName"]
        if keys.contains(where: { equal(bundle.infoDictionary?[$0] as? String) }) { return .identity }
        for key in keys {
            for tag in bundle.localizations {
                let value: String?
                if #available(macOS 15.4, *), tag != "Base" {
                    value = bundle.localizedString(forKey: key, value: nil, table: "InfoPlist",
                                                   localizations: [Locale.Language(identifier: tag)])
                } else {
                    value = bundle.url(forResource: tag, withExtension: "lproj")
                        .flatMap { Bundle(url: $0) }?.localizedString(forKey: key, value: nil, table: "InfoPlist")
                }
                if value != key, equal(value) { return .localized }
            }
        }
        return nil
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
        var identity: [URL] = [], localized: [URL] = [], alias: [URL] = []
        let bare = query.lowercased().hasSuffix(".app") ? String(query.dropLast(4)) : query
        let aliasBundleID = WebBrowser.allCases.first { $0.rawValue.caseInsensitiveCompare(bare) == .orderedSame }?.bundleIdentifier
            ?? aliases[bare.lowercased()]
        for dir in directories {
            let urls = (try? fm.contentsOfDirectory(at: URL(fileURLWithPath: dir), includingPropertiesForKeys: nil)) ?? []
            for url in urls where url.pathExtension.lowercased() == "app" {
                switch match(query, url: url) {
                case .identity?: identity.append(url)
                case .localized?: localized.append(url)
                case nil: break
                }
                if let id = aliasBundleID, Bundle(url: url)?.bundleIdentifier?.caseInsensitiveCompare(id) == .orderedSame,
                   !alias.contains(url) {
                    alias.append(url)
                }
            }
        }
        let hits: [URL]
        if !identity.isEmpty { hits = identity }
        else if !alias.isEmpty { hits = alias }
        else { hits = localized }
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
        if !query.contains("/"),
           let app = installed(query, directories: directories ?? OpenTarget.appDirectories(home: home)) {
            return app
        }
        if let target = OpenTarget.resolve(name, home: home, isFolder: isFolder, list: list) { return target }
        let low = query.lowercased()
        if low.hasSuffix(" folder") {
            let key = String(low.dropLast(7)).trimmingCharacters(in: .whitespaces)
            if let sub = OpenTarget.folders[key] {
                let path = sub.hasPrefix("/") ? sub : sub.isEmpty ? home : home + "/" + sub
                if isFolder(path) { return .folder(path: path) }
            }
        }
        return nil
    }
}
