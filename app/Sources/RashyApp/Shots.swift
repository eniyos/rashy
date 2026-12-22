import AppKit
import RashyClient
import RashyCore
import SwiftUI

/// `RashyApp --shot NAME`: render one window with sample data so the
/// design can be checked against the mock. No brain, no microphone, no prompts.
enum Shots {
    static var keep: [AnyObject] = []
    static let suite = "\(Identity.bundleID).shots"

    /// Sample settings go to a throwaway suite. They used to go to the user's
    /// own settings: a shot of the dry-run page left the real install on the
    /// Demo model, which plans and never acts.
    static func isolateSettings(store given: UserDefaults? = nil) {
        guard let store = given ?? UserDefaults(suiteName: suite) else { exit(2) }
        if given == nil { store.removePersistentDomain(forName: suite) }
        AppState.store = store
        HistoryStore.enabled = false
    }

    /// The PNG path from `--out`, if one was given.
    static func outputPath(in argv: [String]) -> String? {
        guard let i = argv.firstIndex(of: "--out") ?? argv.firstIndex(of: "--image-file"),
              i + 1 < argv.count else { return nil }
        return argv[i + 1].isEmpty ? nil : argv[i + 1]
    }

    /// Draws the window's content view into a 2x bitmap and writes it as a PNG.
    /// `cacheDisplay(in:to:)` renders the view itself, so this needs no screen
    /// recording grant and no `screencapture`; the window is only shown so
    /// SwiftUI has laid it out and drawn its first frame.
    ///
    /// Returns the PNG's pixel size, or nil when the view has no size or the
    /// file could not be written.
    @discardableResult
    static func writePNG(of window: NSWindow, to path: String) -> (width: Int, height: Int)? {
        guard let view = window.contentView else { return nil }
        view.layoutSubtreeIfNeeded()
        let bounds = view.bounds
        guard bounds.width >= 1, bounds.height >= 1 else { return nil }
        // The view's own cached rep follows the display's backing scale; on a
        // 1x display (CI) make the 2x explicit instead.
        guard let cached = view.bitmapImageRepForCachingDisplay(in: bounds) else { return nil }
        let wide = Int((bounds.width * 2).rounded())
        let high = Int((bounds.height * 2).rounded())
        let rep: NSBitmapImageRep
        if cached.pixelsWide >= wide && cached.pixelsHigh >= high {
            rep = cached
        } else {
            guard let scaled = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: wide, pixelsHigh: high,
                                                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                                isPlanar: false, colorSpaceName: .deviceRGB,
                                                bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
            scaled.size = bounds.size
            rep = scaled
        }
        view.cacheDisplay(in: bounds, to: rep)
        guard let png = rep.representation(using: .png, properties: [:]), !png.isEmpty else { return nil }
        let url = URL(fileURLWithPath: path)
        do {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(),
                                                    withIntermediateDirectories: true)
            try png.write(to: url)
        } catch {
            return nil
        }
        return (rep.pixelsWide, rep.pixelsHigh)
    }

    static func run(name: String, argv: [String]) {
        setenv("RASHY_KEYCHAIN_SERVICE", suite, 1)
        isolateSettings()
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        if let i = argv.firstIndex(of: "--theme"), i + 1 < argv.count {
            app.appearance = NSAppearance(named: argv[i + 1] == "dark" ? .darkAqua : .aqua)
        }
        let state = sample()
        state.companionCharacter = character(in: argv)
        let w: NSWindow
        switch name {
        case "popover", "popover-demo":
            if name == "popover-demo" {  // the Demo model with a Codex CLI signed in
                state.provider = "Demo"
                state.model = "demo"
                state.status = .off
                state.tasks = []
                state.chatgptSignIn = .chatgpt
                state.keyIsSaved = { _ in false }
            }
            let host = NSHostingView(rootView: PopoverView(state: state, openPalette: {})
                .background(P.surface)
                .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.popover))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.popover).stroke(P.hairline, lineWidth: 0.5)))
            let size = host.fittingSize
            w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
            w.isOpaque = false
            w.backgroundColor = .clear
            w.contentView = host
        case "settings-safety":
            w = AppWindows.make("settings", state: state, pane: .safety)
        case "settings-general":
            w = AppWindows.make("settings", state: state, pane: .general)
        case "settings-companion":
            w = AppWindows.make("settings", state: state, pane: .companion)
        case "settings-companion-scrolled":
            w = AppWindows.make("settings", state: state, pane: .companion, companionScrollToBottom: true)
        case "companion-marketplace-narrow":
            // The marketplace alone in a narrow window: proves the adaptive
            // grid drops to one column and no card or label truncates.
            let controller = NSHostingController(rootView: CompanionMarketplaceView(state: state).background(P.surface))
            w = NSWindow(contentViewController: controller)
            w.styleMask = [.titled, .closable]
            w.title = "Companion"
            w.setContentSize(NSSize(width: 360, height: 640))
        case "companion":
            // The buddy-state strip, drawn from the same view the overlay
            // demo's sheet uses. OverlayDemo itself is a live window over a
            // stage and still needs `screencapture`; this path does not.
            let host = NSHostingView(rootView: BuddySheetView(character: state.companionCharacter))
            let size = host.fittingSize
            w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
            w.isOpaque = false
            w.backgroundColor = .clear
            w.contentView = host
        case _ where name == "onboarding" || name.hasPrefix("onboarding-"):
            // onboarding (agent), onboarding-share, -permissions, -voice, -practice (old names still work)
            let step = OnboardingRender.step(named: String(name.dropFirst("onboarding".count).drop { $0 == "-" }))
            MainActor.assumeIsolated { OnboardingRender.reset(state) }  // a first launch, not the sample's task
            w = AppWindows.make("onboarding", state: state)
            w.contentViewController = NSHostingController(rootView: OnboardingView(
                state: state, flow: .walked(to: step), previewGrants: [true, false, false])
                .environment(\.onboardingStatic, true))
            w.titlebarAppearsTransparent = true
            w.titleVisibility = .hidden
        case "settings-models", "settings-custom-endpoint":
            if name == "settings-custom-endpoint" {
                state.applyBrainSettings = {}
                state.brainKeys = { accounts in Dictionary(uniqueKeysWithValues: accounts.map { ($0, "shot-key") }) }
                state.applyCustomEndpoint(CustomEndpoint(baseURL: "http://127.0.0.1:8000/v1", model: "qwen3-vl:8b"))
            }
            w = AppWindows.make("settings", state: state)
            w.contentViewController = NSHostingController(rootView: SettingsView(state: state, pane: .models))
        case "history-empty":
            state.tasks = []
            w = AppWindows.make("history", state: state)
        case "command-palette":
            let window = NSWindow(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: false)
            window.contentViewController = NSHostingController(rootView: AppCommandPalette(
                state: state, canCheckForUpdates: true, cancel: { [weak window] in window?.close() }, perform: { [weak window] action in
                    window?.title = switch action {
                    case .settings: "Selected Open Settings"
                    case .history: "Selected Open History"
                    default: "Selected command"
                    }
                }))
            w = window
            w.title = "Command Palette"
        default:
            w = AppWindows.make(name, state: state)
        }
        w.level = .floating
        w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        w.center()
        if argv.contains("--hold") { w.makeKeyAndOrderFront(nil) }
        else { w.orderFrontRegardless() }
        keep.append(w)
        let out = outputPath(in: argv)
        let failureCode: Int32 = argv.contains("--out") ? 1 : 2
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
            let mainH = CGDisplayBounds(CGMainDisplayID()).height
            let f = w.frame
            let s = String(format: "%.0f,%.0f,%.0f,%.0f", f.minX, mainH - f.maxY, f.width, f.height)
            // Window id for `screencapture -l` (captures only this window).
            if let i = argv.firstIndex(of: "--frame-file"), i + 1 < argv.count {
                try? String(w.windowNumber).write(toFile: argv[i + 1], atomically: true, encoding: .utf8)
            }
            print("window \(w.windowNumber) \(s)")
            if let out {
                guard let size = writePNG(of: w, to: out) else {
                    FileHandle.standardError.write(Data("shot failed: \(out)\n".utf8))
                    exit(failureCode)
                }
                print("shot \(out) \(size.width)x\(size.height)")
                exit(0)
            }
        }
        if out == nil {
            DispatchQueue.main.asyncAfter(deadline: .now() + (argv.contains("--hold") ? 120 : 4)) { exit(0) }
        }
        app.run()
    }

    /// `--character SLUG` picks a companion for the shot; Lufy when absent or unknown.
    static func character(in argv: [String]) -> CursorCharacter {
        guard let i = argv.firstIndex(of: "--character"), i + 1 < argv.count else { return .luffy }
        return CursorCharacter(rawValue: argv[i + 1]) ?? .luffy
    }

    /// Sample tasks shaped like the design mock. Never saved to disk.
    static func sample() -> AppState {
        let s = AppState.shared
        s.keyIsSaved = { _ in true }  // the sample has a working model: no Keychain read, no offer
        s.chatgptSignIn = .missing  // and the Codex CLI is never run for a shot
        // The provider at launch depends on which keys this Mac has in the
        // Keychain; pick one so every shot looks the same on every Mac.
        s.provider = "OpenAI"
        s.model = "gpt-6-luna"
        s.status = .connected
        s.label = .waiting
        s.mode = .background
        let now = Date()
        func step(_ id: String, _ line: String, _ text: String, _ st: Step.Status, _ c: [Double], waited: Double? = nil) -> Step {
            var x = Step(id: id, line: line, text: text, status: st)
            if c.count == 6 { (x.see, x.send, x.think, x.act, x.app, x.check) = (c[0], c[1], c[2], c[3], c[4], c[5]) }
            x.waitedMs = waited
            return x
        }
        var current = TaskRecord(id: "9", title: "Search for Jev", state: "active", started: now.addingTimeInterval(-6), mode: "background")
        current.steps = [
            step("c1", "say \"search for Jev\"", "Heard \"search for Jev\"", .done, [120, 60, 520, 40, 80, 80]),
            step("c2", "click 712 116", "Clicked the search field", .done, [90, 40, 610, 60, 210, 130]),
            step("c3", "type \"Jev\"", "Typed \"Jev\"", .done, [80, 40, 430, 90, 120, 80]),
            step("c4", "click 852 116", "Press Search", .waiting, []),
            step("c5", "done \"Check the results\"", "Check the results", .todo, []),
        ]
        var t1 = TaskRecord(id: "8", title: "Search for Jev", state: "done", started: now.addingTimeInterval(-600), ended: now.addingTimeInterval(-591.6), mode: "background",
                            notes: ["Typed Jev in Directory and pressed Search after the 3 s confirm. One result, Jev Lindqvist."])
        t1.steps = [
            step("a1", "click 712 116", "Clicked the search field", .done, [90, 40, 610, 120, 180, 100]),
            step("a2", "type \"Jev\"", "Typed into the field", .done, [80, 40, 430, 90, 120, 80]),
            step("a3", "click 852 116", "Pressed Search", .done, [90, 40, 410, 3260, 120, 100], waited: 3000),
            step("a4", "check \"Results for Jev\"", "Confirmed one result", .done, [60, 30, 300, 0, 0, 70]),
        ]
        let t2 = TaskRecord(id: "7", title: "Rename the Q4 deck in Finder", state: "done", started: now.addingTimeInterval(-7200), ended: now.addingTimeInterval(-7186), mode: "background")
        let t3 = TaskRecord(id: "6", title: "Find the Kitehouse invoice in Mail", state: "done", started: now.addingTimeInterval(-14400), ended: now.addingTimeInterval(-14378), mode: "dry-run")
        let t4 = TaskRecord(id: "5", title: "Book Thursday 3 pm with Sam", state: "stopped", started: now.addingTimeInterval(-90000), ended: now.addingTimeInterval(-89991), mode: "background")
        s.tasks = [current, t1, t2, t3, t4]
        return s
    }
}

struct VisualEffect: NSViewRepresentable {
    let material: NSVisualEffectView.Material
    func makeNSView(context: Context) -> NSVisualEffectView {
        let v = NSVisualEffectView()
        v.material = material
        v.blendingMode = .behindWindow
        v.state = .active
        return v
    }
    func updateNSView(_ v: NSVisualEffectView, context: Context) {}
}
