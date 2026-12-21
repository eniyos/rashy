import Testing
@testable import RashyCore

/// Core's `open "name"` resolution matches the Mac client's rules: an
/// installed app wins over a same-named home folder, browser short names and
/// the Apple Music alias resolve to their apps, and explicit folder paths or
/// "<name> folder" queries stay folders.
@Suite struct OpenTargetRulesTests {
    let home = "/Homes/me"
    let folders: Set<String> = [
        "/Homes/me", "/Homes/me/Music", "/Homes/me/Downloads", "/Homes/me/Desktop", "/Applications",
    ]
    let apps: [String: [String]] = [
        "/Applications": ["Safari.app", "Brave Browser.app", "Google Chrome.app", "Notes.txt"],
        "/System/Applications": ["Music.app", "Notes.app"],
        "/System/Applications/Utilities": ["Terminal.app"],
    ]

    func resolve(_ name: String, apps: [String: [String]]? = nil) -> OpenTarget? {
        let table = apps ?? self.apps
        return OpenTarget.resolve(name, home: home, isFolder: { folders.contains($0) }, list: { table[$0] ?? [] })
    }

    @Test func installedAppWinsOverSameNamedHomeFolder() {
        #expect(resolve("Music") == .app(path: "/System/Applications/Music.app"))
        #expect(resolve("music") == .app(path: "/System/Applications/Music.app"))
        #expect(resolve("Music.app") == .app(path: "/System/Applications/Music.app"))
        // Without the app installed the same name is the well-known folder.
        #expect(resolve("Music", apps: ["/Applications": ["Safari.app"]]) == .folder(path: "/Homes/me/Music"))
    }

    @Test func explicitPathsAndFolderQueriesStayFolders() {
        #expect(resolve("~/Music") == .folder(path: "/Homes/me/Music"))
        #expect(resolve("/Homes/me/Music") == .folder(path: "/Homes/me/Music"))
        #expect(resolve("Music folder") == .folder(path: "/Homes/me/Music"))
        #expect(resolve("music FOLDER") == .folder(path: "/Homes/me/Music"))
        #expect(resolve("home folder") == .folder(path: "/Homes/me"))
        #expect(resolve("Downloads folder") == .folder(path: "/Homes/me/Downloads"))
        // A folder query stays a folder even if an app is named like it.
        let named = ["/Applications": ["Music.app"], "/System/Applications": ["Music folder.app"]]
        #expect(resolve("Music folder", apps: named) == .folder(path: "/Homes/me/Music"))
        // And a missing folder does not fall back to an app.
        #expect(resolve("Movies folder") == nil)
    }

    @Test func appleMusicAliasResolvesToTheMusicApp() {
        #expect(resolve("Apple Music") == .app(path: "/System/Applications/Music.app"))
        #expect(resolve("apple music") == .app(path: "/System/Applications/Music.app"))
        #expect(resolve("Apple Music.app") == .app(path: "/System/Applications/Music.app"))
        // With no Music.app there is no such folder either.
        #expect(resolve("Apple Music", apps: ["/Applications": ["Safari.app"]]) == nil)
    }

    @Test func browserShortNamesResolveToTheirApps() {
        #expect(resolve("brave") == .app(path: "/Applications/Brave Browser.app"))
        #expect(resolve("Brave") == .app(path: "/Applications/Brave Browser.app"))
        #expect(resolve("chrome") == .app(path: "/Applications/Google Chrome.app"))
        #expect(resolve("safari") == .app(path: "/Applications/Safari.app"))
        let browsers = ["/Applications": ["Brave Browser.app", "Google Chrome.app", "Microsoft Edge.app", "Safari.app"]]
        #expect(resolve("edge", apps: browsers) == .app(path: "/Applications/Microsoft Edge.app"))
        #expect(resolve("brave", apps: ["/Applications": ["Safari.app"]]) == nil)
    }

    @Test func appOwnNameBeatsAliasAcrossDirectories() {
        let sameDir = ["/Applications": ["Brave.app", "Brave Browser.app"]]
        #expect(resolve("Brave", apps: sameDir) == .app(path: "/Applications/Brave.app"))
        let laterDir = ["/Applications": ["Brave Browser.app"], "/System/Applications": ["Brave.app"]]
        #expect(resolve("Brave", apps: laterDir) == .app(path: "/System/Applications/Brave.app"))
    }

    @Test func wellKnownFoldersStillResolveWithoutAnApp() {
        #expect(resolve("downloads") == .folder(path: "/Homes/me/Downloads"))
        #expect(resolve("Desktop") == .folder(path: "/Homes/me/Desktop"))
        #expect(resolve("applications") == .folder(path: "/Applications"))
        #expect(resolve("Notes") == .app(path: "/System/Applications/Notes.app"))  // never Notes.txt
        #expect(resolve("Utilities/Terminal") == nil)
        #expect(resolve("Nonexistent") == nil)
    }
}
