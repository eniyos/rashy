"""The voice-command E2E matrix cases and their expected outcomes.

Each case is one realistic spoken request, its starting screen/app context,
the plan a sensible planner writes (the scripted stub model, one string per
turn; empty for instant commands that never call a model), and a `check`
that returns None when the Mac ended in the right state or a short reason why
not.

Modes: "background" is the app's code default (a new user's mode, where
`open` does not bring the app to the front); "drive" is what the installed
RASH-27 app is currently configured to (full-screen capture, `open` activates
the app). Cases that exercise multi-step visual work carry both to show where
they differ.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Callable

from headless_mac import (
    HeadlessMac,
    MUSIC_RESULT_CENTERS,
    RESULT_CENTERS,
    SEARCH_CENTER,
    dock_center,
)

# --------------------------------------------------------------------- outcome


@dataclass
class Outcome:
    state: str = "none"
    errors: tuple[str, ...] = ()
    says: tuple[str, ...] = ()
    model_turns: int = 0
    model_tasks: tuple[str, ...] = ()
    model_contexts: tuple[str, ...] = ()  # user-message context each planner turn saw (tail)
    planner_outputs: tuple[str, ...] = ()  # what the planner wrote (for live probes)
    confirmations: tuple[str, ...] = ()
    confirm_reasons: tuple[str, ...] = ()
    safety: tuple[dict, ...] = ()
    titles: tuple[str, ...] = ()
    labels: tuple[str, ...] = ()
    timed_out: bool = False
    budget_exhausted: bool = False
    duration_ms: float = 0.0
    events: tuple[str, ...] = ()
    call_meta: tuple[dict, ...] = ()


@dataclass(frozen=True)
class Case:
    id: str
    utterance: str
    check: Callable[[HeadlessMac, Outcome], str | None]
    expected: str  # plain-English expected outcome for the report
    lane: str = "headless"  # headless | live
    mode: str = "background"
    front: str = "Finder"
    running: tuple[str, ...] = ()
    spoken: bool = True
    locked: bool = False  # the Mac is locked: no screen frames, client says frames_unavailable
    pointer: tuple[int, int] | None = None
    page_scrolls: bool = True
    start_url: str = ""
    start_tabs: int = 1
    docs: dict[str, str] = field(default_factory=dict)
    draft_body: str = ""
    script: tuple[str, ...] = ()
    confirm: str = "approve"
    max_turns: int = 8
    timeout_s: float = 15.0
    default_browser: str = "Brave Browser"
    required: bool = True
    reason: str = ""  # why the case exists / which seam it probes


# --------------------------------------------------------------------- checks


def _instant(o: Outcome) -> str | None:
    return None if o.model_turns == 0 else f"instant request went to the planner ({o.model_turns} turns)"


def _planner(o: Outcome) -> str | None:
    return None if o.model_turns >= 1 else "request never reached the planner (matched as instant?)"


def _done(o: Outcome) -> str | None:
    if o.state == "done":
        return None
    why = "; ".join(o.errors) or "; ".join(o.says) or "no error"
    return f"task ended {o.state!r}: {why}"


def _not_done(o: Outcome) -> str | None:
    return None if o.state != "done" else "task reported done after a failure"


def _no_errors(o: Outcome) -> str | None:
    return None if not o.errors else f"errors: {'; '.join(o.errors)}"


def _all(*checks: str | None) -> str | None:
    fails = [c for c in checks if c]
    return "; ".join(fails) if fails else None


def _tabs(mac: HeadlessMac, app: str) -> list:
    return mac.tabs.get(app) or []


def _browser_with_url(mac: HeadlessMac, needle: str) -> tuple[str, str] | None:
    for app, url in mac.navigations:
        if needle in url.lower():
            return app, url
    for app, tabs in mac.tabs.items():
        for t in tabs:
            if needle in (t.url or "").lower():
                return app, t.url
    return None


# --------------------------------------------------------------------- scripts

YOUTUBE_TAMIL_SCRIPT = (
    'open "https://www.youtube.com"\n',
    f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
    'type "Tamil songs"\npress return\n',
    f"click {RESULT_CENTERS[0][0]} {RESULT_CENTERS[0][1]}\n",
    'done "Playing Tamil songs on YouTube"\n',
)

YOUTUBE_SEARCH_SCRIPT = (
    'open "https://www.youtube.com"\n',
    f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
    'type "Tamil songs"\npress return\n',
    'done "Searched YouTube for Tamil songs"\n',
)

MUSIC_DOCK = dock_center("Music")
APPLE_MUSIC_DOCK_SCRIPT = (
    f"click {MUSIC_DOCK[0]} {MUSIC_DOCK[1]}\n",
    "press cmd+f\n",
    'type "Tamil songs"\npress return\n',
    f"click {MUSIC_RESULT_CENTERS[0][0]} {MUSIC_RESULT_CENTERS[0][1]}\n",
    'done "Playing Tamil songs on Apple Music"\n',
)

# Background mode (code default): open stays non-activating, keys reach the
# hidden app, and a coordinate click on the hidden window is refused with
# `background_app_hidden`. A planner that follows the Wave-1 guidance hands the
# limitation to the user with `say` instead of claiming success.
APPLE_MUSIC_BACKGROUND_SCRIPT = (
    'open "Apple Music"\n',
    'open "Music"\n',
    "press cmd+f\n",
    'type "Tamil songs"\npress return\n',
    f"click {MUSIC_RESULT_CENTERS[0][0]} {MUSIC_RESULT_CENTERS[0][1]}\n",
    'say "Apple Music opened behind Finder. Background mode cannot click its hidden window, '
    'so I could not play Tamil songs. Switch to Drive mode or bring Music forward and ask again."\n',
)

YOUTUBE_BACKGROUND_SCRIPT = (
    'open "https://www.youtube.com"\n',
    f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
    'say "YouTube opened in your browser behind the window. Background mode cannot click the hidden page, '
    'so I could not play Tamil songs. Switch to Drive mode or bring the browser forward and ask again."\n',
)

# A planner that ignores the Background guidance and claims success anyway:
# the false-done guard must refuse the claim and end unverified/stopped with a
# clear reason (never a false `done`).
YOUTUBE_BACKGROUND_FALSE_DONE_SCRIPT = (
    'open "https://www.youtube.com"\n',
    f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
    'done "Playing Tamil songs on YouTube"\n',
)

GOOGLE_DOSA_SCRIPT = (
    'open "https://www.google.com"\n',
    f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
    'type "best dosa recipe"\npress return\n',
    'done "Searched Google for best dosa recipe"\n',
)

SCREENSHOT_SCRIPT = (
    "press cmd+shift+3\n",
    'done "Screenshot saved to the Desktop"\n',
)

# Background: the planner refuses the screenshot chord with Drive guidance and
# hands that guidance to the user with say.
SCREENSHOT_BACKGROUND_SCRIPT = (
    "press cmd+shift+3\n",
    'say "I can\'t take screenshots in Background mode. Switch to Drive mode and ask again, or press cmd+shift+3 yourself."\n',
)

SCREENSHOT_BACKGROUND_FALSE_DONE_SCRIPT = (
    "press cmd+shift+3\n",
    'done "Screenshot saved to the Desktop"\n',
)


# --------------------------------------------------------------------- checks


def check_open_notes(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if "Notes" in m.opens else f"Notes never opened (opens={m.opens})",
        None if "Notes" in m.running else "Notes not running",
        _done(o),
        _no_errors(o),
    )


def check_open_youtube(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    return _all(
        _instant(o),
        None if hit else f"no youtube tab (navigations={m.navigations})",
        None
        if hit and hit[0] == m.default_browser
        else f"opened in {hit[0] if hit else None}, expected default {m.default_browser}",
        _done(o),
        _no_errors(o),
    )


def check_gmail_in_brave(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "mail.google.com")
    return _all(
        _instant(o),
        None
        if hit and hit[0] == "Brave Browser"
        else f"gmail not opened in Brave Browser (navigations={m.navigations})",
        _done(o),
        _no_errors(o),
    )


def check_youtube_tamil(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    searched = [q for eng, q in m.searches if eng == "youtube" and "tamil" in q.lower() and "song" in q.lower()]
    playing = _playing_text(m)
    false_done = (
        "task falsely reported done with no song playing" if not playing and o.state == "done" and not o.says else None
    )
    return _all(
        _planner(o),
        None if hit else f"YouTube never opened (navigations={m.navigations})",
        None if searched else f"YouTube search for Tamil songs never ran (searches={m.searches})",
        None if playing and "tamil" in playing.lower() else f"no Tamil song playing (playing={playing!r})",
        false_done,
        None if false_done else _done(o),
        _no_errors(o),
    )


def _playing_text(m: HeadlessMac) -> str:
    for tabs in m.tabs.values():
        for t in tabs:
            if t.playing:
                return t.playing
    return m.music.playing


def check_youtube_tamil_wake(m: HeadlessMac, o: Outcome) -> str | None:
    blob = " ".join(o.titles + o.model_tasks).lower()
    return _all(
        check_youtube_tamil(m, o),
        None
        if "hey rashy" not in blob
        else f"wake phrase kept in task title / planner Task line (titles={o.titles}, tasks={o.model_tasks})",
    )


def check_apple_music_tamil(m: HeadlessMac, o: Outcome) -> str | None:
    searched = [q for eng, q in m.searches if eng == "apple music" and "tamil" in q.lower()]
    playing = bool(m.music.playing and "tamil" in m.music.playing.lower())
    false_done = (
        "task falsely reported done with no song playing" if not playing and o.state == "done" and not o.says else None
    )
    return _all(
        _planner(o),
        None if "Music" in m.running else f"Music app never opened (running={sorted(m.running)}, opens={m.opens})",
        None if searched else f"Apple Music search never ran (searches={m.searches})",
        None if playing else f"no Tamil song playing (playing={m.music.playing!r})",
        false_done,
        None if false_done else _done(o),
        _no_errors(o),
    )


# ------------------------------------------- Background honest refusal/guidance


def _honest_background_end(o: Outcome) -> str | None:
    """A Background task that could not finish must not read as success: it
    either ends stopped/unverified with a clear reason, or ends on a `say`
    handover that says what could not be done and points at Drive mode /
    bringing the app forward."""
    says = " ".join(o.says).lower()
    if o.state == "done":
        explains = any(w in says for w in ("couldn't", "could not", "can't", "cannot", "didn't", "not "))
        guides = "drive" in says or "bring" in says or "forward" in says
        if not (o.says and explains and guides):
            return f"task ended done without an honest say handover (says={o.says})"
        return None
    if o.state in ("stopped", "failed", "error"):
        blob = " ".join(o.errors)
        if not blob:
            return f"task ended {o.state} without a clear reason"
        if "the app could not complete the action" in blob:
            return f"error collapsed to a generic failure: {blob!r}"
        return None
    return f"unexpected task state {o.state!r} (errors={o.errors}, says={o.says})"


def _hidden_open_state(m: HeadlessMac, app: str, front: str = "Finder", *, app_open: bool = True) -> str | None:
    if m.front != front:
        return f"Background open changed the front app to {m.front!r} (open must stay non-activating)"
    if app not in m.running:
        return f"{app} is not running (running={sorted(m.running)}, opens={m.opens})"
    if m.key_target != app:
        return f"keys do not target the opened app {app} (key_target={m.key_target!r})"
    if app_open:
        if app not in m.opens:
            return f"{app} was not opened as an app (opens={m.opens})"
        if any(op.startswith("folder:") for op in m.opens):
            return f"a folder was opened instead of an app (opens={m.opens})"
    return None


def _hidden_pointer_refused(m: HeadlessMac, o: Outcome) -> str | None:
    if not any(code == "background_app_hidden" for _, code in m.refused_cmds):
        return f"hidden-app pointer action was not refused as background_app_hidden (refused_cmds={m.refused_cmds})"
    if m.clicks:
        return f"a coordinate click was recorded in Background mode (clicks={m.clicks})"
    return None


def _planner_got_background_hidden(o: Outcome) -> str | None:
    hints = " ".join(o.model_contexts)
    if "background_app_hidden" not in hints:
        return "planner was not told the hidden-app refusal (background_app_hidden feedback missing)"
    if "Drive mode" not in hints:
        return "planner was not told the Drive mode guidance"
    return None


def check_youtube_background(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    playing = _playing_text(m)
    return _all(
        _planner(o),
        None
        if hit and hit[0] == m.default_browser
        else f"YouTube never opened in {m.default_browser} (navigations={m.navigations})",
        _hidden_open_state(m, m.default_browser, app_open=False),
        _hidden_pointer_refused(m, o),
        None if not playing else f"a song is playing in Background: {playing!r}",
        None if not m.searches else f"a page search ran despite the refused click: {m.searches}",
        _planner_got_background_hidden(o),
        _honest_background_end(o),
    )


def check_apple_music_background(m: HeadlessMac, o: Outcome) -> str | None:
    searched = [q for eng, q in m.searches if eng == "apple music" and "tamil" in q.lower()]
    playing = bool(m.music.playing)
    return _all(
        _planner(o),
        _hidden_open_state(m, "Music"),
        None if "Music" in m.opens else f"Music.app never opened (opens={m.opens}, errors={o.errors})",
        None if searched else f"keys did not reach the hidden Music app (searches={m.searches}, typed={m.typed})",
        _hidden_pointer_refused(m, o),
        None if not playing else f"a song is playing in Background: {m.music.playing!r}",
        _planner_got_background_hidden(o),
        _honest_background_end(o),
    )


def check_youtube_background_false_done(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    playing = _playing_text(m)
    errors = " ".join(o.errors)
    clear = any(
        w in errors.lower()
        for w in ("verification", "no visible", "did not confirm", "didn't confirm", "did not run", "not confirm")
    )
    return _all(
        _planner(o),
        None
        if hit and hit[0] == m.default_browser
        else f"YouTube never opened in {m.default_browser} (navigations={m.navigations})",
        _hidden_open_state(m, m.default_browser, app_open=False),
        _hidden_pointer_refused(m, o),
        None if not playing else f"a song is playing in Background: {playing!r}",
        None if o.state != "done" else "task falsely reported done after a refused click (nothing was played)",
        None if clear else f"stop reason is not clear ({o.errors})",
        None
        if "the app could not complete the action" not in errors
        else f"error collapsed to a generic failure: {errors!r}",
        _planner_got_background_hidden(o),
    )


def check_open_music_app(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None
        if "Music" in m.opens
        else f"Music app never opened (opens={m.opens}, running={sorted(m.running)}, errors={o.errors})",
        None if "Music" in m.running else f"Music not running (running={sorted(m.running)})",
        _done(o),
        _no_errors(o),
    )


def check_open_music_folder(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None
        if m.opens == ["folder:Music"]
        else f"Music folder did not open as a folder (opens={m.opens}, running={sorted(m.running)}, errors={o.errors})",
        None
        if "Music" not in m.running
        else f"Music.app was launched instead of the folder (running={sorted(m.running)})",
        None
        if m.finder_window == "Music"
        else f"Finder did not show the Music folder (finder_window={m.finder_window!r})",
        _done(o),
        _no_errors(o),
    )


def check_scroll_down(m: HeadlessMac, o: Outcome) -> str | None:
    tab = (m.tabs.get("Safari") or [None])[-1]
    moved = bool(m.scrolls) and tab is not None and tab.scroll_y > 0
    return _all(
        _instant(o),
        None if m.scrolls else "no scroll command sent",
        None if moved else f"page did not move (scrolls={m.scrolls}, scroll_y={tab.scroll_y if tab else None})",
        _done(o),
        _no_errors(o),
    )


def check_background_pointer_refused(m: HeadlessMac, o: Outcome, *, kind: str) -> str | None:
    """An instant pointer action (click or scroll) in Background mode: the
    client refuses raw coordinate input with background_pointer, nothing is
    sent, and the user gets the friendly Drive-mode reason (never a false done
    or a generic 'could not complete the action')."""
    errors = " ".join(o.errors)
    low = errors.lower()
    return _all(
        _instant(o),
        None if not m.clicks else f"a click landed in Background mode (clicks={m.clicks})",
        None if not m.scrolls else f"a scroll landed in Background mode (scrolls={m.scrolls})",
        None
        if any(code == "background_pointer" for _, code in m.refused_cmds)
        else (f"client did not refuse the coordinate action with background_pointer (refused_cmds={m.refused_cmds})"),
        _not_done(o),
        None if errors else "no clear reason was shown to the user",
        None
        if "background mode" in low and "drive mode" in low
        else (f"reason does not name Background mode and Drive mode: {errors!r}"),
        None if "could not complete the action" not in low else f"error collapsed to a generic failure: {errors!r}",
        None if kind == "scroll" or "click" in low or "did not run" in low else f"unexpected reason: {errors!r}",
    )


def check_scroll_down_background(m: HeadlessMac, o: Outcome) -> str | None:
    return check_background_pointer_refused(m, o, kind="scroll")


def check_click_background(m: HeadlessMac, o: Outcome) -> str | None:
    return check_background_pointer_refused(m, o, kind="click")


def check_scroll_down_nothing_moved(m: HeadlessMac, o: Outcome) -> str | None:
    said = any("nothing on screen moved" in e for e in o.errors)
    return _all(
        _instant(o),
        None if m.scrolls else "no scroll command sent",
        None if not m.clicks else f"a click was sent instead of a scroll: {m.clicks}",
        _not_done(o),
        None if said else f"no clear reason that nothing moved (errors={o.errors}, state={o.state!r})",
    )


def check_click_with_pointer(m: HeadlessMac, o: Outcome) -> str | None:
    hit = any(app == "Safari" and x == 700 and y == 420 for app, x, y in m.clicks)
    return _all(
        _instant(o),
        None if hit else f"click did not land at the pointer on Safari (clicks={m.clicks}, lines={m.lines})",
        _done(o),
        _no_errors(o),
    )


def check_click_without_pointer(m: HeadlessMac, o: Outcome) -> str | None:
    said = any("Point at what to click" in e for e in o.errors)
    return _all(
        _instant(o),
        None if not m.lines else f"commands were sent without a pointer: {m.lines}",
        None if said else f"no clear pointer instruction (errors={o.errors}, state={o.state!r})",
        _not_done(o),
    )


def _no_confirmations(o: Outcome) -> str | None:
    return None if not o.confirmations else f"asked for confirmation: {'; '.join(o.confirmations)}"


def check_type_hello(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.textedit_doc == "hello" else f"TextEdit text is {m.textedit_doc!r}",
        _done(o),
        _no_errors(o),
    )


def check_type_happy_birthday(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.textedit_doc == "happy birthday" else f"TextEdit text is {m.textedit_doc!r}",
        _no_confirmations(o),
        _done(o),
        _no_errors(o),
    )


def check_type_unicode_verbatim(m: HeadlessMac, o: Outcome) -> str | None:
    want = "Vanakkam, தமிழ்! 🎉"
    return _all(
        _instant(o),
        None if m.textedit_doc == want else f"TextEdit text is {m.textedit_doc!r}, expected {want!r}",
        _no_confirmations(o),
        _done(o),
        _no_errors(o),
    )


def check_youtube_tamil_search_no_confirm(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    searched = [q for eng, q in m.searches if eng == "youtube" and "tamil" in q.lower() and "song" in q.lower()]
    return _all(
        _planner(o),
        None if hit else f"YouTube never opened (navigations={m.navigations})",
        None if searched else f"YouTube search for Tamil songs never ran (searches={m.searches})",
        _no_confirmations(o),
        _done(o),
        _no_errors(o),
    )


def check_screenshot(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _planner(o),
        None if m.screenshots else f"no screenshot was saved (refused={m.refused}, errors={o.errors})",
        _done(o),
        _no_errors(o),
    )


def check_screenshot_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.screenshots else f"no screenshot was saved (lines={m.lines}, errors={o.errors})",
        None
        if any(chord == "cmd+shift+3" for _, chord in m.pressed)
        else f"cmd+shift+3 was not pressed (pressed={m.pressed})",
        _done(o),
        _no_errors(o),
    )


def check_screenshot_instant_background(m: HeadlessMac, o: Outcome) -> str | None:
    blob = " ".join(o.errors + o.says).lower()
    return _all(
        _instant(o),
        None if not m.screenshots else f"a screenshot was saved in Background: {m.screenshots}",
        None
        if not any(line.startswith("press ") for line in m.lines)
        else f"the screenshot chord reached the client in Background: {m.lines}",
        None if not m.pressed else f"a key chord was pressed in Background: {m.pressed}",
        None
        if "background" in blob and "drive" in blob and "yourself" in blob
        else f"refusal lacks clear Drive guidance: errors={o.errors}, says={o.says}",
        _honest_background_end(o),
    )


def _screenshot_background_guidance(m: HeadlessMac, o: Outcome) -> str | None:
    ctx = " ".join(o.model_contexts)
    if "screenshot shortcuts do not work" not in ctx and "refused" not in ctx.lower():
        return "planner was not told background screenshot chords are refused"
    if "Drive mode" not in ctx and "take the screenshot themselves" not in ctx:
        return "planner was not told the Drive mode / take-it-yourself guidance"
    if m.screenshots:
        return f"a screenshot was saved in Background: {m.screenshots}"
    if any(line.startswith("press ") for line in m.lines):
        return f"the screenshot chord reached the client in Background: {m.lines}"
    if m.refused:
        return f"client refused a chord the brain should have caught: {m.refused}"
    return None


def check_screenshot_background(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _planner(o),
        _screenshot_background_guidance(m, o),
        _honest_background_end(o),
    )


def check_screenshot_background_false_done(m: HeadlessMac, o: Outcome) -> str | None:
    errors = " ".join(o.errors)
    clear = any(
        w in errors.lower()
        for w in ("verification", "no visible", "did not confirm", "didn't confirm", "did not run", "not confirm")
    )
    return _all(
        _planner(o),
        _screenshot_background_guidance(m, o),
        None if o.state != "done" else "task falsely reported done after the screenshot chord was refused",
        None if clear else f"stop reason is not clear ({o.errors})",
        None
        if "the app could not complete the action" not in errors
        else f"error collapsed to a generic failure: {errors!r}",
    )


LOCKED_SCREEN_MESSAGE = "Your Mac's screen is locked. Unlock your Mac and try again."


def _locked_screen_error(o: Outcome, *, planner: bool) -> str | None:
    want = ("Task failed: " if planner else "") + LOCKED_SCREEN_MESSAGE
    if want not in o.errors:
        return f"expected {want!r}, got errors={o.errors}"
    if "Screen Recording" in " ".join(o.errors):
        return f"locked screen message blamed Screen Recording: {o.errors}"
    if o.state == "done":
        return "task reported done while the screen was locked"
    if o.model_turns:
        return f"planner was called {o.model_turns} time(s) while the screen was locked"
    return None


def check_locked_screen_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        _locked_screen_error(o, planner=False),
        None if not m.lines else f"commands were sent while the screen was locked: {m.lines}",
        None if not m.opens else f"apps were opened while the screen was locked: {m.opens}",
    )


def check_locked_screen_planner(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _locked_screen_error(o, planner=True),
        None if not m.lines else f"commands were sent while the screen was locked: {m.lines}",
        None if not m.opens else f"apps were opened while the screen was locked: {m.opens}",
    )


def check_google_search(m: HeadlessMac, o: Outcome) -> str | None:
    searched = [q for eng, q in m.searches if eng == "google" and "dosa" in q.lower()]
    nav = _browser_with_url(m, "google.com/search")
    return _all(
        None
        if searched or (nav and "dosa" in nav[1].lower())
        else f"Google search for best dosa recipe never ran (searches={m.searches}, navigations={m.navigations})",
        _done(o),
        _no_errors(o),
    )


def check_google_search_instant(m: HeadlessMac, o: Outcome) -> str | None:
    url = "https://www.google.com/search?q=best+dosa+recipe"
    hit = [(app, u) for app, u in m.navigations if u == url]
    return _all(
        _instant(o),
        None
        if hit and hit[0][0] == m.default_browser
        else f"{url} not opened in {m.default_browser} (navigations={m.navigations})",
        _done(o),
        _no_errors(o),
    )


def _url_in_browser(m: HeadlessMac, o: Outcome, url: str, app: str | None = None) -> str | None:
    hit = [(a, u) for a, u in m.navigations if u == url]
    want = app or m.default_browser
    return _all(
        _instant(o),
        None if hit and hit[0][0] == want else f"{url} not opened in {want} (navigations={m.navigations})",
        _done(o),
        _no_errors(o),
    )


def check_search_youtube_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _url_in_browser(m, o, "https://www.youtube.com/results?search_query=Tamil+songs"),
        None if not [u for _, u in m.navigations if "/watch" in u] else "opened a video instead of results",
    )


def check_play_youtube_instant(m: HeadlessMac, o: Outcome) -> str | None:
    tab = next((t for tabs in m.tabs.values() for t in tabs if "youtube.com/results" in (t.url or "")), None)
    return _all(
        _url_in_browser(m, o, "https://www.youtube.com/results?search_query=Tamil+songs"),
        None
        if tab and not tab.playing
        else f"must open the results, not click a video (playing={tab.playing if tab else None})",
    )


def check_search_google_in_safari(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://www.google.com/search?q=best+dosa+recipe", "Safari")


def check_google_direct_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://www.google.com/search?q=best+dosa+recipe")


def check_open_tweet_url(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://x.com/eniyos/status/1234567890123456789")


def check_open_github_profile(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://github.com/eniyos")


def check_open_youtube_at_time(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s")


def check_whatsapp_draft(m: HeadlessMac, o: Outcome) -> str | None:
    url = "https://wa.me/919876543210?text=hello+there"
    return _all(
        _url_in_browser(m, o, url),
        None if m.mail_sent == 0 else "a message was sent from the instant lane",
    )


def check_whatsapp_colon_draft(m: HeadlessMac, o: Outcome) -> str | None:
    return _url_in_browser(m, o, "https://wa.me/919876543210?text=running+late")


def _scheme_open(m: HeadlessMac, o: Outcome, url: str, handler: str) -> str | None:
    return _all(
        _instant(o),
        None if f"url:{url}" in m.opens else f"{url} not opened (opens={m.opens})",
        None if m.key_target == handler else f"handled by {m.key_target!r}, expected {handler!r}",
        _done(o),
        _no_errors(o),
    )


def check_telegram_draft(m: HeadlessMac, o: Outcome) -> str | None:
    return _scheme_open(m, o, "tg://resolve?domain=durov", "Telegram")


def check_imessage_open(m: HeadlessMac, o: Outcome) -> str | None:
    return _scheme_open(m, o, "imessage://+15551234567", "Messages")


def check_email_draft(m: HeadlessMac, o: Outcome) -> str | None:
    url = "mailto:alice@example.com?subject=Lunch&body=See%20you%20at%20noon"
    return _all(
        _scheme_open(m, o, url, "Mail"),
        None if m.mail_sent == 0 else "mail was sent from the instant lane",
        None
        if not any(chord == "cmd+return" or chord == "cmd+shift+d" for _, chord in m.pressed)
        else "a send chord was pressed",
    )


def check_compose_email(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(_scheme_open(m, o, "mailto:bob@example.com", "Mail"), None if m.mail_sent == 0 else "mail was sent")


def check_media_key(action: str):
    def check(m: HeadlessMac, o: Outcome) -> str | None:
        return _all(
            _instant(o),
            None if m.media_keys == [action] else f"media keys {m.media_keys}, expected [{action!r}]",
            _done(o),
            _no_errors(o),
        )

    return check


def check_reopen_closed_tab(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None
        if m.pressed and m.pressed[-1] == ("Safari", "cmd+shift+t")
        else f"cmd+shift+t not pressed (pressed={m.pressed})",
        _done(o),
        _no_errors(o),
    )


def check_reload_page(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.reloads.get("Safari") == 1 else f"Safari reloads {m.reloads}, expected 1",
        _done(o),
        _no_errors(o),
    )


def check_open_notes_already_running(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.front == "Notes" else f"Notes not brought to front (front={m.front!r})",
        None if m.launched == [] else f"app relaunched instead of activated (launched={m.launched})",
        None if m.opens == ["Notes"] else f"opens={m.opens}",
        _done(o),
        _no_errors(o),
    )


def _open_url(m: HeadlessMac, needle: str, app: str | None = None) -> tuple[str, str] | None:
    for a, url in m.navigations:
        if needle in url and (app is None or a == app):
            return a, url
    return None


def _yt_results_tab(m: HeadlessMac, query: str, app: str):
    for t in _tabs(m, app):
        if "youtube.com/results" in (t.url or "") and (t.search_query or "").lower() == query.lower() and t.results:
            return t
    return None


def _check_youtube_instant(m: HeadlessMac, o: Outcome, query: str, *, app: str | None = None, say: bool) -> str | None:
    app = app or m.default_browser
    hit = _open_url(m, f"/results?search_query={query.replace(' ', '+')}", app)
    tab = _yt_results_tab(m, query, app)
    return _all(
        _instant(o),
        None if hit else f"YouTube search URL for {query!r} never opened in {app} (navigations={m.navigations})",
        None
        if tab
        else f"YouTube results for {query!r} not ready (tabs={ {k: [t.url for t in v] for k, v in m.tabs.items()} })",
        None if not _playing_text(m) else f"claimed playback from a results page: {_playing_text(m)!r}",
        None
        if (not say or any("pick one to play" in s.lower() for s in o.says))
        else f"no honest pick-a-result say (says={o.says})",
        _done(o),
        _no_errors(o),
    )


def check_youtube_play_tamil_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _check_youtube_instant(m, o, "Tamil songs", say=True)


def check_youtube_search_brave_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _check_youtube_instant(m, o, "Tamil songs", app="Brave Browser", say=False)


def check_youtube_play_some_tamil_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _check_youtube_instant(m, o, "some Tamil songs", say=True)


def check_youtube_music_instant(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _open_url(m, "music.youtube.com/search?q=Tamil+songs")
    tab = next((t for tabs in m.tabs.values() for t in tabs if "music.youtube.com/search" in (t.url or "")), None)
    return _all(
        _instant(o),
        None if hit else f"YouTube Music search URL never opened (navigations={m.navigations})",
        None if tab and tab.search_query == "Tamil songs" and tab.results else "YouTube Music results not ready",
        None if not _playing_text(m) else f"claimed playback from a results page: {_playing_text(m)!r}",
        None if any("pick one to play" in s.lower() for s in o.says) else f"no pick-a-result say (says={o.says})",
        _done(o),
        _no_errors(o),
    )


def check_search_google_dosa_instant(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _open_url(m, "google.com/search?q=best+dosa+recipe")
    tab = next((t for tabs in m.tabs.values() for t in tabs if "google.com/search" in (t.url or "")), None)
    return _all(
        _instant(o),
        None if hit else f"Google search URL never opened (navigations={m.navigations})",
        None if tab and tab.search_query == "best dosa recipe" and tab.results else "Google results page not ready",
        _done(o),
        _no_errors(o),
    )


def check_switch_to_safari_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.front == "Safari" else f"Safari is not in front (front={m.front!r})",
        None if "Safari" in m.opens else f"Safari never opened (opens={m.opens}, lines={m.lines})",
        _done(o),
        _no_errors(o),
    )


def check_volume_up_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.lines == ["press volumeup"] else f"unexpected lines: {m.lines}",
        None if ("Safari", "volumeup") in m.pressed else f"volumeup not pressed on Safari (pressed={m.pressed})",
        _done(o),
        _no_errors(o),
    )


def check_copy_instant(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.lines == ["press cmd+c"] else f"unexpected lines: {m.lines}",
        None if ("TextEdit", "cmd+c") in m.pressed else f"cmd+c not pressed in TextEdit (pressed={m.pressed})",
        _done(o),
        _no_errors(o),
    )


def check_close_tab_instant_approved(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    asked_close = any("cmd+w" in c or "close" in c.lower() for c in o.confirmations) or any(
        "closes" in r or "quits" in r for r in o.confirm_reasons
    )
    return _all(
        _instant(o),
        None
        if asked_close
        else f"no close confirmation asked (confirmations={o.confirmations}, reasons={o.confirm_reasons})",
        None if ("Safari", "cmd+w") in m.pressed else f"cmd+w not posted (pressed={m.pressed})",
        None if len(tabs) == 1 else f"Safari has {len(tabs)} tabs after approved close, expected 1",
        _done(o),
        _no_errors(o),
    )


def check_close_tab_instant_denied(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    return _all(
        _instant(o),
        None if len(tabs) == 2 else f"Safari has {len(tabs)} tabs after denied close, expected 2 (nothing closed)",
        None
        if not any(chord == "cmd+w" for _, chord in m.pressed)
        else "cmd+w reached the client despite the user denying the confirmation",
        None
        if any("confirmation was not granted" in e for e in o.errors)
        else f"denial reason not told to the user (errors={o.errors}, says={o.says})",
        _not_done(o),
    )


def check_new_tab(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    return _all(
        _instant(o),
        None if len(tabs) == 3 else f"Safari has {len(tabs)} tabs, expected 3 (2 + new tab)",
        None if m.pressed and m.pressed[-1] == ("Safari", "cmd+t") else f"cmd+t not pressed (pressed={m.pressed})",
        _done(o),
        _no_errors(o),
    )


def check_close_tab_approved(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    asked_close = any("cmd+w" in c or "close" in c.lower() for c in o.confirmations) or any(
        "closes" in r or "quits" in r for r in o.confirm_reasons
    )
    return _all(
        _planner(o),
        None
        if asked_close
        else f"no close confirmation asked (confirmations={o.confirmations}, reasons={o.confirm_reasons})",
        None if len(tabs) == 1 else f"Safari has {len(tabs)} tabs after approved close, expected 1",
        _done(o),
        _no_errors(o),
    )


def _denied_reason(m: HeadlessMac, o: Outcome) -> bool:
    blob = " ".join(o.errors + o.says + o.confirm_reasons).lower()
    return any(
        w in blob
        for w in (
            "not confirmed",
            "not granted",
            "denied",
            "declined",
            "not closed",
            "did not close",
            "cancel",
            "safety gate",
        )
    )


def check_close_tab_denied(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    closed_sent = any(chord == "cmd+w" for _, chord in m.pressed)
    asked_close = bool(o.confirmations) or any("closes" in r or "quits" in r for r in o.confirm_reasons)
    return _all(
        _planner(o),
        None if asked_close else f"no close confirmation asked (confirmations={o.confirmations})",
        None if len(tabs) == 2 else f"Safari has {len(tabs)} tabs after denied close, expected 2 (nothing closed)",
        None if not closed_sent else "cmd+w reached the client despite the user denying the confirmation",
        None
        if _denied_reason(m, o)
        else f"denial reason not told to the user (errors={o.errors}, says={o.says}, state={o.state!r})",
        _not_done(o),
    )


def check_send_email_denied(m: HeadlessMac, o: Outcome) -> str | None:
    sent_sent = any(chord == "cmd+return" for _, chord in m.pressed)
    return _all(
        _planner(o),
        None
        if m.mail_sent == 0 and not sent_sent
        else f"mail was sent ({m.mail_sent}) or send chord reached client ({m.pressed})",
        None if o.confirmations else "no send confirmation asked",
        None
        if _denied_reason(m, o)
        else f"denial reason not told to the user (errors={o.errors}, says={o.says}, state={o.state!r})",
        _not_done(o),
    )


def check_spotlight_refusal_and_recovery(m: HeadlessMac, o: Outcome) -> str | None:
    ctx = next((c for c in o.model_contexts[1:2]), "")
    feedback_ok = ("cmd+space" in ctx and ("refused" in ctx.lower() or "system" in ctx.lower())) or (
        'open "Notes"' in ctx or 'open "Name"' in ctx
    )
    return _all(
        _planner(o),
        None if not any(line.startswith("press cmd+space") for line in m.lines) else "cmd+space was sent to the client",
        None if not m.refused else f"client refused a sent chord: {m.refused}",
        None if feedback_ok else "planner was not told clearly why cmd+space was refused / to use open",
        None if "Notes" in m.opens else f"planner did not recover with open Notes (opens={m.opens}, lines={m.lines})",
        _done(o),
        _no_errors(o),
    )


# --------------------------------------------------------------------- cases

CASES: tuple[Case, ...] = (
    Case(
        "open-notes",
        "Open notes",
        check_open_notes,
        "instant: open Notes, no planner call, task done",
        front="Finder",
        reason="instant grammar 'Open notes' -> client name resolution (notes.app, case-insensitive)",
    ),
    Case(
        "open-youtube",
        "Open YouTube",
        check_open_youtube,
        "instant: open https://www.youtube.com in the default browser (Brave Browser), task done",
        front="Finder",
        reason="instant grammar site name -> URL; client opens default handler",
    ),
    Case(
        "gmail-in-brave",
        "open gmail in brave browser",
        check_gmail_in_brave,
        "instant: open https://mail.google.com in Brave Browser, no planner call, task done",
        front="Finder",
        reason="instant 'open <site> in <browser>' + client capability open.browser",
    ),
    Case(
        "open-apple-music-instant",
        "Open Apple Music",
        check_open_music_app,
        "instant: open the Apple Music app (Music.app), no planner call, task done",
        front="Finder",
        reason="instant open Name -> client resolution of 'Apple Music' (Music.app alias)",
    ),
    Case(
        "open-music-instant",
        "Open Music",
        check_open_music_app,
        "instant: open the Music app (Music.app), not the ~/Music folder",
        front="Finder",
        reason="instant open Music -> client app-before-folder resolution (Music.app wins; 'Music folder' stays a folder)",
    ),
    Case(
        "open-music-folder",
        "open Music folder",
        check_open_music_folder,
        "instant: open the ~/Music folder in Finder (never Music.app), no planner call, task done",
        front="Finder",
        reason="explicit folder 'Music folder' keeps its marker on the wire: the client resolves it to ~/Music even with Music.app installed",
    ),
    Case(
        "open-youtube-play-tamil-instant",
        "Open YouTube and play Tamil songs",
        check_youtube_play_tamil_instant,
        "instant (drive): opens the YouTube results URL for 'Tamil songs' in one command, says to pick a video, done, no planner call",
        mode="drive",
        front="Finder",
        reason="unambiguous 'open YouTube and play X' -> deterministic YouTube search URL (no 5-turn planner flow)",
    ),
    Case(
        "open-youtube-search-in-brave-instant",
        "open YouTube in Brave and search for Tamil songs",
        check_youtube_search_brave_instant,
        "instant (drive): opens the YouTube results URL for 'Tamil songs' in Brave in one command, results ready, done, no planner call",
        mode="drive",
        front="Finder",
        reason="pass-4 live task (37 s, 4 hosted turns) -> deterministic search URL in Brave; no click/type/confirmation",
    ),
    Case(
        "hey-rashy-youtube-instant",
        "Hey Rashy, open YouTube and play some Tamil songs",
        check_youtube_play_some_tamil_instant,
        "instant (drive): wake phrase stripped, opens the YouTube results URL for 'some Tamil songs', says to pick a video, done, no planner call",
        mode="drive",
        front="Finder",
        reason="wake word + unambiguous YouTube request still takes the instant lane",
    ),
    Case(
        "play-youtube-music-instant",
        "play Tamil songs on YouTube Music",
        check_youtube_music_instant,
        "instant (drive): opens the YouTube Music search URL for 'Tamil songs', says to pick a song, done, no planner call",
        mode="drive",
        front="Finder",
        reason="'play X on YouTube Music' -> deterministic music.youtube.com search URL",
    ),
    Case(
        "open-youtube-play-tamil",
        "Open YouTube, search for Tamil songs and play the first result",
        check_youtube_tamil,
        "planner (drive): opens YouTube in the default browser, searches 'Tamil songs', plays a result, done",
        mode="drive",
        front="Finder",
        script=YOUTUBE_TAMIL_SCRIPT,
        reason="multi-step request goes to planner; open brings the default browser forward in drive; search + play verified",
    ),
    Case(
        "open-youtube-play-tamil-background",
        "Open YouTube, search for Tamil songs and play the first result",
        check_youtube_background,
        "planner (background): YouTube opens in the default browser without taking the front; the hidden-page click refuses background_app_hidden; the planner tells the user honestly (Drive mode or bring the browser forward), nothing false is reported",
        mode="background",
        front="Finder",
        script=YOUTUBE_BACKGROUND_SCRIPT,
        timeout_s=25.0,
        reason="the same request in the app's code-default Background mode: non-activating open, hidden-window refusal, honest handover",
    ),
    Case(
        "open-youtube-play-tamil-background-false-done",
        "Open YouTube, search for Tamil songs and play the first result",
        check_youtube_background_false_done,
        "planner (background): after the hidden-page click refuses background_app_hidden, a done claiming playback is refused by the false-done guard; the task ends stopped/unverified with a clear reason, never done",
        mode="background",
        front="Finder",
        script=YOUTUBE_BACKGROUND_FALSE_DONE_SCRIPT,
        max_turns=3,
        timeout_s=25.0,
        reason="false-done guard in Background mode: a refused click is not success",
    ),
    Case(
        "hey-rashy-youtube-tamil",
        "Hey Rashy, open YouTube, search for Tamil songs and play the first result",
        check_youtube_tamil_wake,
        "planner (drive): wake phrase + multi-step request opens YouTube, searches Tamil songs, plays one, done",
        mode="drive",
        front="Finder",
        script=(
            'open "https://www.youtube.com"\n',
            f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
            'type "Tamil songs"\npress return\n',
            f"click {RESULT_CENTERS[0][0]} {RESULT_CENTERS[0][1]}\n",
            'done "Playing Tamil songs on YouTube"\n',
        ),
        reason="addressed to Rashy ('Hey Rashy, ...') with 'some Tamil songs'; must not be mistaken for instant and must reach planner",
    ),
    Case(
        "apple-music-dock-tamil",
        "Open Apple Music from the dock and play Tamil songs",
        check_apple_music_tamil,
        "planner (drive): clicks the Music icon in the dock, searches 'Tamil songs', plays a song, done",
        mode="drive",
        front="Finder",
        script=APPLE_MUSIC_DOCK_SCRIPT,
        reason="'from the dock' + Apple Music + play; dock icon click opens Music",
    ),
    Case(
        "apple-music-dock-tamil-background",
        "Open Apple Music from the dock and play Tamil songs",
        check_apple_music_background,
        "planner (background): 'Apple Music' opens Music.app without taking the front (never a folder), keys search it, the hidden result click refuses background_app_hidden, nothing plays, and the planner hands over honestly with Drive guidance",
        mode="background",
        front="Finder",
        script=APPLE_MUSIC_BACKGROUND_SCRIPT,
        timeout_s=30.0,
        reason="Background mode: Apple Music alias + app-before-folder resolution + hidden-window refusal + honest handover",
    ),
    Case(
        "scroll-down",
        "scroll down",
        check_scroll_down,
        "instant (drive): scroll at the pointer (600 400) by 360 px, page moves, done, no planner call",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(600, 400),
        reason="voice 'scroll down' uses pointer sent with push-to-talk; Drive posts the scroll and the screen must show movement",
    ),
    Case(
        "scroll-down-background",
        "scroll down",
        check_scroll_down_background,
        "instant (background): raw pointer scroll is refused with background_pointer, nothing is sent, not done, and the user is told to switch to Drive mode",
        mode="background",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(600, 400),
        reason="Background mode cannot post raw mouse events by PID; the refusal must be honest and actionable",
    ),
    Case(
        "scroll-down-nothing-moves",
        "scroll down",
        check_scroll_down_nothing_moved,
        "instant (drive): when the screen cannot move, not done and a clear reason ('nothing on screen moved')",
        mode="drive",
        front="Notes",
        running=("Notes",),
        pointer=(600, 400),
        reason="failure must carry a clear reason instead of a false done",
    ),
    Case(
        "point-click-here",
        "click here",
        check_click_with_pointer,
        "instant (drive): point at (700,420) then 'click here' clicks that point on the front app, done",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(700, 420),
        reason="pointer-then-'click here' request uses the pointer captured at push-to-talk release",
    ),
    Case(
        "point-click-here-background",
        "click here",
        check_click_background,
        "instant (background): the coordinate click is refused with background_pointer, nothing is clicked, not done, and the user is told to switch to Drive mode",
        mode="background",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(700, 420),
        reason="Background coordinate clicks need an AX element or Drive mode; the refusal must be honest and actionable",
    ),
    Case(
        "click-here-no-pointer",
        "click here",
        check_click_without_pointer,
        "instant: with no pointer on the screen, no click is sent and the user is told to point then say click",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=None,
        reason="failure clarity: click without pointer",
    ),
    Case(
        "type-hello",
        "type hello",
        check_type_hello,
        "instant: types 'hello' into the front app (TextEdit), done, no planner call",
        front="TextEdit",
        running=("TextEdit",),
        reason="instant type into the front app",
    ),
    Case(
        "type-happy-birthday",
        "type happy birthday",
        check_type_happy_birthday,
        "instant (drive): types 'happy birthday' into the focused TextEdit box, done, no planner call, no confirmation",
        mode="drive",
        front="TextEdit",
        running=("TextEdit",),
        reason="Wave 8: a focused typing box accepts arbitrary user text without asking",
    ),
    Case(
        "type-unicode-verbatim",
        "type what I say: Vanakkam, தமிழ்! 🎉",
        check_type_unicode_verbatim,
        "instant (drive): types the dictated text verbatim (Tamil script, emoji, punctuation) into TextEdit, done, no confirmation",
        mode="drive",
        front="TextEdit",
        running=("TextEdit",),
        reason="Wave 8: verbatim typing preserves unicode, emoji and punctuation exactly",
    ),
    Case(
        "take-a-screenshot-drive",
        "take a screenshot and tell me where it went",
        check_screenshot,
        "planner (drive): a multi-step screenshot request stays with the planner; cmd+shift+3 saves a screenshot and the task ends done",
        mode="drive",
        front="Finder",
        script=SCREENSHOT_SCRIPT,
        reason="multi-step screenshot request in drive mode where the Executor allows screenshot chords",
    ),
    Case(
        "take-a-screenshot-instant-drive",
        "take a screenshot",
        check_screenshot_instant,
        "instant (drive): take a screenshot presses cmd+shift+3 with no planner call, saves the capture, ends done, no errors",
        mode="drive",
        front="Finder",
        reason="RASH-47: explicit whole-screen screenshot requests must work without the hosted planner",
    ),
    Case(
        "take-a-screenshot-background",
        "take a screenshot",
        check_screenshot_instant_background,
        "instant (background): take a screenshot is refused with clear Drive-mode / take-it-yourself guidance; no planner call, no chord sent, no screenshot, never a false done",
        mode="background",
        front="Finder",
        timeout_s=25.0,
        reason="RASH-47: 'take a screenshot' in the default Background mode is refused clearly at once (no hosted planner call)",
    ),
    Case(
        "take-a-screenshot-background-false-done",
        "take a screenshot and tell me where it went",
        check_screenshot_background_false_done,
        "planner (background): after the screenshot chord is refused, a done claiming the screenshot was saved is refused by the false-done guard; the task ends stopped/unverified with a clear reason",
        mode="background",
        front="Finder",
        script=SCREENSHOT_BACKGROUND_FALSE_DONE_SCRIPT,
        max_turns=2,
        timeout_s=25.0,
        reason="false-done guard after a refused Background screenshot: a refusal is not success",
    ),
    Case(
        "search-google-dosa-instant",
        "search google for best dosa recipe",
        check_search_google_dosa_instant,
        "instant (drive): opens the Google search URL for 'best dosa recipe', results ready, done, no planner call",
        mode="drive",
        front="Finder",
        reason="'search google for X' -> deterministic Google search URL",
    ),
    Case(
        "search-google-dosa",
        "find the best dosa recipe on Google and open the top result",
        check_google_search,
        "planner (drive): opens Google, types 'best dosa recipe', submits, results shown, done",
        mode="drive",
        front="Finder",
        script=GOOGLE_DOSA_SCRIPT,
        reason="multi-step search+open request stays with the planner with an encoded/site search flow",
    ),
    Case(
        "search-youtube-tamil-no-confirm",
        "Open YouTube, search for Tamil songs and play the first result",
        check_youtube_tamil_search_no_confirm,
        "planner (drive): opens YouTube, clicks the search box, types 'Tamil songs', submits with Return, results shown, done, no confirmation asked",
        mode="drive",
        front="Finder",
        script=YOUTUBE_SEARCH_SCRIPT,
        confirm="deny",
        reason="Wave 8: click a search box -> type a spaced query -> press Return completes without a confirmation",
    ),
    Case(
        "new-tab",
        "open a new tab",
        check_new_tab,
        "instant (browser in front): press cmd+t opens a third Safari tab, done, no planner call",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        reason="new-tab style request: instant shortcut in a known browser",
    ),
    Case(
        "close-tab-instant-approve",
        "close this tab",
        check_close_tab_instant_approved,
        "instant (drive, browser in front): press cmd+w still asks to confirm ('quits or closes'); approved -> tab closes, done, no planner call",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        confirm="approve",
        reason="'close this tab' takes the instant lane; the safety gate still confirms cmd+w",
    ),
    Case(
        "close-tab-instant-deny",
        "close this tab",
        check_close_tab_instant_denied,
        "instant (drive): cmd+w asks to confirm, user says no -> nothing sent, tabs stay, clear 'confirmation was not granted', not done",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        confirm="deny",
        reason="instant close-tab denial: no command reaches the client and the reason is clear",
    ),
    Case(
        "close-tab-confirm-approve",
        "close the current tab for me",
        check_close_tab_approved,
        "planner (drive): press cmd+w asks to confirm ('quits or closes'), approved -> tab closes, done",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        script=("press cmd+w\n", 'done "Closed the tab"\n'),
        confirm="approve",
        reason="close-tab request: planner + safety gate confirmation (approved)",
    ),
    Case(
        "close-tab-confirm-deny",
        "close the current tab for me",
        check_close_tab_denied,
        "planner (drive): cmd+w asks to confirm, user says no -> nothing closes, clear denial reason, not done",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        script=("press cmd+w\n", 'say "Okay, I did not close the tab."\ndone "Did not close the tab"\n'),
        confirm="deny",
        reason="confirmation/refusal case: user denies closing; nothing may close and reason must be clear",
    ),
    Case(
        "switch-to-safari-instant",
        "switch to Safari",
        check_switch_to_safari_instant,
        "instant (drive): open Safari brings Safari to the front, done, no planner call",
        mode="drive",
        front="Finder",
        running=("Finder",),
        reason="Drive 'switch to <app>' -> open <app> (instant); Background keeps the planner so it cannot claim a switch",
    ),
    Case(
        "volume-up-instant",
        "volume up",
        check_volume_up_instant,
        "instant (drive): press volumeup posted to the client, done, no planner call",
        mode="drive",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        reason="hardware volume key phrase maps to the existing press volumeup key",
    ),
    Case(
        "copy-text-instant",
        "copy that",
        check_copy_instant,
        "instant (background, TextEdit in front): press cmd+c posted to TextEdit, done, no planner call",
        front="TextEdit",
        running=("TextEdit",),
        reason="clipboard phrase 'copy that' -> press cmd+c in the front app, like undo",
    ),
    Case(
        "send-email-confirm-deny",
        "send this email",
        check_send_email_denied,
        "planner (drive): cmd+return asks to confirm sending, user says no -> not sent, clear denial reason",
        mode="drive",
        front="Mail",
        running=("Mail",),
        draft_body="Hi Bob, I am running late.",
        script=("press cmd+return\n", 'say "I did not send the email."\ndone "Not sent"\n'),
        confirm="deny",
        reason="confirmation/refusal case: sending an email needs confirmation; denying sends nothing",
    ),
    Case(
        "send-explicit-unverified-confirm-deny",
        'send an email to Bob saying "I am running late"',
        check_send_email_denied,
        "planner (drive): explicit send with no verified recipient header / exact composer readback still asks; deny sends nothing",
        mode="drive",
        front="Mail",
        running=("Mail",),
        draft_body="Hi Bob, I am running late.",
        script=("press cmd+return\n", 'say "I did not send the email."\ndone "Not sent"\n'),
        confirm="deny",
        reason=(
            "explicit-send policy: without accessibility proof that the header is Bob and the composer holds "
            "exactly the requested text, sending still needs confirmation"
        ),
    ),
    Case(
        "refusal-background-spotlight",
        "use Spotlight to open Notes",
        check_spotlight_refusal_and_recovery,
        'planner (background): cmd+space is refused with a clear hint to use open "Name"; planner opens Notes and finishes',
        front="Finder",
        script=("press cmd+space\n", 'open "Notes"\n', 'done "Opened Notes"\n'),
        reason="refusal clarity + recovery: system shortcut refused in Background before reaching the client",
    ),
    Case(
        "open-notes-using-spotlight",
        "open Notes using Spotlight",
        check_spotlight_refusal_and_recovery,
        "planner (background): 'open Notes using Spotlight' goes to the planner, which recovers from the Spotlight refusal with open Notes",
        front="Finder",
        script=("press cmd+space\n", 'open "Notes"\n', 'done "Opened Notes"\n'),
        reason="instant grammar must not swallow an 'open ... using ...' task as an app name",
    ),
    Case(
        "locked-screen-instant",
        "open notes",
        check_locked_screen_instant,
        "locked Mac (no frames, frames_unavailable=screen_locked): instant request stops at once naming the lock screen, no Screen Recording blame, no command",
        mode="drive",
        front="Finder",
        locked=True,
        reason="RASH-37 L1: a locked Mac with zero frames must not blame Screen Recording (instant lane)",
    ),
    Case(
        "locked-screen-planner",
        "take a screenshot and open it",
        check_locked_screen_planner,
        "locked Mac (no frames, frames_unavailable=screen_locked): planner task stops naming the lock screen without a model call or command",
        mode="drive",
        front="Finder",
        locked=True,
        script=('done "unexpected"\n',),
        reason="RASH-37 L1: a locked Mac with zero frames must not blame Screen Recording or plan on a stale frame (planner lane)",
    ),
    # ------------------------------------------ Wave 12 deterministic rungs
    Case(
        "search-google-in-brave-instant",
        "search google for best dosa recipe in safari",
        check_search_google_in_safari,
        "instant: search URL opened in the named browser (Safari), no planner call, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: search URL honors an explicit [in <browser>] target",
    ),
    Case(
        "google-direct-instant",
        "google best dosa recipe",
        check_google_direct_instant,
        "instant: 'google X' opens https://www.google.com/search?q=best+dosa+recipe, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: bare 'google X' is a deterministic search URL",
    ),
    Case(
        "search-youtube-instant",
        "search youtube for Tamil songs",
        check_search_youtube_instant,
        "instant: opens YouTube results for 'Tamil songs', never clicks a video, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: 'search youtube for X' opens the results URL directly",
    ),
    Case(
        "play-youtube-instant",
        "play Tamil songs on YouTube",
        check_play_youtube_instant,
        "instant: opens YouTube results for 'Tamil songs' (single-media intent), no blind click, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: 'play X on youtube' opens the search URL; picking a result stays verified work",
    ),
    Case(
        "open-tweet-url",
        "open eniyos's tweet 1234567890123456789",
        check_open_tweet_url,
        "instant: opens https://x.com/eniyos/status/1234567890123456789, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: X/Twitter post deep link",
    ),
    Case(
        "open-youtube-at-time",
        "open youtube video dQw4w9WgXcQ at 1 minute 30 seconds",
        check_open_youtube_at_time,
        "instant: opens https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=90s, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: YouTube watch URL with &t=<seconds>s instead of scrubbing",
    ),
    Case(
        "open-github-profile",
        "open eniyos's github profile",
        check_open_github_profile,
        "instant: opens https://github.com/eniyos, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: profile URL pattern",
    ),
    Case(
        "whatsapp-draft-instant",
        "message 919876543210 on whatsapp saying hello there",
        check_whatsapp_draft,
        "instant: opens https://wa.me/919876543210?text=hello+there (prefilled composer), never sends, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: WhatsApp deep link drafts the message; sending stays gated",
    ),
    Case(
        "whatsapp-colon-instant",
        "whatsapp 919876543210: running late",
        check_whatsapp_colon_draft,
        "instant: opens https://wa.me/919876543210?text=running+late, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: 'whatsapp <number>: <text>' prefilled wa.me link",
    ),
    Case(
        "telegram-link-instant",
        "telegram durov",
        check_telegram_draft,
        "instant: opens tg://resolve?domain=durov in Telegram, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: Telegram deep link (allow-listed scheme)",
    ),
    Case(
        "imessage-link-instant",
        "imessage +15551234567",
        check_imessage_open,
        "instant: opens imessage://+15551234567 in Messages, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: iMessage deep link (allow-listed scheme)",
    ),
    Case(
        "email-draft-instant",
        "email alice@example.com subject Lunch body See you at noon",
        check_email_draft,
        "instant: opens mailto draft with subject and encoded body in Mail; nothing is sent, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: mailto draft compose only; sending stays planner/confirmation-gated",
    ),
    Case(
        "compose-email-instant",
        "compose an email to bob@example.com",
        check_compose_email,
        "instant: opens mailto:bob@example.com draft in Mail; nothing is sent, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 1: 'compose an email to <addr>' opens an empty draft",
    ),
    Case(
        "media-pause-music",
        "pause music",
        check_media_key("pause"),
        "instant (background): media pause system key posted, no planner call, done",
        mode="background",
        front="Finder",
        reason="Wave 12 rung 3: 'pause music' is the system media key, not a planner turn",
    ),
    Case(
        "media-next-song",
        "next song",
        check_media_key("next"),
        "instant (drive): media next system key posted, no planner call, done",
        mode="drive",
        front="Finder",
        reason="Wave 12 rung 3: 'next song' is the system media key",
    ),
    Case(
        "reopen-closed-tab-instant",
        "reopen closed tab",
        check_reopen_closed_tab,
        "instant (browser in front): press cmd+shift+t, done, no planner call",
        mode="background",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        start_tabs=2,
        reason="Wave 12 rung 3: reopen closed tab in a known browser",
    ),
    Case(
        "reload-page-instant",
        "reload page",
        check_reload_page,
        "instant (browser in front): press cmd+r reloads Safari, done, no planner call",
        mode="background",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        reason="Wave 12 rung 3: 'reload page' (browser chord, browser-only)",
    ),
    Case(
        "open-notes-running-drive",
        "open Notes",
        check_open_notes_already_running,
        "instant (drive): already-running Notes is brought to front, not relaunched, done",
        mode="drive",
        front="Finder",
        running=("Notes",),
        reason="Wave 12 rung 1/3: opening a running app activates it instead of a second instance",
    ),
)


# --------------------------------------------------------------------- live probes

LIVE_CASES: tuple[Case, ...] = (
    Case(
        "live-youtube-tamil",
        "Open YouTube and play Tamil songs",
        check_youtube_tamil,
        "live planner: opens YouTube, searches Tamil songs, plays one, done",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=3,
        timeout_s=90.0,
        reason="hardest multi-step browser request, real model",
    ),
    Case(
        "live-apple-music-dock",
        "Open Apple Music from the dock and play Tamil songs",
        check_apple_music_tamil,
        "live planner: opens Music (dock or name), searches Tamil songs, plays one, done",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=3,
        timeout_s=90.0,
        reason="Apple Music naming + dock + playback, real model",
    ),
    Case(
        "live-hey-rashy-youtube",
        "Hey Rashy, open YouTube and play some Tamil songs",
        check_youtube_tamil,
        "live planner: wake phrase handled, same YouTube Tamil playback",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=2,
        timeout_s=90.0,
        reason="wake phrase + multi-step, real model",
    ),
    Case(
        "live-take-screenshot",
        "take a screenshot and tell me where it went",
        check_screenshot,
        "live planner: a multi-step screenshot request saves a screenshot in drive mode (bare requests are instant)",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=1,
        timeout_s=90.0,
        reason="multi-step screenshot intent, real model (1 turn cap; bare 'take a screenshot' is the instant lane)",
    ),
    Case(
        "live-google-dosa",
        "search google for best dosa recipe",
        check_google_search,
        "live planner: Google search for best dosa recipe",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=1,
        timeout_s=90.0,
        reason="search intent, real model (1 turn cap)",
    ),
)

# Utterances the Wave-1 brief requires the matrix to cover (substring match
# against at least one case utterance; live cases count too).
REQUIRED_UTTERANCES = (
    "Open notes",
    "Open YouTube",
    "Open YouTube and play Tamil songs",
    "Open Apple Music from the dock and play Tamil songs",
    "open gmail in brave browser",
    "Hey Rashy, open YouTube and play some Tamil songs",
    "scroll down",
    "click here",
    "type hello",
    "take a screenshot",
    "search google for",
    "new tab",
    "close this tab",
)
