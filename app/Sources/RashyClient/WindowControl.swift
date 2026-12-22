import AppKit
import ApplicationServices
import Foundation
import RashyCore

/// macOS window control for the `window` command lines. Pure planning maps
/// screenshot pixels to Quartz points through the frame's `Mapping`; execution
/// acts on the target app's key window through the Accessibility API
/// (`kAXPositionAttribute`, `kAXSizeAttribute`, zoom and close buttons), with
/// an AppleScript (System Events) fallback for windows that do not expose
/// settable AX frame attributes or buttons (some Electron/Chromium apps).
///
/// Hook in `Executor.execute(_:mapping:)` (right after the `copyRegion` line):
///
///     if let out = WindowControl.execute(cmd, mapping: mapping, targetApp: targetApp, mode: mode) { return out }
public enum WindowControl {
    public enum Failure: Error, Equatable, Sendable {
        case notAWindow
        case noFrameMapping
        case noTargetApp
        case noWindow
        case invalidFrame
    }

    /// What a window command asks for, in Quartz global points.
    public enum Action: Equatable, Sendable {
        case move(to: CGPoint)
        case resize(to: CGSize)
        case maximize(CGRect)
        case close
    }

    public struct Plan: Equatable, Sendable {
        public var action: Action

        public init(action: Action) { self.action = action }
    }

    /// Pure planning: `window` screenshot pixels are converted through the
    /// frame mapping; `window` is the window's current frame and `visible`
    /// the usable area of its display (both Quartz global points).
    public static func plan(_ cmd: Command, mapping: Mapping?, window: CGRect, visible: CGRect) throws -> Plan {
        switch cmd {
        case .windowMove(let x, let y):
            guard let m = mapping else { throw Failure.noFrameMapping }
            let g = m.toGlobalCorner(Double(x), Double(y))
            return Plan(action: .move(to: CGPoint(x: g.x, y: g.y)))
        case .windowResize(let w, let h):
            guard let m = mapping else { throw Failure.noFrameMapping }
            let d = m.scaleDelta(Double(w), Double(h))
            guard d.0.isFinite, d.1.isFinite, d.0 > 0, d.1 > 0 else { throw Failure.invalidFrame }
            return Plan(action: .resize(to: CGSize(width: d.0, height: d.1)))
        case .windowMaximize:
            let area = visible.width > 1 && visible.height > 1 ? visible : window
            guard area.width.isFinite, area.height.isFinite, area.width > 0, area.height > 0 else { throw Failure.invalidFrame }
            return Plan(action: .maximize(area))
        case .windowClose:
            return Plan(action: .close)
        default:
            throw Failure.notAWindow
        }
    }

    /// Testable seam over one target window.
    public struct Target {
        public var name: String
        public var frame: () -> CGRect?
        public var setPosition: (CGPoint) -> Bool
        public var setSize: (CGSize) -> Bool
        public var pressZoom: () -> Bool
        public var pressClose: () -> Bool
        public var runScript: (String) -> Bool

        public init(name: String, frame: @escaping () -> CGRect?, setPosition: @escaping (CGPoint) -> Bool,
                    setSize: @escaping (CGSize) -> Bool, pressZoom: @escaping () -> Bool,
                    pressClose: @escaping () -> Bool, runScript: @escaping (String) -> Bool)
        {
            self.name = name
            self.frame = frame
            self.setPosition = setPosition
            self.setSize = setSize
            self.pressZoom = pressZoom
            self.pressClose = pressClose
            self.runScript = runScript
        }
    }

    /// Replaceable environment for tests; defaults talk to the real apps.
    public struct Seams {
        public var findTargetPID: (String?) -> pid_t?
        public var makeTarget: (pid_t) -> Target?
        public var visibleFrame: (CGRect) -> CGRect?
        public var ownPID: pid_t

        public init(findTargetPID: ((String?) -> pid_t?)? = nil, makeTarget: ((pid_t) -> Target?)? = nil,
                    visibleFrame: ((CGRect) -> CGRect?)? = nil, ownPID: pid_t? = nil)
        {
            self.findTargetPID = findTargetPID ?? { name in
                if let name { return Apps.find(name)?.processIdentifier }
                return Apps.frontmost?.processIdentifier
            }
            self.makeTarget = makeTarget ?? { WindowControl.axTarget(pid: $0) }
            self.visibleFrame = visibleFrame ?? { WindowControl.liveVisibleFrame(containing: $0) }
            self.ownPID = ownPID ?? ProcessInfo.processInfo.processIdentifier
        }
    }

    /// Run a window command, or return nil when `cmd` is not one. `mode`
    /// mirrors `Executor`: Guide refuses, dry-run only plans, background and
    /// drive act.
    public static func execute(_ cmd: Command, mapping: Mapping?, targetApp: String? = nil,
                               mode: InputMode = .drive, seams: Seams = Seams()) -> ExecOutcome?
    {
        let op: String
        switch cmd {
        case .windowMove: op = "move"
        case .windowResize: op = "resize"
        case .windowMaximize: op = "maximize"
        case .windowClose: op = "close"
        default: return nil
        }
        if mode == .guide { return ExecOutcome(ok: false, error: Executor.guideRefusal, via: "none") }
        guard let pid = seams.findTargetPID(targetApp), pid != seams.ownPID else {
            return ExecOutcome(ok: false, error: "no_target_app", via: "none")
        }
        guard let target = seams.makeTarget(pid), let current = target.frame() else {
            return ExecOutcome(ok: false, error: "no_window", via: "none")
        }
        let visible = seams.visibleFrame(current) ?? current
        let planned: Plan
        do {
            planned = try WindowControl.plan(cmd, mapping: mapping, window: current, visible: visible)
        } catch Failure.noFrameMapping {
            return ExecOutcome(ok: false, error: "no_frame_mapping", via: "none")
        } catch {
            return ExecOutcome(ok: false, error: "window_failed", via: "none")
        }
        if mode == .dryRun {
            return ExecOutcome(ok: true, via: "dry-run",
                               observed: ["op": op, "target": frameName(targetFrame(for: planned, current: current))])
        }
        let applied = apply(planned, target: target, current: current)
        var observed = ["op": op]
        if let name = applied.frame.map(frameName) { observed["frame"] = name }
        return ExecOutcome(ok: applied.ok, error: applied.error, via: applied.via, observed: observed)
    }

    static func targetFrame(for plan: Plan, current: CGRect) -> CGRect {
        switch plan.action {
        case .move(let p): return CGRect(origin: p, size: current.size)
        case .resize(let s): return CGRect(origin: current.origin, size: s)
        case .maximize(let r): return r
        case .close: return current
        }
    }

    // MARK: - Live Accessibility target

    /// The target app's key window (focused, else main, else first).
    public static func axTarget(pid: pid_t) -> Target? {
        let app = AXNode.application(pid: pid)
        guard let window = keyWindow(of: app) else { return nil }
        let name = NSRunningApplication(processIdentifier: pid)?.localizedName ?? ""
        return Target(
            name: name,
            frame: { window.frame },
            setPosition: { point in
                var p = point
                guard let v = AXValueCreate(.cgPoint, &p) else { return false }
                return window.set(kAXPositionAttribute, v)
            },
            setSize: { size in
                var s = size
                guard let v = AXValueCreate(.cgSize, &s) else { return false }
                return window.set(kAXSizeAttribute, v)
            },
            pressZoom: { button(window, kAXZoomButtonAttribute)?.perform(kAXPressAction) ?? false },
            pressClose: { button(window, kAXCloseButtonAttribute)?.perform(kAXPressAction) ?? false },
            runScript: { AppleScript.run($0) }
        )
    }

    static func keyWindow(of app: AXNode) -> AXNode? {
        for name in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
            guard let v = app.attr(name), CFGetTypeID(v) == AXUIElementGetTypeID() else { continue }
            return AXNode(v as! AXUIElement)
        }
        return app.allWindows.first
    }

    static func button(_ window: AXNode, _ attribute: String) -> AXNode? {
        guard let v = window.attr(attribute), CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
        return AXNode(v as! AXUIElement)
    }

    /// The usable area of the display holding the window (Quartz points).
    public static func liveVisibleFrame(containing window: CGRect) -> CGRect? {
        let displays = Displays.all()
        let center = CGPoint(x: window.midX, y: window.midY)
        guard let d = OverlayGeometry.display(for: center, in: displays) else { return nil }
        return Displays.visibleFrame(of: d)
    }

    // MARK: - Applying

    struct Applied {
        var ok: Bool
        var error: String?
        var via: String
        var frame: CGRect?
    }

    static let tolerance: Double = 2.0

    static func closeEnough(_ got: CGRect, _ want: CGRect, tolerance: Double = tolerance) -> Bool {
        abs(got.minX - want.minX) <= tolerance && abs(got.minY - want.minY) <= tolerance
            && abs(got.width - want.width) <= tolerance && abs(got.height - want.height) <= tolerance
    }

    static func frameName(_ r: CGRect) -> String {
        String(format: "%.1f,%.1f,%.1f,%.1f", r.minX, r.minY, r.width, r.height)
    }

    static func apply(_ plan: Plan, target: Target, current: CGRect) -> Applied {
        switch plan.action {
        case .move(let origin):
            let want = CGRect(origin: origin, size: current.size)
            let accepted = target.setPosition(origin)
            let after = target.frame()
            if accepted, let after, closeEnough(after, want) || after != current {
                return Applied(ok: true, via: "ax-window", frame: after)
            }
            let ran = target.runScript(moveScript(app: target.name, origin: origin))
            let scripted = target.frame()
            if ran { return Applied(ok: true, via: "ax-window-script", frame: scripted ?? after) }
            if accepted {
                return Applied(ok: true, via: "ax-window", frame: after)
            }
            return Applied(ok: false, error: "window_move_failed", via: "none", frame: after)
        case .resize(let size):
            let want = CGRect(origin: current.origin, size: size)
            let accepted = target.setSize(size)
            let after = target.frame()
            if accepted, let after, closeEnough(after, want) || after != current {
                return Applied(ok: true, via: "ax-window", frame: after)
            }
            let ran = target.runScript(resizeScript(app: target.name, size: size))
            let scripted = target.frame()
            if ran { return Applied(ok: true, via: "ax-window-script", frame: scripted ?? after) }
            if accepted {
                return Applied(ok: true, via: "ax-window", frame: after)
            }
            return Applied(ok: false, error: "window_resize_failed", via: "none", frame: after)
        case .maximize(let want):
            let p = target.setPosition(want.origin)
            let s = target.setSize(want.size)
            if p || s { _ = target.setPosition(want.origin) }  // resizing can shift the origin
            let after = target.frame()
            if (p || s), let after, closeEnough(after, want) || after != current {
                return Applied(ok: true, via: "ax-window", frame: after)
            }
            if target.pressZoom() { return Applied(ok: true, via: "ax-zoom", frame: target.frame() ?? after) }
            let ran = target.runScript(frameScript(app: target.name, frame: want))
            let scripted = target.frame()
            if ran { return Applied(ok: true, via: "ax-window-script", frame: scripted ?? after) }
            if p || s { return Applied(ok: true, via: "ax-window", frame: after) }
            return Applied(ok: false, error: "window_maximize_failed", via: "none", frame: after)
        case .close:
            if target.pressClose() { return Applied(ok: true, via: "ax-window", frame: nil) }
            if target.runScript(closeScript(app: target.name)) {
                return Applied(ok: true, via: "ax-window-script", frame: nil)
            }
            return Applied(ok: false, error: "window_close_failed", via: "none", frame: nil)
        }
    }

    // MARK: - AppleScript fallback

    public static func scriptQuote(_ s: String) -> String {
        "\"" + s.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"") + "\""
    }

    static func processClause(_ app: String) -> String {
        "tell application \"System Events\" to tell process \(scriptQuote(app))"
    }

    public static func moveScript(app: String, origin: CGPoint) -> String {
        "\(processClause(app)) to set position of window 1 to {\(Int(origin.x.rounded())), \(Int(origin.y.rounded()))}"
    }

    public static func resizeScript(app: String, size: CGSize) -> String {
        "\(processClause(app)) to set size of window 1 to {\(Int(size.width.rounded())), \(Int(size.height.rounded()))}"
    }

    public static func frameScript(app: String, frame: CGRect) -> String {
        let clause = processClause(app)
        let x = Int(frame.minX.rounded()), y = Int(frame.minY.rounded())
        let w = Int(frame.width.rounded()), h = Int(frame.height.rounded())
        return "\(clause)\nset position of window 1 to {\(x), \(y)}\nset size of window 1 to {\(w), \(h)}\nend tell"
    }

    public static func closeScript(app: String) -> String {
        "\(processClause(app)) to click (first button of window 1 whose subrole is \"AXCloseButton\")"
    }

    enum AppleScript {
        static func run(_ script: String, timeout: TimeInterval = 2.0) -> Bool {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            p.arguments = ["-e", script]
            p.standardOutput = FileHandle.nullDevice
            p.standardError = FileHandle.nullDevice
            let done = DispatchSemaphore(value: 0)
            p.terminationHandler = { _ in done.signal() }
            do {
                try p.run()
            } catch {
                return false
            }
            if done.wait(timeout: .now() + timeout) == .timedOut {
                p.terminate()
                return false
            }
            return p.terminationStatus == 0
        }
    }
}
