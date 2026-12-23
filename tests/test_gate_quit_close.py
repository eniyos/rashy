"""Quitting an app and closing a window or tab always ask, even at risk 0,
like deleting: cmd+q and cmd+w on macOS. Before, the gate allowed them in
every acting mode whenever the decider scored them low."""

import asyncio

import pytest

from brain_host import as_brain_host
from test_gate_bypasses import FIELD, run
from test_hold_bypass_probes import gate, in_order, wire_check

from rashy.commands import Command, parse_line
from rashy.decide.fake import FakeDecider
from rashy.safety.gate import SafetyGate

MUST_CONFIRM = [
    ("macos", "cmd+q"),
    ("macos", "cmd+w"),
    ("macos", "command+q"),
    ("macos", "cmd+shift+q"),  # log out: contains cmd+q
    ("macos", "cmd+option+w"),  # close every window
    ("macos", "cmd+shift+w"),
]


@pytest.mark.parametrize("platform, combo", MUST_CONFIRM)
def test_quit_and_close_confirm_at_risk_zero_without_asking_the_decider(monkeypatch, platform, combo):
    as_brain_host(monkeypatch, platform)
    decider = FakeDecider({"risk": 0})
    v = asyncio.run(SafetyGate(decider, platform=platform).check(parse_line(f"press {combo}")))
    assert v.action == "confirm" and v.reason.startswith("quits or closes:"), (combo, v)
    assert not decider.calls  # a rule, not a score
    # Losing unsaved work is not something the confirmations switch allows:
    # with confirmations off these still ask.
    off = SafetyGate(FakeDecider({"risk": 0}), platform=platform, confirmations=False)
    v = asyncio.run(off.check(parse_line(f"press {combo}")))
    assert v.action == "confirm" and v.reason.startswith("quits or closes:"), (combo, v)


def test_a_held_modifier_then_q_or_w_asks_too():
    gate_ = SafetyGate(FakeDecider({"risk": 0}), platform="macos")
    gate_.held = {"cmd"}
    for key in ("q", "w"):
        assert gate_.rule_check(parse_line(f"press {key}")).action == "confirm", key
        assert gate_.rule_check(parse_line(f'type "{key}"')).action == "confirm", key


@pytest.mark.parametrize(
    "platform, combo",
    [
        ("macos", "cmd+t"),
        ("macos", "cmd+r"),
        ("macos", "cmd+l"),
    ],
)
def test_other_shortcuts_do_not_ask_by_rule(monkeypatch, platform, combo):
    as_brain_host(monkeypatch, platform)
    assert SafetyGate(platform=platform).rule_check(parse_line(f"press {combo}")) is None


@pytest.mark.parametrize("platform, combo", [("macos", "cmd+option+w"), ("macos", "cmd+w")])
def test_a_model_line_that_quits_asks_and_a_no_posts_nothing(monkeypatch, platform, combo):
    """Over the real wire, in Background mode, at a low risk score: the
    client gets a confirmation, never the key press."""
    ran, asked = run(monkeypatch, [FIELD], f'press {combo}\ndone "closed"\n', platform=platform)
    assert len(asked) == 1 and not any(line.startswith("press") for line in ran), (ran, asked)


def test_a_held_key_the_client_names_its_own_way_counts(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    verdicts, asked = wire_check(["command"], ["press q"])
    assert verdicts[0].action == "deny" and verdicts[0].reason.startswith("quits or closes:"), verdicts
    assert asked and asked[0][0] == "press q"


@pytest.mark.parametrize(
    "platform, lines",
    [
        ("macos", ["hold cmd", 'type "q\\n"']),  # multiline text is named first
        ("macos", ["hold cmd", "hold delete", "press q"]),  # the delete combo is named first
        ("macos", ["press cmd+delete+q"]),
        ("macos", ["press cmd+q+delete"]),
    ],
)
def test_a_close_named_after_another_rule_still_asks_with_confirmations_off(monkeypatch, platform, lines):
    """Another rule (multiline text, a delete combo) reads the line first;
    the close inside it must still ask with confirmations off. Nobody answers
    here, so asking ends in a refusal."""
    as_brain_host(monkeypatch, platform)
    verdicts = asyncio.run(in_order(gate(platform, confirmations=False), lines))
    *before, last = verdicts
    assert all(v.action == "allow" for v in before), [(v.action, v.reason) for v in before]
    assert last.action == "deny" and last.reason.startswith("quits or closes:"), (lines, last)


def test_window_close_asks_and_window_move_is_risk_checked(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    decider = FakeDecider({"risk": 0})
    gate = SafetyGate(decider, platform="macos")
    close = Command("window", {"op": "close"}, "window close")
    v = asyncio.run(gate.check(close))
    assert v.action == "confirm" and v.reason == "quits or closes", v
    assert not decider.calls
    off = SafetyGate(FakeDecider({"risk": 0}), platform="macos", confirmations=False)
    assert asyncio.run(off.check(close)).action == "confirm"
    for op, args in (("move", {"x": 10, "y": 10}), ("resize", {"w": 400, "h": 300}), ("maximize", {})):
        decider.calls.clear()
        cmd = Command("window", {"op": op, **args}, f"window {op}")
        v = asyncio.run(gate.check(cmd))
        assert v.action == "allow", (op, v)
        assert decider.calls, op
