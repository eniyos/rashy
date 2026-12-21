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

MUSIC_DOCK = dock_center("Music")
APPLE_MUSIC_DOCK_SCRIPT = (
    f"click {MUSIC_DOCK[0]} {MUSIC_DOCK[1]}\n",
    "press cmd+f\n",
    'type "Tamil songs"\npress return\n',
    f"click {MUSIC_RESULT_CENTERS[0][0]} {MUSIC_RESULT_CENTERS[0][1]}\n",
    'done "Playing Tamil songs on Apple Music"\n',
)

# A planner that follows the "open Name" instruction literally, then hits the
# hidden-window reality of Background mode and tries to click blind.
APPLE_MUSIC_BACKGROUND_SCRIPT = (
    'open "Apple Music"\n',
    'open "Music"\n',
    "press cmd+f\n",
    'type "Tamil songs"\npress return\n',
    f"click {MUSIC_RESULT_CENTERS[0][0]} {MUSIC_RESULT_CENTERS[0][1]}\n",
    'done "Playing Tamil songs on Apple Music"\n',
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
        None if hit and hit[0] == m.default_browser else f"opened in {hit[0] if hit else None}, expected default {m.default_browser}",
        _done(o),
        _no_errors(o),
    )


def check_gmail_in_brave(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "mail.google.com")
    return _all(
        _instant(o),
        None if hit and hit[0] == "Brave Browser" else f"gmail not opened in Brave Browser (navigations={m.navigations})",
        _done(o),
        _no_errors(o),
    )


def check_youtube_tamil(m: HeadlessMac, o: Outcome) -> str | None:
    hit = _browser_with_url(m, "youtube.com")
    searched = [q for eng, q in m.searches if eng == "youtube" and "tamil" in q.lower() and "song" in q.lower()]
    playing = _playing_text(m)
    false_done = "task falsely reported done with no song playing" if not playing and o.state == "done" and not o.says else None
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


def check_apple_music_tamil(m: HeadlessMac, o: Outcome) -> str | None:
    searched = [q for eng, q in m.searches if eng == "apple music" and "tamil" in q.lower()]
    playing = bool(m.music.playing and "tamil" in m.music.playing.lower())
    false_done = "task falsely reported done with no song playing" if not playing and o.state == "done" and not o.says else None
    return _all(
        _planner(o),
        None if "Music" in m.running else f"Music app never opened (running={sorted(m.running)}, opens={m.opens})",
        None if searched else f"Apple Music search never ran (searches={m.searches})",
        None if playing else f"no Tamil song playing (playing={m.music.playing!r})",
        false_done,
        None if false_done else _done(o),
        _no_errors(o),
    )


def check_open_music_app(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if "Music" in m.opens else f"Music app never opened (opens={m.opens}, running={sorted(m.running)}, errors={o.errors})",
        None if "Music" in m.running else f"Music not running (running={sorted(m.running)})",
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


def check_scroll_down_nothing_moved(m: HeadlessMac, o: Outcome) -> str | None:
    said = any("nothing on screen moved" in e for e in o.errors)
    return _all(
        _instant(o),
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


def check_type_hello(m: HeadlessMac, o: Outcome) -> str | None:
    return _all(
        _instant(o),
        None if m.textedit_doc == "hello" else f"TextEdit text is {m.textedit_doc!r}",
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


def check_google_search(m: HeadlessMac, o: Outcome) -> str | None:
    searched = [q for eng, q in m.searches if eng == "google" and "dosa" in q.lower()]
    return _all(
        _planner(o),
        None if searched else f"Google search for best dosa recipe never ran (searches={m.searches}, navigations={m.navigations})",
        _done(o),
        _no_errors(o),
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
        None if asked_close else f"no close confirmation asked (confirmations={o.confirmations}, reasons={o.confirm_reasons})",
        None if len(tabs) == 1 else f"Safari has {len(tabs)} tabs after approved close, expected 1",
        _done(o),
        _no_errors(o),
    )


def _denied_reason(m: HeadlessMac, o: Outcome) -> bool:
    blob = " ".join(o.errors + o.says + o.confirm_reasons).lower()
    return any(
        w in blob
        for w in ("not confirmed", "not granted", "denied", "declined", "not closed", "did not close", "cancel")
    )


def check_close_tab_denied(m: HeadlessMac, o: Outcome) -> str | None:
    tabs = _tabs(m, "Safari")
    closed_sent = any(chord == "cmd+w" for _, chord in m.pressed)
    return _all(
        _planner(o),
        None if len(tabs) == 2 else f"Safari has {len(tabs)} tabs after denied close, expected 2 (nothing closed)",
        None if not closed_sent else "cmd+w reached the client despite the user denying the confirmation",
        None if _denied_reason(m, o) else f"denial reason not told to the user (errors={o.errors}, says={o.says}, state={o.state!r})",
        _not_done(o),
    )


def check_send_email_denied(m: HeadlessMac, o: Outcome) -> str | None:
    sent_sent = any(chord == "cmd+return" for _, chord in m.pressed)
    return _all(
        _planner(o),
        None if m.mail_sent == 0 and not sent_sent else f"mail was sent ({m.mail_sent}) or send chord reached client ({m.pressed})",
        None if o.confirmations else "no send confirmation asked",
        None if _denied_reason(m, o) else f"denial reason not told to the user (errors={o.errors}, says={o.says}, state={o.state!r})",
        _not_done(o),
    )


def check_spotlight_refusal_and_recovery(m: HeadlessMac, o: Outcome) -> str | None:
    ctx = next((c for c in o.model_contexts[1:2]), "")
    feedback_ok = ("cmd+space" in ctx and ("refused" in ctx.lower() or "system" in ctx.lower())) or (
        "open \"Notes\"" in ctx or 'open "Name"' in ctx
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
        reason="instant open Music -> client OpenTarget folder-vs-app precedence (folders dict checked before apps)",
    ),
    Case(
        "open-youtube-play-tamil",
        "Open YouTube and play Tamil songs",
        check_youtube_tamil,
        "planner (drive): opens YouTube in Brave, searches 'Tamil songs', plays a result, done",
        mode="drive",
        front="Finder",
        script=YOUTUBE_TAMIL_SCRIPT,
        reason="multi-step request goes to planner; open brings Brave forward in drive; search + play verified",
    ),
    Case(
        "open-youtube-play-tamil-background",
        "Open YouTube and play Tamil songs",
        check_youtube_tamil,
        "planner (background): YouTube opens hidden behind Finder; keys reach it but clicks cannot see it; play should still end correctly or say why",
        mode="background",
        front="Finder",
        script=(
            'open "https://www.youtube.com"\n',
            f"click {SEARCH_CENTER[0]} {SEARCH_CENTER[1]}\n",
            'type "Tamil songs"\npress return\n',
            f"click {RESULT_CENTERS[0][0]} {RESULT_CENTERS[0][1]}\n",
            'done "Playing Tamil songs on YouTube"\n',
        ),
        reason="the same request in the app's code-default Background mode: opened app stays behind",
    ),
    Case(
        "hey-rashy-youtube-tamil",
        "Hey Rashy, open YouTube and play some Tamil songs",
        check_youtube_tamil,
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
        check_apple_music_tamil,
        "planner (background): open/switch to Music without Spotlight, search Tamil songs, play; must not falsely claim playback",
        mode="background",
        front="Finder",
        script=APPLE_MUSIC_BACKGROUND_SCRIPT,
        reason="Background mode: 'Apple Music' name resolution, Spotlight refusal, hidden-opened-app visibility",
    ),
    Case(
        "scroll-down",
        "scroll down",
        check_scroll_down,
        "instant: scroll at the pointer (600 400) by 360 px, page moves, done, no planner call",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(600, 400),
        reason="voice 'scroll down' uses pointer sent with push-to-talk; screen must show movement",
    ),
    Case(
        "scroll-down-nothing-moves",
        "scroll down",
        check_scroll_down_nothing_moved,
        "instant: when the screen cannot move, not done and a clear reason ('nothing on screen moved')",
        front="Notes",
        running=("Notes",),
        reason="failure must carry a clear reason instead of a false done",
    ),
    Case(
        "point-click-here",
        "click here",
        check_click_with_pointer,
        "instant: point at (700,420) then 'click here' clicks that point on the front app, done",
        front="Safari",
        running=("Safari",),
        start_url="https://example.com/article",
        pointer=(700, 420),
        reason="pointer-then-'click here' request uses the pointer captured at push-to-talk release",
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
        "take-a-screenshot-drive",
        "take a screenshot",
        check_screenshot,
        "planner (drive): cmd+shift+3 saves a screenshot and the task ends done",
        mode="drive",
        front="Finder",
        script=SCREENSHOT_SCRIPT,
        reason="'take a screenshot' in drive mode where the Executor allows screenshot chords",
    ),
    Case(
        "take-a-screenshot-background",
        "take a screenshot",
        check_screenshot,
        "planner (background): takes a screenshot (or at minimum never falsely reports done); default mode should work",
        mode="background",
        front="Finder",
        script=SCREENSHOT_SCRIPT,
        reason="'take a screenshot' in the default Background mode: Swift Executor refuses screenshot chords when keys stay in the shared app",
    ),
    Case(
        "search-google-dosa",
        "search google for best dosa recipe",
        check_google_search,
        "planner (drive): opens Google, types 'best dosa recipe', submits, results shown, done",
        mode="drive",
        front="Finder",
        script=GOOGLE_DOSA_SCRIPT,
        reason="natural search request goes to planner with an encoded/site search flow",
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
        "close-tab-confirm-approve",
        "close this tab",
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
        "close this tab",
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
        "refusal-background-spotlight",
        "use Spotlight to open Notes",
        check_spotlight_refusal_and_recovery,
        "planner (background): cmd+space is refused with a clear hint to use open \"Name\"; planner opens Notes and finishes",
        front="Finder",
        script=('press cmd+space\n', 'open "Notes"\n', 'done "Opened Notes"\n'),
        reason="refusal clarity + recovery: system shortcut refused in Background before reaching the client",
    ),
    Case(
        "open-notes-using-spotlight",
        "open Notes using Spotlight",
        check_spotlight_refusal_and_recovery,
        "planner (background): 'open Notes using Spotlight' goes to the planner, which recovers from the Spotlight refusal with open Notes",
        front="Finder",
        script=('press cmd+space\n', 'open "Notes"\n', 'done "Opened Notes"\n'),
        reason="instant grammar must not swallow an 'open ... using ...' task as an app name",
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
        "take a screenshot",
        check_screenshot,
        "live planner: saves a screenshot in drive mode",
        lane="live",
        mode="drive",
        front="Finder",
        max_turns=1,
        timeout_s=90.0,
        reason="screenshot intent, real model (1 turn cap)",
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
