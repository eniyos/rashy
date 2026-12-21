import ApplicationServices
import CoreGraphics
import Foundation
import RashyCore

/// Where OS events go.
public enum PostTarget: Hashable, Sendable {
    /// The HID event stream (drive mode): moves the real pointer.
    case system
    /// One process (background mode): the real pointer does not move.
    case process(pid_t)
}

public protocol EventPoster: AnyObject {
    func post(_ e: OSEvent, to target: PostTarget) throws
}

public enum PostError: Error, CustomStringConvertible, Equatable {
    case createFailed(String)
    case noPostAccess
    public var description: String {
        switch self {
        case .createFailed(let k): return "could not create \(k) event"
        case .noPostAccess: return "no_post_access: macOS has not allowed Rashy to post events (Accessibility), so nothing was sent"
        }
    }
}

/// Records events instead of posting them (dry-run and tests).
public final class RecordingPoster: EventPoster {
    public private(set) var log: [(OSEvent, PostTarget)] = []
    public init() {}
    public func post(_ e: OSEvent, to target: PostTarget) throws { log.append((e, target)) }
    public func clear() { log.removeAll() }
}

/// Builds CGEvents tagged with `Rashy.eventTag` and posts them.
public final class CGEventPoster: EventPoster {
    let source: CGEventSource?
    /// Last position we sent to each target, used for button events without coordinates.
    var lastPoint: [PostTarget: CGPoint] = [:]
    /// Whether macOS lets this process post events right now. Posting without
    /// the grant is silently dropped by the system, so every post checks it
    /// and fails honestly instead of claiming the input landed.
    public var canPost: () -> Bool

    public init(canPost: @escaping () -> Bool = { CGPreflightPostEventAccess() }) {
        self.canPost = canPost
        source = CGEventSource(stateID: .privateState)
        source?.userData = Rashy.eventTag
        // Let our events through right after real user input.
        source?.localEventsSuppressionInterval = 0
    }

    /// Status only: never prompts.
    public static var canPost: Bool { CGPreflightPostEventAccess() }

    /// Ask macOS for post-event access. Call it when the user opts into Drive;
    /// on macOS 26 and later a preflight alone never grants it. Returns the
    /// grant's status at the moment of the call (a new grant can need a relaunch).
    @discardableResult
    public static func requestPostAccess() -> Bool {
        PostEventAccess.ensure(preflight: { CGPreflightPostEventAccess() },
                               request: { CGRequestPostEventAccess() })
    }

    /// kCGMouseEventWindowUnderMousePointer(ThatCanHandleThisEvent).
    static let windowUnderPointer = CGEventField(rawValue: 91)!
    static let windowThatCanHandle = CGEventField(rawValue: 92)!

    /// The target app's on-screen window under `p`, else its frontmost normal window.
    public static func windowID(pid: pid_t, at p: CGPoint) -> CGWindowID? {
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return nil
        }
        return windowID(pid: pid, at: p, info: info)
    }

    /// Window routing for a click, scroll or move posted to one process:
    /// the app's topmost visible window containing the point (menus, popovers
    /// and panels included), else its frontmost normal window.
    static func windowID(pid: pid_t, at p: CGPoint, info: [[String: Any]]) -> CGWindowID? {
        var fallback: CGWindowID?
        for w in info {
            guard (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid,
                  let id = (w[kCGWindowNumber as String] as? NSNumber)?.uint32Value,
                  let b = w[kCGWindowBounds as String] as? [String: CGFloat] else { continue }
            let alpha = (w[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1
            if alpha <= 0 { continue }
            let r = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
            if r.width > 0, r.height > 0, r.contains(p) { return id }
            if fallback == nil, ((w[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0) == 0 { fallback = id }
        }
        return fallback
    }

    func tag(_ ev: CGEvent, flags: UInt64) {
        ev.setIntegerValueField(.eventSourceUserData, value: Rashy.eventTag)
        ev.flags = CGEventFlags(rawValue: flags)
    }

    func routeToWindow(_ ev: CGEvent, pid: pid_t, at point: CGPoint) {
        guard let wid = Self.windowID(pid: pid, at: point) else { return }
        ev.setIntegerValueField(Self.windowUnderPointer, value: Int64(wid))
        ev.setIntegerValueField(Self.windowThatCanHandle, value: Int64(wid))
    }

    func deliver(_ ev: CGEvent, _ target: PostTarget) {
        switch target {
        case .system: ev.post(tap: .cghidEventTap)
        case .process(let pid): ev.postToPid(pid)
        }
    }

    func mouseTypes(_ b: MouseButton) -> (down: CGEventType, up: CGEventType, drag: CGEventType, cg: CGMouseButton) {
        switch b {
        case .left: return (.leftMouseDown, .leftMouseUp, .leftMouseDragged, .left)
        case .right: return (.rightMouseDown, .rightMouseUp, .rightMouseDragged, .right)
        case .middle: return (.otherMouseDown, .otherMouseUp, .otherMouseDragged, .center)
        }
    }

    func currentPoint(_ target: PostTarget) -> CGPoint {
        if let p = lastPoint[target] { return p }
        return CGEvent(source: nil)?.location ?? .zero
    }

    private var downStrokes: [String: KeyStroke] = [:]

    public func post(_ e: OSEvent, to target: PostTarget) throws {
        if e.kind != .sleep, !canPost() { throw PostError.noPostAccess }
        let point = (e.x != nil && e.y != nil) ? CGPoint(x: e.x!, y: e.y!) : currentPoint(target)
        switch e.kind {
        case .sleep:
            if e.ms > 0 { usleep(useconds_t(e.ms) * 1000) }
        case .mouseMove, .mouseDown, .mouseUp, .mouseDrag:
            let t = mouseTypes(e.button)
            let type: CGEventType
            switch e.kind {
            case .mouseMove: type = .mouseMoved
            case .mouseDown: type = t.down
            case .mouseUp: type = t.up
            default: type = t.drag
            }
            guard let ev = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: t.cg) else {
                throw PostError.createFailed(e.kind.rawValue)
            }
            if e.kind == .mouseDown || e.kind == .mouseUp {
                ev.setIntegerValueField(.mouseEventClickState, value: Int64(e.clickState))
            }
            if case .process(let pid) = target {
                // Events posted to a process skip the window server's hit test;
                // without a window number AppKit cannot route them.
                routeToWindow(ev, pid: pid, at: point)
            }
            tag(ev, flags: e.flags)
            deliver(ev, target)
            lastPoint[target] = point
        case .keyDown, .keyUp:
            // Character keys follow the user's layout (AZERTY code 0 is "q").
            guard let key = e.key, let stroke = downStrokes[key] ?? KeyboardLayout.shared.resolveStroke(key),
                let ev = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(stroke.code), keyDown: e.kind == .keyDown)
            else { throw PostError.createFailed(e.kind.rawValue) }
            tag(ev, flags: e.flags | stroke.flags)
            deliver(ev, target)
            downStrokes[key] = e.kind == .keyDown ? stroke : nil
        case .unicode:
            let units = Array((e.text ?? "").utf16)
            for down in [true, false] {
                guard let ev = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else {
                    throw PostError.createFailed("unicode")
                }
                units.withUnsafeBufferPointer { ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: $0.baseAddress) }
                tag(ev, flags: e.flags)
                deliver(ev, target)
            }
        case .scroll:
            guard let ev = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: Int32(e.dy), wheel2: Int32(e.dx), wheel3: 0) else {
                throw PostError.createFailed("scroll")
            }
            ev.location = point
            if case .process(let pid) = target { routeToWindow(ev, pid: pid, at: point) }
            tag(ev, flags: e.flags)
            deliver(ev, target)
        }
    }
}
