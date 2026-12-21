"""Wave-1 cross-seam: executor failures reach the planner and the user clearly.

The Mac client (w1/executor) now refuses Background pointer actions it cannot
perform (`background_pointer`, `background_app_hidden`), unconfirmed typing
(`type_unverified`), and posting without Accessibility permission
(`no_post_access`). The planner must get a specific recovery hint for the
recoverable refusals, an honest stop reason when it cannot continue, and
Background `open` guidance that points at element lines / Drive mode instead
of coordinate clicks on a hidden app. Offline: scripted planner + websocket.
"""

from __future__ import annotations

import asyncio
import json

from brain_host import as_brain_host
from rashy.brain.loop import BACKGROUND_OPENED, BACKGROUND_OPENED_LINK
from rashy.brain.prompt import BACKGROUND_HINT
from rashy.providers.fake import FakeProvider
from rashy.server.dispatch import RECOVERY_HINTS, STOP_REASONS, recoverable
from test_server import client, frame, send

# Exact error strings the Mac client returns (app/Sources/RashyClient/Executor.swift,
# EventPoster.swift on w1/executor).
BACKGROUND_POINTER = (
    "background_pointer: no accessible control was found at that point; nothing was sent. "
    "Use an element line (press #N, type #N) or Drive mode"
)
BACKGROUND_APP_HIDDEN = (
    "background_app_hidden: the app opened in Background is not visible at that point because another "
    "window is in front; nothing was sent. Use Drive mode or bring the app forward first"
)
TYPE_UNVERIFIED = "type_unverified: the focused field did not show the typed text; nothing was confirmed typed"
NO_POST_ACCESS = "no_post_access: macOS has not allowed Rashy to post events (Accessibility), so nothing was sent"
GENERIC = "the app could not complete the action"


def test_new_client_codes_have_recovery_hints_and_specific_stop_reasons():
    for code, payload in (
        ("background_pointer", BACKGROUND_POINTER),
        ("background_app_hidden", BACKGROUND_APP_HIDDEN),
        ("type_unverified", TYPE_UNVERIFIED),
    ):
        # Client refusals that posted nothing are recoverable in Background
        # (and dry-run, like the other safe refusals), never in Drive.
        assert recoverable(payload, "background") == RECOVERY_HINTS[code], code
        assert recoverable(payload, "dry-run") == RECOVERY_HINTS[code], code
        assert recoverable(payload, "drive") is None, code
        assert recoverable(payload, "guide") is None, code
        assert "Drive mode" in RECOVERY_HINTS[code], code
        assert STOP_REASONS[code] and STOP_REASONS[code] != GENERIC, code
    assert "element line" in RECOVERY_HINTS["background_pointer"]
    assert "front app" in RECOVERY_HINTS["background_app_hidden"]
    assert "click" in RECOVERY_HINTS["type_unverified"].lower() and "type #N" in RECOVERY_HINTS["type_unverified"]

    # Missing Accessibility permission is not recoverable: stop and name it.
    for mode in ("background", "dry-run", "drive"):
        assert recoverable(NO_POST_ACCESS, mode) is None
    assert "Accessibility" in STOP_REASONS["no_post_access"]
    assert GENERIC not in STOP_REASONS["no_post_access"]
    # STOP_REASONS keys parse the client's "code: detail" shape.
    assert NO_POST_ACCESS.split(":", 1)[0] in STOP_REASONS


def test_background_guidance_explains_hidden_app_pointer_refusals():
    for text in (BACKGROUND_OPENED, BACKGROUND_OPENED_LINK, BACKGROUND_HINT):
        assert "background_app_hidden" in text
        assert "Drive mode" in text
        assert "click #N" in text and "type #N" in text
    opened = BACKGROUND_OPENED.format(line='open "Music"')
    assert 'open "Music" ran. In Background mode the app opens but stays behind the window in front' in opened
    assert "Keys and typing now go to it" in opened
    assert "Do not open it again" in opened
    for action in ("clicks", "double-clicks", "scrolls", "drags", "mouse holds"):
        assert action in opened
    link = BACKGROUND_OPENED_LINK.format(line='open "https://www.youtube.com" in brave')
    assert "a link opens without bringing the browser to the front" in link
    assert "Do not open the link again" in link
    # Safety guidance kept: app never comes to the front; screenshots need Drive.
    assert "never comes to the front" in BACKGROUND_HINT
    assert "screenshot" in BACKGROUND_HINT and "Drive mode" in BACKGROUND_HINT


def scripted(monkeypatch, turns):
    """A planner that writes turns[i] on its i-th turn and records the
    system prompt and last context message it was sent."""
    seen = []

    class Planner(FakeProvider):
        async def stream(self, messages, *a, **kw):
            seen.append((messages[0].content, messages[-1].content))
            for line in turns[min(len(seen), len(turns)) - 1]:
                yield line + "\n"

    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: Planner())
    monkeypatch.setenv("OPENROUTER_API_KEY", "test-key")
    return seen


async def task_flow(mode, task, reply):
    """Run one real websocket task: scripted planner, a client that answers
    each command with `reply(line)` -> extra result fields (ok/error/observed)."""
    async with client(mode, platform="macos", drive_consent=True, capabilities=["open.browser"]) as (ws, s):
        s.cfg.provider = "openrouter:test/planner"
        s.cfg.decider = "local"
        s.cfg.app_response_timeout_s = 0.02
        await send(ws, "client.state", held=[], frontmost_app="Finder", pointer={"x": 10, "y": 10})
        await send(ws, "input.text.append", text=task)
        seq, lines, events = 17, [], []
        colors = iter(["blue", "green", "yellow", "purple", "orange", "pink", "brown", "gray"])
        async with asyncio.timeout(15):
            while True:
                event = json.loads(await ws.recv())
                events.append(event)
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        lines.append(c["line"])
                        extra = reply(c["line"])
                        if extra is None:
                            observed = (
                                {"via": "workspace", "open": "url"} if c["line"].startswith("open") else {"via": "noop"}
                            )
                            extra = dict(ok=True, observed=observed)
                        await send(
                            ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=float(seq), **extra)]
                        )
                        seq += 1
                        await ws.send(frame(seq=seq, color=next(colors, "white")))
                        await send(ws, "media.frame.meta", seq=seq, display=7)
                elif kind == "confirm.request":
                    await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                elif kind == "task.updated" and data.get("state") in ("done", "stopped", "failed", "cancelled"):
                    return lines, events, data


def of(events, kind):
    return [e["data"] for e in events if e["type"] == kind]


def test_background_hidden_app_click_is_feedback_and_the_planner_recovers(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(
        monkeypatch,
        [
            ['open "https://www.youtube.com" in brave'],
            ["click 40 20\nscroll 40 20 0 200"],
            ['say "Brave is open behind your window; bring it forward or switch to Drive mode."'],
        ],
    )

    def reply(line):
        if line == "click 40 20":
            return dict(ok=False, error=BACKGROUND_APP_HIDDEN)
        if line.startswith("scroll"):
            return dict(ok=False, error=BACKGROUND_APP_HIDDEN)
        return None

    lines, events, final = asyncio.run(
        task_flow("background", "Open YouTube, search for Tamil songs and play the first result", reply)
    )
    # The refused click ends its reply before the scroll line runs.
    assert lines == [
        'open "https://www.youtube.com" in brave',
        "click 40 20",
        'say "Brave is open behind your window; bring it forward or switch to Drive mode."',
    ]
    assert len(seen) == 3
    # After the Background open, the planner is told about the hidden-app refusal.
    assert BACKGROUND_OPENED_LINK.format(line='open "https://www.youtube.com" in brave') in seen[1][1]
    # The next turn says what was refused and how to recover; the run went on.
    feedback = seen[2][1]
    assert "click 40 20 did not run (background_app_hidden)" in feedback
    assert RECOVERY_HINTS["background_app_hidden"] in feedback
    assert "say" in lines[-1]
    assert final["state"] == "done"
    assert of(events, "error") == []
    assert of(events, "confirm.request") == []


def test_background_pointer_feedback_recovers_then_stops_with_the_specific_reason(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(monkeypatch, [["click 40 20"], ["click 40 20"], ["click 40 20"], ['say "never"']])

    def reply(line):
        return dict(ok=False, error=BACKGROUND_POINTER) if line.startswith("click") else None

    lines, events, final = asyncio.run(task_flow("background", "click the search box", reply))
    assert lines == ["click 40 20", "click 40 20", "click 40 20"]
    # The client's "nothing was sent" error detail is trimmed from the safety
    # decider's Recent context: the retries are not mistaken for risky lines.
    assert of(events, "confirm.request") == []
    # MAX_RECOVERIES = 2: the first two refusals are feedback, the third stops.
    assert len(seen) == 3
    assert "click 40 20 did not run (background_pointer)" in seen[1][1]
    assert RECOVERY_HINTS["background_pointer"] in seen[1][1]
    assert RECOVERY_HINTS["background_pointer"] in seen[2][1]
    assert final["state"] == "stopped"
    errors = of(events, "error")
    assert errors and errors[-1]["message"] == f"Task stopped: click failed: {STOP_REASONS['background_pointer']}"
    assert GENERIC not in errors[-1]["message"]


def test_risk_context_keeps_error_codes_but_drops_refusal_prose():
    from rashy.brain.loop import Brain

    brain = Brain.__new__(Brain)
    brain.task = "click the search box"
    brain.confirmed = [
        "click 40 20 (error: background_pointer: no accessible control was found; nothing was sent. Use Drive mode)",
        'type "hello (error: x)" (error: type_unverified: the focused field did not show the typed text)',
        'open "Music" (ok)',
        "click 10 10 (error: stale_target)",
    ]
    recent = brain._risk_context()
    assert "click 40 20 (error: background_pointer)" in recent
    assert 'type "hello (error: x)" (error: type_unverified)' in recent
    assert 'open "Music" (ok)' in recent
    assert "click 10 10 (error: stale_target)" in recent
    assert "sent" not in recent and "typed text" not in recent


def test_type_unverified_is_feedback_in_background(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(monkeypatch, [['type "Tamil"'], ['say "I could not confirm the text in the field."']])

    def reply(line):
        return dict(ok=False, error=TYPE_UNVERIFIED) if line.startswith("type") else None

    lines, events, final = asyncio.run(task_flow("background", "find Tamil songs on the page", reply))
    assert lines[0] == 'type "Tamil"'
    assert len(seen) == 2
    feedback = seen[1][1]
    assert 'type "Tamil" did not run (type_unverified)' in feedback
    assert RECOVERY_HINTS["type_unverified"] in feedback
    assert final["state"] == "done"
    assert of(events, "error") == []


def test_no_post_access_is_not_recovered_and_stops_with_an_honest_message(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    seen = scripted(monkeypatch, [["click 40 20"], ['say "never"']])

    def reply(line):
        return dict(ok=False, error=NO_POST_ACCESS) if line.startswith("click") else None

    lines, events, final = asyncio.run(task_flow("background", "click the button", reply))
    assert lines == ["click 40 20"]  # no recovery turn: the client cannot post events
    assert len(seen) == 1
    assert final["state"] == "stopped"
    errors = of(events, "error")
    assert errors and errors[-1]["message"] == f"Task stopped: click failed: {STOP_REASONS['no_post_access']}"
    assert "Accessibility" in errors[-1]["message"] and GENERIC not in errors[-1]["message"]
