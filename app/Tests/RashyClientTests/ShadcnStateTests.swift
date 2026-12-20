import Testing
@testable import RashyClient

@Test func commandSearchMatchesGroupsKeywordsAndAccents() {
    let rows = [ShChoice(1, "Open Settings", group: "Rashy", keywords: ["Preferences"]),
                ShChoice(2, "Open Café", group: "History")]
    #expect(ShChoice.matching(rows, query: "  rashy PREF\n").map(\.id) == [1])
    #expect(ShChoice.matching(rows, query: "cafe history").map(\.id) == [2])
    #expect(ShChoice.matching(rows, query: "cafe preferences").isEmpty)
    #expect(ShChoice.matching(rows, query: " \t ").map(\.id) == [1, 2])
}

@Test func commandNavigationClampsAndFallsBackAfterFiltering() {
    var state = ShChoiceState<String>()
    #expect(state.active(in: ["settings", "history"]) == "settings")
    state.move(by: 1, in: ["settings", "history"])
    state.move(by: 1, in: ["settings", "history"])
    #expect(state.selected == "history")
    #expect(state.active(in: ["settings"]) == "settings")
    state.move(by: -1, in: ["settings"])
    #expect(state.selected == "settings")
    state.move(by: 1, in: [])
    #expect(state.selected == nil)
    #expect(state.active(in: []) == nil)
}

@Test func selectFilterKeepsOrderAndAnExistingSelectedMatch() {
    let rows = [ShChoice("small", "Whisper Small"), ShChoice("base", "Whisper Base"), ShChoice("cloud", "OpenAI")]
    let matches = ShChoice.matching(rows, query: "whisper").map(\.id)
    #expect(matches == ["small", "base"])
    #expect(ShChoiceState(selected: "base").active(in: matches) == "base")
    #expect(ShChoiceState(selected: "cloud").active(in: matches) == "small")
}

@Test func tabsMoveThroughTheDisplayedOrder() {
    let order = ["general", "voice", "models"]
    var tabs = ShChoiceState(selected: "voice")
    tabs.move(by: -1, in: order)
    #expect(tabs.selected == "general")
    tabs.move(by: 1, in: order)
    tabs.move(by: 1, in: order)
    #expect(tabs.selected == "models")
}

@Test func accordionOpensOnlyOneItemAndDoesNotCloseADifferentItem() {
    var state = ShAccordionState(expanded: "brain")
    state.set("privacy", expanded: true)
    state.set("brain", expanded: false)
    #expect(state.expanded == "privacy")
    state.set("privacy", expanded: false)
    #expect(state.expanded == nil)
}

@MainActor @Test func toastQueueShowsInOrderAndOnlyRunsTheCurrentActionOnce() {
    let queue = ShToastQueue()
    var performed = 0
    let first = ShToast("First", duration: .seconds(60), action: .init("Open") { performed += 1 })
    let second = ShToast("Second", duration: .seconds(60))
    let third = ShToast("Third", duration: .seconds(60))
    queue.show(first)
    queue.show(second)
    queue.show(third)
    queue.dismiss(second.id)
    #expect(queue.current?.id == first.id)
    queue.performAction(first.id)
    queue.performAction(first.id)
    #expect(performed == 1)
    #expect(queue.current?.id == third.id)
    queue.dismiss(third.id)
    #expect(queue.current == nil)
}

@MainActor @Test func toastExpiryStartsOnlyWhenAnItemBecomesVisible() throws {
    var scheduled: [(duration: Duration, expire: @MainActor () -> Void)] = []
    var cancelled: [Duration] = []
    let queue = ShToastQueue { duration, expire in
        scheduled.append((duration, expire))
        return { cancelled.append(duration) }
    }
    let first = ShToast("First", duration: .seconds(60))
    let second = ShToast("Second", duration: .zero)
    let third = ShToast("Third", duration: .seconds(30))
    queue.show(first)
    queue.show(second)
    queue.show(third)
    #expect(queue.current?.id == first.id)
    #expect(scheduled.map(\.duration) == [.seconds(60)])
    queue.dismiss(first.id)
    #expect(queue.current?.id == second.id)
    #expect(scheduled.map(\.duration) == [.seconds(60), .zero])
    #expect(cancelled == [.seconds(60)])
    let expireSecond = try #require(scheduled.last?.expire)
    expireSecond()
    #expect(queue.current?.id == third.id)
    #expect(scheduled.map(\.duration) == [.seconds(60), .zero, .seconds(30)])
    queue.dismiss(third.id)
}
