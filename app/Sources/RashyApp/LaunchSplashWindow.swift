import AppKit
import RashyClient
import SwiftUI

/// The splash window: a landscape, resizable dark window with a hidden title
/// bar. Escape, Tab, Space and Return are routed to the splash model before
/// AppKit's key handling, while Command shortcuts still go to the menu.
final class LaunchSplashWindow: NSWindow {
    var onKey: ((SplashKey, Bool) -> Bool)?
    private var closeDelegate: LaunchSplashWindowDelegate?

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, let key = Self.splashKey(event),
           event.modifierFlags.intersection([.command, .control, .option]).isEmpty {
            if onKey?(key, event.modifierFlags.contains(.shift)) == true { return }
        }
        super.sendEvent(event)
    }

    func installCloseHandler(_ handler: @escaping () -> Void) {
        let delegate = LaunchSplashWindowDelegate()
        delegate.onClose = handler
        closeDelegate = delegate
        self.delegate = delegate
    }

    static func splashKey(forKeyCode code: UInt16) -> SplashKey? {
        switch code {
        case 53: return .escape
        case 36, 76: return .returnKey
        case 49: return .space
        case 48: return .tab
        default: return nil
        }
    }

    private static func splashKey(_ event: NSEvent) -> SplashKey? {
        splashKey(forKeyCode: event.keyCode)
    }
}

final class LaunchSplashWindowDelegate: NSObject, NSWindowDelegate {
    var onClose: () -> Void = {}

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        onClose()
        return false
    }
}

enum LaunchSplashWindowSpec {
    static let defaultSize = NSSize(width: 1040, height: 640)
    static let minSize = NSSize(width: 680, height: 440)

    static func fittedSize(in visible: NSRect) -> NSSize {
        NSSize(width: min(defaultSize.width, max(minSize.width, visible.width - 96)),
               height: min(defaultSize.height, max(minSize.height, visible.height - 96)))
    }
}

@MainActor
enum LaunchSplashWindowFactory {
    static func make(model: LaunchSplashModel, onClose: @escaping () -> Void,
                     onKey: @escaping (SplashKey, Bool) -> Void) -> LaunchSplashWindow {
        let w = LaunchSplashWindow(contentRect: NSRect(origin: .zero, size: LaunchSplashWindowSpec.defaultSize),
                                   styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                                   backing: .buffered, defer: false)
        w.title = "Rashy"
        w.titleVisibility = .hidden
        w.titlebarAppearsTransparent = true
        w.appearance = NSAppearance(named: .darkAqua)
        w.backgroundColor = NSColor(srgbRed: 8 / 255, green: 11 / 255, blue: 16 / 255, alpha: 1)
        w.isOpaque = true
        w.isReleasedWhenClosed = false
        w.isMovableByWindowBackground = true
        w.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        w.minSize = LaunchSplashWindowSpec.minSize
        w.contentViewController = NSHostingController(rootView: LaunchSplashView(model: model))
        if let visible = NSScreen.main?.visibleFrame {
            w.setContentSize(LaunchSplashWindowSpec.fittedSize(in: visible))
        } else {
            w.setContentSize(LaunchSplashWindowSpec.defaultSize)
        }
        w.center()
        w.setAccessibilityLabel("Rashy launch splash")
        w.installCloseHandler(onClose)
        w.onKey = { key, shift in
            onKey(key, shift)
            return true
        }
        return w
    }
}

/// `RashyApp --render-splash DIR`: key moments to 2x PNGs with SwiftUI's
/// ImageRenderer. No window, no screen capture permission, no brain.
@MainActor
enum LaunchSplashRender {
    struct Shot {
        let name: String
        let size: CGSize
        var time: Double?
        var reduceMotion = false
        var focused: SplashControl? = .continueButton
        var pressed: SplashControl?
    }

    static let shots: [Shot] = [
        Shot(name: "01-nebula", size: CGSize(width: 1040, height: 640), time: 1.35),
        Shot(name: "02-nebula-fade", size: CGSize(width: 1040, height: 640), time: 2.95),
        Shot(name: "03-blackout", size: CGSize(width: 1040, height: 640), time: 3.42),
        Shot(name: "04-luffy-arrival", size: CGSize(width: 1040, height: 640), time: 3.74),
        Shot(name: "05-luffy-midflight", size: CGSize(width: 1040, height: 640), time: 3.95),
        Shot(name: "06-final", size: CGSize(width: 1040, height: 640), time: 6.3),
        Shot(name: "07-reduced-motion", size: CGSize(width: 1040, height: 640), reduceMotion: true),
        Shot(name: "08-final-small", size: CGSize(width: 720, height: 460), time: 6.3),
        Shot(name: "09-final-large", size: CGSize(width: 1440, height: 900), time: 6.3),
        Shot(name: "10-continue-pressed", size: CGSize(width: 1040, height: 640), time: 6.3,
             focused: .continueButton, pressed: .continueButton),
        Shot(name: "11-skip-focused", size: CGSize(width: 1040, height: 640), time: 6.3, focused: .skip),
    ]

    static func run(to dir: String) -> Bool {
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        app.appearance = NSAppearance(named: .darkAqua)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        var ok = true
        for shot in shots {
            let timeline = SplashTimeline.desktop
            let look = shot.reduceMotion
                ? timeline.finalLook()
                : timeline.look(at: shot.time ?? timeline.total, reduceMotion: false)
            let stage = LaunchSplashStage(look: look, focused: shot.focused, pressed: shot.pressed,
                                          reduceMotion: shot.reduceMotion)
                .frame(width: shot.size.width, height: shot.size.height)
                .environment(\.colorScheme, .dark)
            let renderer = ImageRenderer(content: stage)
            renderer.scale = 2
            var image: CGImage?
            let appearance = NSAppearance(named: .darkAqua) ?? NSAppearance.currentDrawing()
            appearance.performAsCurrentDrawingAppearance { image = renderer.cgImage }
            let file = out.appendingPathComponent("\(shot.name)-\(Int(shot.size.width))x\(Int(shot.size.height)).png")
            guard let image, let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]),
                  (try? png.write(to: file)) != nil else {
                print("failed \(file.path)")
                ok = false
                continue
            }
            print(file.path)
        }
        return ok
    }
}
