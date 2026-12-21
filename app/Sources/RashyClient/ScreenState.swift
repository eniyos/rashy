import CoreGraphics
import Foundation
import RashyCore

extension InputReadiness.ScreenState {
    /// What the session dictionary's lock flag says: CGSSessionScreenIsLocked
    /// is 1 (or true) while the login window holds the screen.
    static func sessionLocked(_ raw: Any?) -> Bool {
        if let n = raw as? NSNumber { return n.intValue != 0 }
        if let b = raw as? Bool { return b }
        return false
    }

    /// What macOS reports right now: a locked session, a sleeping display, no
    /// active display, or Screen Recording not granted. Never captures pixels.
    public static func system(permitted: Bool = ScreenCapturer.hasPermission) -> InputReadiness.ScreenState {
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        let locked = sessionLocked(session?["CGSSessionScreenIsLocked"])
        var count: UInt32 = 0
        CGGetActiveDisplayList(0, nil, &count)
        var ids = [CGDirectDisplayID](repeating: 0, count: Int(count))
        let err = CGGetActiveDisplayList(count, &ids, &count)
        let active = err == .success ? Array(ids.prefix(Int(count))) : []
        let main = CGMainDisplayID()
        let asleep = (main != 0 && CGDisplayIsAsleep(main) != 0)
            || (!active.isEmpty && active.allSatisfy { CGDisplayIsAsleep($0) != 0 })
        let hasDisplay = main != 0 && (!active.isEmpty || asleep)
        return InputReadiness.ScreenState(isLocked: locked, isAsleep: asleep, hasDisplay: hasDisplay,
                                          canRecord: permitted)
    }
}
