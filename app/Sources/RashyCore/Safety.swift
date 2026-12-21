import Foundation

/// Monotonic session clock in seconds; starts at 0 on `session.create`.
public final class SessionClock: @unchecked Sendable {
    private let start: UInt64
    public init() { start = DispatchTime.now().uptimeNanoseconds }
    public init(startNanos: UInt64) { start = startNanos }
    public func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds &- start) / 1e9 }
    public func ms(since t: Double) -> Double { (now() - t) * 1000 }
    /// A host-time instant (mach_absolute_time ticks, as ScreenCaptureKit's
    /// displayTime) on this clock; nil before the clock started.
    public func at(hostTicks: UInt64) -> Double? {
        var tb = mach_timebase_info_data_t()
        guard mach_timebase_info(&tb) == 0, tb.denom != 0 else { return nil }
        let nanos = UInt64((Double(hostTicks) * Double(tb.numer) / Double(tb.denom)).rounded())
        return at(uptimeNanos: nanos)
    }
    /// An uptime instant in nanoseconds (DispatchTime's) on this clock; nil before the clock started.
    public func at(uptimeNanos: UInt64) -> Double? {
        uptimeNanos >= start ? Double(uptimeNanos - start) / 1e9 : nil
    }
}

/// Esc twice within `window` seconds stops everything. Pure logic.
public struct KillSwitch: Sendable {
    public var window: Double
    public private(set) var lastEscape: Double?
    public private(set) var reason: String?
    public var stopped: Bool { reason != nil }

    public init(window: Double = 1.0) { self.window = window }

    /// Feed an Esc key-down at time `t` (seconds). True if this one triggers the stop.
    public mutating func onEscape(at t: Double) -> Bool {
        if let last = lastEscape, t - last >= 0, t - last <= window {
            trigger("Esc pressed twice")
            lastEscape = nil
            return true
        }
        lastEscape = t
        return false
    }

    public mutating func trigger(_ why: String) { if reason == nil { reason = why } }
    public mutating func reset() {
        reason = nil
        lastEscape = nil
    }
}

/// What the listen-only tap saw, reduced to what the arbiter needs.
public struct ObservedInput: Equatable, Sendable {
    public enum Kind: String, Sendable { case keyDown, keyUp, flagsChanged, mouseDown, mouseUp, mouseMove, mouseDrag, scroll }
    public var kind: Kind
    public var keyCode: UInt16?
    /// kCGEventSourceUserData of the event; Rashy tags its own events.
    public var userData: Int64
    public var time: Double
    /// Pointer location (Quartz global points) for mouse events, when known.
    public var x: Double?
    public var y: Double?
    /// Modifier state after a `flagsChanged` event (device-independent
    /// modifier bits of its CGEventFlags), when known.
    public var flags: UInt64?

    public init(kind: Kind, keyCode: UInt16? = nil, userData: Int64 = 0, time: Double, x: Double? = nil, y: Double? = nil,
                flags: UInt64? = nil) {
        self.kind = kind
        self.keyCode = keyCode
        self.userData = userData
        self.time = time
        self.x = x
        self.y = y
        self.flags = flags
    }

    public var isOurs: Bool { userData == Rashy.eventTag }
}

/// Decides what user input means for a running agent (user priority rules).
///
/// - Agent-tagged events are ignored.
/// - Esc twice within 1 s: `.killAll` (NACK scope "escape").
/// - Any other user key or mouse button/scroll while commands are in flight:
///   `.interrupt` (NACK scope "user-input").
/// - A `flagsChanged` event whose modifier state equals the last known one
///   changes nothing and is ignored. Keyboard remappers such as
///   Karabiner-Elements post such untagged events when the frontmost app
///   changes (#371). A real modifier press or release changes the state and
///   interrupts like any other key.
/// - Plain mouse motion interrupts only past `moveThreshold` events inside
///   `moveWindow` seconds, so a bumped trackpad does not stop a task, and,
///   when `minTravel` is above 0, only once that motion covers `minTravel`
///   points in a straight line (the pointer tolerance, `PointerTolerance`).
public struct InputArbiter: Sendable {
    public enum Decision: Equatable, Sendable { case ignore, interrupt, killAll }

    public var killSwitch = KillSwitch()
    public var moveThreshold = 3
    public var moveWindow = 0.25
    /// Straight-line travel (points) from the oldest motion event inside the
    /// window to the newest one before motion counts; 0 = any distance.
    /// Without locations on the events the count alone decides.
    public var minTravel = 0.0
    private var moves: [(time: Double, x: Double?, y: Double?)] = []
    public private(set) var lastUserInput: Double?
    /// Modifier state from the last untagged `flagsChanged` event that
    /// carried one; nothing held at start.
    public private(set) var lastFlags: UInt64 = 0

    public init() {}

    public init(tolerance: PointerTolerance) {
        apply(tolerance)
    }

    /// Use the motion rule of `t`. `.standard` is the rule above with its
    /// defaults (3 events in 0.25 s, any distance).
    public mutating func apply(_ t: PointerTolerance) {
        moveThreshold = t.moveThreshold
        moveWindow = t.moveWindow
        minTravel = t.minTravel
        moves.removeAll()
    }

    public mutating func observe(_ e: ObservedInput, agentBusy: Bool) -> Decision {
        if e.isOurs { return .ignore }
        if e.kind == .flagsChanged, let f = e.flags {
            let unchanged = f == lastFlags
            lastFlags = f
            if unchanged { return .ignore }
        }
        if e.kind == .keyDown, e.keyCode == Keys.escapeKeyCode {
            lastUserInput = e.time
            if killSwitch.onEscape(at: e.time) { return .killAll }
            return agentBusy ? .interrupt : .ignore
        }
        lastUserInput = e.time
        guard agentBusy else { return .ignore }
        switch e.kind {
        case .keyDown, .mouseDown, .scroll, .mouseDrag, .flagsChanged:
            return .interrupt
        case .mouseMove:
            moves = moves.filter { e.time - $0.time <= moveWindow } + [(e.time, e.x, e.y)]
            guard moves.count >= moveThreshold else { return .ignore }
            guard minTravel > 0, let a = moves.first, let ax = a.x, let ay = a.y, let bx = e.x, let by = e.y else {
                return .interrupt
            }
            return hypot(bx - ax, by - ay) >= minTravel ? .interrupt : .ignore
        case .keyUp, .mouseUp:
            return .ignore
        }
    }

    public func idleFor(now: Double) -> Double { lastUserInput.map { now - $0 } ?? .infinity }
}

/// How much pointer motion counts as "you took control" (Settings > Safety).
/// Gamepad and assistive pointers (head pointers, joysticks, eye trackers)
/// drift and jitter by themselves, which Standard can read as a takeover.
///
/// - `standard` (default): 3 motion events within 0.25 s, any distance:
///   exactly the rule before this setting existed.
/// - `sensitive`: 2 motion events within 0.25 s.
/// - `assistive`: 3 motion events within 0.5 s that also travel at least
///   48 points in a straight line, so drift and jitter in place never stop a
///   task while a deliberate move (about 100 points a second or faster) does.
///
/// Only motion changes: a click, key, scroll or drag by the user interrupts
/// in every tolerance, and Esc twice always stops everything. Drive and
/// Dry-run use the chosen tolerance; Background keeps Standard
/// (`effective(for:)`).
public enum PointerTolerance: String, CaseIterable, Codable, Sendable {
    case sensitive, standard, assistive

    public var moveThreshold: Int { self == .sensitive ? 2 : 3 }
    public var moveWindow: Double { self == .assistive ? 0.5 : 0.25 }
    public var minTravel: Double { self == .assistive ? 48 : 0 }

    public var title: String {
        switch self {
        case .sensitive: return "Sensitive"
        case .standard: return "Standard"
        case .assistive: return "Assistive"
        }
    }

    public var note: String {
        switch self {
        case .sensitive: return "The smallest pointer move stops a task."
        case .standard: return "A short pointer move stops a task."
        case .assistive: return "For gamepad, head and other assistive pointers: drift is ignored, a deliberate move still stops a task."
        }
    }

    /// The tolerance takeover detection uses in `mode`: the chosen one in
    /// Drive and Dry-run, Standard in Background.
    public func effective(for mode: InputMode) -> PointerTolerance {
        mode == .background ? .standard : self
    }
}

/// A frame's coarse luma fingerprint: `cols` x `rows` samples over a
/// `width` x `height` frame in frame pixels (the same grid FrameGate samples
/// to detect change). Kept on the client: it lets a stale-target check compare
/// the patch around the target between the frame the command was written
/// against and the newest frame, instead of trusting a screen-wide bounding
/// box of every changed cell (a playing video would cover the whole screen).
public struct FrameLuma: Equatable, Sendable {
    public let width: Int
    public let height: Int
    public let cols: Int
    public let rows: Int
    public let values: [UInt8]

    public init?(width: Int, height: Int, cols: Int, rows: Int, values: [UInt8]) {
        guard width > 0, height > 0, cols > 0, rows > 0, values.count == cols * rows else { return nil }
        self.width = width
        self.height = height
        self.cols = cols
        self.rows = rows
        self.values = values
    }
}

/// Stale-target check (PROTOCOL.md "Ordering and freshness"): drop a command
/// whose frame is older than `staleMs` when the screen changed since.
public struct FrameHistory: Sendable {
    public struct Entry: Equatable, Sendable {
        public var seq: UInt32
        public var ts: Double
        public var changedRect: [Int]?
        public var luma: FrameLuma?

        public init(seq: UInt32, ts: Double, changedRect: [Int]?, luma: FrameLuma? = nil) {
            self.seq = seq
            self.ts = ts
            self.changedRect = changedRect
            self.luma = luma
        }
    }

    public var staleMs: Double
    public var capacity: Int
    public private(set) var entries: [Entry] = []

    public init(staleMs: Double = 1500, capacity: Int = 64) {
        self.staleMs = staleMs
        self.capacity = capacity
    }

    public mutating func record(seq: UInt32, ts: Double, changedRect: [Int]?, luma: FrameLuma? = nil) {
        entries.append(Entry(seq: seq, ts: ts, changedRect: changedRect, luma: luma))
        if entries.count > capacity { entries.removeFirst(entries.count - capacity) }
    }

    public var latest: Entry? { entries.last }

    /// How far around the click point the luma patch reaches: the target the
    /// click lands on lives here. Animations beyond it (a video right below a
    /// header search box, a spinner across the window) must not block the
    /// click. The brain also compares the raw pixels ±8 px at dispatch.
    public static let patchRadius = 16

    /// True when the command written against `seq` should be dropped. `point`
    /// is the command's target in frame pixels; when given, only changes in a
    /// small patch around it count. With luma fingerprints on both the base
    /// and the newest frame, that patch is compared cell by cell: an
    /// animation elsewhere on the screen (a video, a spinner, a ticker) never
    /// touches it. Without fingerprints, the older changed-rect check applies
    /// with `radius`.
    public func isStale(seq: UInt32?, now: Double, point: (x: Int, y: Int)? = nil, radius: Int = 48, threshold: Int = 6)
        -> Bool
    {
        guard let seq, let base = entries.first(where: { $0.seq == seq }) else { return false }
        guard (now - base.ts) * 1000 > staleMs else { return false }
        let later = entries.filter { $0.seq > seq }
        guard let latest = later.last else { return false }
        guard let p = point else { return true }
        if let a = base.luma, let b = latest.luma {
            // A different frame size or crop: the point the command names no
            // longer maps to the same screen place.
            guard a.width == b.width, a.height == b.height else { return true }
            return Self.patchChanged(a, b, x: p.x, y: p.y, radius: min(radius, Self.patchRadius), threshold: threshold)
        }
        for e in later {
            guard let r = e.changedRect else { return true }  // unknown region: assume it changed
            if r.isEmpty { continue }  // heartbeat: nothing changed since the previous frame
            guard r.count == 4 else { return true }
            let hit = p.x + radius >= r[0] && p.x - radius <= r[0] + r[2] && p.y + radius >= r[1] && p.y - radius <= r[1] + r[3]
            if hit { return true }
        }
        return false
    }

    /// Whether the target patch in `a` differs from `b`. A lone blinking caret
    /// changes only a few grid cells (about one column by a few rows), while a
    /// moved, covered or replaced target changes a meaningful share (15%) of
    /// the patch; changes under that floor do not make the target stale.
    static func patchChanged(_ a: FrameLuma, _ b: FrameLuma, x: Int, y: Int, radius: Int, threshold: Int) -> Bool {
        let fx = Double(x), fy = Double(y), r = Double(max(0, radius))
        guard fx + r >= 0, fx - r <= Double(a.width - 1), fy + r >= 0, fy - r <= Double(a.height - 1) else { return false }
        guard let cols = patchCells(point: fx, radius: r, size: a.width, cells: a.cols),
              let rows = patchCells(point: fy, radius: r, size: a.height, cells: a.rows)
        else { return false }
        let cells = (cols.hi - cols.lo + 1) * (rows.hi - rows.lo + 1)
        let minimum = max(2, (cells * 3 + 19) / 20)  // ceil(15% of the patch)
        var changed = 0
        for row in rows.lo...rows.hi {
            let base = row * a.cols
            for c in cols.lo...cols.hi where abs(Int(a.values[base + c]) - Int(b.values[base + c])) > threshold {
                changed += 1
                if changed >= minimum { return true }
            }
        }
        return false
    }

    /// Grid cells whose sampled pixel (FrameGate.grid samples cell centers)
    /// lies within `radius` of `point` along one axis, or nil when the patch
    /// is off the frame.
    static func patchCells(point: Double, radius: Double, size: Int, cells: Int) -> (lo: Int, hi: Int)? {
        guard size > 0, cells > 0 else { return nil }
        let lo = max(0.0, point - radius), hi = min(Double(size - 1), point + radius)
        guard lo <= hi else { return nil }
        func sample(_ c: Int) -> Int { min(size - 1, (c * size + size / 2) / cells) }
        var c0 = min(cells - 1, max(0, Int(lo * Double(cells) / Double(size))))
        var c1 = min(cells - 1, max(0, Int(hi * Double(cells) / Double(size))))
        while c0 < c1, Double(sample(c0)) < lo { c0 += 1 }
        while c1 > c0, Double(sample(c1)) > hi { c1 -= 1 }
        guard Double(sample(c0)) >= lo, Double(sample(c1)) <= hi else { return nil }
        return (c0, c1)
    }
}
