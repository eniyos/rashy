import CoreGraphics
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// Wave 12 deterministic rungs (the operating manual's ladder 1-4): system
/// media keys, bundle-id exact app resolution, activating an already-running
/// app and reopening a windowless one, messaging deep-link schemes, and the
/// browser tab chords. Offline: nothing is opened, posted or sent.
@Suite struct DeterministicRungsTests {
    final class Opens {
        var calls: [(OpenTarget, Bool)] = []
    }

    func executor(_ mode: InputMode, opens: Opens, running: [String: pid_t] = [:]) -> Executor {
        let e = Executor(mode: mode, poster: RecordingPoster())
        e.resolveOpen = { name in
            switch name {
            case "Notes": return .app(path: "/Applications/Notes.app")
            case "Safari": return .app(path: "/Applications/Safari.app")
            default: return nil
            }
        }
        e.performOpen = { t, activate in opens.calls.append((t, activate)); return nil }
        e.runningPID = { running[$0] }
        e.frontmostPID = { running.values.first }
        e.activationSleep = { _ in }
        e.windowWait = 0
        return e
    }

    // MARK: media keys

    @Test func mediaVerbParsesAndPlansNoInputEvents() throws {
        for action in Command.mediaActions {
            let parsed = try #require(CommandParser.parse("media \(action)")?.command)
            #expect(parsed == .media(action: action))
            #expect(parsed.verb == "media" && parsed.isMutating && !parsed.isGuideSafe && parsed.point == nil)
            var held = HeldState()
            #expect(try EventPlanner.plan(parsed, mapping: nil, held: &held).isEmpty)
        }
        for bad in ["media", "media jump", "media next song", "media play pause"] {
            #expect(CommandParser.parse(bad)?.command == nil, "\(bad)")
        }
        #expect(CommandParser.parse("Media controls are on the keyboard") == nil)  // prose
    }

    @Test func mediaKeyEventsCarryTheSystemDefinedKeyType() throws {
        let down = try #require(Executor.mediaKeyEvent(16, down: true))
        #expect(down.type == .systemDefined && down.subtype.rawValue == 8)
        #expect(down.data1 == (16 << 16) | 0xA00 && down.data2 == -1)
        #expect(down.cgEvent != nil)
        let up = try #require(Executor.mediaKeyEvent(17, down: false))
        #expect(up.data1 == (17 << 16) | 0xB00)
        #expect(Executor.mediaKeyTypes["next"] == 17 && Executor.mediaKeyTypes["previous"] == 18)
        #expect(Executor.mediaKeyTypes["playpause"] == 16 && Executor.mediaKeyTypes["jump"] == nil)
    }

    @Test func mediaFollowsModeAndNeverPostsInGuideOrDryRun() {
        let poster = RecordingPoster()
        let dry = Executor(mode: .dryRun, poster: poster)
        dry.postMediaKey = { _ in Issue.record("dry-run must not post"); return nil }
        let out = dry.execute(.media(action: "next"), mapping: nil)
        #expect(out.ok && out.via == "dry-run" && out.observed["media"] == "next" && dry.postedCount == 0)

        for mode in [InputMode.background, .drive] {
            let e = Executor(mode: mode, poster: poster)
            var posted: [String] = []
            e.postMediaKey = { posted.append($0); return nil }
            let result = e.execute(.media(action: "pause"), mapping: nil)
            #expect(result.ok && result.via == "media" && result.observed["media"] == "pause")
            #expect(posted == ["pause"] && e.postedCount == 1)
            #expect(e.execute(.media(action: "jump"), mapping: nil).error == "bad_command: unknown media key")
            #expect(e.execute(.media(action: "jump"), mapping: nil).ok == false)

            let failing = Executor(mode: mode, poster: poster)
            failing.postMediaKey = { _ in "no_post_access: test" }
            let bad = failing.execute(.media(action: "next"), mapping: nil)
            #expect(!bad.ok && bad.error == "no_post_access: test" && failing.postedCount == 0)
        }

        let guide = Executor(mode: .guide, poster: poster)
        guide.postMediaKey = { _ in Issue.record("Guide must not post a media key"); return nil }
        let refused = guide.execute(.media(action: "pause"), mapping: nil)
        #expect(!refused.ok && refused.error == Executor.guideRefusal && guide.postedCount == 0)
    }

    // MARK: volume keys

    @Test func volumeKeyEventsCarryTheSystemDefinedKeyType() throws {
        let keys: [(String, Int32)] = [("volumeup", 0), ("volumedown", 1), ("mute", 7)]
        #expect(Executor.volumeKeyTypes == Dictionary(uniqueKeysWithValues: keys))
        for (key, keyType) in keys {
            let down = try #require(Executor.volumeKeyEvent(key, down: true))
            #expect(down.type == .systemDefined && down.subtype.rawValue == 8)
            #expect(down.data1 == (Int(keyType) << 16) | 0xA00 && down.data2 == -1)
            let cgDown = try #require(down.cgEvent)
            #expect(cgDown.type.rawValue == 14 && cgDown.type != .keyDown && cgDown.type != .keyUp)
            let up = try #require(Executor.volumeKeyEvent(key, down: false))
            #expect(up.type == .systemDefined && up.subtype.rawValue == 8)
            #expect(up.data1 == (Int(keyType) << 16) | 0xB00 && up.data2 == -1)
            let cgUp = try #require(up.cgEvent)
            #expect(cgUp.type.rawValue == 14 && cgUp.type != .keyDown && cgUp.type != .keyUp)
        }
        #expect(Executor.volumeKeyEvent("brightnessup", down: true) == nil)
        #expect(Executor.volumeKeyEvent("play", down: true) == nil)
        // The shared key map and the media mapping stay unchanged.
        #expect(Keys.codes["volumeup"] == 72 && Keys.codes["volumedown"] == 73 && Keys.codes["mute"] == 74)
        #expect(Executor.mediaKeyTypes == ["play": 16, "pause": 16, "playpause": 16, "next": 17, "previous": 18])
        #expect(CommandParser.parse("media volumeup")?.command == nil)
    }

    @Test func pressVolumeKeysPostSystemDefinedEventsNotKeyboardEvents() throws {
        let poster = RecordingPoster()
        let names = ["volumeup", "volumedown", "mute"]
        for key in names {
            let parsed = try #require(CommandParser.parse("press \(key)")?.command)
            #expect(parsed == .press(keys: [key]))
        }

        let dry = Executor(mode: .dryRun, poster: poster)
        dry.postVolumeKey = { _ in Issue.record("dry-run must not post"); return nil }
        let dryOut = dry.execute(try #require(CommandParser.parse("press volumeup")?.command), mapping: nil)
        #expect(dryOut.ok && dryOut.via == "dry-run" && dryOut.observed["press"] == "volumeup" && dry.postedCount == 0)
        #expect(poster.log.isEmpty)

        for mode in [InputMode.background, .drive] {
            let poster = RecordingPoster()
            let e = Executor(mode: mode, poster: poster)
            e.frontmostPID = { nil }  // a volume key is global: no front app needed
            var posted: [String] = []
            e.postVolumeKey = { posted.append($0); return nil }
            for key in names {
                let out = e.execute(.press(keys: [key]), mapping: nil)
                #expect(out.ok && out.via == "hid-events" && out.observed["press"] == key, "\(mode) \(key)")
            }
            #expect(posted == names && e.postedCount == 3)
            #expect(poster.log.isEmpty)  // no CGEvent keyboard event with keycode 72/73/74

            let failing = Executor(mode: mode, poster: poster)
            failing.frontmostPID = { 42 }
            failing.postVolumeKey = { _ in "no_post_access: test" }
            let bad = failing.execute(.press(keys: ["mute"]), mapping: nil)
            #expect(!bad.ok && bad.error == "no_post_access: test" && failing.postedCount == 0)
        }

        // Ordinary press keys keep posting keyboard events.
        let ordinary = Executor(mode: .drive, poster: poster)
        ordinary.frontmostPID = { 42 }
        #expect(ordinary.execute(.press(keys: ["a"]), mapping: nil).ok)
        #expect(poster.log.contains { $0.0.kind == .keyDown && $0.0.key == "a" })

        // Held keys stay held across a volume key press and release normally.
        let held = Executor(mode: .drive, poster: RecordingPoster())
        held.frontmostPID = { 42 }
        held.postVolumeKey = { _ in nil }
        #expect(held.execute(.hold(key: "shift"), mapping: nil).ok)
        #expect(held.execute(.press(keys: ["volumeup"]), mapping: nil).ok)
        #expect(held.held.keys == ["shift"])
        #expect(held.execute(.release(key: "all"), mapping: nil).ok && held.held.isEmpty)

        let guidePoster = RecordingPoster()
        let guide = Executor(mode: .guide, poster: guidePoster)
        guide.postVolumeKey = { _ in Issue.record("Guide must not post a volume key"); return nil }
        let refused = guide.execute(.press(keys: ["volumeup"]), mapping: nil)
        #expect(!refused.ok && refused.error == Executor.guideRefusal && guide.postedCount == 0 && guidePoster.log.isEmpty)
    }

    // MARK: links

    @Test func messagingSchemesAreAllowedAndEverythingElseStaysRefused() throws {
        let allowed = [
            "tg://resolve?domain=durov", "tg://resolve?domain=RashyApp",
            "sms:+15551234567", "sms:15551234567",
            "imessage://+15551234567", "imessage://alice@example.com",
        ]
        for address in allowed {
            let url = try #require(try OpenTarget.linkURL(address))
            #expect(url.absoluteString == address)
        }
        let refused = [
            "tel:+15555550100", "facetime:someone@example.org", "file:///tmp/x", "FILE:///etc/passwd",
            "javascript:alert(1)", "data:text/plain,hi", "shortcuts://run-shortcut?name=x",
            "zoommtg://zoom.us/join", "slack://open", "ftp://example.org/file",
        ]
        for address in refused {
            #expect(throws: OpenTarget.LinkError.scheme) { try OpenTarget.linkURL(address) }
        }
        let invalid = [
            "tg://resolve?domain=abc", "tg://resolve?domain=bad-name", "tg://resolve?domain=durov&start=1",
            "tg://join?invite=abc", "TG://resolve?domain=durov",
            "sms:12345", "sms:+1234567890123456", "sms:+1 555 123 4567", "sms:+15551234567?body=hi",
            "imessage://", "imessage://12345", "imessage://bad address@example.com", "imessage://user@",
            "tg://resolve?domain=durov%0A",
        ]
        for address in invalid {
            #expect(throws: OpenTarget.LinkError.invalid) { try OpenTarget.linkURL(address) }
        }
    }

    @Test func openRoutesMessagingLinksToTheirHandlersOnly() {
        let opens = Opens()
        let e = executor(.drive, opens: opens)
        for address in ["tg://resolve?domain=durov", "sms:+15551234567", "imessage://+15551234567",
                        "imessage://alice@example.com", "mailto:alice@example.com"] {
            let out = e.execute(.open(target: address), mapping: nil)
            #expect(out.ok && out.observed["open"] == (address.hasPrefix("mailto:") ? "draft" : "url"), "\(address)")
        }
        #expect(opens.calls.count == 5)
        #expect(opens.calls.first?.0 == .link(url: URL(string: "tg://resolve?domain=durov")!, browser: nil))
        #expect(opens.calls.first?.1 == true)

        // A named browser and a bound target app are for web links only.
        for address in ["tg://resolve?domain=durov", "sms:+15551234567", "imessage://+15551234567"] {
            #expect(e.execute(.open(target: address, browser: .brave), mapping: nil).error == "open_browser_requires_web_link")
        }
        let before = opens.calls.count
        #expect(e.execute(.open(target: "javascript:alert(1)"), mapping: nil).error == "open_scheme_refused")
        #expect(e.execute(.open(target: "sms:12345"), mapping: nil).error == "open_invalid_url")
        #expect(opens.calls.count == before)

        let bound = executor(.drive, opens: opens)
        bound.targetApp = "Notes"
        bound.targetBrowser = { URL(fileURLWithPath: "/Applications/Safari.app") }
        #expect(bound.execute(.open(target: "tg://resolve?domain=durov"), mapping: nil).error == "off_target_app")
    }

    // MARK: apps: bundle-id aliases, activation, reopen

    @discardableResult
    private func writeApp(in directory: URL, file: String, id: String, name: String? = nil) throws -> URL {
        let url = directory.appendingPathComponent("\(file).app")
        let contents = url.appendingPathComponent("Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let info = ["CFBundleIdentifier": id, "CFBundleName": name ?? file, "CFBundlePackageType": "APPL"]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            .write(to: contents.appendingPathComponent("Info.plist"))
        return url
    }

    @Test func bundleIdAliasesResolveExactlyAndNeverPartially() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        let zoom = try writeApp(in: dir, file: "zoom.us", id: "us.zoom.xos", name: "zoom.us")
        try writeApp(in: dir, file: "Other", id: "com.example.other", name: "Zoom Companion")
        func resolve(_ query: String) -> String? {
            guard case .app(let path) = ApplicationNames.installed(query, directories: [dir.path]) else { return nil }
            return URL(fileURLWithPath: path).lastPathComponent
        }
        // Spoken name -> exact bundle id (us.zoom.xos), not the other app's name.
        for query in ["zoom", "Zoom", "ZOOM", "us.zoom.xos"] {
            #expect(resolve(query) == "zoom.us.app", "\(query)")
        }
        // No substring, prefix or partial-name matching.
        for query in ["zoo", "zoom meeting", "us.zoom", "u", "Other App"] {
            #expect(resolve(query) == nil, "\(query)")
        }
        #expect(ApplicationNames.aliases["whatsapp"] == "net.whatsapp.WhatsApp")
        #expect(ApplicationNames.aliases["telegram"] == "ru.keepcoder.Telegram")
        #expect(ApplicationNames.aliases["visual studio code"] == "com.microsoft.VSCode")
        // Two bundles claiming the same bundle id resolve to nothing (ambiguous).
        let other = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: other) }
        try writeApp(in: other, file: "zoom-meeting", id: "us.zoom.xos", name: "zoom-meeting")
        #expect(ApplicationNames.installed("zoom", directories: [dir.path, other.path]) == nil)
        #expect(zoom.lastPathComponent == "zoom.us.app")
    }

    @Test func openConfigurationNeverCreatesASecondInstance() {
        let bg = Executor.openConfiguration(activates: false)
        #expect(bg.activates == false && bg.createsNewApplicationInstance == false)
        let drive = Executor.openConfiguration(activates: true)
        #expect(drive.activates == true && drive.createsNewApplicationInstance == false)
    }

    @Test func driveOpenActivatesAnAlreadyRunningApp() {
        let opens = Opens()
        let path = "/Applications/Notes.app"
        let e = executor(.drive, opens: opens, running: [path: 777])
        var activated: [pid_t] = []
        var checks = 0
        e.activateApp = { activated.append($0); return true }
        e.hasWindows = { _ in checks += 1; return true }
        let out = e.execute(.open(target: "Notes"), mapping: nil)
        #expect(out.ok && out.via == "workspace")
        #expect(out.observed["already_running"] == "true" && out.observed["frontmost"] == "true")
        #expect(activated == [777])
        #expect(checks >= 1)
        #expect(opens.calls.count == 1)
        #expect(opens.calls.first?.0 == .app(path: path) && opens.calls.first?.1 == true)
    }

    @Test func driveOpenReopensAWindowlessApp() {
        let opens = Opens()
        let path = "/Applications/Notes.app"
        let e = executor(.drive, opens: opens, running: [path: 777])
        var windows = false
        var reopens = 0
        var newWindows = 0
        e.hasWindows = { _ in windows }
        e.reopenApp = { _ in reopens += 1; windows = true; return true }
        e.pressNewWindow = { _ in newWindows += 1; return true }
        let out = e.execute(.open(target: "Notes"), mapping: nil)
        #expect(out.ok && reopens == 1 && newWindows == 0)
        #expect(out.observed["reopened"] == "true")
        #expect(out.observed["new_window"] == nil)
    }

    @Test func driveOpenFallsBackToNewWindowWhenReopenLeavesItWindowless() {
        let opens = Opens()
        let path = "/Applications/Notes.app"
        let e = executor(.drive, opens: opens, running: [path: 777])
        var windows = false
        var reopens = 0
        var newWindows = 0
        e.hasWindows = { _ in windows }
        e.reopenApp = { _ in reopens += 1; return true }
        e.pressNewWindow = { _ in newWindows += 1; windows = true; return true }
        let out = e.execute(.open(target: "Notes"), mapping: nil)
        #expect(out.ok && reopens == 1 && newWindows == 1)
        #expect(out.observed["reopened"] == "false" && out.observed["new_window"] == "true")
    }

    @Test func driveOpenOfAFreshLaunchDoesNotActivateOrReopenFirst() {
        let path = "/Applications/Notes.app"
        let e = Executor(mode: .drive, poster: RecordingPoster())
        var running = false
        e.resolveOpen = { _ in .app(path: path) }
        e.performOpen = { _, _ in running = true; return nil }
        e.runningPID = { _ in running ? 777 : nil }
        e.frontmostPID = { 777 }
        e.activateApp = { _ in Issue.record("not running before: activateApp is only for a running app"); return false }
        e.reopenApp = { _ in Issue.record("a launched app with a window is never reopened"); return false }
        e.hasWindows = { _ in true }
        e.activationSleep = { _ in }
        e.windowWait = 0
        let out = e.execute(.open(target: "Notes"), mapping: nil)
        #expect(out.ok && out.observed["frontmost"] == "true")
        #expect(out.observed["already_running"] == nil && out.observed["reopened"] == nil)
    }

    @Test func backgroundOpenOfARunningAppStaysNonActivating() {
        let opens = Opens()
        let path = "/Applications/Notes.app"
        let e = executor(.background, opens: opens, running: [path: 777])
        e.frontmostPID = { 42 }  // another app (Finder) is in front
        var touched = false
        e.activateApp = { _ in touched = true; return true }
        e.reopenApp = { _ in touched = true; return true }
        e.pressNewWindow = { _ in touched = true; return true }
        e.hasWindows = { _ in false }
        let out = e.execute(.open(target: "Notes"), mapping: nil)
        #expect(out.ok && !touched)
        #expect(opens.calls.count == 1 && opens.calls.first?.1 == false)
        #expect(out.observed["frontmost"] == "false")
    }

    // MARK: browser tab chords

    @Test func tabChordsParseOnTheClient() {
        #expect(CommandParser.parse("press cmd+w")?.command == .press(keys: ["cmd", "w"]))
        #expect(CommandParser.parse("press cmd+shift+t")?.command == .press(keys: ["cmd", "shift", "t"]))
        #expect(CommandParser.parse("press cmd+r")?.command == .press(keys: ["cmd", "r"]))
        #expect(CommandParser.parse("press cmd+[")?.command == .press(keys: ["cmd", "["]))
        #expect(CommandParser.parse("press cmd+]")?.command == .press(keys: ["cmd", "]"]))
    }
}
