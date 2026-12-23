import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

@Suite struct TakeoverTests {
    final class Nacks: @unchecked Sendable {
        var items: [InputNack] = []
    }

    @MainActor func makeSession(mode: InputMode = .drive) -> (ClientSession, UserInputTap, Nacks) {
        var cfg = SessionConfig()
        cfg.mode = mode
        cfg.driveConsent = true
        cfg.captureEnabled = false
        cfg.inputTap = false
        let s = ClientSession(config: cfg)
        let tap = UserInputTap(clock: s.clock)
        tap.agentBusy = { s.acceptsTakeover }
        tap.onDecision = { d, _ in s.userInput(d) }
        let nacks = Nacks()
        s.connection.sentTap = { env in
            guard env.type == EventType.inputNack, let nack = try? env.payload(InputNack.self) else { return }
            nacks.items.append(nack)
        }
        return (s, tap, nacks)
    }

    @MainActor @Test func inputWhileThinkingDoesNotStopOrNackTheTask() {
        let (s, tap, nacks) = makeSession()
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        #expect(!s.acceptsTakeover && !s.busy && s.queue.isEmpty && s.inFlight == nil)
        // Real mouse motion past the threshold, a click, a key and a scroll while the model thinks.
        var moves: [InputArbiter.Decision] = []
        for i in 0..<8 {
            moves.append(tap.handle(ObservedInput(kind: .mouseMove, time: 0.01 * Double(i), x: 12 * Double(i), y: 0)))
        }
        let click = tap.handle(ObservedInput(kind: .mouseDown, time: 1, x: 5, y: 5))
        let key = tap.handle(ObservedInput(kind: .keyDown, keyCode: 0, time: 2))
        let scroll = tap.handle(ObservedInput(kind: .scroll, time: 3, x: 5, y: 5))
        #expect(moves.allSatisfy { $0 == .ignore } && click == .ignore && key == .ignore && scroll == .ignore)
        #expect(nacks.items.isEmpty && s.connection.sentEvents == 0)
        #expect(!s.stopped && !s.acceptsTakeover && !s.busy && s.queue.isEmpty)
        // The task is still alive: the next command from the model runs.
        s.handle(Envelope(type: EventType.commands, ts: 4,
                          data: ["cmds": [["cmd_id": "next", "line": "wait 10000", "mode": "dry-run"]]]))
        #expect(s.busy && s.inFlight?.cmd_id == "next")
        s.halt(nack: nil)
    }

    @MainActor @Test func busyInputInterruptsWithTheUserInputNackAndCommandIDs() {
        let cases: [(String, (UserInputTap) -> InputArbiter.Decision)] = [
            ("click", { $0.handle(ObservedInput(kind: .mouseDown, time: 1, x: 5, y: 5)) }),
            ("key", { $0.handle(ObservedInput(kind: .keyDown, keyCode: 0, time: 1)) }),
            ("escape", { $0.handle(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 1)) }),
            ("move", { tap in
                var d = InputArbiter.Decision.ignore
                for i in 0..<3 {
                    d = tap.handle(ObservedInput(kind: .mouseMove, time: 1 + 0.01 * Double(i), x: 12 * Double(i), y: 0))
                }
                return d
            }),
        ]
        for (name, input) in cases {
            let (s, tap, nacks) = makeSession()
            s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
            s.queue = [
                WireCommand(cmdID: "running", line: "wait 10000", frameSeq: nil, mode: "dry-run"),
                WireCommand(cmdID: "queued", line: "wait 10000", frameSeq: nil, mode: "dry-run"),
            ]
            s.pump()
            #expect(s.acceptsTakeover && s.busy && s.inFlight?.cmd_id == "running", "\(name)")
            #expect(s.queue.map(\.cmd_id) == ["queued"], "\(name)")
            #expect(input(tap) == .interrupt, "\(name)")
            #expect(!s.acceptsTakeover && !s.busy && s.inFlight == nil && s.queue.isEmpty, "\(name)")
            #expect(nacks.items == [InputNack(scope: .userInput, cmdIDs: ["running", "queued"], released: [])],
                    "\(name)")
        }
    }

    @MainActor @Test func heldInputTakesOverWithoutARunningCommand() {
        let (s, tap, nacks) = makeSession(mode: .dryRun)
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        #expect(!s.acceptsTakeover)
        #expect(s.executor.execute(.hold(key: "shift"), mapping: nil).ok)
        #expect(!s.busy && s.inFlight == nil && s.executor.held.names == ["shift"])
        #expect(s.acceptsTakeover)
        #expect(tap.handle(ObservedInput(kind: .mouseDown, time: 1, x: 5, y: 5)) == .interrupt)
        #expect(!s.acceptsTakeover && s.executor.held.isEmpty)
        #expect(nacks.items == [InputNack(scope: .userInput, cmdIDs: [], released: ["shift"])])
    }

    @MainActor @Test func takeoverUsesTheExistingInputThresholdAndStopsLateCommands() {
        let (s, tap, nacks) = makeSession(mode: .dryRun)
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        // Our own input never counts.
        #expect(tap.handle(ObservedInput(kind: .keyDown, userData: Rashy.eventTag, time: 0)) == .ignore)
        s.queue = [WireCommand(cmdID: "acting", line: "wait 10000", frameSeq: nil, mode: "dry-run")]
        s.pump()
        #expect(s.acceptsTakeover && s.busy)
        // Motion under the standard threshold does not stop it.
        #expect(tap.handle(ObservedInput(kind: .mouseMove, time: 0.01, x: 0, y: 0)) == .ignore)
        #expect(tap.handle(ObservedInput(kind: .mouseMove, time: 0.02, x: 12, y: 0)) == .ignore)
        #expect(tap.handle(ObservedInput(kind: .mouseMove, time: 0.03, x: 24, y: 0)) == .interrupt)
        #expect(!s.acceptsTakeover && !s.busy && s.inFlight == nil && s.queue.isEmpty)
        #expect(nacks.items == [InputNack(scope: .userInput, cmdIDs: ["acting"], released: [])])
        // Late commands from the brain are dropped while the take-over is pending.
        s.handle(Envelope(type: EventType.commands, ts: 1,
                          data: ["cmds": [["cmd_id": "late", "line": "wait 10000", "mode": "dry-run"]]]))
        #expect(!s.acceptsTakeover && !s.busy && s.queue.isEmpty && s.inFlight == nil)
        // Paused from the brain ends the take-over; later commands run again.
        s.handle(Envelope(type: EventType.labelUpdated, ts: 2, data: ["label": "Paused"]))
        #expect(!s.acceptsTakeover)
        s.handle(Envelope(type: EventType.commands, ts: 3,
                          data: ["cmds": [["cmd_id": "next", "line": "wait 10000", "mode": "dry-run"]]]))
        #expect(s.busy && s.inFlight?.cmd_id == "next")
        s.halt(nack: nil)
    }

    @MainActor @Test func inputDuringGuideBackgroundOrConfirmationDoesNotTakeOver() {
        for mode in InputMode.allCases {
            let (s, tap, nacks) = makeSession(mode: mode)
            #expect(!s.acceptsTakeover)
            s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
            #expect(!s.acceptsTakeover)
            #expect(tap.handle(ObservedInput(kind: .mouseDown, time: 1, x: 5, y: 5)) == .ignore)
            s.handle(Envelope(type: EventType.labelUpdated, ts: 1, data: ["label": "Waiting for you"]))
            #expect(!s.acceptsTakeover)
            #expect(tap.handle(ObservedInput(kind: .keyDown, keyCode: 0, time: 2)) == .ignore)
            s.handle(Envelope(type: EventType.labelUpdated, ts: 2, data: ["label": "Listening"]))
            #expect(!s.acceptsTakeover)
            #expect(nacks.items.isEmpty && s.connection.sentEvents == 0)
        }
    }

    @MainActor @Test func escTwiceDuringThinkingStillStopsEverything() {
        let (s, tap, nacks) = makeSession()
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        #expect(!s.acceptsTakeover && !s.busy)
        #expect(tap.handle(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 1)) == .ignore)
        #expect(!s.stopped && nacks.items.isEmpty)
        #expect(tap.handle(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 1.2)) == .killAll)
        #expect(s.stopped && !s.acceptsTakeover)
        #expect(nacks.items == [InputNack(scope: .escape, cmdIDs: [], released: [])])
    }

    @MainActor @Test func aCommandPlannedOnAScreenChangedWhileThinkingIsStale() {
        let (s, _, _) = makeSession(mode: .dryRun)
        let t = s.clock.now()
        s.history.record(seq: 1, ts: t - 2, changedRect: nil)
        s.history.record(seq: 2, ts: t, changedRect: [40, 40, 80, 80])
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        var done: [(String, ExecOutcome)] = []
        s.events.commandDone = { cmd, out in done.append((cmd.cmd_id, out)) }
        s.handle(Envelope(type: EventType.commands, ts: 1,
                          data: ["cmds": [["cmd_id": "old", "line": "click 50 50", "frame_seq": 1, "mode": "dry-run"]]]))
        #expect(done.count == 1 && done[0].0 == "old" && done[0].1.error == "stale_target")
        #expect((s.simulation.poster as? RecordingPoster)?.log.isEmpty == true)
    }
}
