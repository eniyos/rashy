import CoreGraphics
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// macOS window commands: plan screenshot pixels into Quartz points through
/// the frame mapping, then execute through an Accessibility target with an
/// AppleScript fallback. Every target here is a fake; no real window, AX call
/// or desktop automation is touched.
@Suite struct WindowControlTests {
    let retina = Mapping(frameWidth: 1280, frameHeight: 831,
                         source: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 1512, heightPt: 982, scale: 2))
    let oneX = Mapping(frameWidth: 1470, frameHeight: 956,
                       source: DisplayGeometry(id: 2, x: -1470, y: 0, widthPt: 1470, heightPt: 956, scale: 1))
    let crop = Mapping(frameWidth: 872, frameHeight: 576,
                       source: DisplayGeometry(id: 1, x: 1044, y: 662, widthPt: 436, heightPt: 288, scale: 2))
    let window = CGRect(x: 100, y: 120, width: 600, height: 400)
    let visible = CGRect(x: 0, y: 25, width: 1512, height: 957)

    final class FakeWindow: @unchecked Sendable {
        var rect: CGRect
        var positionCalls: [CGPoint] = []
        var sizeCalls: [CGSize] = []
        var zoomCalls = 0
        var closeCalls = 0
        var scripts: [String] = []
        var acceptsPosition = true
        var acceptsSize = true
        var zoomWorks = false
        var closeWorks = false
        var scriptWorks = false

        init(_ rect: CGRect) { self.rect = rect }

        var target: WindowControl.Target {
            WindowControl.Target(
                name: "FixtureApp",
                frame: { [unowned self] in self.rect },
                setPosition: { [unowned self] point in
                    self.positionCalls.append(point)
                    guard self.acceptsPosition else { return false }
                    self.rect.origin = point
                    return true
                },
                setSize: { [unowned self] size in
                    self.sizeCalls.append(size)
                    guard self.acceptsSize else { return false }
                    self.rect.size = size
                    return true
                },
                pressZoom: { [unowned self] in
                    self.zoomCalls += 1
                    if self.zoomWorks { self.rect = CGRect(x: 0, y: 0, width: 1512, height: 982) }
                    return self.zoomWorks
                },
                pressClose: { [unowned self] in
                    self.closeCalls += 1
                    return self.closeWorks
                },
                runScript: { [unowned self] script in
                    self.scripts.append(script)
                    return self.scriptWorks
                }
            )
        }

        func seams(pid: pid_t = 42, visible: CGRect, ownPID: pid_t = 99) -> WindowControl.Seams {
            WindowControl.Seams(
                findTargetPID: { _ in pid },
                makeTarget: { _ in self.target },
                visibleFrame: { _ in visible },
                ownPID: ownPID
            )
        }
    }

    // MARK: Plan

    @Test func planMovesAndResizesThroughTheFrameMapping() throws {
        let move = try WindowControl.plan(.windowMove(x: 640, y: 415), mapping: retina, window: window, visible: visible)
        guard case .move(let p) = move.action else {
            Issue.record("window move did not plan a move")
            return
        }
        #expect(abs(p.x - 640 * 1512 / 1280) <= 2 * 1512 / 1280)
        #expect(abs(p.y - 415 * 982 / 831) <= 2 * 982 / 831)

        let resize = try WindowControl.plan(.windowResize(w: 320, h: 415), mapping: retina, window: window, visible: visible)
        guard case .resize(let s) = resize.action else {
            Issue.record("window resize did not plan a resize")
            return
        }
        #expect(abs(s.width - 320 * 1512 / 1280) <= 2 * 1512 / 1280)
        #expect(abs(s.height - 415 * 982 / 831) <= 2 * 982 / 831)

        // 1x display with a negative origin: 0,0 is its top-left.
        let neg = try WindowControl.plan(.windowMove(x: 0, y: 0), mapping: oneX, window: window, visible: visible)
        guard case .move(let n) = neg.action else {
            Issue.record("not a move")
            return
        }
        #expect(abs(n.x + 1470) < 0.11 && abs(n.y) < 0.11)

        // Private-mode crop: 0,0 is the crop's top-left, not the display's.
        let cropMove = try WindowControl.plan(.windowMove(x: 100, y: 50), mapping: crop, window: window, visible: visible)
        guard case .move(let c) = cropMove.action else {
            Issue.record("not a move")
            return
        }
        #expect(abs(c.x - (1044 + 100 * 436 / 872)) <= 2 * 436 / 872)
        #expect(abs(c.y - (662 + 50 * 288 / 576)) <= 2 * 288 / 576)
        let cropResize = try WindowControl.plan(.windowResize(w: 200, h: 100), mapping: crop, window: window, visible: visible)
        guard case .resize(let cr) = cropResize.action else {
            Issue.record("not a resize")
            return
        }
        #expect(abs(cr.width - 200 * 436 / 872) <= 2 * 436 / 872)
        #expect(abs(cr.height - 100 * 288 / 576) <= 2 * 288 / 576)

        let maxPlan = try WindowControl.plan(.windowMaximize, mapping: nil, window: window, visible: visible)
        #expect(maxPlan.action == .maximize(visible))
        let close = try WindowControl.plan(.windowClose, mapping: nil, window: window, visible: visible)
        #expect(close.action == .close)
        #expect(throws: WindowControl.Failure.noFrameMapping) {
            try WindowControl.plan(.windowMove(x: 1, y: 1), mapping: nil, window: window, visible: visible)
        }
        #expect(throws: WindowControl.Failure.noFrameMapping) {
            try WindowControl.plan(.windowResize(w: 10, h: 10), mapping: nil, window: window, visible: visible)
        }
        #expect(throws: WindowControl.Failure.notAWindow) {
            try WindowControl.plan(.click(x: 1, y: 2, button: .left, count: 1), mapping: retina, window: window, visible: visible)
        }
    }

    // MARK: Execute

    @Test func moveAndResizeExecuteThroughAXPositionAndSize() throws {
        let fake = FakeWindow(window)
        let seams = fake.seams(visible: visible)
        let moved = try #require(WindowControl.execute(.windowMove(x: 640, y: 415), mapping: retina, mode: .drive, seams: seams))
        #expect(moved.ok && moved.via == "ax-window")
        let wantX = 640.0 * 1512 / 1280, wantY = 415.0 * 982 / 831
        #expect(abs(fake.rect.minX - wantX) <= 2 * 1512 / 1280)
        #expect(abs(fake.rect.minY - wantY) <= 2 * 982 / 831)
        #expect(fake.rect.size == window.size)  // moving keeps the size
        #expect(fake.positionCalls.count == 1 && fake.scripts.isEmpty)
        #expect(moved.observed["op"] == "move" && moved.observed["frame"] != nil)

        let fake2 = FakeWindow(window)
        let resized = try #require(WindowControl.execute(.windowResize(w: 320, h: 415), mapping: retina, mode: .background,
                                                         seams: fake2.seams(visible: visible)))
        #expect(resized.ok && resized.via == "ax-window")
        #expect(abs(fake2.rect.width - 320.0 * 1512 / 1280) <= 2 * 1512 / 1280)
        #expect(abs(fake2.rect.height - 415.0 * 982 / 831) <= 2 * 982 / 831)
        #expect(fake2.rect.origin == window.origin)  // resizing keeps the top-left
        #expect(fake2.sizeCalls.count == 1 && fake2.scripts.isEmpty)
    }

    @Test func maximizeUsesTheVisibleFrameThenZoomThenScript() throws {
        // AX position/size available: fills the visible display area exactly.
        let fake = FakeWindow(window)
        let out = try #require(WindowControl.execute(.windowMaximize, mapping: nil, mode: .drive, seams: fake.seams(visible: visible)))
        #expect(out.ok && out.via == "ax-window")
        #expect(fake.rect == visible)
        #expect(fake.zoomCalls == 0 && fake.scripts.isEmpty)

        // AX frame attributes refused, zoom button works.
        let zoom = FakeWindow(window)
        zoom.acceptsPosition = false
        zoom.acceptsSize = false
        zoom.zoomWorks = true
        let zoomOut = try #require(WindowControl.execute(.windowMaximize, mapping: nil, mode: .drive,
                                                         seams: zoom.seams(visible: visible)))
        #expect(zoomOut.ok && zoomOut.via == "ax-zoom" && zoom.zoomCalls == 1)
        #expect(zoom.scripts.isEmpty)

        // Neither AX frame nor zoom: AppleScript fallback sets position and size.
        let script = FakeWindow(window)
        script.acceptsPosition = false
        script.acceptsSize = false
        script.scriptWorks = true
        let scriptOut = try #require(WindowControl.execute(.windowMaximize, mapping: nil, mode: .drive,
                                                           seams: script.seams(visible: visible)))
        #expect(scriptOut.ok && scriptOut.via == "ax-window-script")
        #expect(script.scripts.count == 1)
        #expect(script.scripts[0].contains("System Events") && script.scripts[0].contains("FixtureApp"))
        #expect(script.scripts[0].contains("set position of window 1 to {0, 25}"))
        #expect(script.scripts[0].contains("set size of window 1 to {1512, 957}"))
    }

    @Test func closeUsesTheCloseButtonThenScript() throws {
        let fake = FakeWindow(window)
        fake.closeWorks = true
        let out = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive, seams: fake.seams(visible: visible)))
        #expect(out.ok && out.via == "ax-window" && fake.closeCalls == 1 && fake.scripts.isEmpty)

        let script = FakeWindow(window)
        script.scriptWorks = true
        let scriptOut = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive,
                                                           seams: script.seams(visible: visible)))
        #expect(scriptOut.ok && scriptOut.via == "ax-window-script")
        #expect(script.scripts.count == 1 && script.scripts[0].contains("AXCloseButton"))
        #expect(script.scripts[0].contains("FixtureApp"))

        let failed = FakeWindow(window)
        let bad = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive,
                                                     seams: failed.seams(visible: visible)))
        #expect(!bad.ok && bad.error == "window_close_failed" && bad.via == "none")
    }

    @Test func appleScriptFallbackWhenAXFrameAttributesAreRefused() throws {
        let fake = FakeWindow(window)
        fake.acceptsPosition = false
        fake.scriptWorks = true
        let out = try #require(WindowControl.execute(.windowMove(x: 10, y: 20), mapping: retina, mode: .drive,
                                                     seams: fake.seams(visible: visible)))
        #expect(out.ok && out.via == "ax-window-script")
        #expect(fake.scripts.count == 1 && fake.scripts[0].contains("set position of window 1"))
        #expect(fake.scripts[0].contains("FixtureApp"))

        let resize = FakeWindow(window)
        resize.acceptsSize = false
        resize.scriptWorks = true
        let r = try #require(WindowControl.execute(.windowResize(w: 100, h: 50), mapping: retina, mode: .drive,
                                                   seams: resize.seams(visible: visible)))
        #expect(r.ok && r.via == "ax-window-script")
        #expect(resize.scripts[0].contains("set size of window 1"))

        let both = FakeWindow(window)
        both.acceptsPosition = false
        let failed = try #require(WindowControl.execute(.windowMove(x: 10, y: 20), mapping: retina, mode: .drive,
                                                        seams: both.seams(visible: visible)))
        #expect(!failed.ok && failed.error == "window_move_failed")
    }

    @Test func dryRunPlansWithoutActingAndFailuresUseShortErrorCodes() throws {
        let fake = FakeWindow(window)
        let seams = fake.seams(visible: visible)
        let dry = try #require(WindowControl.execute(.windowMove(x: 640, y: 415), mapping: retina, mode: .dryRun, seams: seams))
        #expect(dry.ok && dry.via == "dry-run" && dry.observed["op"] == "move")
        #expect(fake.positionCalls.isEmpty && fake.scripts.isEmpty && fake.rect == window)
        guard let target = dry.observed["target"], let x = Double(target.split(separator: ",")[0]) else {
            Issue.record("dry-run did not report a target frame")
            return
        }
        #expect(abs(x - 640 * 1512 / 1280) <= 2 * 1512 / 1280)

        let guide = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .guide, seams: seams))
        #expect(!guide.ok && guide.error == Executor.guideRefusal && guide.via == "none")
        #expect(fake.closeCalls == 0)

        let noPID = WindowControl.Seams(findTargetPID: { _ in nil }, makeTarget: { _ in nil },
                                        visibleFrame: { _ in nil }, ownPID: 99)
        let noTarget = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive, seams: noPID))
        #expect(!noTarget.ok && noTarget.error == "no_target_app")
        let own = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive,
                                                     seams: fake.seams(pid: 99, visible: visible, ownPID: 99)))
        #expect(!own.ok && own.error == "no_target_app")
        let noWindow = WindowControl.Seams(findTargetPID: { _ in 42 }, makeTarget: { _ in nil },
                                           visibleFrame: { _ in nil }, ownPID: 99)
        let missing = try #require(WindowControl.execute(.windowClose, mapping: nil, mode: .drive, seams: noWindow))
        #expect(!missing.ok && missing.error == "no_window")
        let noMapping = try #require(WindowControl.execute(.windowMove(x: 1, y: 1), mapping: nil, mode: .drive, seams: seams))
        #expect(!noMapping.ok && noMapping.error == "no_frame_mapping")
        // Non-window commands are not handled here.
        #expect(WindowControl.execute(.click(x: 1, y: 1, button: .left, count: 1), mapping: retina, mode: .drive, seams: seams) == nil)
    }

    @Test func appleScriptsQuoteNamesAndConvertAppKitVisibleFrames() {
        #expect(WindowControl.scriptQuote("A \"B\" \\ C") == "\"A \\\"B\\\" \\\\ C\"")
        let main = WindowControl.moveScript(app: "Notes", origin: CGPoint(x: 10.4, y: 20.6))
        #expect(main == "tell application \"System Events\" to tell process \"Notes\" to set position of window 1 to {10, 21}")
        let size = WindowControl.resizeScript(app: "Notes", size: CGSize(width: 800.2, height: 600.8))
        #expect(size == "tell application \"System Events\" to tell process \"Notes\" to set size of window 1 to {800, 601}")
        // AppKit visibleFrame (bottom-left of main) -> Quartz global (top-left, Y down).
        let mainVisible = OverlayGeometry.quartzRect(fromAppKit: CGRect(x: 0, y: 0, width: 1440, height: 875),
                                                     mainHeight: 900)
        #expect(mainVisible == CGRect(x: 0, y: 25, width: 1440, height: 875))
        let leftVisible = OverlayGeometry.quartzRect(fromAppKit: CGRect(x: -1920, y: -100, width: 1920, height: 1055),
                                                     mainHeight: 982)
        #expect(leftVisible == CGRect(x: -1920, y: 27, width: 1920, height: 1055))
    }
}
