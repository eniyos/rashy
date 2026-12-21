import ApplicationServices
import CoreGraphics
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// Executor seam regressions: honest failures, verified AX focus/insert,
/// Background click/scroll/drag honesty, open aliases and Drive activation.
@Suite struct ExecutorSeamTests {
    func mapping(_ w: Int = 100, _ h: Int = 100) -> Mapping {
        Mapping(shotW: w, shotH: h, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: Double(w), heightPt: Double(h), scale: 1))
    }

    func finderPID() throws -> pid_t {
        try #require(Apps.find("com.apple.finder")?.processIdentifier)
    }

    // MARK: - Event poster

    func windowRow(pid: pid_t, id: CGWindowID, layer: Int = 0, x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat,
                   alpha: Double = 1) -> [String: Any] {
        [
            kCGWindowOwnerPID as String: NSNumber(value: pid),
            kCGWindowNumber as String: NSNumber(value: id),
            kCGWindowLayer as String: NSNumber(value: layer),
            kCGWindowAlpha as String: NSNumber(value: alpha),
            kCGWindowBounds as String: ["X": x, "Y": y, "Width": w, "Height": h],
        ]
    }

    @Test func windowRoutingCountsAllLayersAndSkipsInvisibleWindows() {
        let target: pid_t = 700
        let info = [
            windowRow(pid: 999, id: 1, x: 0, y: 0, w: 100, h: 100),
            windowRow(pid: target, id: 2, x: 0, y: 0, w: 100, h: 100, alpha: 0),
            windowRow(pid: target, id: 3, layer: 3, x: 0, y: 0, w: 80, h: 80),
            windowRow(pid: target, id: 4, layer: 0, x: 0, y: 0, w: 200, h: 200),
        ]
        #expect(CGEventPoster.windowID(pid: target, at: CGPoint(x: 10, y: 10), info: info) == 3)
        #expect(CGEventPoster.windowID(pid: target, at: CGPoint(x: 150, y: 150), info: info) == 4)
        #expect(CGEventPoster.windowID(pid: target, at: CGPoint(x: 300, y: 300), info: info) == 4)
        #expect(CGEventPoster.windowID(pid: target, at: CGPoint(x: 10, y: 10),
                                       info: [windowRow(pid: target, id: 5, layer: 24, x: 0, y: 0, w: 10, h: 10)]) == nil)
    }

    @Test func posterDoesNotPreflightEveryEvent() throws {
        // CGPreflightPostEventAccess costs ~14-17 ms per call on this Mac: a
        // per-event check added ~41-50 ms to a Drive click. The Drive session
        // refuses to start without the grant (DrivePostEventTests); posting
        // itself never calls canPost.
        var checks = 0
        let poster = CGEventPoster(canPost: { checks += 1; return false })
        try poster.post(OSEvent(.unicode, text: "x"), to: .process(999_999))
        try poster.post(OSEvent(.sleep, ms: 0), to: .system)
        #expect(checks == 0)
        #expect(PostError.noPostAccess.description.hasPrefix("no_post_access:"))
    }

    @Test func driveClickPostsMoveDownUpBackToBackWithoutWaiting() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, poster: poster)
        ex.frontmostPID = { 42 }
        var pointLookups = 0
        var sleeps = 0
        ex.pidAtPoint = { _ in pointLookups += 1; return 42 }
        ex.activationSleep = { _ in sleeps += 1 }
        let out = ex.execute(.click(x: 10, y: 50, button: .left, count: 1), mapping: mapping())
        #expect(out.ok && out.via == "hid-events")
        #expect(poster.log.map(\.0.kind) == [.mouseMove, .mouseDown, .mouseUp])
        #expect(pointLookups == 0 && sleeps == 0)
    }

    // MARK: - Background pointer honesty

    @Test func backgroundRawPointerCommandsNeverPostDeadPIDMouseEvents() {
        let commands: [Command] = [
            .click(x: 10, y: 50, button: .left, count: 1),
            .click(x: 10, y: 50, button: .right, count: 1),
            .double(x: 10, y: 50),
            .drag(x1: 10, y1: 50, x2: 60, y2: 50),
            .scroll(x: 10, y: 50, dx: 0, dy: 360),
            .holdMouse(button: .left),
        ]
        for cmd in commands {
            let poster = RecordingPoster()
            let ex = Executor(mode: .background, targetApp: "com.apple.finder", poster: poster)
            ex.axHitTest = { _, _ in nil }
            let out = ex.execute(cmd, mapping: mapping())
            #expect(!out.ok && out.error?.hasPrefix("background_pointer:") == true, "\(cmd)")
            #expect(out.via == "none" && poster.log.isEmpty && ex.postedCount == 0, "\(cmd)")
        }
    }

    @Test func backgroundReleaseClearsHeldKeysWhenTargetIsGoneOrChanged() throws {
        let poster = RecordingPoster()
        let ex = Executor(mode: .background, targetApp: "com.apple.finder", poster: poster)
        #expect(ex.execute(.hold(key: "shift"), mapping: nil).ok)
        #expect(ex.held.keys == ["shift"])
        let old = try finderPID()
        ex.targetApp = "999999"
        let released = ex.execute(.release(key: "all"), mapping: nil)
        #expect(released.ok && released.via == "pid-events")
        #expect(ex.held.isEmpty)
        #expect(poster.log.contains { $0.0.kind == .keyUp && $0.0.key == "shift" && $0.1 == .process(old) })
        // Releasing again with nothing held is a no-op, even with no target app.
        let noop = ex.execute(.release(key: "all"), mapping: nil)
        #expect(noop.ok && noop.via == "noop")

        // A release after the target changed lets go where the key went down.
        let poster2 = RecordingPoster()
        let ex2 = Executor(mode: .background, targetApp: "com.apple.finder", poster: poster2)
        #expect(ex2.execute(.hold(key: "shift"), mapping: nil).ok)
        ex2.targetApp = "com.apple.dock"
        let moved = ex2.execute(.release(key: "all"), mapping: nil)
        #expect(moved.ok && ex2.held.isEmpty)
        #expect(poster2.log.contains { $0.0.kind == .keyUp && $0.0.key == "shift" && $0.1 == .process(old) })
    }

    @Test func backgroundTypeReportsWhenTheFocusedFieldDidNotChange() throws {
        let poster = RecordingPoster()
        let ex = Executor(mode: .background, targetApp: "com.apple.finder", poster: poster)
        ex.preferAX = false
        ex.axTypeSettleTimeout = 0
        ex.axTypeSleep = { _ in }
        var value = "hello"
        ex.focusedTextFieldProvider = { _ in
            Executor.AXTextField(
                readValue: { value },
                isSettable: { _ in true },
                set: { _, new in value = new; return true }
            )
        }
        let out = ex.execute(.type(text: "X"), mapping: nil)
        #expect(!out.ok && out.error == Executor.typeUnverified && out.via == "pid-events")
        #expect(poster.log.contains { $0.0.kind == .unicode && $0.0.text == "X" })

        var reads = 0
        ex.focusedTextFieldProvider = { _ in
            Executor.AXTextField(
                readValue: {
                    reads += 1
                    return reads == 1 ? "hello" : "helloX"
                },
                isSettable: { _ in true },
                set: { _, _ in true }
            )
        }
        poster.clear()
        let changed = ex.execute(.type(text: "X"), mapping: nil)
        #expect(changed.ok && changed.via == "pid-events" && changed.observed["verified"] == "true")
    }

    // MARK: - AX focus verification and text insertion

    @Test func backgroundTextClickRequiresReportedFocus() {
        let ex = Executor(mode: .background, poster: RecordingPoster())
        var focused = false
        var pressCalled = false
        let text = Executor.AXClickTarget(
            isText: { true },
            canPress: { false },
            focus: { false },
            press: { false },
            onFocused: { focused = true },
            summary: { ["role": "AXTextField"] }
        )
        let button = Executor.AXClickTarget(
            isText: { false },
            canPress: { true },
            focus: { false },
            press: { pressCalled = true; return true },
            onFocused: {},
            summary: { ["role": "AXButton"] }
        )
        #expect(ex.axClickTargets([text, button], planned: [], cursor: .zero) == nil)
        #expect(!focused && !pressCalled)

        let verified = Executor.AXClickTarget(
            isText: { true },
            canPress: { false },
            focus: { true },
            press: { false },
            onFocused: { focused = true },
            summary: { ["role": "AXTextField"] }
        )
        let out = ex.axClickTargets([verified], planned: [], cursor: .zero)
        #expect(out?.ok == true && out?.via == "ax-focus" && out?.observed["focused"] == "true" && focused)

        let pressed = ex.axClickTargets([button], planned: [], cursor: .zero)
        #expect(pressed?.ok == true && pressed?.via == "ax-press" && pressCalled)
    }

    @Test func focusAXUsesTheSingleSetWithoutPolling() {
        let ex = Executor(mode: .background, poster: RecordingPoster())
        let node = AXNode.application(pid: ProcessInfo.processInfo.processIdentifier)
        var sets = 0
        ex.setAXFocused = { _ in sets += 1; return true }
        #expect(ex.focusAX(node))
        #expect(sets == 1)

        ex.setAXFocused = { _ in sets += 1; return false }
        #expect(!ex.focusAX(node))
        #expect(sets == 2)
    }

    @Test func backgroundFocusAndTextElementPressAreRefusedHonestly() {
        #expect(Executor.backgroundElementRefusal(.focusElement(n: 1), role: "AXButton") == Executor.backgroundFocusRefused)
        #expect(Executor.backgroundElementRefusal(.focusElement(n: 1), role: "AXTextField") == Executor.backgroundFocusRefused)
        #expect(Executor.backgroundElementRefusal(.pressElement(n: 1), role: "AXTextField") == Executor.backgroundFocusRefused)
        #expect(Executor.backgroundElementRefusal(.pressElement(n: 1), role: "AXButton") == nil)
        #expect(Executor.backgroundElementRefusal(.typeElement(n: 1, text: "x"), role: "AXTextField") == nil)
        #expect(Executor.backgroundFocusRefused.hasPrefix("background_focus:"))
    }

    @Test func axTypeInsertsAtCaretAndReplacesSelectionInsteadOfAppending() {
        let ex = Executor(mode: .background, poster: RecordingPoster())
        ex.axTypeSettleTimeout = 0
        ex.axTypeSleep = { _ in }

        func field(value initial: String, range initialRange: NSRange?) -> (Executor.AXTextField, () -> String, () -> NSRange?, () -> Int) {
            var value = initial
            var range = initialRange
            var rangeSets = 0
            let field = Executor.AXTextField(
                readValue: { value },
                isSettable: { $0 == kAXValueAttribute },
                set: { _, new in value = new; return true },
                readRange: { range },
                setRange: { range = $0; rangeSets += 1; return true }
            )
            return (field, { value }, { range }, { rangeSets })
        }

        // Caret in the middle: "hello world" with caret after "hello".
        let (mid, midValue, midRange, midSets) = field(value: "hello world", range: NSRange(location: 5, length: 0))
        let midOut = ex.axType("X", field: mid, planned: [])
        #expect(midOut?.ok == true && midOut?.via == "ax-value")
        #expect(midValue() == "helloX world")
        #expect(midRange() == NSRange(location: 6, length: 0) && midSets() == 1)

        // Selection replaced in place.
        let (sel, selValue, selRange, _) = field(value: "hello world", range: NSRange(location: 0, length: 5))
        let selOut = ex.axType("Hi", field: sel, planned: [])
        #expect(selOut?.ok == true && selValue() == "Hi world" && selRange() == NSRange(location: 2, length: 0))

        // Caret at the end and the empty-block sentinel keep the old append path.
        let (tail, tailValue, _, tailSets) = field(value: "abc", range: NSRange(location: 3, length: 0))
        let tailOut = ex.axType("X", field: tail, planned: [])
        #expect(tailOut?.ok == true && tailOut?.via == "ax-value" && tailValue() == "abcX" && tailSets() == 0)
        let (empty, emptyValue, _, emptySets) = field(value: "\n", range: NSRange(location: 0, length: 0))
        let emptyOut = ex.axType("Hi", field: empty, planned: [])
        #expect(emptyOut?.ok == true && emptyValue() == "Hi" && emptySets() == 0)
    }

    // MARK: - App lookup, display order, open aliases

    @Test func appsFindResolvesNumericPIDAndUnknownNames() throws {
        let finder = try finderPID()
        #expect(Apps.find(String(finder))?.processIdentifier == finder)
        #expect(Apps.find("  \(finder)  ")?.processIdentifier == finder)
        #expect(Apps.find("999999") == nil)
        #expect(Apps.find("No Such App \(UUID().uuidString)") == nil)
    }

    @Test func displaysOrderMainFirstWithoutLosingOthers() {
        #expect(Displays.ordered([3, 1, 2], main: 2) == [2, 3, 1])
        #expect(Displays.ordered([3, 1], main: 9) == [3, 1])
        #expect(Displays.ordered([], main: 1) == [])
    }

    private func tempDir() -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    }

    @discardableResult
    private func writeApp(in directory: URL, file: String, id: String, name: String) throws -> URL {
        let url = directory.appendingPathComponent("\(file).app")
        let contents = url.appendingPathComponent("Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let info = ["CFBundleIdentifier": id, "CFBundleName": name, "CFBundlePackageType": "APPL"]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            .write(to: contents.appendingPathComponent("Info.plist"))
        return url
    }

    private func canonical(_ url: URL) -> String {
        let parent = url.deletingLastPathComponent()
        if let sibling = (try? FileManager.default.contentsOfDirectory(at: parent, includingPropertiesForKeys: nil))?
            .first(where: { $0.lastPathComponent == url.lastPathComponent }) {
            return sibling.path
        }
        return url.resolvingSymlinksInPath().path
    }

    private func real(_ url: URL) -> String { canonical(url) }

    private func appPath(_ target: OpenTarget?) -> String? {
        guard case .app(let path)? = target else { return nil }
        return canonical(URL(fileURLWithPath: path))
    }

    @Test func applicationNamesResolvesBrowserAliasAndAppleMusic() throws {
        let dir = tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let brave = try writeApp(in: dir, file: "Brave Browser", id: "com.brave.Browser", name: "Brave Browser")
        let music = try writeApp(in: dir, file: "Music", id: "com.apple.Music", name: "Music")
        func resolved(_ q: String) -> String? {
            appPath(ApplicationNames.installed(q, directories: [dir.path]))
        }
        #expect(resolved("brave") == real(brave))
        #expect(resolved("brave.app") == real(brave))
        #expect(resolved("Brave Browser") == real(brave))
        #expect(resolved("Apple Music") == real(music))
        #expect(resolved("apple music.app") == real(music))

        // Two bundles with the alias's identifier are ambiguous and resolve to nothing.
        let dir2 = tempDir()
        defer { try? FileManager.default.removeItem(at: dir2) }
        try FileManager.default.createDirectory(at: dir2, withIntermediateDirectories: true)
        try writeApp(in: dir2, file: "Brave Copy", id: "com.brave.Browser", name: "Brave Copy")
        #expect(ApplicationNames.installed("brave", directories: [dir.path, dir2.path]) == nil)
    }

    @Test func openPrefersInstalledAppOverSameNamedFolderButKeepsExplicitFolders() throws {
        let dir = tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let music = try writeApp(in: dir, file: "Music", id: "com.apple.Music", name: "Music")
        let home = "/Homes/me"
        let folders: Set<String> = [home + "/Music", home + "/Downloads"]
        func resolve(_ name: String, dirs: [String]) -> OpenTarget? {
            ApplicationNames.resolve(name, home: home, isFolder: { folders.contains($0) }, list: { _ in [] }, directories: dirs)
        }
        #expect(appPath(resolve("Music", dirs: [dir.path])) == real(music))
        #expect(appPath(resolve("Apple Music", dirs: [dir.path])) == real(music))
        #expect(resolve("Music folder", dirs: [dir.path]) == .folder(path: home + "/Music"))
        #expect(resolve("~/Music", dirs: [dir.path]) == .folder(path: home + "/Music"))
        #expect(resolve("~/Music", dirs: []) == .folder(path: home + "/Music"))
        #expect(resolve("Downloads", dirs: [dir.path]) == .folder(path: home + "/Downloads"))
        let empty = tempDir()
        defer { try? FileManager.default.removeItem(at: empty) }
        try FileManager.default.createDirectory(at: empty, withIntermediateDirectories: true)
        #expect(resolve("Music", dirs: [empty.path]) == .folder(path: home + "/Music"))
    }

    @Test func backgroundOpenRemembersTheHiddenAppAndRefusesClickingAnotherApp() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .background, poster: poster)
        var opened: [(OpenTarget, Bool)] = []
        ex.resolveOpen = { name in
            name == "Brave Browser" ? .app(path: "/Applications/Brave Browser.app") : nil
        }
        ex.performOpen = { target, activate in opened.append((target, activate)); return nil }
        ex.runningPID = { $0 == "/Applications/Brave Browser.app" ? 4242 : nil }
        ex.frontmostPID = { 999 }
        ex.pidAtPoint = { _ in 999 }
        let open = ex.execute(.open(target: "Brave Browser"), mapping: nil)
        #expect(open.ok && opened.count == 1 && opened[0].1 == false && open.observed["frontmost"] == "false")
        #expect(ex.lastPID == 4242 && ex.backgroundOpenedPath == "/Applications/Brave Browser.app")

        let click = ex.execute(.click(x: 10, y: 50, button: .left, count: 1), mapping: mapping())
        #expect(!click.ok && click.error == Executor.backgroundAppHidden)
        #expect(click.via == "none" && ex.lastPID == 4242 && poster.log.isEmpty)

        let scroll = ex.execute(.scroll(x: 10, y: 50, dx: 0, dy: 360), mapping: mapping())
        #expect(!scroll.ok && scroll.error == Executor.backgroundAppHidden)
        #expect(ex.lastPID == 4242 && poster.log.isEmpty)

        // Opening a folder in Background clears the pending opened app.
        ex.resolveOpen = { _ in .folder(path: "/Homes/me/Downloads") }
        #expect(ex.execute(.open(target: "Downloads"), mapping: nil).ok)
        #expect(ex.backgroundOpenedPath == nil)
    }

    @Test func screenshotRefusalTextIsClearAndSafetyIsKept() {
        let chord = Command.press(keys: ["cmd", "shift", "3"])
        for mode in [InputMode.background, .drive] {
            let poster = RecordingPoster()
            let ex = Executor(mode: mode, targetApp: "com.apple.finder", poster: poster)
            if mode == .drive { ex.restrictClicksToTarget = true }
            let out = ex.execute(chord, mapping: nil)
            #expect(!out.ok && out.error == Executor.appOnlyChordRefused)
            #expect(out.error?.contains("screenshot") == true && out.error?.contains("Drive mode") == true)
            #expect(poster.log.isEmpty)
        }
        let poster = RecordingPoster()
        let whole = Executor(mode: .drive, poster: poster)
        whole.restrictClicksToTarget = false
        whole.frontmostPID = { 42 }
        #expect(whole.execute(chord, mapping: nil).ok)
    }

    // MARK: - Drive key and activation guards

    @Test func wholeScreenDriveKeysNeedARealFrontAppOtherThanRashy() {
        for front in [Optional<pid_t>.none, ProcessInfo.processInfo.processIdentifier] {
            let poster = RecordingPoster()
            let ex = Executor(mode: .drive, poster: poster)
            ex.frontmostPID = { front }
            let out = ex.execute(.press(keys: ["a"]), mapping: nil)
            #expect(!out.ok && out.error == Executor.noFrontApp && out.via == "none")
            #expect(poster.log.isEmpty)
        }
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, poster: poster)
        ex.frontmostPID = { 42 }
        #expect(ex.execute(.press(keys: ["a"]), mapping: nil).ok)
        #expect(poster.log.contains { $0.0.kind == .keyDown })
    }

    @Test func driveClickReturnsAtOnceAndTheNextKeyLineWaitsForTheClickedApp() {
        var front: pid_t = 999
        var slept = 0
        var sawFrontAtKeyPost = false
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, poster: poster)
        ex.frontmostPID = { front }
        ex.pidAtPoint = { _ in 42 }
        ex.isRegularApp = { $0 == 42 }
        ex.activationWait = 0.05
        ex.activationSleep = { _ in
            slept += 1
            front = 42
        }
        #expect(ex.execute(.click(x: 10, y: 50, button: .left, count: 1), mapping: mapping()).ok)
        #expect(slept == 0 && front == 999 && poster.log.count == 3)

        // The next whole-screen key line waits for the clicked app, once.
        #expect(ex.execute(.press(keys: ["a"]), mapping: mapping()).ok)
        #expect(slept == 1 && front == 42)
        sawFrontAtKeyPost = poster.log.contains { $0.0.kind == .keyDown }
        #expect(sawFrontAtKeyPost)

        // Non-regular apps (Spotlight, Dock, menus) are not awaited.
        var dockSleeps = 0
        let dock = Executor(mode: .drive, poster: RecordingPoster())
        dock.frontmostPID = { 999 }
        dock.pidAtPoint = { _ in 77 }
        dock.isRegularApp = { _ in false }
        dock.activationWait = 0.05
        dock.activationSleep = { _ in dockSleeps += 1 }
        #expect(dock.execute(.click(x: 10, y: 50, button: .left, count: 1), mapping: mapping()).ok)
        #expect(dockSleeps == 0)
        #expect(dock.execute(.press(keys: ["a"]), mapping: mapping()).ok)
        #expect(dockSleeps == 0)

        // Drive open waits for the opened app to be frontmost and reports it.
        var openFront: pid_t = 999
        var openSlept = 0
        let opening = Executor(mode: .drive, poster: RecordingPoster())
        opening.frontmostPID = { openFront }
        opening.resolveOpen = { _ in .app(path: "/Applications/Sample.app") }
        opening.performOpen = { _, _ in nil }
        opening.runningPID = { $0 == "/Applications/Sample.app" ? 42 : nil }
        opening.activationWait = 0.05
        opening.activationSleep = { _ in openSlept += 1; openFront = 42 }
        let opened = opening.execute(.open(target: "Sample"), mapping: nil)
        #expect(opened.ok && opened.observed["frontmost"] == "true" && openSlept == 1)

        var linkFront: pid_t = 999
        var linkSlept = 0
        let linking = Executor(mode: .drive, poster: RecordingPoster())
        linking.frontmostPID = { linkFront }
        linking.defaultHandler = { _ in URL(fileURLWithPath: "/Applications/Browser.app") }
        linking.performOpen = { _, _ in nil }
        linking.runningPID = { $0 == "/Applications/Browser.app" ? 43 : nil }
        linking.activationWait = 0.05
        linking.activationSleep = { _ in linkSlept += 1; linkFront = 43 }
        let link = linking.execute(.open(target: "https://example.com"), mapping: nil)
        #expect(link.ok && link.observed["frontmost"] == "true" && linkSlept == 1)
    }
}
