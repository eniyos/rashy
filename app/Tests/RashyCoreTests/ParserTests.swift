import Testing
@testable import RashyCore

@Suite struct ParserTests {
    func cmd(_ s: String, w: Int? = nil, h: Int? = nil) -> Command? { CommandParser.parse(s, width: w, height: h)?.command }
    func rejected(_ s: String, w: Int? = nil, h: Int? = nil) -> String? {
        if case .rejected(let r)? = CommandParser.parse(s, width: w, height: h)?.result { return r }
        return nil
    }

    @Test func numericBounds() {
        #expect(rejected("wait " + String(repeating: "9", count: 500)) != nil)
        #expect(rejected("scroll 0 0 0 2147483648") != nil)
        #expect(cmd("move 2.5 3.5") == .move(x: 2, y: 4))
    }

    @Test func basicVerbs() {
        #expect(cmd("move 10 20") == .move(x: 10, y: 20))
        #expect(cmd("click 10 20") == .click(x: 10, y: 20, button: .left, count: 1))
        #expect(cmd("click 10 20 right x2") == .click(x: 10, y: 20, button: .right, count: 2))
        #expect(cmd("double 5 6") == .double(x: 5, y: 6))
        #expect(cmd("drag 1 2 3 4") == .drag(x1: 1, y1: 2, x2: 3, y2: 4))
        #expect(cmd("scroll 100 200 0 -120") == .scroll(x: 100, y: 200, dx: 0, dy: -120))
        #expect(cmd(#"type "Jev""#) == .type(text: "Jev"))
        #expect(cmd("press cmd+shift+t") == .press(keys: ["cmd", "shift", "t"]))
        #expect(cmd("press Enter") == .press(keys: ["return"]))
        // Menu routes the planner prompt teaches: Help-menu search, settings.
        #expect(cmd("press cmd+shift+/") == .press(keys: ["cmd", "shift", "/"]))
        #expect(cmd("press cmd+,") == .press(keys: ["cmd", ","]))
        #expect(cmd("hold shift") == .hold(key: "shift"))
        #expect(cmd("release all") == .release(key: "all"))
        #expect(cmd("hold mouse right") == .holdMouse(button: .right))
        #expect(cmd("release mouse") == .releaseMouse)
        #expect(cmd("wait 250") == .wait(ms: 250))
        #expect(cmd("inspect 1 2 30 40") == .inspect(x: 1, y: 2, w: 30, h: 40))
        #expect(cmd(#"say "on it""#) == .say(text: "on it"))
        #expect(cmd(#"done "searched""#) == .done(text: "searched"))
        #expect(cmd(#"task add "buy milk""#) == .taskAdd(text: "buy milk"))
        #expect(cmd("task activate 3") == .taskActivate(id: 3))
        #expect(cmd("task done 2") == .taskDone(id: 2))
        #expect(cmd(#"note "remember this""#) == .note(text: "remember this"))
    }

    @Test func lenientForms() {
        #expect(cmd("- click 10, 20") == .click(x: 10, y: 20, button: .left, count: 1))
        #expect(cmd("1. click 10 20") == .click(x: 10, y: 20, button: .left, count: 1))
        #expect(cmd("`click 10 20`") == .click(x: 10, y: 20, button: .left, count: 1))
        #expect(cmd("click(10, 20)") == .click(x: 10, y: 20, button: .left, count: 1))
        #expect(cmd("type “smart quotes”") == .type(text: "smart quotes"))
        #expect(cmd("doubleclick 3 4") == .double(x: 3, y: 4))
        #expect(cmd("rightclick 3 4") == .click(x: 3, y: 4, button: .right, count: 1))
        #expect(cmd("hotkey cmd+c") == .press(keys: ["cmd", "c"]))
        #expect(cmd("click 10.6 20.4") == .click(x: 11, y: 20, button: .left, count: 1))
        #expect(cmd(#"type "a\nb""#) == .type(text: "a\nb"))
        #expect(cmd("press cmd++") == .press(keys: ["cmd", "+"]))
    }

    @Test func proseIsIgnored() {
        #expect(CommandParser.parse("I will click the search field now") == nil)
        #expect(CommandParser.parse("Type the query into the box") == nil)
        #expect(CommandParser.parse("Move the mouse to the button") == nil)
        #expect(CommandParser.parse("# comment") == nil)
        #expect(CommandParser.parse("   ") == nil)
        #expect(CommandParser.parse("click1 2") == nil)
    }

    @Test func rejections() {
        #expect(rejected("click 2000 10", w: 1280, h: 800) == "point 2000,10 outside screenshot")
        #expect(rejected("click 10 20 x5") == "click count must be 1-3")
        #expect(rejected("click 10 20 sideways") == "unknown click option 'sideways'")
        #expect(rejected("wait 99999") == "wait must be 0-10000 ms")
        #expect(rejected("press cmd+banana") != nil)
        #expect(rejected("drag 1 2 3") == "drag needs X1 Y1 X2 Y2")
        #expect(rejected("inspect 1 2 0 5") == "inspect needs positive W H")
        #expect(rejected("task activate x") == "task activate needs a numeric ID")
        #expect(rejected(#"type """#) == "type needs text")
    }

    @Test func streamingLineParser() {
        var p = LineParser(width: 1280, height: 800)
        var got: [Command] = []
        for chunk in ["Sure.\n```\ncli", "ck 10 20\ntype \"J", "ev\"\n``", "`\npress ret", "urn"] {
            got += p.feed(chunk).compactMap(\.command)
        }
        #expect(got == [.click(x: 10, y: 20, button: .left, count: 1), .type(text: "Jev")])
        got += p.flush().compactMap(\.command)
        #expect(got.last == .press(keys: ["return"]))
        #expect(p.prose == ["Sure."])
        #expect(p.count == 3)
    }

    @Test func windowCommands() {
        #expect(cmd("window move 10 20") == .windowMove(x: 10, y: 20))
        #expect(cmd("window resize 640 400") == .windowResize(w: 640, h: 400))
        #expect(cmd("window maximize") == .windowMaximize)
        #expect(cmd("window close") == .windowClose)
        #expect(cmd("- window move 10, 20") == .windowMove(x: 10, y: 20))
        #expect(cmd("window move 10.6 20.4") == .windowMove(x: 11, y: 20))
        #expect(cmd("window resize 5000 4000") == .windowResize(w: 5000, h: 4000))
        let move = cmd("window move 10 20")
        #expect(move?.verb == "window" && move?.isMutating == true && move?.isGuideSafe == false && move?.point == nil)
        let close = cmd("window close")
        #expect(close?.verb == "window" && close?.isMutating == true && close?.isGuideSafe == false)
        #expect(Command.windowMove(x: 10, y: 20).verb == "window")
        #expect(rejected("window move 1280 10", w: 1280, h: 800) == "point 1280,10 outside screenshot")
        #expect(rejected("window move -1 10") != nil)
        #expect(rejected("window resize 0 10") == "window resize needs positive W H")
        #expect(rejected("window resize 10 -1") == "window resize needs positive W H")
        #expect(rejected("window resize 1281 10", w: 1280, h: 800) == "window resize 1281,10 outside screenshot")
        #expect(rejected("window resize 10 801", w: 1280, h: 800) == "window resize 10,801 outside screenshot")
        #expect(rejected("window move 10") == "window move needs X Y")
        #expect(rejected("window move 10 20 30") == "window move needs X Y")
        #expect(rejected("window resize 10") == "window resize needs W H")
        #expect(rejected("window maximize 3") == "window maximize takes no arguments")
        #expect(rejected("window close 3") == "window close takes no arguments")
        #expect(rejected("window") == "window needs move X Y, resize W H, maximize or close")
        #expect(rejected("window go") == "window needs move X Y, resize W H, maximize or close")
        #expect(CommandParser.parse("Window settings") == nil)
        #expect(CommandParser.parse("Window move the mouse to the corner") == nil)
    }

    @Test func keys() {
        #expect(Keys.normalize("Ctrl") == "control")
        #expect(Keys.normalize("⌘") == "cmd")
        #expect(Keys.normalize("nope") == nil)
        #expect(Keys.parseCombo("+") == nil)
        #expect(Keys.parseCombo("plus") == ["+"])
        #expect(Keys.parseCombo("cmd++") == ["cmd", "+"])
        #expect(Keys.parseCombo("cmd+plus") == ["cmd", "+"])
        #expect(Keys.flags(for: ["cmd", "shift"]) == 0x0012_0000)
        #expect(Keys.codes["return"] == 36)
    }
}
