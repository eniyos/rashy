import Foundation
import Testing
@testable import RashyCore

@Suite struct SafetyTests {
    @Test func confirmationCountdownBoundsAndStoredValues() {
        #expect(Confirmation.defaultCountdown == 5)
        #expect(Confirmation.minCountdown == 3 && Confirmation.maxCountdown == 10)
        #expect(Confirmation.countdownRange == 3...10)
        #expect(Confirmation.clamped(1) == 3)
        #expect(Confirmation.clamped(3) == 3)
        #expect(Confirmation.clamped(7) == 7)
        #expect(Confirmation.clamped(12) == 10)
        #expect(Confirmation.stored(nil) == 5)
        #expect(Confirmation.stored(1) == 5)
        #expect(Confirmation.stored(3) == 3)
        #expect(Confirmation.stored(8) == 8)
        #expect(Confirmation.stored(12) == 10)
    }

    @Test func sessionClockPlacesHostTimesOnItsOwnClock() throws {
        // ScreenCaptureKit's displayTime is in host ticks; the brain compares
        // it with a command's `at`, which is this clock.
        let start = DispatchTime.now().uptimeNanoseconds
        let clock = SessionClock(startNanos: start)
        #expect(clock.at(uptimeNanos: start + 1_500_000_000) == 1.5)
        #expect(clock.at(uptimeNanos: start - 1) == nil)
        let before = clock.now()
        let captured = try #require(clock.at(hostTicks: mach_absolute_time()))
        let after = clock.now()
        #expect(captured >= before - 0.001 && captured <= after + 0.001)
    }

    @Test func escapeTwiceWithinOneSecond() {
        var k = KillSwitch()
        let first = k.onEscape(at: 1.0)
        let second = k.onEscape(at: 1.8)
        #expect(!first)
        #expect(second)
        #expect(k.stopped)
        var k2 = KillSwitch()
        let a = k2.onEscape(at: 1.0)
        let b = k2.onEscape(at: 2.5)
        #expect(!a && !b)
        #expect(!k2.stopped)
    }

    /// Feed a sequence of inputs, return the decisions.
    func run(_ a: inout InputArbiter, _ events: [(ObservedInput, Bool)]) -> [InputArbiter.Decision] {
        events.map { a.observe($0.0, agentBusy: $0.1) }
    }

    @Test func arbiterIgnoresOwnTaggedEvents() {
        var a = InputArbiter()
        let d = run(&a, [(ObservedInput(kind: .mouseDown, userData: Rashy.eventTag, time: 1), true)])
        #expect(d == [.ignore])
        #expect(a.lastUserInput == nil)
    }

    @Test func arbiterInterruptsOnUserInputOnlyWhenBusy() {
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .keyDown, keyCode: 0, time: 1), false),
            (ObservedInput(kind: .keyDown, keyCode: 0, time: 2), true),
            (ObservedInput(kind: .mouseDown, time: 3), true),
            (ObservedInput(kind: .scroll, time: 4), true),
            (ObservedInput(kind: .keyUp, keyCode: 0, time: 5), true),
        ])
        #expect(d == [.ignore, .interrupt, .interrupt, .interrupt, .ignore])
        #expect(a.idleFor(now: 6) == 1)
    }

    // Karabiner-Elements posts untagged flagsChanged events that repeat the
    // current modifier state when the frontmost app changes (#371).
    @Test func flagsChangedWithoutAStateChangeDoesNotInterrupt() {
        let shift: UInt64 = 0x20000
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .flagsChanged, time: 1, flags: 0), true),
            (ObservedInput(kind: .flagsChanged, time: 1.1, flags: 0), true),
            (ObservedInput(kind: .flagsChanged, time: 2, flags: shift), false),
            (ObservedInput(kind: .flagsChanged, time: 3, flags: shift), true),
        ])
        #expect(d == [.ignore, .ignore, .ignore, .ignore])
        #expect(a.idleFor(now: 3) == 1)
        // A real key still takes over after the noise.
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 0, time: 4), agentBusy: true) == .interrupt)
    }

    @Test func realModifierPressOrReleaseStillTakesOver() {
        let shift: UInt64 = 0x20000, command: UInt64 = 0x100000
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .flagsChanged, time: 1, flags: shift), true),          // press shift
            (ObservedInput(kind: .flagsChanged, time: 2, flags: shift | command), true), // add command while holding shift
            (ObservedInput(kind: .flagsChanged, time: 3, flags: shift), true),          // release command
            (ObservedInput(kind: .flagsChanged, time: 4, flags: 0), true),              // release shift
        ])
        #expect(d == [.interrupt, .interrupt, .interrupt, .interrupt])
    }

    @Test func modifierHeldBeforeTheRunThenReleasedTakesOver() {
        let option: UInt64 = 0x80000
        var a = InputArbiter()
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 1, flags: option), agentBusy: false) == .ignore)
        // A remapper repeating the held state mid-run is not a takeover.
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 2, flags: option), agentBusy: true) == .ignore)
        // Letting go of the key is.
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 3, flags: 0), agentBusy: true) == .interrupt)
    }

    @Test func ownTaggedModifierEventsDoNotMoveTheKnownState() {
        let command: UInt64 = 0x100000
        var a = InputArbiter()
        #expect(a.observe(ObservedInput(kind: .flagsChanged, userData: Rashy.eventTag, time: 1, flags: command), agentBusy: true) == .ignore)
        #expect(a.lastFlags == 0)
        // An untagged event that repeats the state before ours is still no change.
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 2, flags: 0), agentBusy: true) == .ignore)
        // The user pressing command is a change.
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 3, flags: command), agentBusy: true) == .interrupt)
    }

    @Test func flagsChangedWithoutKnownStateStillInterrupts() {
        var a = InputArbiter()
        #expect(a.observe(ObservedInput(kind: .flagsChanged, time: 1), agentBusy: true) == .interrupt)
    }

    @Test func smallMouseJitterDoesNotInterrupt() {
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .mouseMove, time: 1.0), true),
            (ObservedInput(kind: .mouseMove, time: 1.5), true),
            (ObservedInput(kind: .mouseMove, time: 1.55), true),
            (ObservedInput(kind: .mouseMove, time: 1.6), true),
        ])
        #expect(d == [.ignore, .ignore, .ignore, .interrupt])
    }

    @Test func escapeTwiceKillsEvenWhenIdle() {
        var a = InputArbiter()
        let esc = Keys.escapeKeyCode
        let d = run(&a, [
            (ObservedInput(kind: .keyDown, keyCode: esc, time: 1.0), false),
            (ObservedInput(kind: .keyDown, keyCode: esc, time: 1.4), false),
        ])
        #expect(d == [.ignore, .killAll])
    }

    @Test func staleTargets() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: nil)
        h.record(seq: 2, ts: 1.0, changedRect: [0, 0, 100, 100])
        // young command: never stale
        #expect(!h.isStale(seq: 1, now: 1.0))
        // old, and the screen changed since: stale
        #expect(h.isStale(seq: 1, now: 2.0))
        // old, but the change is far from the target: still fresh
        #expect(!h.isStale(seq: 1, now: 2.0, point: (900, 700)))
        #expect(h.isStale(seq: 1, now: 2.0, point: (120, 120)))
        // newest frame, nothing changed since
        #expect(!h.isStale(seq: 2, now: 9.0))
        // unknown seq or none: keep
        #expect(!h.isStale(seq: 99, now: 9.0))
        #expect(!h.isStale(seq: nil, now: 9.0))
    }

    @Test func heartbeatsNeverMakeACommandStale() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: [0, 0, 872, 576])
        h.record(seq: 2, ts: 1.0, changedRect: [])  // heartbeat: same picture
        h.record(seq: 3, ts: 2.0, changedRect: [])
        #expect(!h.isStale(seq: 1, now: 3.0, point: (100, 100)))
        h.record(seq: 4, ts: 2.5, changedRect: nil)  // unknown region still counts
        #expect(h.isStale(seq: 1, now: 3.0, point: (100, 100)))
    }

    /// Two small changes far apart: the merged bounding box covers a target
    /// between them, the changed-cell mask does not.
    @Test func changedCellsOnlyMakeTargetsNearThemStale() {
        var h = FrameHistory(staleMs: 1500)
        var bits = [UInt64](repeating: 0, count: (256 * 160 + 63) / 64)
        func add(_ col: Int, _ row: Int) {
            let i = row * 256 + col
            bits[i >> 6] |= 1 << UInt64(i & 63)
        }
        add(10, 10)  // cell rect x 50..55, y 52..57
        add(220, 60)  // cell rect x 1100..1105, y 312..317
        let mask = ChangedMask(cols: 256, rows: 160, width: 1280, height: 832, bits: bits)
        let bbox = [50, 52, 1055, 265]
        h.record(seq: 1, ts: 0.0, changedRect: nil)
        h.record(seq: 2, ts: 1.0, changedRect: bbox, changedMask: mask)
        // The old bbox test would call (348, 143) stale; no changed cell is near it.
        #expect(!h.isStale(seq: 1, now: 2.0, point: (348, 143)))
        #expect(!h.isStale(seq: 1, now: 2.0, point: (600, 200)))
        // A changed cell at the point, or inside its radius, is stale.
        #expect(h.isStale(seq: 1, now: 2.0, point: (52, 54)))
        #expect(h.isStale(seq: 1, now: 2.0, point: (100, 54)))
        #expect(!h.isStale(seq: 1, now: 2.0, point: (120, 54)))
        #expect(h.isStale(seq: 1, now: 2.0, point: (1102, 314)))
        // A heartbeat is still skipped and an unknown rect still counts.
        h.record(seq: 3, ts: 2.0, changedRect: [])
        #expect(!h.isStale(seq: 1, now: 3.0, point: (348, 143)))
        h.record(seq: 4, ts: 2.5, changedRect: nil)
        #expect(h.isStale(seq: 1, now: 3.0, point: (348, 143)))
    }

    /// Without a mask (an entry from an older client), the coarse bbox rule stays.
    @Test func entriesWithoutAMaskKeepTheBoundingBoxRule() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: nil)
        h.record(seq: 2, ts: 1.0, changedRect: [50, 52, 1055, 265])
        #expect(h.isStale(seq: 1, now: 2.0, point: (348, 143)))
        #expect(!h.isStale(seq: 1, now: 2.0, point: (1200, 700)))
    }

    @Test func changedMaskHitTestMatchesASingleCellBoundingBox() {
        var bits = [UInt64](repeating: 0, count: (256 * 160 + 63) / 64)
        let i = 10 * 256 + 10
        bits[i >> 6] |= 1 << UInt64(i & 63)
        let mask = ChangedMask(cols: 256, rows: 160, width: 1280, height: 832, bits: bits)
        #expect(mask.changed(col: 10, row: 10) && !mask.changed(col: 11, row: 10))
        #expect(mask.isEmpty == false)
        #expect(ChangedMask(cols: 256, rows: 160, width: 1280, height: 832,
                            bits: [UInt64](repeating: 0, count: bits.count)).isEmpty)
        // Cell rect is [50, 52, 5, 5]: same inclusive edges the bbox test uses.
        #expect(mask.hits(x: 2, y: 4, radius: 48))
        #expect(mask.hits(x: 103, y: 57, radius: 48))
        #expect(!mask.hits(x: 104, y: 57, radius: 48))
        #expect(!mask.hits(x: 52, y: 106, radius: 48))
        #expect(mask.hits(x: 52, y: 105, radius: 48))
    }
}
