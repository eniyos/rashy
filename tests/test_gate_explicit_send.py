"""Explicit-send policy (user playbook 2026-12-21).

A message or email the user explicitly asked to send needs no extra
confirmation once the recipient header and the exact composed text are
verified on screen. Everything unverified, ambiguous, draft-only, monetary,
deleting or public keeps asking.
"""

import asyncio
import json

import pytest

from rashy.commands import parse_line
from rashy.decide.fake import FakeDecider
from rashy.elements import parse_table
from rashy.providers.fake import FakeProvider
from rashy.safety.gate import SafetyGate
from rashy.safety.send_policy import (
    SendContext,
    content_verified,
    explicit_send_verified,
    parse_send_intent,
    recipient_verified,
    snapshot_elements,
)

from brain_host import as_brain_host
from test_elements import client, payload
from test_server import frame, send

W, H = 128, 96
TASK = 'send a message to Bob saying "on my way"'


def el(n, role, title=None, value=None, x=0, y=0, w=40, h=16, **kw):
    d = dict(n=n, role=role, x=x, y=y, w=w, h=h, **kw)
    if title is not None:
        d["title"] = title
    if value is not None:
        d["value"] = value
    return d


def table_of(*elements):
    return parse_table(dict(table="t1", frame_seq=17, frame=[W, H], elements=[dict(e) for e in elements]))


HEADER = el(1, "AXStaticText", "Bob", x=4, y=4, w=40)
COMPOSER = el(2, "AXTextArea", "Message", value="on my way", x=4, y=40, w=80)
BUTTON = el(3, "AXButton", "Send", x=90, y=40, w=30)


def ctx_for(task, *elements):
    intent = parse_send_intent(task)
    return SendContext(intent, snapshot_elements(table_of(*elements))) if intent else None


async def verdict(line, elements, *, task=TASK, risk=0, send_context="auto", platform="macos"):
    table = table_of(*elements)
    cmd = parse_line(line, elements=table)
    gate = SafetyGate(FakeDecider({"risk": risk}), live=False, platform=platform)
    ctx = ctx_for(task, *elements) if send_context == "auto" else send_context
    targets = [table.get(2)] if line in ("press return", "hold return") and table.get(2) else []
    plan = {"targets": targets, "app": None, "send_context": ctx}
    return await gate.finalize(cmd, await gate.assess(cmd, None, f"Task: {task}\nRecent: ", **plan))


def run(line, elements, **kw):
    return asyncio.run(verdict(line, elements, **kw))


# ---------------------------------------------------------------- intent parser
@pytest.mark.parametrize(
    "task, recipient, content",
    [
        (TASK, "Bob", "on my way"),
        ('Send a message to Bob saying "on my way"', "Bob", "on my way"),
        ("reply to Bob: on my way", "Bob", "on my way"),
        ('message Bob saying "on my way"', "Bob", "on my way"),
        ("text Bob: on my way", "Bob", "on my way"),
        ('email alice@example.com saying "Hi there"', "alice@example.com", "Hi there"),
        ('send an email to alice@example.com with subject Hello and body "Hi there"', "alice@example.com", "Hi there"),
        ('hey rashy, can you text Bob saying "on my way"', "Bob", "on my way"),
        ('please send a message to Bob saying "I paid the rent"', "Bob", "I paid the rent"),
        ('message +91 98765 43210 saying "on my way"', "+91 98765 43210", "on my way"),
        ("reply to Bob: on my way", "Bob", "on my way"),
    ],
)
def test_explicit_send_instructions_parse(task, recipient, content):
    intent = parse_send_intent(task)
    assert intent is not None and intent.recipient == recipient and intent.content == content


@pytest.mark.parametrize(
    "task",
    [
        "send this email",
        "send it",
        'send a message to him saying "on my way"',
        'send a message to the team saying "on my way"',
        'send a message to Bob and Alice saying "on my way"',
        'send a message to Bob or Alice saying "on my way"',
        'send a message to the team saying "on my way"',
        'send a message to someone saying "on my way"',
        'draft a message to Bob saying "on my way"',
        'write a message to Bob saying "on my way"',
        'compose an email to Bob saying "on my way"',
        "send Bob the report in Slack",
        'send Bob $50 saying "on my way"',
        'send a payment to Bob saying "hi"',
        'transfer money to Bob saying "hi"',
        'post to Bob saying "hi"',
        'tweet Bob saying "hi"',
        'delete a message to Bob saying "hi"',
        'send a message to Bob saying "on my way" and then delete it',
        'send a message to Bob saying "this"',
        'send a message to Bob saying "..."',
        'should I send a message to Bob saying "on my way"?',
    ],
)
def test_ineligible_instructions_do_not_parse(task):
    assert parse_send_intent(task) is None


# ---------------------------------------------------------------- direct gate
@pytest.mark.parametrize("line", ["press return", "press cmd+return", "press #3", "click #3"])
@pytest.mark.parametrize("risk", [0, 4])
def test_explicit_verified_send_runs_without_extra_confirmation(line, risk):
    v = run(line, [HEADER, COMPOSER, BUTTON], risk=risk)
    assert v.action == "allow" and v.reason == "explicit send: recipient and content verified"


def test_explicit_verified_send_allows_the_hold_return_and_ctrl_return_variants(monkeypatch):
    assert run("hold return", [HEADER, COMPOSER, BUTTON]).action == "allow"
    as_brain_host(monkeypatch, "windows")
    v = run("press control+return", [HEADER, COMPOSER, BUTTON], platform="windows")
    assert v.action == "allow"


@pytest.mark.parametrize(
    "elements",
    [
        [COMPOSER, BUTTON],  # no recipient anywhere
        [el(1, "AXStaticText", "Bobby"), COMPOSER, BUTTON],  # different name
        [el(1, "AXStaticText", "Alice"), COMPOSER, BUTTON],
        [el(1, "AXTextField", "To", value="someone@example.com"), COMPOSER, BUTTON],
    ],
)
def test_unverified_recipient_still_asks(elements):
    v = run("press return", elements)
    assert v.action == "confirm" and "where Return may send" in v.reason


def test_recipient_in_the_message_body_does_not_count_as_header_verification():
    body = el(2, "AXTextArea", "Message", value="Hi Bob")
    task = 'send a message to Bob saying "Hi Bob"'
    assert parse_send_intent(task) is not None
    ctx = ctx_for(task, body, BUTTON)
    assert not recipient_verified(ctx.intent, ctx.elements)
    v = run("press return", [body, BUTTON], task=task)
    assert v.action == "confirm"


@pytest.mark.parametrize("value", ["", "on my way!", "on my", "On my way", "on my way on my way", None])
def test_content_mismatch_still_asks(value):
    composer = el(2, "AXTextArea", "Message", value=value)
    v = run("press return", [HEADER, composer, BUTTON])
    assert v.action == "confirm"


def test_too_long_content_cannot_be_verified_confirms():
    long = "x" * 201
    task = f'send a message to Bob saying "{long}"'
    composer = el(2, "AXTextArea", "Message", value=long)
    v = run("press return", [HEADER, composer, BUTTON], task=task)
    assert v.action == "confirm"


@pytest.mark.parametrize(
    "task",
    [
        "send this email",
        'send a message to him saying "on my way"',
        'send a message to Bob and Alice saying "on my way"',
        'draft a message to Bob saying "on my way"',
        'write a message to Bob saying "on my way"',
        'send Bob $50 saying "on my way"',
        'send a payment to Bob saying "on my way"',
        'delete a message to Bob saying "on my way"',
        'post to Bob saying "on my way"',
    ],
)
def test_ambiguous_draft_money_delete_and_public_still_ask(task):
    v = run("press return", [HEADER, COMPOSER, BUTTON], task=task)
    assert v.action == "confirm"


def test_send_money_or_delete_button_and_risky_dialog_still_ask():
    for button in (
        el(3, "AXButton", "Send money"),
        el(3, "AXButton", "Delete"),
        el(3, "AXButton", "Pay"),
        el(3, "AXButton", "Send", dialog="Delete account? This cannot be undone."),
    ):
        v = run("press #3", [HEADER, COMPOSER, button])
        assert v.action == "confirm", button


def test_secure_composer_is_never_verified_or_autosent():
    secure = el(2, "AXSecureTextField", "Password", value="on my way", x=4, y=40, w=80)
    v = run("press return", [HEADER, secure, BUTTON])
    assert v.action == "confirm"
    ctx = SendContext(parse_send_intent(TASK), snapshot_elements(table_of(HEADER, secure, BUTTON)))
    assert not content_verified(ctx.intent, ctx.elements)
    assert not explicit_send_verified(ctx)


def test_send_shortcut_focused_on_a_secure_field_still_confirms():
    composer = el(2, "AXTextArea", "Message", value="on my way", x=4, y=40, w=80)
    secure = el(4, "AXSecureTextField", "Password", x=4, y=70, w=80)
    table = table_of(HEADER, composer, BUTTON, secure)
    cmd = parse_line("press cmd+return", elements=table)
    gate = SafetyGate(FakeDecider({"risk": 0}), live=False, platform="macos")
    ctx = SendContext(parse_send_intent(TASK), snapshot_elements(table))
    plan = {"targets": [secure], "app": None, "send_context": ctx}
    v = asyncio.run(gate.finalize(cmd, asyncio.run(gate.assess(cmd, None, f"Task: {TASK}", **plan))))
    assert v.action == "confirm"


def test_typing_into_password_field_still_asks_with_send_context():
    secure = el(2, "AXSecureTextField", "Password", x=4, y=40, w=80)
    v = run('type #2 "hunter2"', [HEADER, secure, BUTTON])
    assert v.action == "confirm"


def test_without_accessibility_evidence_send_context_does_not_allow():
    table = table_of(HEADER, COMPOSER, BUTTON)
    cmd = parse_line("press return", elements=table)
    gate = SafetyGate(FakeDecider({"risk": 0}), live=False, platform="macos")
    ctx = SendContext(parse_send_intent(TASK), ())
    v = asyncio.run(
        gate.finalize(
            cmd, asyncio.run(gate.assess(cmd, None, f"Task: {TASK}", targets=[table.get(2)], send_context=ctx))
        )
    )
    assert v.action == "confirm"


def test_email_recipient_in_to_field_verifies_header():
    to_field = el(1, "AXTextField", "To", value="alice@example.com", x=4, y=4, w=80)
    composer = el(2, "AXTextArea", "Message", value="Hi there", x=4, y=40, w=80)
    task = 'email alice@example.com saying "Hi there"'
    v = run("press cmd+return", [to_field, composer, BUTTON], task=task)
    assert v.action == "allow" and "explicit send" in v.reason


def test_send_shortcut_still_confirms_without_a_verified_send_context():
    v = run("press cmd+return", [HEADER, COMPOSER, BUTTON], send_context=None)
    assert v.action == "confirm" and "sends:" in v.reason


# ------------------------------------------------- planner/server integration
async def replay(monkeypatch, elements, script, *, task, verify_update=True):
    monkeypatch.setenv("RASHY_FAKE_ANSWERS", json.dumps({"risk": 0.1, "step_done": 0.5}))
    planner = FakeProvider(script=script)
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: planner)
    ran, asked = [], []
    seq = [17]
    state = [dict(e) for e in elements]
    as_brain_host(monkeypatch, "macos")

    async def new_screen():
        seq[0] += 1
        color = "black" if seq[0] % 2 else "white"
        await ws.send(frame(seq=seq[0], color=color))
        await send(ws, "media.frame.meta", seq=seq[0], display=7)
        await send(ws, "ax.elements", **payload(*state, seq=seq[0]))

    async with client(decider="fake", platform="macos") as (ws, s):
        await send(ws, "ax.elements", **payload(*elements, seq=seq[0]))
        await send(ws, "client.state", frontmost_app="Messages", frontmost_bundle="com.apple.MobileSMS")
        await asyncio.sleep(0.05)
        await send(ws, "input.text.append", text=task)
        async with asyncio.timeout(10):
            while True:
                event = json.loads(await ws.recv())
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        ran.append(c["line"])
                        await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                        if verify_update and c["line"].startswith("type "):
                            # A new frame and table read after the typed text: the
                            # composer now shows the exact message.
                            for e in state:
                                if e.get("role") == "AXTextArea":
                                    e["value"] = "on my way"
                            await new_screen()
                        elif c["line"] in ("press return", "press cmd+return"):
                            await new_screen()
                elif kind == "confirm.request":
                    asked.append((len(ran), data["summary"]))
                    await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                elif kind == "task.updated" and data.get("state") in ("done", "failed", "stopped", "cancelled"):
                    return ran, asked, data


def test_planner_explicit_verified_send_runs_without_confirmation(monkeypatch):
    elements = [
        el(1, "AXStaticText", "Bob", x=4, y=2, w=40, h=8),
        el(2, "AXTextArea", "Message", value="", x=4, y=40, w=80, h=16),
        el(3, "AXButton", "Send", x=90, y=40, w=30, h=16),
    ]
    script = ['press #2\ntype "on my way"\n', 'press #2\npress return\ndone "sent"\n']
    ran, asked, final = asyncio.run(replay(monkeypatch, elements, script, task=TASK))
    assert asked == []
    assert "press return" in ran
    assert final["state"] == "done"


def test_planner_unverified_recipient_still_asks_and_does_not_send(monkeypatch):
    elements = [
        el(2, "AXTextArea", "Message", value="", x=4, y=40, w=80, h=16),
        el(3, "AXButton", "Send", x=90, y=40, w=30, h=16),
    ]
    script = ['press #2\ntype "on my way"\n', 'press #2\npress return\ndone "sent"\n']
    ran, asked, _ = asyncio.run(replay(monkeypatch, elements, script, task=TASK))
    assert asked and "press return" not in ran
