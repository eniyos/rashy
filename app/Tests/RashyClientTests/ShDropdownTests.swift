import Testing
@testable import RashyClient

struct ShDropdownTests {
    private let items = [ShDropdownItem(1, "Slow"), .init(2, "Soft", isDisabled: true),
                         .init(3, "Normal"), .init(4, "Fast"), .init(5, "Swift")]

    @Test func selectsEnabledStartingPointAndWrapsInBothDirections() {
        var state = ShDropdownState<Int>()
        state.open(items: items, selection: 2)
        #expect(state.active == 1)
        state.move(items: items, forward: true)
        #expect(state.active == 3)
        state.move(items: items, forward: false)
        #expect(state.active == 1)
        state.move(items: items, forward: false)
        #expect(state.active == 5)
        state.move(items: items, forward: true)
        #expect(state.active == 1)

        state.close()
        state.open(items: items, selection: 3)
        #expect(state.active == 3)
        state.close()
        state.open(items: items, selection: 3, fromEnd: true)
        #expect(state.active == 5)
        state.edge(items: items, last: false)
        #expect(state.active == 1)
        state.edge(items: items, last: true)
        #expect(state.active == 5)
    }

    @Test func prefixSearchSkipsDisabledAndExpiresAfter600Milliseconds() {
        var state = ShDropdownState<Int>()
        state.open(items: items, selection: 1)
        state.type("s", at: 0, items: items)
        #expect(state.active == 5)
        state.type("L", at: 0.59, items: items)
        #expect(state.active == 1)
        state.type("f", at: 1.18, items: items)
        #expect(state.active == 1)
        state.type("F", at: 1.79, items: items)
        #expect(state.active == 4)
        state.close()
        state.open(items: items, selection: 4)
        state.type("n", at: 1.8, items: items)
        #expect(state.active == 3)
    }

    @Test func pointerMovesActiveWithoutCommittingAndCancelDiscardsIt() {
        var state = ShDropdownState<Int>()
        state.open(items: items, selection: 1)
        #expect(state.requestsScroll)
        state.point(at: items[1])
        #expect(state.active == 1)
        state.point(at: items[3])
        #expect(!state.requestsScroll)
        #expect(state.candidate(in: items) == 4)
        #expect(state.candidate(in: items, id: 5) == 5)
        #expect(state.candidate(in: items, id: 2) == nil)
        state.close()
        #expect(!state.isOpen)
        #expect(state.active == nil)
        #expect(state.candidate(in: items, id: 1) == nil)
        state.open(items: items, selection: 1)
        #expect(state.active == 1)
    }

    @Test func highlightCountsDisabledRowsAndReconcilesRemovedChoices() {
        var state = ShDropdownState<Int>()
        state.open(items: items, selection: 3)
        #expect(state.highlightOffset(in: items) == 64)
        state.edge(items: items, last: true)
        #expect(state.highlightOffset(in: items) == 128)
        let remaining = Array(items.prefix(2))
        state.reconcile(items: remaining)
        #expect(state.active == 1)
        #expect(state.highlightOffset(in: remaining) == 0)
    }

    @Test func emptyAndAllDisabledListsHaveNoCandidate() {
        var state = ShDropdownState<Int>()
        for unavailable in [[], [items[1]]] {
            state.open(items: unavailable, selection: 2)
            #expect(state.isOpen)
            state.move(items: unavailable, forward: false)
            state.type("s", at: 0, items: unavailable)
            #expect(state.activeIndex(in: unavailable) == nil)
            #expect(state.candidate(in: unavailable) == nil)
            state.close()
        }
    }
}
