import Foundation
import Testing
@testable import RashyCore

/// A locked screen, sleeping display, missing display or stalled capture is
/// named as its own problem instead of a false all-clear (RASH-37 L2).
@Suite struct InputReadinessTests {
    @Test func screenStateIssueOrder() {
        #expect(InputReadiness.ScreenState(isLocked: true, isAsleep: true, hasDisplay: false, canRecord: false).issue == .screenLocked)
        #expect(InputReadiness.ScreenState(isAsleep: true, hasDisplay: false, canRecord: false).issue == .noDisplay)
        #expect(InputReadiness.ScreenState(isAsleep: true, hasDisplay: true, canRecord: false).issue == .displayAsleep)
        #expect(InputReadiness.ScreenState(canRecord: false).issue == .screenRecording)
        #expect(InputReadiness.ScreenState().issue == nil)
    }

    @Test func lockedScreenReportsAProblemInsteadOfAllClear() {
        let p = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                           screenFramesSeen: false, captureIssue: .screenLocked)
        // The Screen Recording grant itself is still reported as granted.
        #expect(p.screenRecordingWorks)
        let problems = InputReadiness.problems(p, for: .spoken)
        #expect(problems.map(\.id) == ["screen-locked"])
        #expect(problems[0].full == "Rashy cannot see the screen: your Mac's screen is locked. Unlock your Mac and try again.")
        #expect(problems[0].short == "Unlock your Mac")
        #expect(problems[0].short.count <= 40)
    }

    @Test func stalledCaptureGuidanceNamesUnlockAndScreenRecording() {
        let p = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                           screenFramesSeen: false, captureIssue: .framesMissing)
        let problems = InputReadiness.problems(p, for: .typed)
        #expect(problems.map(\.id) == ["no-screen-frames"])
        let full = problems[0].full
        #expect(full.contains("locked or asleep"))
        #expect(full.contains("Screen Recording"))
        #expect(problems[0].short.count <= 40)
    }

    @Test func everyCaptureIssueHasAProblemWithAShortLabel() {
        let issues: [(InputReadiness.CaptureIssue, String)] = [
            (.screenLocked, "screen-locked"),
            (.displayAsleep, "display-asleep"),
            (.noDisplay, "no-display"),
            (.screenRecording, "screen-recording"),
            (.framesMissing, "no-screen-frames"),
            (.captureStartFailed, "capture-start-failed"),
        ]
        for (issue, id) in issues {
            let problem = InputReadiness.problem(for: issue)
            #expect(problem.id == id)
            #expect(!problem.full.isEmpty)
            #expect(problem.short.count <= 40)
        }
    }

    @Test func captureStartFailureReportsAProblemInsteadOfAllClear() {
        let p = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                           screenFramesSeen: false, captureIssue: .captureStartFailed)
        #expect(p.screenRecordingWorks)
        let problems = InputReadiness.problems(p, for: .typed)
        #expect(problems.map(\.id) == ["capture-start-failed"])
        #expect(problems[0].short == "Screen capture failed to start")
        #expect(problems[0].full.contains("Unlock or wake your Mac"))
        #expect(!problems[0].full.contains("Screen Recording"))
    }

    @Test func statusRecordsCaptureStartFailure() throws {
        let perms = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                               screenFramesSeen: false, captureIssue: .captureStartFailed)
        let status = InputReadiness.Status(checkedAt: Date(timeIntervalSince1970: 0), appPath: "/Applications/Rashy.app",
                                           permissions: perms, provider: "OpenAI", modelKey: "saved",
                                           talkShortcutProblem: nil)
        #expect(status.captureIssue == .captureStartFailed)
        #expect(status.problems == ["capture-start-failed"])
        let obj = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(status)) as? [String: Any])
        #expect(obj["capture_issue"] as? String == "capture_start_failed")
    }

    @Test func captureIssuesComeBeforePermissionsButKeepTheirOrder() {
        let p = InputReadiness.Permissions(screenRecording: false, accessibility: false, microphone: .denied,
                                           captureIssue: .screenLocked)
        let ids = InputReadiness.problems(p, for: .spoken).map(\.id)
        #expect(ids == ["microphone", "screen-locked", "screen-recording", "accessibility"])
        // Nil captureIssue leaves the existing order unchanged.
        let old = InputReadiness.Permissions(screenRecording: false, accessibility: false, microphone: .denied)
        #expect(InputReadiness.problems(old, for: .spoken).map(\.id) == ["microphone", "screen-recording", "accessibility"])
    }

    @Test func screenRecordingIssueOverridesAStalePreflightYes() {
        let p = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                           captureIssue: .screenRecording)
        #expect(InputReadiness.problems(p, for: .typed).map(\.id) == ["screen-recording"])
        let both = InputReadiness.Permissions(screenRecording: false, accessibility: true, microphone: .allowed,
                                              captureIssue: .screenRecording)
        #expect(InputReadiness.problems(both, for: .typed).map(\.id) == ["screen-recording"])
    }

    @Test func statusRecordsCaptureIssueAndProblemIds() throws {
        let perms = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                               screenFramesSeen: false, captureIssue: .screenLocked)
        let status = InputReadiness.Status(checkedAt: Date(timeIntervalSince1970: 0), appPath: "/Applications/Rashy.app",
                                           permissions: perms, provider: "OpenAI", modelKey: "saved",
                                           talkShortcutProblem: nil)
        #expect(status.captureIssue == .screenLocked)
        #expect(status.screenFramesSeen == false)
        #expect(status.problems == ["screen-locked"])
        let obj = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(status)) as? [String: Any])
        #expect(obj["capture_issue"] as? String == "screen_locked")
        #expect(obj["screen_frames_seen"] as? Bool == false)
        // A status with no capture issue stays as it was (no extra problem, no key).
        let healthy = InputReadiness.Permissions(screenRecording: true, accessibility: true, microphone: .allowed,
                                                 screenFramesSeen: true)
        let clean = InputReadiness.Status(checkedAt: Date(timeIntervalSince1970: 0), appPath: "/Applications/Rashy.app",
                                          permissions: healthy, provider: "OpenAI", modelKey: "saved",
                                          talkShortcutProblem: nil)
        #expect(clean.problems == [])
        let cleanObj = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(clean)) as? [String: Any])
        #expect(cleanObj["capture_issue"] == nil)
    }

    @Test func framesSeenWindowStillGovernsProof() {
        let now = Date()
        #expect(InputReadiness.framesSeen(lastFrame: now.addingTimeInterval(-6), now: now) == false)
        #expect(InputReadiness.framesSeen(lastFrame: now.addingTimeInterval(-4), now: now))
    }
}
