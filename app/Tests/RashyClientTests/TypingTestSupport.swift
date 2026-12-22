import ApplicationServices
import Foundation
import Testing
@testable import RashyClient
@testable import RashyCore

/// A fake focused text field: AX adapters read and mutate `text`, and the
/// recording poster's `onPost` hook feeds key events into it like a target app.
/// Tests replace `handler` to drop, partially apply or alter events.
class FakeTypingField {
    var pid: pid_t
    var role = "AXTextArea"
    var secure = false
    var enabled = true
    var present = true
    var reportsTextRole = true
    var focusID = "field-1"
    var text = ""
    var valueReadable = true
    var selectedTextOnly = false
    var selectedText: String?
    var valueReads = 0
    var selectedReads = 0
    var axAttributes: Set<String> = []
    var axSets: [(String, String)] = []
    var axWriter: ((String, String) -> Bool)?
    var handler: ((OSEvent) -> Bool)?

    init(pid: pid_t = 42, text: String = "") {
        self.pid = pid
        self.text = text
        self.selectedText = text
    }

    func adapter() -> Executor.AXTextField {
        var f = Executor.AXTextField(isSecure: secure,
            readValue: {
                self.valueReads += 1
                if self.secure || self.selectedTextOnly || !self.valueReadable { return nil }
                return self.text
            },
            isSettable: { self.axAttributes.contains($0) },
            set: { attribute, value in
                self.axSets.append((attribute, value))
                if let custom = self.axWriter { return custom(attribute, value) }
                if attribute == kAXSelectedTextAttribute {
                    self.text += value
                    return true
                }
                if attribute == kAXValueAttribute {
                    self.text = value
                    return true
                }
                return false
            },
            summary: { ["role": self.role] })
        f.readSelectedText = {
            self.selectedReads += 1
            return self.selectedTextOnly ? self.selectedText : nil
        }
        return f
    }

    func reading() -> Executor.FocusReading? {
        guard present else { return nil }
        let shownRole = reportsTextRole ? role : "AXButton"
        return Executor.FocusReading(pid: pid, role: shownRole, isSecure: secure, enabled: enabled, field: adapter(),
                                     summary: ["role": shownRole], id: focusID)
    }

    func feed(_ e: OSEvent, clipboard: FakeClipboard? = nil) {
        if handler?(e) == true {
            if selectedTextOnly { selectedText = text }
            return
        }
        switch e.kind {
        case .unicode:
            text += e.text ?? ""
        case .keyDown:
            switch e.key {
            case "return": text += "\n"
            case "tab": text += "\t"
            case "v" where e.flags & (Keys.modifierFlags["cmd"] ?? 0) != 0:
                if let s = clipboard?.current { text += s }
            default: break
            }
        default:
            break
        }
        if selectedTextOnly { selectedText = text }
    }
}

final class FakeClipboard: Clipboard {
    var items: [String]
    var current: String? { items.last }
    var events: [String] = []
    var writes: [String] = []
    var restored: [PasteboardSnapshot] = []

    init(items: [String] = ["old clipboard"]) { self.items = items }

    func snapshot() -> PasteboardSnapshot {
        events.append("snapshot")
        let entries = items.map { [PasteboardEntry(type: "public.utf8-plain-text", data: Data($0.utf8))] }
        return PasteboardSnapshot(items: entries)
    }

    func setString(_ text: String) {
        events.append("set")
        writes.append(text)
        items = [text]
    }

    func restore(_ snapshot: PasteboardSnapshot) {
        events.append("restore")
        restored.append(snapshot)
        items = snapshot.items.compactMap { item in
            item.first.flatMap { String(data: $0.data, encoding: .utf8) }
        }
    }
}

/// Give `ex` a fake focused field, a no-op sleep and a poster that feeds the
/// field, so tests exercise the real typing pipeline without a GUI or waits.
func wireTyping(_ ex: Executor, field: FakeTypingField, clipboard: FakeClipboard? = nil,
                sleep: @escaping (useconds_t) -> Void = { _ in })
{
    ex.readFocus = { pid in
        guard let r = field.reading() else { return nil }
        if r.pid == pid { return r }
        return Executor.FocusReading(pid: pid, role: r.role, isSecure: r.isSecure, enabled: r.enabled, field: r.field,
                                     summary: r.summary, element: r.element, id: r.id)
    }
    ex.typeSleep = sleep
    ex.typingFocusWait = 0
    ex.typeVerifyTimeout = 0.02
    ex.typeVerifyPoll = 0.002
    if let clipboard { ex.clipboard = clipboard }
    if let poster = ex.poster as? RecordingPoster {
        poster.onPost = { event in field.feed(event, clipboard: clipboard) }
    }
}

/// A background executor whose `open` stub routes plain commands to `pid`.
func backgroundExecutor(pid: pid_t = 42) -> Executor {
    let ex = Executor(mode: .background, poster: RecordingPoster())
    ex.resolveOpen = { _ in .app(path: "/tmp/FixtureApp.app") }
    ex.performOpen = { _, _ in nil }
    ex.runningPID = { _ in pid }
    _ = ex.execute(.open(target: "FixtureApp"), mapping: nil)
    return ex
}

/// A private-Drive executor bound to `pid` in front.
func privateDriveExecutor(pid: pid_t = 42) -> Executor {
    let ex = Executor(mode: .drive, targetApp: "FixtureApp", poster: RecordingPoster())
    ex.frontmostPID = { pid }
    ex.frontmostWait = 0.05
    ex.boundTarget = { ProcessIdentity(pid: pid, startSec: 1, startUsec: 0) }
    ex.targetAlive = { _ in true }
    return ex
}
