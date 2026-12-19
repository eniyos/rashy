import Foundation
import Testing
@testable import RashyCore

/// Drive's post-event grant: preflight is the status, and the request runs
/// once when access is missing. The wording has to send people to the page
/// macOS actually shows and mention the relaunch.
@Suite struct PostEventAccessTests {
    @Test func accessAlreadyGrantedIsNeverPromptedFor() {
        var requests = 0
        #expect(PostEventAccess.ensure(preflight: { true }, request: { requests += 1; return false }))
        #expect(requests == 0)
    }

    @Test func missingAccessAsksOnceAndUsesTheAnswer() {
        var requests = 0
        #expect(PostEventAccess.ensure(preflight: { false }, request: { requests += 1; return true }))
        #expect(requests == 1)
        #expect(!PostEventAccess.ensure(preflight: { false }, request: { requests += 1; return false }))
        #expect(requests == 2)
    }

    @Test func theRefusalNamesThePageAndTheRelaunch() {
        let v = OperatingSystemVersion(majorVersion: 27, minorVersion: 2, patchVersion: 0)
        let why = PostEventAccess.refusal(version: v)
        #expect(why.contains("macOS has not allowed Rashy to post events"))
        #expect(why.contains("System Settings > Privacy & Security > Accessibility"))
        #expect(why.contains("turn on Rashy (not your terminal)"))
        #expect(why.contains("quit and reopen Rashy"))
        #expect(PostEventAccess.page(v) == "System Settings > Privacy & Security > Accessibility")
    }

    @Test func newerMacOSNamesTheProtectionOverridePage() {
        let v = OperatingSystemVersion(majorVersion: 27, minorVersion: 3, patchVersion: 0)
        let why = PostEventAccess.refusal(version: v)
        #expect(why.contains("System Settings > Privacy & Security > System & App Protection Override"))
        #expect(why.contains("Accessibility for apps like Rashy is called System & App Protection Override"))
    }

    @Test func theOverlayLineFits() {
        #expect(PostEventAccess.short(controlName: "Accessibility").count <= 40)
        #expect(PostEventAccess.short(controlName: ControlPermission.overrideName).count <= 40)
    }
}
