import Foundation

public enum WebBrowser: String, CaseIterable, Sendable {
    case brave, chrome, safari, firefox, edge, arc, opera, vivaldi, chromium

    public var bundleIdentifier: String {
        switch self {
        case .brave: return "com.brave.Browser"
        case .chrome: return "com.google.Chrome"
        case .safari: return "com.apple.Safari"
        case .firefox: return "org.mozilla.firefox"
        case .edge: return "com.microsoft.edgemac"
        case .arc: return "company.thebrowser.Browser"
        case .opera: return "com.operasoftware.Opera"
        case .vivaldi: return "com.vivaldi.Vivaldi"
        case .chromium: return "org.chromium.Chromium"
        }
    }

    public var displayName: String {
        switch self {
        case .brave: return "Brave Browser"
        case .chrome: return "Google Chrome"
        case .edge: return "Microsoft Edge"
        default: return rawValue.capitalized
        }
    }
}

/// An app, plain folder, web link or mail draft.
///
/// Pure: the file system is injected, so tests need no real apps. Paths
/// resolve only to existing plain folders (never a file, a package or a
/// program). Bare names prefer an installed app (`<name>.app`, a browser's
/// short name like `brave`, or a spoken alias like `Apple Music`) over a
/// same-named well-known home folder (`Music` opens Music.app when installed),
/// while explicit paths (`~/Music`) and "<name> folder" (`Music folder`)
/// stay folders. Otherwise they resolve to a well-known home folder
/// ("downloads", "desktop"). The client opens folders in Finder and apps with
/// NSWorkspace; nothing here launches anything.
public enum OpenTarget: Equatable, Sendable {
    case folder(path: String)
    case app(path: String)
    case link(url: URL, browser: URL?)

    public enum LinkError: String, Error {
        case scheme = "open_scheme_refused"
        case invalid = "open_invalid_url"
    }

    /// Schemes an `open` link may carry: web links, mailto drafts, and the
    /// messaging deep links from the playbook (`tg://resolve?domain=...`,
    /// `sms:<phone>`, `imessage://<phone|email>`). Mirrors
    /// `rashy/open_links.py` ALLOWED_SCHEMES; file/javascript/data/tel and
    /// every other scheme stay refused.
    public static let allowedSchemes: Set<String> = ["http", "https", "mailto", "tg", "sms", "imessage"]

    /// A refused scheme never falls through to an application lookup.
    public static func linkURL(_ name: String) throws -> URL? {
        let text = name.trimmingCharacters(in: .whitespaces)
        guard text.range(of: #"^[a-zA-Z][a-zA-Z0-9+.-]*:"#, options: .regularExpression) != nil else { return nil }
        let scheme = text.prefix { $0 != ":" }.lowercased()
        guard allowedSchemes.contains(scheme) else { throw LinkError.scheme }
        guard text.count <= 200, !text.contains("\\"),
              let decoded = text.removingPercentEncoding,
              decoded.rangeOfCharacter(from: .controlCharacters) == nil,
              let url = URL(string: text, encodingInvalidCharacters: false) else { throw LinkError.invalid }
        if scheme == "tg" || scheme == "sms" || scheme == "imessage" {
            let pattern: String
            switch scheme {
            case "tg": pattern = #"^tg://resolve\?domain=[A-Za-z][A-Za-z0-9_]{4,31}$"#
            case "sms": pattern = #"^sms:\+?[0-9]{6,15}$"#
            default: pattern = #"^imessage://(?:\+?[0-9]{6,15}|[^@/:,;?&%]+@[\w.-]+)$"#
            }
            guard !text.contains(where: { $0.isWhitespace }),
                  text.range(of: pattern, options: .regularExpression) != nil else { throw LinkError.invalid }
            return url
        }
        guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              parts.user == nil, parts.password == nil else { throw LinkError.invalid }
        if scheme == "mailto" {
            guard parts.host == nil, parts.fragment == nil,
                  parts.percentEncodedPath.range(of: #"^[^@/:,;?&%]+@[\w.-]+$"#, options: .regularExpression) != nil,
                  (parts.queryItems ?? []).allSatisfy({ ["subject", "body"].contains($0.name.lowercased()) && $0.value != nil })
            else { throw LinkError.invalid }
        } else {
            guard let host = parts.percentEncodedHost, !host.isEmpty, !host.contains("%"),
                  parts.port.map({ (1...65535).contains($0) }) ?? true else { throw LinkError.invalid }
        }
        return url
    }

    /// Spoken folder names -> path under the home folder ("" = home itself),
    /// or an absolute path.
    public static let folders: [String: String] = [
        "home": "", "home folder": "", "desktop": "Desktop", "documents": "Documents", "downloads": "Downloads",
        "pictures": "Pictures", "music": "Music", "movies": "Movies", "public": "Public",
        "applications": "/Applications",
    ]

    /// Spoken names for apps published under a different name. The Mac client
    /// matches the same aliases by bundle identifier (`com.apple.Music`); a
    /// directory listing can only match the bundle filename stem.
    public static let aliases: [String: String] = ["apple music": "Music"]

    /// App names a query may match, in order: the name itself first (an app
    /// whose own name equals the query wins), then a browser's short name
    /// (`brave` -> Brave Browser.app) and a spoken alias (`Apple Music` ->
    /// Music.app).
    static func appNames(_ name: String) -> [String] {
        let bare = name.lowercased().hasSuffix(".app") ? String(name.dropLast(4)) : name
        var names = [name]
        func add(_ candidate: String) {
            if !names.contains(where: { $0.caseInsensitiveCompare(candidate) == .orderedSame }) {
                names.append(candidate)
            }
        }
        if let browser = WebBrowser.allCases.first(where: { $0.rawValue.caseInsensitiveCompare(bare) == .orderedSame }) {
            add(browser.displayName)
        }
        if let alias = aliases[bare.lowercased()] { add(alias) }
        return names
    }

    public static func appDirectories(home: String) -> [String] {
        ["/Applications", "/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities",
         home + "/Applications"]
    }

    /// - Parameters:
    ///   - isFolder: true when `path` is an existing plain folder (not a package).
    ///   - list: the entry names of a directory.
    public static func resolve(_ name: String, home: String, isFolder: (String) -> Bool,
                               list: (String) -> [String]) -> OpenTarget? {
        let n = name.trimmingCharacters(in: .whitespaces)
        guard !n.isEmpty, !n.contains("\0") else { return nil }
        if n.hasPrefix("/") || n == "~" || n.hasPrefix("~/") {
            let raw = n.hasPrefix("~") ? home + n.dropFirst() : n
            let path = (raw as NSString).standardizingPath
            return isFolder(path) ? .folder(path: path) : nil
        }
        guard !n.contains("/") else { return nil }
        let low = n.lowercased()
        // "<name> folder" is an explicit folder query ("Music folder" ->
        // ~/Music) and stays a folder even when a same-named app is installed.
        if low.hasSuffix(" folder") {
            let key = String(low.dropLast(7)).trimmingCharacters(in: .whitespaces)
            if let sub = folders[key] {
                let path = sub.hasPrefix("/") ? sub : sub.isEmpty ? home : home + "/" + sub
                return isFolder(path) ? .folder(path: path) : nil
            }
        }
        // An installed app wins over a same-named home folder ("Music" opens
        // Music.app when it is installed; ~/Music and "Music folder" stay folders).
        for candidate in appNames(n) {
            let bare = candidate.lowercased()
            let want = bare.hasSuffix(".app") ? bare : bare + ".app"
            for dir in appDirectories(home: home) {
                if let hit = list(dir).first(where: { $0.lowercased() == want }) { return .app(path: dir + "/" + hit) }
            }
        }
        if let sub = folders[low] {
            let path = sub.hasPrefix("/") ? sub : sub.isEmpty ? home : home + "/" + sub
            if isFolder(path) { return .folder(path: path) }
        }
        return nil
    }
}
