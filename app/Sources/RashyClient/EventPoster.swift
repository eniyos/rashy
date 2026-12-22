import AppKit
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
        case .noPostAccess: return "no permission to post events (Accessibility)"
        }
    }
}

/// Records events instead of posting them (dry-run and tests).
public final class RecordingPoster: EventPoster {
    public private(set) var log: [(OSEvent, PostTarget)] = []
    /// Called after each recorded event; tests use it to simulate the target app.
    public var onPost: ((OSEvent) -> Void)?
    public init() {}
    public func post(_ e: OSEvent, to target: PostTarget) throws {
        log.append((e, target))
        onPost?(e)
    }
    public func clear() { log.removeAll() }
}

/// One pasteboard item's types and data, copied so the clipboard can be put
/// back exactly as it was after a typing paste fallback.
public struct PasteboardEntry: Equatable, Sendable {
    public var type: String
    public var data: Data
    public init(type: String, data: Data) {
        self.type = type
        self.data = data
    }
}

public struct PasteboardSnapshot: Equatable, Sendable {
    public var items: [[PasteboardEntry]]
    public init(items: [[PasteboardEntry]]) { self.items = items }
}

/// The general clipboard, replaceable in tests.
public protocol Clipboard: AnyObject {
    func snapshot() -> PasteboardSnapshot
    func setString(_ text: String)
    func restore(_ snapshot: PasteboardSnapshot)
}

public final class SystemClipboard: Clipboard {
    let board: NSPasteboard

    public init(board: NSPasteboard = .general) { self.board = board }

    public func snapshot() -> PasteboardSnapshot {
        let items: [[PasteboardEntry]] = (board.pasteboardItems ?? []).map { item in
            item.types.compactMap { type in
                item.data(forType: type).map { PasteboardEntry(type: type.rawValue, data: $0) }
            }
        }
        return PasteboardSnapshot(items: items)
    }

    public func setString(_ text: String) {
        board.clearContents()
        board.setString(text, forType: .string)
    }

    public func restore(_ snapshot: PasteboardSnapshot) {
        board.clearContents()
        let items = snapshot.items.map { entries -> NSPasteboardItem in
            let item = NSPasteboardItem()
            for entry in entries { item.setData(entry.data, forType: NSPasteboard.PasteboardType(entry.type)) }
            return item
        }
        if !items.isEmpty { board.writeObjects(items) }
    }
}

/// Builds CGEvents tagged with `Rashy.eventTag` and posts them.
public final class CGEventPoster: EventPoster {
    let source: CGEventSource?
    /// Last position we sent to each target, used for button events without coordinates.
    var lastPoint: [PostTarget: CGPoint] = [:]

    public init() {
        source = CGEventSource(stateID: .privateState)
        source?.userData = Rashy.eventTag
        // Let our events through right after real user input.
        source?.localEventsSuppressionInterval = 0
    }

    public static var canPost: Bool { CGPreflightPostEventAccess() }

    /// kCGMouseEventWindowUnderMousePointer(ThatCanHandleThisEvent).
    static let windowUnderPointer = CGEventField(rawValue: 91)!
    static let windowThatCanHandle = CGEventField(rawValue: 92)!

    /// The target app's on-screen window under `p`, else its frontmost normal window.
    public static func windowID(pid: pid_t, at p: CGPoint) -> CGWindowID? {
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return nil
        }
        var fallback: CGWindowID?
        for w in info {
            guard (w[kCGWindowOwnerPID as String] as? pid_t) == pid, (w[kCGWindowLayer as String] as? Int) == 0,
                let id = w[kCGWindowNumber as String] as? CGWindowID,
                let b = w[kCGWindowBounds as String] as? [String: CGFloat]
            else { continue }
            let r = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
            if r.contains(p) { return id }
            if fallback == nil { fallback = id }
        }
        return fallback
    }

    func tag(_ ev: CGEvent, flags: UInt64) {
        ev.setIntegerValueField(.eventSourceUserData, value: Rashy.eventTag)
        ev.flags = CGEventFlags(rawValue: flags)
    }

    func deliver(_ ev: CGEvent, _ target: PostTarget) {
        switch target {
        case .system: ev.post(tap: .cghidEventTap)
        case .process(let pid): ev.postToPid(pid)
        }
    }

    /// One unicode chunk of at most `EventPlanner.typeChunk` UTF-16 units as a
    /// key-down/key-up pair. `EventPlanner.typeUnits` guarantees the limit.
    func postUnicode(_ text: String, flags: UInt64, to target: PostTarget) throws {
        let units = Array(text.utf16)
        guard !units.isEmpty, units.count <= EventPlanner.typeChunk else { throw PostError.createFailed("unicode") }
        for down in [true, false] {
            guard let ev = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else {
                throw PostError.createFailed("unicode")
            }
            units.withUnsafeBufferPointer { ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: $0.baseAddress) }
            tag(ev, flags: flags)
            deliver(ev, target)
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
            if case .process(let pid) = target, let wid = Self.windowID(pid: pid, at: point) {
                // Events posted to a process skip the window server's hit test;
                // without a window number AppKit cannot route the click.
                ev.setIntegerValueField(Self.windowUnderPointer, value: Int64(wid))
                ev.setIntegerValueField(Self.windowThatCanHandle, value: Int64(wid))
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
            let text = e.text ?? ""
            guard !text.isEmpty else { return }
            // A raw unicode event may arrive with any length: one CGEvent takes
            // at most 20 UTF-16 units, so split it here too and send newlines
            // and tabs as Return and Tab key events.
            for unit in EventPlanner.typeUnits(text, flags: e.flags) {
                if unit.events.count == 1, unit.events[0].kind == .unicode {
                    try postUnicode(unit.text, flags: e.flags, to: target)
                } else {
                    for sub in unit.events { try post(sub, to: target) }
                }
            }
        case .scroll:
            guard let ev = CGEvent(scrollWheelEvent2Source: source, units: .line, wheelCount: 2, wheel1: Int32(e.dy), wheel2: Int32(e.dx), wheel3: 0) else {
                throw PostError.createFailed("scroll")
            }
            ev.location = point
            tag(ev, flags: e.flags)
            deliver(ev, target)
        }
    }
}
