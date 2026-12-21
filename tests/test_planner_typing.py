"""Wave 8 typing flows through the real planner, session and gate.

Each test drives a fake Mac app client over the websocket: the planner is a
scripted provider, the safety decider answers low risk (0.10) and neutral
step_done (0.50), and every confirmation is refused, so a flow that asks
cannot complete. Focus reports are sent asynchronously shortly after the
command ran (after_cmd), like the Mac client's next client.state; the
production focus lag stays 1.2 s.
"""

from __future__ import annotations

import asyncio
import json

import pytest

from rashy import instant
from rashy.brain.prompt import system_prompt
from rashy.commands import parse_line, quote
from rashy.providers.fake import FakeProvider
from rashy.server import dispatch as dispatch_mod

from brain_host import as_brain_host
from test_server import client, frame, send


@pytest.fixture(autouse=True)
def _mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


class Flow:
    """A fake app client that acks commands, rotates frames and reports focus."""

    NOTES = ("Notes", "com.apple.Notes")
    BRAVE = ("Brave", "com.brave.Browser")
    FINDER = ("Finder", "com.apple.finder")

    def __init__(
        self,
        ws,
        session,
        *,
        focus_after=None,
        delay=0.15,
        initial_focus=None,
        initial_app="Finder",
        initial_bundle="com.apple.finder",
    ):
        self.ws, self.s = ws, session
        self.focus_after = focus_after or {}
        self.delay = delay
        self.initial_focus = initial_focus
        self.initial_app = initial_app
        self.initial_bundle = initial_bundle
        self.seq = 17
        self.lines: list[str] = []
        self.confirmations: list[str] = []
        self.events: list[dict] = []
        self.tasks: list[asyncio.Task] = []

    async def frame(self, color="white"):
        self.seq += 1
        await self.ws.send(frame(seq=self.seq, color=color))
        await send(self.ws, "media.frame.meta", seq=self.seq, display=7)

    async def report_focus(self, cmd_id, focus):
        await asyncio.sleep(self.delay)
        await send(
            self.ws,
            "client.state",
            held=[],
            frontmost_app=self.initial_app if self.initial_bundle == "com.apple.finder" else "Brave",
            frontmost_bundle=self.initial_bundle,
            pointer={"x": 40, "y": 20},
            ax_focus=dict(focus, after_cmd=cmd_id),
        )

    async def start(self, task):
        state = dict(
            held=[],
            frontmost_app=self.initial_app,
            frontmost_bundle=self.initial_bundle,
            pointer={"x": 40, "y": 20},
        )
        if self.initial_focus is not None:
            state["ax_focus"] = dict(self.initial_focus)
        await send(self.ws, "client.state", **state)
        await asyncio.sleep(0.03)
        await send(self.ws, "input.text.append", text=task)

    async def run(self, task, done_states=("done", "stopped", "failed", "cancelled")):
        await self.start(task)
        colors = iter(["gray", "blue", "green", "yellow", "purple", "orange", "pink", "brown"])
        async with asyncio.timeout(20):
            while True:
                event = json.loads(await self.ws.recv())
                self.events.append(event)
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        self.lines.append(c["line"])
                        observed = (
                            {"via": "workspace", "open": "url"} if c["line"].startswith("open") else {"via": "noop"}
                        )
                        await send(
                            self.ws,
                            "computer.command.results",
                            results=[dict(cmd_id=c["cmd_id"], at=float(self.seq), ok=True, observed=observed)],
                        )
                        await self.frame(next(colors, "white"))
                        if c["line"] in self.focus_after and self.focus_after[c["line"]] is not None:
                            self.tasks.append(
                                asyncio.create_task(self.report_focus(c["cmd_id"], self.focus_after[c["line"]]))
                            )
                elif kind == "confirm.request":
                    self.confirmations.append(data["summary"])
                    await send(self.ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                elif kind == "task.updated" and data.get("state") in done_states:
                    return data

    def of(self, kind):
        return [e["data"] for e in self.events if e["type"] == kind]

    async def close(self):
        for t in self.tasks:
            t.cancel()
        await asyncio.gather(*self.tasks, return_exceptions=True)


async def flow_session(
    monkeypatch,
    script,
    *,
    task,
    mode="drive",
    focus_after=None,
    initial_focus=None,
    initial_app="Finder",
    initial_bundle="com.apple.finder",
    delay=0.15,
):
    monkeypatch.setenv("OPENROUTER_API_KEY", "test-key")
    monkeypatch.setenv("RASHY_FAKE_ANSWERS", json.dumps({"risk": 0.4, "step_done": 0.5}))
    planner = FakeProvider(script=script, chunk=7)
    monkeypatch.setattr("rashy.server.session.get_provider", lambda *_: planner)
    async with client(mode, platform="macos", drive_consent=True, capabilities=["open.browser"]) as (ws, s):
        s.cfg.provider = "openrouter:test/planner"
        s.cfg.decider = "fake"
        s.cfg.app_response_timeout_s = 0.05
        flow = Flow(
            ws,
            s,
            focus_after=focus_after,
            delay=delay,
            initial_focus=initial_focus,
            initial_app=initial_app,
            initial_bundle=initial_bundle,
        )
        try:
            final = await flow.run(task)
        finally:
            await flow.close()
        return flow, final, planner


def run_flow(monkeypatch, script, **kw):
    return asyncio.run(flow_session(monkeypatch, script, **kw))


SEARCH = {"role": "AXComboBox", "title": "Search query"}
ADDRESS = {"role": "AXTextField", "title": "Address and search bar"}


# ------------------------------------------- the Wave 8 YouTube search flow


def test_click_then_type_then_return_in_youtube_search_never_asks(monkeypatch):
    """The live Mac client reads focus after the click, then sends its one
    client.state report ~0.15 s later: well inside the old fixed 1.2 s lag.
    That report counts at once (after_cmd is the click), so the query and
    Return run without a confirmation."""
    assert dispatch_mod.FOCUS_REPORT_LAG_S == 1.2
    script = [
        'open "https://www.youtube.com" in brave\n',
        "click 40 20\n",
        'type "Tamil songs"\n',
        "press return\n",
        'done "The Tamil songs search results are open"\n',
    ]
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Open YouTube, search for Tamil songs and play the first result",
        focus_after={
            'open "https://www.youtube.com" in brave': ADDRESS,
            "click 40 20": SEARCH,
            'type "Tamil songs"': SEARCH,
            "press return": SEARCH,
        },
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.confirmations == []
    assert flow.lines == [
        'open "https://www.youtube.com" in brave',
        "click 40 20",
        'type "Tamil songs"',
        "press return",
        'done "The Tamil songs search results are open"',
    ]
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 5


def test_same_turn_type_and_return_submits_a_browser_search(monkeypatch):
    """`type "Tamil songs"` and `press return` in one planner turn: typing
    keeps the known text focus for the Return, and the browser search box
    lets a plain Return submit."""
    script = [
        "click 40 20\n",
        'type "Tamil songs"\npress return\n',
        'done "Searched Tamil songs"\n',
    ]
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Click the YouTube search box and search for Tamil songs",
        focus_after={"click 40 20": SEARCH},
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.confirmations == []
    assert flow.lines == ["click 40 20", 'type "Tamil songs"', "press return", 'done "Searched Tamil songs"']
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 3


def test_unknown_focus_after_click_still_asks_and_never_types(monkeypatch):
    monkeypatch.setattr(dispatch_mod, "FOCUS_REPORT_WAIT_S", 0.3)
    script = ["click 40 20\n", 'type "Tamil songs"\n']
    flow, final, _ = run_flow(
        monkeypatch,
        script,
        task="Open YouTube, search for Tamil songs and play the first result",
        focus_after={},
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.lines == ["click 40 20"]
    assert flow.confirmations == ['type "Tamil songs" (the focused element is unknown)']
    assert final["state"] == "stopped"
    errors = flow.of("error")
    assert errors and errors[-1]["message"] == "Task stopped: type did not run: confirmation was not granted"


def test_separate_type_and_return_turns_in_notes_need_no_confirmation(monkeypatch):
    """Notes is focused already (a legacy report without after_cmd), the
    planner types on one turn and presses Return on the next: typing keeps
    the app, so the earlier report's Notes bundle still lets Return start a
    new line while the newer focus report is still on its way."""
    script = ['type "milk"\n', "press return\n", 'type "eggs"\n', 'done "Wrote the list in Notes"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Write milk and eggs on separate lines in Notes",
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
        focus_after={
            'type "milk"': {"role": "AXTextArea", "title": "Notes"},
            "press return": {"role": "AXTextArea", "title": "Notes"},
            'type "eggs"': {"role": "AXTextArea", "title": "Notes"},
        },
    )
    assert flow.confirmations == []
    assert flow.lines == ['type "milk"', "press return", 'type "eggs"', 'done "Wrote the list in Notes"']
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 4


# ------------------------------------------- safety: secure and non-text focus


def test_same_turn_pixel_click_and_type_with_unknown_focus_still_asks(monkeypatch):
    """Pixel-only targets keep the staged flow: a click in the same turn does
    not make an unlisted focus safe to type into."""
    script = ['click 40 20\ntype "Tamil songs"\n', 'say "blocked"\n']
    flow, final, _ = run_flow(
        monkeypatch,
        script,
        task="Click the YouTube search box and search for Tamil songs",
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.lines == ["click 40 20"]
    assert flow.confirmations == ['type "Tamil songs" (the focused element is unknown)']
    assert final["state"] == "stopped"


def test_secure_focus_after_click_always_asks_before_typing(monkeypatch):
    script = ["click 40 20\n", 'type "hunter2"\n']
    flow, final, _ = run_flow(
        monkeypatch,
        script,
        task="Type into the field",
        focus_after={"click 40 20": {"role": "AXSecureTextField", "title": "Password"}},
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.lines == ["click 40 20"]
    assert flow.confirmations == ['type "hunter2" (securetextfield "Password")']
    assert final["state"] == "stopped"


def test_known_button_focus_asks_before_typing(monkeypatch):
    script = ['type "happy birthday"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Type happy birthday",
        initial_focus={"role": "AXButton", "title": "Done"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert planner.calls  # instant typing routed to the planner with no typing focus
    assert flow.lines == []
    assert flow.confirmations == ['type "happy birthday" (the focused element is button "Done", not a text field)']
    assert final["state"] == "stopped"


# ------------------------------------------- instant typing and focus routing


def test_instant_typing_runs_when_a_text_box_is_already_focused(monkeypatch):
    script = ['done "should not be called"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="type happy birthday",
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert flow.lines == ['type "happy birthday"']
    assert planner.calls == []
    assert flow.confirmations == []
    assert final["state"] == "done"
    assert flow.of("error") == []


def test_instant_typing_without_focus_goes_to_the_planner_for_an_honest_stop(monkeypatch):
    script = ['say "There is no text box on screen to type into."\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="type happy birthday",
        initial_focus=None,
        initial_app="Finder",
        initial_bundle="com.apple.finder",
    )
    assert len(planner.calls) == 1
    assert flow.lines == ['say "There is no text box on screen to type into."']
    assert not any(line.startswith("type ") for line in flow.lines)
    assert flow.confirmations == []
    assert final["state"] == "done"
    prompt = str(planner.calls[0]["messages"])
    assert "type happy birthday" in prompt
    assert "To type text for the user" in prompt


def test_instant_typing_with_secure_focus_goes_to_the_planner(monkeypatch):
    script = ['say "I cannot type into a password field without asking."\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="type hunter2",
        initial_focus={"role": "AXSecureTextField", "title": "Password"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert len(planner.calls) == 1
    assert not any(line.startswith("type ") for line in flow.lines)
    assert flow.confirmations == []
    assert final["state"] == "done"


# ------------------------------------------- arbitrary text, unicode, notes


def test_planner_types_exact_unicode_punctuation_and_quotes(monkeypatch):
    text = 'Vanakkam, தமிழ்! 🎉 — don’t stop! "quoted" \\ end'
    script = [f"type {quote(text)}\n", 'done "Typed the note"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Write a birthday note in Notes",
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert flow.confirmations == []
    parsed = [parse_line(line) for line in flow.lines]
    assert parsed[0].args["text"] == text
    assert flow.lines[-1] == 'done "Typed the note"'
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 2


def test_planner_writes_several_note_lines_with_plain_return(monkeypatch):
    script = ['type "milk"\npress return\ntype "eggs"\n', 'done "Wrote the list in Notes"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Write milk and eggs on separate lines in Notes",
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert flow.confirmations == []
    assert flow.lines == ['type "milk"', "press return", 'type "eggs"', 'done "Wrote the list in Notes"']
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 2


def test_browser_chat_textarea_accepts_typing_but_return_still_asks(monkeypatch):
    script = ['type "on my way"\npress return\n']
    flow, final, _ = run_flow(
        monkeypatch,
        script,
        task="Put on my way in the box",
        initial_focus={"role": "AXTextArea", "title": "Message"},
        initial_app="Brave",
        initial_bundle="com.brave.Browser",
    )
    assert flow.lines == ['type "on my way"']
    assert flow.confirmations == ['press return (the focused element is textarea "Message", where Return may send)']
    assert final["state"] == "stopped"


def test_planner_splits_long_text_across_type_lines(monkeypatch):
    first = "A" * 1700 + " தமிழ்"
    second = "🎉" * 300 + " end"
    whole = first + second
    assert len(first) <= 2000 and len(second) <= 2000 and len(whole) > 2000
    script = [f"type {quote(first)}\ntype {quote(second)}\n", 'done "Typed the whole note"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task="Write the long note in Notes",
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert flow.confirmations == []
    pieces = [parse_line(line).args["text"] for line in flow.lines[:2]]
    assert len(pieces) == 2 and pieces[0] == first and pieces[1] == second
    assert "".join(pieces) == whole
    assert final["state"] == "done"
    assert flow.of("error") == []
    assert len(planner.calls) == 2


# ------------------------------------------- instant verbatim grammar


@pytest.mark.parametrize(
    "utterance, expected",
    [
        ("type what I say: Hello, world!", "Hello, world!"),
        ("Type exactly: Tamil பாடல்கள் 🎵!", "Tamil பாடல்கள் 🎵!"),
        ("type verbatim don’t stop.", "don’t stop."),
        ("type: Café — 2 + 2 = 4?", "Café — 2 + 2 = 4?"),
        ("write what I say: please call me", "please call me"),
        ("Hey Rashy, type this: open notes and type hello", "open notes and type hello"),
        ("type that: I’m ready!", "I’m ready!"),
        ('type the following: a\\b "quoted"', 'a\\b "quoted"'),
        ("type don’t stop", "don’t stop"),
        ('type "don’t stop!"', "don’t stop!"),
        ("type hello.", "hello"),
    ],
)
def test_instant_verbatim_typing_keeps_the_users_words(utterance, expected):
    intent = instant.match(utterance, platform="macos")
    assert intent is not None and intent.kind == "type"
    assert intent.text == expected
    line = instant.plan(intent, 128, 96)[0]
    parsed = parse_line(line)
    assert parsed.verb == "type" and parsed.args["text"] == expected


def test_type_punctuated_question_without_verbatim_still_goes_to_planner():
    assert instant.match("type hello?", platform="macos") is None


def test_instant_verbatim_unicode_runs_without_the_planner(monkeypatch):
    task = "type what I say: Vanakkam, தமிழ்! 🎉"
    script = ['done "should not be called"\n']
    flow, final, planner = run_flow(
        monkeypatch,
        script,
        task=task,
        initial_focus={"role": "AXTextArea", "title": "Notes"},
        initial_app="Notes",
        initial_bundle="com.apple.Notes",
    )
    assert flow.lines == ['type "Vanakkam, தமிழ்! 🎉"']
    assert parse_line(flow.lines[0]).args["text"] == "Vanakkam, தமிழ்! 🎉"
    assert planner.calls == []
    assert flow.confirmations == []
    assert final["state"] == "done"
    assert flow.of("error") == []


# ------------------------------------------- planner prompt guidance


@pytest.mark.parametrize("platform", ["macos", "windows"])
def test_planner_prompt_has_typing_and_verbatim_guidance(platform):
    prompt = system_prompt(platform=platform, app_client=True)
    assert "To type text for the user" in prompt
    assert "Never type into empty space or guess where the cursor is" in prompt
    assert "If no text box is visible to type into" in prompt
    assert "never translated, reworded, summarised or answered" in prompt
    assert "Tamil, Hindi" in prompt
    assert "split longer text into several type lines" in prompt
    assert "press return, then type the next line" in prompt
    assert 'escape a backslash as \\\\ and a double quote as \\"' in prompt
    assert "Fast typing" in prompt
    assert "Pixel-only, big changes, Background, unknown/secure focus stay staged" in prompt
