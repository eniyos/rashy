import AppKit
import CoreGraphics
import Foundation
import RashyCore

/// An external dictation app Rashy can drive: find it, start it if needed,
/// press and release its push-to-talk trigger, and know where to send someone
/// who does not have it. Wispr Flow is the first implementation; the capture
/// panel and the spoken-text wire seam do not depend on which one is used.
public protocol DictationProvider: AnyObject {
    var kind: DictationProviderKind { get }
    var name: String { get }
    var isInstalled: Bool { get }
    var isRunning: Bool { get }
    var trigger: DictationTrigger { get }
    var downloadPage: URL { get }
    /// Launch or bring the app forward. True when the open request was made.
    @discardableResult func open() -> Bool
}

public final class WisprFlowProvider: DictationProvider {
    public let kind: DictationProviderKind
    private let installedCheck: () -> Bool
    private let runningCheck: () -> Bool
    private let opener: () -> Bool

    public init(kind: DictationProviderKind = .wisprFlow,
                isInstalled: (() -> Bool)? = nil,
                isRunning: (() -> Bool)? = nil,
                open: (() -> Bool)? = nil) {
        self.kind = kind
        installedCheck = isInstalled ?? { WisprFlowProvider.detectedInstalled(kind) }
        runningCheck = isRunning ?? { WisprFlowProvider.detectedRunning(kind) }
        opener = open ?? { WisprFlowProvider.launch(kind) }
    }

    public var name: String { kind.displayName }
    public var isInstalled: Bool { installedCheck() }
    public var isRunning: Bool { runningCheck() }
    public var trigger: DictationTrigger { kind.trigger }
    public var downloadPage: URL { kind.downloadPage }

    @discardableResult
    public func open() -> Bool { opener() }

    /// Installed when Launch Services knows the bundle id or the usual app
    /// path has the bundle.
    public static func detectedInstalled(_ kind: DictationProviderKind = .wisprFlow) -> Bool {
        if NSWorkspace.shared.urlForApplication(withBundleIdentifier: kind.bundleIdentifier) != nil { return true }
        return FileManager.default.fileExists(atPath: "/Applications/Wispr Flow.app")
    }

    /// Running includes its companion helper, so a running Wispr Flow counts
    /// even while the main process is restarting.
    public static func detectedRunning(_ kind: DictationProviderKind = .wisprFlow) -> Bool {
        NSWorkspace.shared.runningApplications.contains { app in
            app.bundleIdentifier?.hasPrefix(kind.bundleIdentifier) == true
        }
    }

    public static func launch(_ kind: DictationProviderKind = .wisprFlow) -> Bool {
        let fallback = URL(fileURLWithPath: "/Applications/Wispr Flow.app")
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: kind.bundleIdentifier) ?? Optional(fallback),
              FileManager.default.fileExists(atPath: url.path) else { return false }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, _ in }
        return true
    }
}

/// Where the synthetic push-to-talk press and release go. Tests record the
/// calls; the app posts tagged CGEvent keyboard events at the HID tap.
public protocol DictationKeyPosting: AnyObject {
    var canPost: Bool { get }
    /// Press. False when macOS refuses event posting (no Post Events access).
    @discardableResult func postDown(_ trigger: DictationTrigger) -> Bool
    /// Release. Safe to call even when no press landed.
    func postUp(_ trigger: DictationTrigger)
}

/// Posts the provider's trigger as CGEvents tagged with `Rashy.eventTag`, so
/// Rashy's own listen-only tap ignores them while the provider's tap sees
/// them like a real key. Tracks the held trigger so a crash/quit path can
/// release it instead of leaving a modifier stuck system-wide.
public final class CGEventDictationKeyPoster: DictationKeyPosting {
    nonisolated(unsafe) public static weak var current: CGEventDictationKeyPoster?
    private let source: CGEventSource?
    private var held: DictationTrigger?

    public var canPost: Bool { CGPreflightPostEventAccess() }

    public init() {
        let s = CGEventSource(stateID: .privateState)
        s?.userData = Rashy.eventTag
        s?.localEventsSuppressionInterval = 0
        source = s
        Self.current = self
    }

    deinit { releaseHeld() }

    @discardableResult
    public func postDown(_ trigger: DictationTrigger) -> Bool {
        guard canPost else { return false }
        let ok = post(DictationKeyPlan.events(for: trigger, down: true))
        if ok { held = trigger }
        return ok
    }

    public func postUp(_ trigger: DictationTrigger) {
        if held == trigger { held = nil }
        _ = post(DictationKeyPlan.events(for: trigger, down: false))
    }

    /// Posts the release for a trigger that is still down (quit, signal, deinit).
    public func releaseHeld() {
        guard let trigger = held else { return }
        held = nil
        _ = post(DictationKeyPlan.events(for: trigger, down: false))
    }

    private func post(_ events: [DictationKeyEvent]) -> Bool {
        guard canPost, !events.isEmpty else { return false }
        for e in events {
            guard let ev = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(e.keyCode), keyDown: e.down) else {
                return false
            }
            switch e.phase {
            case .flagsChanged: ev.type = .flagsChanged
            case .keyDown: ev.type = .keyDown
            case .keyUp: ev.type = .keyUp
            }
            ev.flags = CGEventFlags(rawValue: e.flags)
            ev.setIntegerValueField(.eventSourceUserData, value: Rashy.eventTag)
            ev.post(tap: .cghidEventTap)
        }
        return true
    }
}
