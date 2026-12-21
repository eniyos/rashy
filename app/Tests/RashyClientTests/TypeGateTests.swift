import Foundation
import Testing

@testable import RashyClient

/// Web page focus resolution (`WebFocusResolver`): a Chromium page's
/// app-level AXFocusedUIElement is the AXWebArea, so the resolver asks the
/// page for its focused control or caret and lifts a static-text child to
/// its control. Unresolvable pages fail closed (nil), never reporting the
/// page as a text field.
@Suite struct TypeGateTests {
    struct Resolver {
        var roles: [Int: String] = [:]
        var focused: [Int: Int] = [:]
        var caret: [Int: Int] = [:]
        var parents: [Int: Int] = [:]
        var childCounts: [Int: Int] = [:]
        var controls: Set<Int> = []
        var secure: Set<Int> = []

        func resolve(_ top: Int) -> Int? {
            WebFocusResolver.resolve(
                top: top,
                role: { roles[$0] ?? "" },
                focused: { focused[$0] },
                caret: { caret[$0] },
                parent: { parents[$0] },
                childCount: { childCounts[$0] },
                same: { $0 == $1 },
                isControl: { controls.contains($0) },
                isSecure: { secure.contains($0) }
            )
        }
    }

    @Test func nonWebTopReturnsItself() {
        var r = Resolver()
        r.roles[1] = "AXTextField"
        r.controls.insert(1)
        #expect(r.resolve(1) == 1)

        var button = Resolver()
        button.roles[2] = "AXButton"
        button.controls.insert(2)
        #expect(button.resolve(2) == 2)

        // A control nested under a non-web top is not resolved further.
        var other = Resolver()
        other.roles[3] = "AXGroup"
        other.focused[3] = 4
        #expect(other.resolve(3) == 3)
    }

    @Test func pageFocusedControlsAreReported() {
        for role in ["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXButton", "AXLink"] {
            var r = Resolver()
            r.roles[1] = "AXWebArea"
            r.childCounts[1] = 1
            r.roles[2] = role
            r.controls.insert(2)
            r.focused[1] = 2
            #expect(r.resolve(1) == 2, "role \(role)")
        }
    }

    @Test func pageFocusedSecureFieldIsReportedAsSecure() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.roles[2] = "AXTextField"
        r.secure.insert(2)
        r.focused[1] = 2
        #expect(r.resolve(1) == 2)
    }

    @Test func staticTextFocusLiftsToItsControlParent() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.roles[2] = "AXStaticText"
        r.roles[3] = "AXTextField"
        r.controls.insert(3)
        r.focused[1] = 2
        r.parents[2] = 3
        #expect(r.resolve(1) == 3)

        // Up to three parents are walked; anything deeper fails closed.
        var deep = Resolver()
        deep.roles[1] = "AXWebArea"
        deep.childCounts[1] = 1
        deep.roles[2] = "AXStaticText"
        deep.roles[3] = "AXGroup"
        deep.roles[4] = "AXGroup"
        deep.roles[5] = "AXTextArea"
        deep.controls.insert(5)
        deep.focused[1] = 2
        deep.parents = [2: 3, 3: 4, 4: 5]
        #expect(deep.resolve(1) == 5)

        var tooDeep = Resolver()
        tooDeep.roles[1] = "AXWebArea"
        tooDeep.childCounts[1] = 1
        tooDeep.roles[2] = "AXStaticText"
        tooDeep.roles[3] = "AXGroup"
        tooDeep.roles[4] = "AXGroup"
        tooDeep.roles[5] = "AXGroup"
        tooDeep.roles[6] = "AXTextArea"
        tooDeep.controls.insert(6)
        tooDeep.focused[1] = 2
        tooDeep.parents = [2: 3, 3: 4, 4: 5, 5: 6]
        #expect(tooDeep.resolve(1) == nil)
    }

    @Test func staticTextFocusLiftsToASecureParent() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.roles[2] = "AXStaticText"
        r.roles[3] = "AXTextField"
        r.secure.insert(3)
        r.focused[1] = 2
        r.parents[2] = 3
        #expect(r.resolve(1) == 3)
    }

    @Test func liftingStopsAtTheWebAreaAndFailsClosed() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.roles[2] = "AXStaticText"
        r.focused[1] = 2
        r.parents[2] = 1
        #expect(r.resolve(1) == nil)

        var loose = Resolver()
        loose.roles[1] = "AXWebArea"
        loose.childCounts[1] = 1
        loose.roles[2] = "AXStaticText"
        loose.focused[1] = 2
        #expect(loose.resolve(1) == nil)
    }

    @Test func caretFindsTheTextControlWhenPageFocusIsAbsent() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.roles[2] = "AXStaticText"
        r.roles[3] = "AXTextArea"
        r.controls.insert(3)
        r.caret[1] = 2
        r.parents[2] = 3
        #expect(r.resolve(1) == 3)

        var secure = Resolver()
        secure.roles[1] = "AXWebArea"
        secure.childCounts[1] = 1
        secure.roles[2] = "AXStaticText"
        secure.roles[3] = "AXTextField"
        secure.secure.insert(3)
        secure.caret[1] = 2
        secure.parents[2] = 3
        #expect(secure.resolve(1) == 3)

        var direct = Resolver()
        direct.roles[1] = "AXWebArea"
        direct.childCounts[1] = 1
        direct.roles[2] = "AXComboBox"
        direct.controls.insert(2)
        direct.caret[1] = 2
        #expect(direct.resolve(1) == 2)
    }

    @Test func nestedWebAreaFramesAreFollowedUpToFour() {
        var r = Resolver()
        r.roles = [1: "AXWebArea", 2: "AXWebArea", 3: "AXWebArea", 4: "AXWebArea", 5: "AXComboBox"]
        r.childCounts = [1: 1, 2: 1, 3: 1, 4: 1]
        r.focused = [1: 2, 2: 3, 3: 4, 4: 5]
        r.controls.insert(5)
        #expect(r.resolve(1) == 5)

        var tooDeep = Resolver()
        tooDeep.roles = [1: "AXWebArea", 2: "AXWebArea", 3: "AXWebArea", 4: "AXWebArea", 5: "AXWebArea", 6: "AXComboBox"]
        tooDeep.childCounts = [1: 1, 2: 1, 3: 1, 4: 1, 5: 1]
        tooDeep.focused = [1: 2, 2: 3, 3: 4, 4: 5, 5: 6]
        tooDeep.controls.insert(6)
        #expect(tooDeep.resolve(1) == nil)
    }

    @Test func pagesWithNoChildrenOrUnknownCountFailClosed() {
        var empty = Resolver()
        empty.roles[1] = "AXWebArea"
        empty.childCounts[1] = 0
        empty.roles[2] = "AXTextField"
        empty.controls.insert(2)
        empty.focused[1] = 2
        #expect(empty.resolve(1) == nil)

        var unknown = Resolver()
        unknown.roles[1] = "AXWebArea"
        unknown.roles[2] = "AXTextField"
        unknown.controls.insert(2)
        unknown.focused[1] = 2
        #expect(unknown.resolve(1) == nil)

        var nestedEmpty = Resolver()
        nestedEmpty.roles = [1: "AXWebArea", 2: "AXWebArea", 3: "AXComboBox"]
        nestedEmpty.childCounts = [1: 1, 2: 0]
        nestedEmpty.focused = [1: 2, 2: 3]
        nestedEmpty.controls.insert(3)
        #expect(nestedEmpty.resolve(1) == nil)
    }

    @Test func focusedWebAreaItselfIsFollowedNotReturned() {
        var r = Resolver()
        r.roles[1] = "AXWebArea"
        r.childCounts[1] = 1
        r.focused[1] = 1  // the page names itself
        #expect(r.resolve(1) == nil)

        var nested = Resolver()
        nested.roles = [1: "AXWebArea", 2: "AXWebArea", 3: "AXButton"]
        nested.childCounts = [1: 1, 2: 1]
        nested.focused = [1: 2, 2: 3]
        nested.controls.insert(3)
        #expect(nested.resolve(1) == 3)
    }
}
