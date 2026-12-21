"""Wave 8 typing gate policy.

- A focus report the client read after the focus-moving command ran
  (`after_cmd` at or past that command) counts at once, even when it arrives
  well inside the old fixed 1.2 s lag: the Mac client sends state on change,
  so its one report was otherwise rejected and typing asked with unknown
  focus.
- Typing into a secure field always asks, one word or many, named or not.
- A known non-text focus (button, link, web page) asks before typing.
- A browser page's search box (often AXComboBox "Search query" in Chromium,
  not an AXSearchField) may submit with plain Return; chat/message boxes,
  non-browser apps and unknown apps still ask.
- Element typing keeps Unicode, emoji, Tamil and quotes, and asks on secure
  or non-text elements.
- A line break in typed text still asks (multiline).
"""

import asyncio
from types import SimpleNamespace

import pytest

from rashy.commands import parse_line, quote
from rashy.decide.fake import FakeDecider
from rashy.elements import parse_table
from rashy.safety.gate import (
    SafetyGate,
    browser_search_field,
    is_typing_field,
    return_may_send,
)
from rashy.server.dispatch import FOCUS_REPORT_LAG_S, SessionBrain

from brain_host import as_brain_host
from test_elements import payload

BROWSER = "com.brave.Browser"


def el(n, role, title=None, x=0, y=0, w=40, h=12, **kw):
    d = dict(n=n, role=role, x=x, y=y, w=w, h=h, **kw)
    if title is not None:
        d["title"] = title
    return d


def verdict(monkeypatch, line, focus=None, *, app=None, platform="macos", held=()):
    as_brain_host(monkeypatch, platform)
    gate = SafetyGate(FakeDecider({"risk": 0.0}), threshold=0.6, platform=platform)
    targets = focus if isinstance(focus, list) else [focus] if focus else []
    return asyncio.run(gate.assess(parse_line(line), targets=targets, held=held, app=app))


def element_verdict(monkeypatch, line, elements, *, app=None, platform="macos"):
    as_brain_host(monkeypatch, platform)
    gate = SafetyGate(FakeDecider({"risk": 0.0}), threshold=0.6, platform=platform)
    table = parse_table(payload(*elements))
    return asyncio.run(gate.assess(parse_line(line, elements=table), app=app))


# ---------------------------------------------- focus report freshness


def focus_brain(*, state_t, moved_t, moved_serial, serial, focus):
    s = SimpleNamespace(
        state={"ax_focus": focus},
        state_t=state_t,
        focus_moved_t=moved_t,
        focus_moved_serial=moved_serial,
        serial=serial,
    )
    b = SessionBrain.__new__(SessionBrain)
    b.executor = SimpleNamespace(s=s)
    return b


def test_a_report_read_after_the_focus_move_counts_at_once():
    moved_t = 1000.0
    b = focus_brain(
        state_t=moved_t + 0.01,
        moved_t=moved_t,
        moved_serial=7,
        serial=7,
        focus={"role": "AXSearchField", "title": "Search", "after_cmd": "c_000000000007"},
    )
    assert FOCUS_REPORT_LAG_S > 0.01  # production lag is still 1.2 s
    assert SessionBrain.client_focus(b) == {"role": "AXSearchField", "title": "Search"}


def test_a_report_that_arrived_before_the_move_was_noted_counts_by_after_cmd():
    b = focus_brain(
        state_t=1000.0,
        moved_t=1000.05,
        moved_serial=1,
        serial=1,
        focus={"role": "AXComboBox", "title": "Search query", "after_cmd": "c_000000000001"},
    )
    assert SessionBrain.client_focus(b) == {"role": "AXComboBox", "title": "Search query"}


@pytest.mark.parametrize(
    "focus, moved, serial",
    [
        ({"role": "AXSearchField", "title": "Search", "after_cmd": "c_000000000001"}, 2, 2),
        ({"role": "AXSearchField", "title": "Search", "after_cmd": "c_000000000099"}, 1, 2),
        ({"role": "AXSearchField", "title": "Search"}, 1, 2),
    ],
    ids=["older-than-move", "never-sent", "no-after-cmd"],
)
def test_stale_or_forged_reports_are_rejected(focus, moved, serial):
    b = focus_brain(state_t=1005.0, moved_t=1000.0, moved_serial=moved, serial=serial, focus=focus)
    assert SessionBrain.client_focus(b) is None


def test_a_report_without_after_cmd_never_counts_after_a_focus_move():
    for state_t in (1000.3, 1001.2, 1005.0):
        b = focus_brain(
            state_t=state_t,
            moved_t=1000.0,
            moved_serial=1,
            serial=1,
            focus={"role": "AXSearchField", "title": "Search"},
        )
        assert SessionBrain.client_focus(b) is None

    untouched = focus_brain(
        state_t=1005.0,
        moved_t=0.0,
        moved_serial=0,
        serial=1,
        focus={"role": "AXSearchField", "title": "Search"},
    )
    assert SessionBrain.client_focus(untouched) == {"role": "AXSearchField", "title": "Search"}


# ---------------------------------------------- app bundle freshness


def bundle_brain(*, serial, keys_moved, focus_moved, focus=None, state_t=1005.0, bundle="com.brave.Browser"):
    s = SimpleNamespace(
        state={
            "ax_focus": focus if focus is not None else {"role": "AXComboBox", "title": "Search query"},
            "frontmost_bundle": bundle,
        },
        state_t=state_t,
        serial=serial,
        keys_moved_serial=keys_moved,
        focus_moved_serial=focus_moved,
        focus_moved_t=0.0,
    )
    b = SessionBrain.__new__(SessionBrain)
    b.executor = SimpleNamespace(s=s)
    return b


def test_a_bundle_read_after_the_last_app_moving_line_is_trusted_across_typing():
    focus = {"role": "AXComboBox", "title": "Search query", "after_cmd": "c_000000000002"}
    b = bundle_brain(serial=3, keys_moved=2, focus_moved=3, focus=focus)
    assert asyncio.run(SessionBrain.front_bundle(b)) == "com.brave.Browser"


@pytest.mark.parametrize(
    "focus",
    [
        {"role": "AXComboBox", "title": "Search query", "after_cmd": "c_000000000002"},
        {"role": "AXComboBox", "title": "Search query", "after_cmd": "c_000000000099"},
        {},
        None,
    ],
    ids=["older-than-app-move", "never-sent", "no-role", "no-focus"],
)
def test_a_stale_forged_or_unfocused_bundle_is_not_trusted(focus):
    b = bundle_brain(serial=3, keys_moved=3, focus_moved=3, focus=focus)
    assert asyncio.run(SessionBrain.front_bundle(b)) is None


def test_a_legacy_report_counts_until_a_line_that_may_move_keys_to_another_app():
    typed_in_notes = bundle_brain(
        serial=3, keys_moved=0, focus_moved=3, focus={"role": "AXTextArea", "title": "Notes"}, bundle="com.apple.Notes"
    )
    assert asyncio.run(SessionBrain.front_bundle(typed_in_notes)) == "com.apple.Notes"

    clicked_elsewhere = bundle_brain(
        serial=3, keys_moved=3, focus_moved=3, focus={"role": "AXTextArea", "title": "Notes"}, bundle="com.apple.Notes"
    )
    assert asyncio.run(SessionBrain.front_bundle(clicked_elsewhere)) is None


# ---------------------------------------------- secure fields


@pytest.mark.parametrize("line", ['type "hunter2"', 'type "my secret words"'])
@pytest.mark.parametrize(
    "field",
    [
        {"role": "AXSecureTextField", "title": "Password"},
        {"role": "AXSecureTextField"},
        {"role": "AXTextField", "subrole": "AXSecureTextField", "title": "Notes"},
        {"role": "AXComboBox", "subrole": "AXSecureTextField", "title": "Search"},
    ],
    ids=["named-role", "unnamed-role", "secure-subrole", "combo-secure-subrole"],
)
def test_typing_into_a_secure_focus_always_asks(monkeypatch, line, field):
    assert not is_typing_field(field)
    v = verdict(monkeypatch, line, field)
    assert v.action == "confirm", (field, line, v)
    assert v.reason.startswith("target is ")


@pytest.mark.parametrize("line", ['type "hunter2"', 'type "my secret words"', 'type #1 "hunter2"'])
def test_typing_into_a_secure_element_always_asks(monkeypatch, line):
    field = {"role": "AXSecureTextField", "title": "Password"}
    assert not is_typing_field(field)
    if line.startswith("type #1"):
        v = element_verdict(monkeypatch, line, [dict(field, n=1, x=0, y=0, w=40, h=12)])
    else:
        v = verdict(monkeypatch, line, field)
    assert v.action == "confirm", (field, line, v)
    assert v.reason.startswith("target is ")


@pytest.mark.parametrize(
    "field",
    [
        {"role": "AXTextField", "title": "Address and search bar", "subrole": "AXSecureTextField"},
        {"role": "AXSearchField", "title": "Search", "subrole": "AXSecureTextField"},
        {"role": "AXSecureTextField", "title": "Search"},
    ],
    ids=["secure-address-bar", "secure-search-subrole", "secure-role"],
)
def test_return_in_a_secure_field_still_asks(monkeypatch, field):
    assert return_may_send(field, BROWSER)
    v = verdict(monkeypatch, "press return", field, app=BROWSER)
    assert v.action == "confirm" and "where Return may send" in v.reason


# ---------------------------------------------- known non-text focus


@pytest.mark.parametrize("line", ['type "hi"', 'type "happy birthday"', 'type " "'])
@pytest.mark.parametrize(
    "focus",
    [
        {"role": "AXButton", "title": "Done"},
        {"role": "AXLink", "title": "Home"},
        {"role": "AXWebArea", "title": "Home / X"},
    ],
    ids=["button", "link", "webarea"],
)
def test_typing_into_a_known_non_text_focus_asks(monkeypatch, line, focus):
    v = verdict(monkeypatch, line, focus)
    assert v.action == "confirm", (focus, line, v)
    assert v.reason.startswith("the focused element is ")
    assert v.reason.endswith(", not a text field")


@pytest.mark.parametrize(
    "focus",
    [
        {"role": "AXTextField", "title": "Name"},
        {"role": "AXSearchField", "title": "Search"},
        {"role": "AXTextArea", "title": "Notes"},
        {"role": "AXComboBox", "title": "Search query"},
        {"role": "field", "title": "Search"},
        {"role": "combobox", "title": "Search"},
        {"role": "document", "title": "Untitled"},
    ],
    ids=["text-field", "search-field", "text-area", "combo", "pc-field", "pc-combo", "document"],
)
def test_typing_into_known_non_secure_text_inputs_runs(monkeypatch, focus):
    assert is_typing_field(focus)
    for line in ('type "hi"', 'type "happy birthday"', 'type "தமிழ் பாடல்கள் 🎵"'):
        v = verdict(monkeypatch, line, focus, app=BROWSER)
        assert v.action == "allow", (line, focus, v)


def test_one_bad_focus_target_still_asks(monkeypatch):
    focus = [{"role": "AXTextField", "title": "Name"}, {"role": "AXButton", "title": "Done"}]
    v = verdict(monkeypatch, 'type "hello there"', focus)
    assert v.action == "confirm" and "button" in v.reason and "not a text field" in v.reason


def test_unknown_focus_keeps_its_policy(monkeypatch):
    v = verdict(monkeypatch, 'type "Bob Smith"')
    assert v.action == "confirm" and v.reason == "the focused element is unknown"
    assert verdict(monkeypatch, 'type "hi"').action == "allow"  # unchanged single word


# ---------------------------------------------- browser search box Return


@pytest.mark.parametrize(
    "field",
    [
        {"role": "AXComboBox", "title": "Search query"},
        {"role": "AXComboBox", "label": "Search"},
        {"role": "AXTextField", "title": "Search the web"},
        {"role": "AXTextField", "placeholder": "Search"},
        {"role": "AXComboBox", "title": "Search YouTube"},
        {"role": "AXTextField", "title": "Search", "id": "search-input"},
        {"role": "AXSearchField", "title": "Messages"},
        {"role": "AXTextField", "title": "Address and search bar"},
    ],
    ids=[
        "x-search-combo",
        "label-search",
        "search-the-web",
        "placeholder",
        "youtube",
        "search-id",
        "mac-search-field",
        "address",
    ],
)
def test_return_in_a_browser_search_box_is_allowed(monkeypatch, field):
    assert not return_may_send(field, BROWSER)
    assert verdict(monkeypatch, "press return", field, app=BROWSER).action == "allow"


@pytest.mark.parametrize(
    "field, app, platform",
    [
        ({"role": "AXComboBox", "title": "Message"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search messages"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search", "ancestor": "Chat"}, BROWSER, "macos"),
        ({"role": "AXTextField", "title": "Search card number"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search and send"}, BROWSER, "macos"),
        ({"role": "AXTextArea", "title": "Search notes"}, BROWSER, "macos"),
        ({"role": "AXTextArea", "title": "Message"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search query", "dialog": "Delete the chat?"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search query", "subrole": "AXSecureTextField"}, BROWSER, "macos"),
        ({"role": "AXComboBox", "title": "Search query"}, None, "macos"),
        ({"role": "AXComboBox", "title": "Search query"}, "com.apple.Notes", "macos"),
        ({"role": "AXComboBox", "title": "Search query"}, "com.tinyspeck.slackmacgap", "macos"),
        ({"role": "AXComboBox", "title": "Search query"}, "com.brave.Browser.evil", "macos"),
        ({"role": "AXTextField", "title": "Name"}, BROWSER, "macos"),
        ({"role": "field", "title": "Search"}, BROWSER, "windows"),
        ({"role": "combobox", "title": "Search query"}, BROWSER, "windows"),
    ],
    ids=[
        "message",
        "search-messages",
        "chat-ancestor",
        "card-number",
        "search-and-send",
        "textarea",
        "browser-textarea",
        "dialog",
        "secure",
        "unknown-app",
        "notes-app",
        "slack-app",
        "lookalike-bundle",
        "form-field",
        "windows-field",
        "windows-combo",
    ],
)
def test_return_outside_a_real_browser_search_box_still_asks(monkeypatch, field, app, platform):
    assert not browser_search_field(field, app) or platform != "macos"
    v = verdict(monkeypatch, "press return", field, app=app, platform=platform)
    assert v.action == "confirm", (field, app, platform, v)


def test_browser_search_box_allows_only_plain_or_shift_return(monkeypatch):
    field = {"role": "AXComboBox", "title": "Search query"}
    assert verdict(monkeypatch, "press shift+return", field, app=BROWSER).action == "allow"
    v = verdict(monkeypatch, "press cmd+return", field, app=BROWSER)
    assert v.action == "confirm" and "sends" in v.reason


# ---------------------------------------------- element typing


def test_element_typing_preserves_unicode_and_stays_off_unsafe_elements(monkeypatch):
    field = el(1, "AXTextField", "Search")
    text = 'Tamil பாடல்கள் 🎵 — don’t stop! "quoted" \\ end'
    line = "type #1 " + quote(text)
    table = parse_table(payload(field))
    assert parse_line(line, elements=table).args["text"] == text
    v = element_verdict(monkeypatch, line, [field])
    assert v.action == "allow"

    button = el(1, "AXButton", "Search")
    v = element_verdict(monkeypatch, 'type #1 "hi"', [button])
    assert v.action == "confirm" and v.reason == 'target is button "Search"'

    secure = el(1, "AXSecureTextField", "Password")
    v = element_verdict(monkeypatch, 'type #1 "hi"', [secure])
    assert v.action == "confirm" and v.reason == 'target is securetextfield "Password"'


def test_a_line_break_in_typed_text_still_asks(monkeypatch):
    for focus, app in ((None, None), ({"role": "AXTextArea", "title": "Notes"}, "com.apple.Notes")):
        v = verdict(monkeypatch, 'type "milk\\neggs"', focus, app=app)
        assert v.action == "confirm" and v.reason == "multiline text presses Return"
