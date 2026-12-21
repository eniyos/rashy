"""A headless Mac client for the end-to-end voice-command matrix.

It stands in for the Rashy Mac app's client (Background and Drive modes): it
takes the brain's `computer.commands`, changes a small model of macOS the way
the real client does, answers each command, and sends a new screen frame whose
picture is a function of what is actually visible. Nothing here touches a real
app, window, key, pointer or screen.

What it mirrors from the Swift client (app/Sources/RashyClient/Executor.swift,
OpenTarget.swift, ApplicationNames.swift):

* `open "Name"` resolves an app the way OpenTarget + ApplicationNames do on
  this Mac: bundle filename, bundle id, CFBundleDisplayName, CFBundleName
  (case-insensitive). So "Notes" and "Music" resolve; "Apple Music" does not
  (the bundle is Music.app with CFBundleName/DisplayName "Music").
* `open "https://..."` opens the URL in the default browser (Brave Browser on
  this Mac); `open "https://..." in brave` opens it in that browser, with the
  supported browser list from open_links.BROWSERS and the installed ones here
  (brave, chrome, safari).
* Background mode: `open` does NOT bring the app to the front. The opened app
  stays behind the frontmost window, so the screen frame keeps showing the
  front app; keys/typing go to the app last opened or clicked ("key target"),
  and a click at screen coordinates targets the app under the point (the
  front app's window when it covers the screen). Drive mode: `open` brings the
  app to the front, and keys/typing follow the front app.
* Keyboard chords the Swift Executor refuses: session chords (lock/log out/
  force quit) always; app-only system shortcuts (Spotlight, app switcher,
  screenshot chords cmd+shift+3/4/5, Dock, VoiceOver, focus keys) while
  `keysStayInApp` (always in Background mode). A refused chord posts nothing
  and returns the Executor's error text.
* Screenshot chords save a screenshot only where the Executor allows them
  (Drive full-screen). In Background mode they are refused.
* The screen renders a simple readable UI for each app/page so a real planner
  model can read it in live probes, and every visible change changes the JPEG
  bytes (a heartbeat with no change sends the identical picture).
"""

from __future__ import annotations

import hashlib
import re
import shlex
from dataclasses import dataclass, field
from io import BytesIO
from urllib.parse import parse_qs, urlsplit

from PIL import Image, ImageDraw, ImageFont

# Frame / display geometry (1 px per pt so global points == frame pixels).
W, H = 1280, 800
DISPLAY = dict(id=7, width_pt=W, height_pt=H, scale=1, origin=[0, 0])
DOCK_TOP = 744
DOCK_Y = 774
DOCK_APPS = ("Finder", "Safari", "Brave Browser", "Notes", "Music", "Mail", "TextEdit", "Terminal")
DOCK_STEP = 116
DOCK_X0 = 212


def dock_center(app: str) -> tuple[int, int]:
    return (DOCK_X0 + DOCK_APPS.index(app) * DOCK_STEP + 58, DOCK_Y)


# Shared page layout (used by the case scripts and the renderer / hit tests).
TAB_STRIP_H = 56
ADDRESS_BAR_Y = 56
ADDRESS_BAR_H = 44
CONTENT_Y = 108
SEARCH_BOX = (280, 116, 600, 44)  # x, y, w, h
SEARCH_CENTER = (SEARCH_BOX[0] + SEARCH_BOX[2] // 2, SEARCH_BOX[1] + SEARCH_BOX[3] // 2)
RESULT_Y0 = 200
RESULT_H = 64
RESULT_X = 560
RESULT_CENTERS = [(RESULT_X, RESULT_Y0 + i * RESULT_H + RESULT_H // 2) for i in range(6)]
MUSIC_SEARCH_BOX = (40, 116, 400, 44)
MUSIC_SEARCH_CENTER = (MUSIC_SEARCH_BOX[0] + MUSIC_SEARCH_BOX[2] // 2, MUSIC_SEARCH_BOX[1] + MUSIC_SEARCH_BOX[3] // 2)
MUSIC_RESULT_X = 480
MUSIC_RESULT_CENTERS = [(MUSIC_RESULT_X, RESULT_Y0 + i * RESULT_H + RESULT_H // 2) for i in range(6)]

# Canonical display name -> names that resolve to it, mirroring the real
# bundles in /Applications and /System/Applications on this Mac.
INSTALLED_APPS: dict[str, tuple[str, ...]] = {
    "Notes": ("notes", "notes.app", "com.apple.notes"),
    "Music": ("music", "music.app", "com.apple.music"),
    "Safari": ("safari", "safari.app", "com.apple.safari"),
    "Brave Browser": ("brave browser", "brave browser.app", "brave", "com.brave.browser"),
    "Google Chrome": ("google chrome", "google chrome.app", "chrome", "com.google.chrome"),
    "Mail": ("mail", "mail.app", "com.apple.mail"),
    "TextEdit": ("textedit", "textedit.app", "com.apple.textedit"),
    "Terminal": ("terminal", "terminal.app", "com.apple.terminal"),
    "Finder": ("finder", "finder.app", "com.apple.finder"),
    "Calculator": ("calculator", "calculator.app", "com.apple.calculator"),
    "Messages": ("messages", "messages.app", "com.apple.mobilesms"),
}
BROWSER_KEY_TO_APP = {
    "brave": "Brave Browser",
    "chrome": "Google Chrome",
    "safari": "Safari",
}
INSTALLED_BROWSERS = {"brave": "Brave Browser", "chrome": "Google Chrome", "safari": "Safari"}
BROWSER_APPS = frozenset(INSTALLED_BROWSERS.values())
FOLDERS = {
    "home": "",
    "home folder": "",
    "desktop": "Desktop",
    "documents": "Documents",
    "downloads": "Downloads",
    "pictures": "Pictures",
    "music": "Music",
    "movies": "Movies",
    "applications": "/Applications",
}

APP_ONLY_CHORDS = [
    {"cmd", "space"},
    {"cmd", "option", "space"},
    {"cmd", "tab"},
    {"cmd", "shift", "tab"},
    {"cmd", "option", "d"},
    {"cmd", "f5"},
    {"control", "f2"},
    {"control", "f3"},
    {"control", "f8"},
    *({"cmd", "shift", k} for k in ("3", "4", "5")),
    *({"cmd", "shift", "control", k} for k in ("3", "4", "5")),
]
SESSION_CHORDS = [
    {"control", "cmd", "q"},
    {"cmd", "shift", "q"},
    {"cmd", "option", "shift", "q"},
    {"cmd", "option", "escape"},
    {"cmd", "option", "shift", "escape"},
]
SCREENSHOT_CHORDS = {
    frozenset({"cmd", "shift", "3"}),
    frozenset({"cmd", "shift", "4"}),
    frozenset({"cmd", "shift", "5"}),
    frozenset({"cmd", "shift", "control", "3"}),
    frozenset({"cmd", "shift", "control", "4"}),
    frozenset({"cmd", "shift", "control", "5"}),
}
APP_ONLY_REFUSED = (
    "bad_command: system shortcut (app search, app switcher, screenshot, Dock, "
    "VoiceOver or a focus key) is not sent while keys go only to the shared app"
)
SESSION_REFUSED = "bad_command: system chord (lock, log out or Force Quit) is never sent"

_KEY_ALIASES = {
    "command": "cmd",
    "meta": "cmd",
    "super": "cmd",
    "win": "cmd",
    "alt": "option",
    "opt": "option",
    "ctrl": "control",
    "ctl": "control",
    "enter": "return",
    "ret": "return",
    "esc": "escape",
    "backspace": "delete",
}
_MODIFIERS = {"cmd", "shift", "option", "control", "fn"}

_FONT_CANDIDATES = (
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
)


def _font(size: int):
    for path in _FONT_CANDIDATES:
        try:
            return ImageFont.truetype(path, size)
        except Exception:
            continue
    return ImageFont.load_default(size=size)


_FONTS = {s: _font(s) for s in (16, 18, 20, 22, 26, 30, 44)}


def _norm_key(name: str) -> str:
    k = name.strip().lower()
    return _KEY_ALIASES.get(k, k)


@dataclass
class Tab:
    url: str = ""
    title: str = "New Tab"
    scroll_y: int = 0
    zoom: int = 0
    search_query: str = ""
    results: list[str] = field(default_factory=list)
    playing: str = ""
    address_focus: bool = False
    address_buf: str = ""
    search_focus: bool = False
    search_buf: str = ""
    find_open: bool = False
    reloads: int = 0

    def page(self) -> str:
        if not self.url:
            return "newtab"
        low = self.url.lower()
        if "youtube.com" in low:
            return "youtube"
        if "google.com" in low:
            return "google"
        if "mail.google.com" in low:
            return "gmail"
        return "web"


def _youtube_results(query: str) -> list[str]:
    q = query.strip()
    return [
        f"{q} - Official Video",
        f"{q} | Full Playlist",
        f"{q} - Top Hits Mix",
        f"{q} - Live Songs",
    ]


def _google_results(query: str) -> list[str]:
    q = query.strip()
    return [
        f"{q} - Recipe and tips",
        f"{q} - Video guide",
        f"{q} - Wikipedia",
        f"{q} - Blog",
    ]


def _music_results(query: str) -> list[str]:
    q = query.strip()
    return [
        f"{q} - Song 1",
        f"{q} - Song 2",
        f"{q} - Song 3",
        f"{q} - Song 4",
    ]


@dataclass
class MusicState:
    search_focus: bool = False
    search_buf: str = ""
    search_query: str = ""
    results: list[str] = field(default_factory=list)
    playing: str = ""
    paused: str = ""


class HeadlessMac:
    """Simulated Mac client. `run(line)` applies one command line; returns (ok, error, observed)."""

    def __init__(
        self,
        front: str = "Finder",
        *,
        mode: str = "background",
        running: tuple[str, ...] = (),
        default_browser: str = "Brave Browser",
        page_scrolls: bool = True,
        start_url: str = "",
        start_tabs: int = 1,
        docs: dict[str, str] | None = None,
        draft_body: str = "",
    ) -> None:
        self.front = front
        self.mode = mode
        self.running: set[str] = set(running) | {front}
        self.default_browser = default_browser
        self.page_scrolls = page_scrolls
        self.key_target: str | None = None
        self.tabs: dict[str, list[Tab]] = {b: [] for b in BROWSER_APPS}
        if front in BROWSER_APPS and (start_url or start_tabs):
            for _ in range(max(1, start_tabs)):
                self.tabs[front].append(Tab())
        if front in BROWSER_APPS and start_url:
            t = self.tabs[front][0]
            t.url = start_url
            self._apply_url(t)
        self.music = MusicState()
        self.docs: dict[str, str] = dict(docs or {})
        self.summary_docs: dict[str, str] = {}
        self.draft_body = draft_body
        self.mail_sent = 0
        self.notes_doc = self.docs.get("Notes", "")
        self.textedit_doc = self.docs.get("TextEdit", "")
        self.terminal_line = ""
        self.unfocused_typed: list[tuple[str, str]] = []
        self.lines: list[str] = []
        self.opens: list[str] = []
        self.dock_clicks: list[str] = []
        self.typed: list[tuple[str, str]] = []
        self.pressed: list[tuple[str, str]] = []
        self.clicks: list[tuple[str, int, int]] = []
        self.scrolls: list[tuple[str, int, int, int, int]] = []
        self.searches: list[tuple[str, str]] = []
        self.navigations: list[tuple[str, str]] = []
        self.refused: list[tuple[str, str]] = []
        self.screenshots: list[str] = []
        self.find_bar: list[str] = []
        self.finder_window: str | None = None
        self.zoom: dict[str, int] = {}
        self.reloads: dict[str, int] = {}
        self._jpeg: bytes | None = None
        self._jpeg_key: tuple | None = None

    # ------------------------------------------------------------------ helpers
    def _browser(self, app: str) -> list[Tab]:
        return self.tabs[app]

    def _active(self, app: str) -> Tab:
        tabs = self.tabs[app]
        if not tabs:
            tabs.append(Tab())
        return tabs[-1]

    def _keys_app(self) -> str | None:
        if self.mode == "background":
            return self.key_target or self.front
        return self.front

    def _tab_app(self, app: str) -> Tab | None:
        if app in BROWSER_APPS:
            return self._active(app)
        return None

    def _apply_url(self, tab: Tab) -> None:
        url = tab.url
        low = url.lower()
        q = ""
        try:
            u = urlsplit(url)
            if "youtube.com" in low:
                if u.path.startswith("/results"):
                    q = (parse_qs(u.query).get("search_query") or [""])[0]
                tab.title = f"YouTube: {q}" if q else "YouTube"
                if q:
                    tab.search_query = q
                    tab.results = _youtube_results(q)
            elif "google.com" in low:
                if u.path.startswith("/search"):
                    q = (parse_qs(u.query).get("q") or [""])[0]
                tab.title = f"Google: {q}" if q else "Google"
                if q:
                    tab.search_query = q
                    tab.results = _google_results(q)
            elif "mail.google.com" in low:
                tab.title = "Gmail - Inbox"
            else:
                tab.title = u.hostname or url[:40]
        except Exception:
            tab.title = url[:40]

    def _navigate(self, app: str, url: str, *, new_tab: bool = False) -> None:
        tabs = self._browser(app)
        if new_tab:
            tab = Tab(url=url)
            tabs.append(tab)
        else:
            tab = self._active(app)
            tab.url = url
            tab.search_query = ""
            tab.results = []
            tab.playing = ""
            tab.search_buf = ""
            tab.address_buf = ""
        tab.address_focus = False
        self._apply_url(tab)
        self.navigations.append((app, url))

    def _resolve_app(self, name: str) -> str | None:
        q = name.strip().lower()
        for app, names in INSTALLED_APPS.items():
            if q in names:
                return app
        return None

    def _focus_address(self, tab: Tab) -> None:
        tab.address_focus = True
        tab.address_buf = ""
        tab.search_focus = False
        tab.find_open = False

    def _run_search(self, tab: Tab, engine: str, query: str) -> None:
        self.searches.append((engine, query))
        if engine == "youtube":
            tab.search_query = query
            tab.results = _youtube_results(query)
            tab.search_buf = query
        elif engine == "google":
            tab.search_query = query
            tab.results = _google_results(query)
            tab.search_buf = query
            tab.title = f"Google: {query}"
        elif engine == "apple music":
            self.music.search_query = query
            self.music.results = _music_results(query)
            self.music.search_buf = query
            self.music.search_focus = False

    def _hit_page(self, app: str, tab: Tab, x: int, y: int) -> None:
        page = tab.page()
        # Search box hit.
        if page in ("youtube", "google"):
            bx, by, bw, bh = SEARCH_BOX
            if bx <= x <= bx + bw and by <= y <= by + bh:
                tab.search_focus = True
                tab.address_focus = False
                return
            if page in ("youtube", "google") and tab.results:
                idx = (y - RESULT_Y0) // RESULT_H
                if 0 <= idx < len(tab.results) and x >= 40:
                    title = tab.results[idx]
                    tab.playing = title
                    tab.search_focus = False
                    return
        # Any other click clears field focus in the page.
        tab.search_focus = False
        tab.address_focus = False

    # --------------------------------------------------------------- command run
    def run(self, line: str) -> tuple[bool, str | None, dict]:
        """Apply one brain command line; returns (ok, error, observed)."""
        self.lines.append(line)
        verb, _, rest = line.partition(" ")
        rest = rest.strip()
        try:
            if verb == "open":
                return self._open(rest)
            if verb == "type":
                return self._type(rest)
            if verb == "press":
                return self._press(rest)
            if verb in ("click", "double"):
                return self._click(line, verb, rest)
            if verb == "scroll":
                return self._scroll(rest)
            if verb == "copy":
                return True, None, {"via": "clipboard", "copied": "picture"}
            if verb == "wait":
                return True, None, {"via": "noop"}
            if verb in ("say", "done", "note", "task", "point", "inspect", "focus", "hold", "release", "move", "drag"):
                return True, None, {"via": "noop"}
            if verb in ("answer", "circle", "arrow", "highlight", "clear", "box", "ellipse", "line", "stroke", "step", "label", "card", "text", "pen", "marker", "erase", "ink"):
                return True, None, {"via": "overlay"}
            return False, f"bad_command: unknown command {verb!r}", {"via": "none"}
        except Exception as exc:  # malformed line: report like the client would
            return False, f"bad_command: {exc}", {"via": "none"}

    def _open(self, rest: str) -> tuple[bool, str | None, dict]:
        try:
            parts = shlex.split(rest)
        except ValueError:
            return False, "open_invalid_url", {"via": "none"}
        if not parts:
            return False, "open_not_found", {"via": "none"}
        name = parts[0]
        requested = None
        if len(parts) == 3 and parts[1] == "in":
            requested = parts[2].strip().lower()
        elif len(parts) != 1:
            return False, "open_invalid_url", {"via": "none"}
        is_url = bool(re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", name))
        if is_url:
            scheme = name.split(":", 1)[0].lower()
            if scheme not in ("http", "https", "mailto"):
                return False, "open_scheme_refused", {"via": "none"}
            if requested is not None:
                if scheme not in ("http", "https"):
                    return False, "open_browser_requires_web_link", {"via": "none"}
                browser = INSTALLED_BROWSERS.get(requested)
                if not browser:
                    return False, f"open_browser_not_found: {requested} isn't installed", {"via": "none"}
                app = browser
            else:
                app = self.default_browser
            if requested is None and scheme == "mailto":
                app = "Mail"
            self.running.add(app)
            if app in BROWSER_APPS:
                self._navigate(app, name, new_tab=True)
            self.key_target = app
            if self.mode == "drive":
                self.front = app
            self.opens.append(f"url:{name}")
            return True, None, {"via": "workspace", "open": "url"}
        if requested is not None:
            return False, "open_browser_requires_web_link", {"via": "none"}
        low = name.strip().lower()
        if low in FOLDERS:
            folder = FOLDERS[low]
            if folder.startswith("/"):
                path = folder
            elif folder == "":
                path = "/Users/enjo"
            else:
                path = "/Users/enjo/" + folder
            self.finder_window = folder or "Home"
            self.running.add("Finder")
            self.key_target = "Finder"
            if self.mode == "drive":
                self.front = "Finder"
            self.opens.append(f"folder:{self.finder_window}")
            return True, None, {"via": "workspace", "open": "folder"}
        app = self._resolve_app(name)
        if app is None:
            return False, "open_not_found", {"via": "none"}
        self.running.add(app)
        if app in BROWSER_APPS:
            self._browser(app)
        self.key_target = app
        if self.mode == "drive":
            self.front = app
        self.opens.append(app)
        observed = {"via": "workspace", "open": "app"}
        if self.mode == "drive":
            observed["opened_app"] = app
        return True, None, observed

    def _type(self, rest: str) -> tuple[bool, str | None, dict]:
        try:
            parts = shlex.split(rest)
            text = parts[0] if parts else ""
        except ValueError:
            return False, "bad_command: unterminated quote", {"via": "none"}
        app = self._keys_app()
        if app is None:
            return False, "no_target_app", {"via": "none"}
        self.typed.append((app, text))
        if app in BROWSER_APPS:
            tab = self._active(app)
            if tab.address_focus:
                tab.address_buf += text
                return True, None, {"via": "pid-events" if self.mode == "background" else "hid-events"}
            if tab.search_focus:
                tab.search_buf += text
                return True, None, {"via": "pid-events" if self.mode == "background" else "hid-events"}
            # Typing with no field focused lands nowhere (e.g. typing at a browser page).
            if tab.page() == "newtab":
                self._focus_address(tab)
                tab.address_buf += text
                return True, None, {"via": "ax-type"}
            self.unfocused_typed.append((app, text))
            return True, None, {"via": "pid-events" if self.mode == "background" else "hid-events"}
        if app == "Music":
            if self.music.search_focus:
                self.music.search_buf += text
            else:
                self.unfocused_typed.append((app, text))
            return True, None, {"via": "ax-type"}
        if app == "Notes":
            self.notes_doc += text
            return True, None, {"via": "ax-type"}
        if app == "TextEdit":
            self.textedit_doc += text
            return True, None, {"via": "ax-type"}
        if app == "Mail":
            self.draft_body += text
            return True, None, {"via": "ax-type"}
        if app == "Terminal":
            self.terminal_line += text
            return True, None, {"via": "pid-events"}
        self.unfocused_typed.append((app, text))
        return True, None, {"via": "noop"}

    def _press(self, rest: str) -> tuple[bool, str | None, dict]:
        chord = rest.strip().lower()
        keys = [_norm_key(k) for k in chord.split("+") if k.strip()]
        keyset = frozenset(keys)
        if keyset in {frozenset(c) for c in SESSION_CHORDS}:
            self.refused.append((chord, "session"))
            return False, SESSION_REFUSED, {"via": "none"}
        keys_stay_in_app = self.mode == "background"
        if keys_stay_in_app and keyset in {frozenset(c) for c in APP_ONLY_CHORDS}:
            self.refused.append((chord, "app-only"))
            return False, APP_ONLY_REFUSED, {"via": "none"}
        app = self._keys_app()
        if app is None:
            return False, "no_target_app", {"via": "none"}
        self.pressed.append((app, chord))
        via = "pid-events" if self.mode == "background" else "hid-events"
        if keyset in SCREENSHOT_CHORDS:
            name = "Screenshot %d.png" % (len(self.screenshots) + 1)
            self.screenshots.append(name)
            return True, None, {"via": via, "screenshot": name}
        if app in BROWSER_APPS:
            tab = self._active(app)
            if keyset == {"cmd", "t"}:
                self._browser(app).append(Tab())
                nt = self._active(app)
                self._focus_address(nt)
                return True, None, {"via": via}
            if keyset == {"cmd", "w"}:
                tabs = self._browser(app)
                if len(tabs) > 1:
                    tabs.pop()
                else:
                    tabs.clear()
                return True, None, {"via": via, "closed": "tab"}
            if keyset == {"cmd", "q"}:
                self.running.discard(app)
                self.tabs[app] = []
                if self.front == app:
                    self.front = "Finder"
                return True, None, {"via": via, "quit": app}
            if keyset == {"cmd", "l"}:
                self._focus_address(tab)
                return True, None, {"via": via}
            if keyset == {"cmd", "f"}:
                tab.find_open = True
                self.find_bar.append(app)
                return True, None, {"via": via}
            if keyset == {"cmd", "r"}:
                tab.reloads += 1
                self.reloads[app] = self.reloads.get(app, 0) + 1
                return True, None, {"via": via}
            if keyset in ({"cmd", "="}, {"cmd", "+"}):
                tab.zoom += 1
                self.zoom[app] = tab.zoom
                return True, None, {"via": via}
            if keyset == {"cmd", "-"}:
                tab.zoom -= 1
                self.zoom[app] = tab.zoom
                return True, None, {"via": via}
            if keyset == {"control", "tab"}:
                tabs = self._browser(app)
                if len(tabs) > 1:
                    tabs.insert(0, tabs.pop())
                return True, None, {"via": via}
            if keyset == {"control", "shift", "tab"}:
                tabs = self._browser(app)
                if len(tabs) > 1:
                    tabs.append(tabs.pop(0))
                return True, None, {"via": via}
            if keyset == {"escape"}:
                tab.address_focus = tab.search_focus = tab.find_open = False
                return True, None, {"via": via}
            if keyset == {"return"}:
                if tab.address_focus:
                    target = tab.address_buf.strip()
                    if target:
                        if re.match(r"^https?://", target) or ("." in target and " " not in target):
                            url = target if re.match(r"^https?://", target) else "https://" + target
                            self._navigate(app, url)
                        else:
                            q = target.replace(" ", "+")
                            self.searches.append(("google", target))
                            self._navigate(app, f"https://www.google.com/search?q={q}")
                            tab.search_query = target
                            tab.results = _google_results(target)
                    return True, None, {"via": via}
                if tab.search_focus:
                    q = tab.search_buf.strip()
                    if q:
                        page = tab.page()
                        self._run_search(tab, "youtube" if page == "youtube" else "google", q)
                    return True, None, {"via": via}
                if tab.find_open:
                    self.find_bar.append(f"typed:{app}")
                    return True, None, {"via": via}
                return True, None, {"via": via}
            return True, None, {"via": via}
        if app == "Music":
            if keyset == {"cmd", "f"}:
                self.music.search_focus = True
                self.music.search_buf = ""
                return True, None, {"via": via}
            if keyset == {"cmd", "w"}:
                self.music.playing = ""
                self.music.paused = ""
                return True, None, {"via": via, "closed": "window"}
            if keyset == {"cmd", "q"}:
                self.running.discard("Music")
                self.music.playing = ""
                if self.front == "Music":
                    self.front = "Finder"
                return True, None, {"via": via, "quit": "Music"}
            if keyset == {"return"}:
                if self.music.search_focus:
                    q = self.music.search_buf.strip()
                    if q:
                        self._run_search(None, "apple music", q)
                    return True, None, {"via": via}
                if self.music.results and not self.music.playing:
                    self.music.playing = self.music.results[0]
                    return True, None, {"via": via}
                return True, None, {"via": via}
            if keyset == {"space"}:
                if self.music.playing:
                    self.music.paused, self.music.playing = self.music.playing, ""
                elif self.music.paused:
                    self.music.playing, self.music.paused = self.music.paused, ""
                elif self.music.results:
                    self.music.playing = self.music.results[0]
                return True, None, {"via": via}
            return True, None, {"via": via}
        if app == "Mail":
            if keyset == {"cmd", "return"}:
                self.mail_sent += 1
                return True, None, {"via": via, "sent": True}
            if keyset == {"cmd", "q"}:
                self.running.discard("Mail")
                if self.front == "Mail":
                    self.front = "Finder"
                return True, None, {"via": via}
            return True, None, {"via": via}
        if app in ("Notes", "TextEdit", "Terminal"):
            if keyset == {"return"}:
                if app == "Notes":
                    self.notes_doc += "\n"
                elif app == "TextEdit":
                    self.textedit_doc += "\n"
                elif app == "Terminal":
                    self.terminal_line = ""
                return True, None, {"via": via}
            if keyset == {"cmd", "q"}:
                self.running.discard(app)
                if self.front == app:
                    self.front = "Finder"
                return True, None, {"via": via}
            if keyset == {"cmd", "w"}:
                return True, None, {"via": via, "closed": "window"}
            if keyset == {"escape"}:
                return True, None, {"via": via}
            return True, None, {"via": via}
        return True, None, {"via": via}

    def _click(self, line: str, verb: str, rest: str) -> tuple[bool, str | None, dict]:
        tokens = rest.replace(",", " ").split()
        nums = [t for t in tokens if re.fullmatch(r"-?\d+", t)]
        if len(nums) < 2:
            return False, "bad_command: click needs X Y", {"via": "none"}
        x, y = int(nums[0]), int(nums[1])
        if not (0 <= x < W and 0 <= y < H):
            return False, "bad_command: point outside screenshot", {"via": "none"}
        button = "right" if "right" in tokens else "left"
        via = "pid-events" if self.mode == "background" else "hid-events"
        if y >= DOCK_TOP:
            idx = (x - DOCK_X0) // DOCK_STEP
            if 0 <= idx < len(DOCK_APPS):
                app = DOCK_APPS[idx]
                self.dock_clicks.append(app)
                self.running.add(app)
                if app in BROWSER_APPS:
                    self._browser(app)
                self.key_target = app
                if self.mode == "drive":
                    self.front = app
                self.clicks.append((f"Dock:{app}", x, y))
                return True, None, {"via": via, "dock": app}
        app = self.front
        self.key_target = app
        self.clicks.append((app, x, y))
        if app in BROWSER_APPS:
            tab = self._active(app)
            if ADDRESS_BAR_Y <= y <= ADDRESS_BAR_Y + ADDRESS_BAR_H:
                self._focus_address(tab)
            else:
                self._hit_page(app, tab, x, y)
        elif app == "Music":
            bx, by, bw, bh = MUSIC_SEARCH_BOX
            if bx <= x <= bx + bw and by <= y <= by + bh:
                self.music.search_focus = True
                self.music.search_buf = self.music.search_query
            elif self.music.results and y >= RESULT_Y0:
                idx = (y - RESULT_Y0) // RESULT_H
                if 0 <= idx < len(self.music.results) and x >= 20:
                    self.music.playing = self.music.results[idx]
                    self.music.search_focus = False
            else:
                self.music.search_focus = False
        return True, None, {"via": via}

    def _scroll(self, rest: str) -> tuple[bool, str | None, dict]:
        nums = [int(v) for v in rest.split()[:4] if re.fullmatch(r"-?\d+", v)]
        if len(nums) < 4:
            return False, "bad_command: scroll needs X Y DX DY", {"via": "none"}
        x, y, dx, dy = nums
        via = "pid-events" if self.mode == "background" else "hid-events"
        app = self.front
        if y >= DOCK_TOP:
            idx = (x - DOCK_X0) // DOCK_STEP
            if 0 <= idx < len(DOCK_APPS):
                app = DOCK_APPS[idx]
        self.scrolls.append((app, x, y, dx, dy))
        if app in BROWSER_APPS:
            tab = self._active(app)
            if self.page_scrolls:
                tab.scroll_y = max(0, tab.scroll_y + dy)
        elif app == "Music":
            pass
        elif app == "Notes":
            pass
        return True, None, {"via": via}

    # ------------------------------------------------------------------ screen
    def _visible_app(self) -> str:
        # Background mode: an app opened there stays behind the front window;
        # the screen still shows `front`. Drive mode: `open` changes `front`.
        return self.front

    def screen_key(self) -> tuple:
        app = self._visible_app()
        if app in BROWSER_APPS:
            tabs = self.tabs[app]
            tab = tabs[-1] if tabs else Tab()
            return (
                app,
                len(tabs),
                tab.url,
                tab.title,
                tab.page(),
                tab.scroll_y,
                tab.zoom,
                tab.search_query,
                tuple(tab.results),
                tab.playing,
                tab.address_focus,
                tab.address_buf,
                tab.search_focus,
                tab.search_buf,
                tab.find_open,
                tab.reloads,
            )
        if app == "Music":
            m = self.music
            return (app, m.search_focus, m.search_buf, m.search_query, tuple(m.results), m.playing, m.paused)
        if app == "Notes":
            return (app, self.notes_doc)
        if app == "TextEdit":
            return (app, self.textedit_doc)
        if app == "Mail":
            return (app, self.draft_body, self.mail_sent)
        if app == "Terminal":
            return (app, self.terminal_line)
        if app == "Finder":
            return (app, self.finder_window)
        return (app, self.running and tuple(sorted(self.running)))

    def jpeg(self) -> bytes:
        key = self.screen_key()
        if self._jpeg is not None and key == self._jpeg_key:
            return self._jpeg
        img = Image.new("RGB", (W, H), (245, 245, 247))
        d = ImageDraw.Draw(img)
        # Menu bar.
        d.rectangle((0, 0, W, 28), fill=(236, 236, 238))
        d.text((16, 5), f"Rashy QA Mac  —  front app: {self._visible_app()}", fill=(60, 60, 66), font=_FONTS[16])
        self._draw_window(d, self._visible_app())
        self._draw_dock(d)
        buf = BytesIO()
        img.save(buf, "JPEG", quality=78)
        self._jpeg = buf.getvalue()
        self._jpeg_key = key
        return self._jpeg

    def _draw_dock(self, d: ImageDraw.ImageDraw) -> None:
        d.rectangle((0, DOCK_TOP, W, H), fill=(225, 228, 234))
        for i, app in enumerate(DOCK_APPS):
            x = DOCK_X0 + i * DOCK_STEP
            color = (70, 110, 175) if app in self.running else (150, 155, 165)
            d.rounded_rectangle((x, DOCK_TOP + 6, x + 92, DOCK_TOP + 52), radius=12, fill=color)
            label = app if len(app) <= 12 else app.replace(" Browser", "")[:12]
            d.text((x + 6, DOCK_TOP + 16), label[:12], fill=(255, 255, 255), font=_FONTS[16])
            d.text((x + 6, DOCK_TOP + 34), "(dock)", fill=(235, 238, 244), font=_FONTS[16])

    def _draw_window(self, d: ImageDraw.ImageDraw, app: str) -> None:
        d.rectangle((0, 28, W, DOCK_TOP - 2), fill=(255, 255, 255))
        f20, f22, f26, f30, f44 = _FONTS[20], _FONTS[22], _FONTS[26], _FONTS[30], _FONTS[44]
        if app in BROWSER_APPS:
            tabs = self.tabs[app]
            tab = tabs[-1] if tabs else Tab()
            d.rectangle((0, 28, W, TAB_STRIP_H), fill=(230, 232, 236))
            # Tab strip.
            for i, t in enumerate(tabs[:3]):
                d.rectangle((8 + i * 260, 30, 260 + i * 260, TAB_STRIP_H - 4), fill=(255, 255, 255))
                d.text((16 + i * 260, 36), (t.title or "New Tab")[:28], fill=(50, 50, 56), font=f20)
            d.text((W - 220, 36), f"{app}  tabs={len(tabs)}", fill=(60, 60, 66), font=f20)
            # Address bar.
            d.rectangle((0, ADDRESS_BAR_Y, W, ADDRESS_BAR_Y + ADDRESS_BAR_H), fill=(244, 244, 246))
            d.rounded_rectangle((120, ADDRESS_BAR_Y + 6, W - 24, ADDRESS_BAR_Y + ADDRESS_BAR_H - 6), radius=8,
                                outline=(90, 130, 190) if tab.address_focus else (200, 202, 208), width=2,
                                fill=(255, 255, 255))
            shown = (tab.address_buf + ("|" if tab.address_focus else "")) if tab.address_focus else (tab.url or "Search or enter address")
            d.text((136, ADDRESS_BAR_Y + 11), shown[:110], fill=(30, 30, 36), font=f22)
            d.text((24, ADDRESS_BAR_Y + 11), app[:10], fill=(70, 70, 76), font=f20)
            # Page.
            page = tab.page()
            if page == "youtube":
                d.rectangle((20, 108, W - 20, DOCK_TOP - 12), fill=(255, 250, 250))
                d.text((32, 114), "YouTube", fill=(200, 25, 25), font=f30)
                self._draw_search_box(d, SEARCH_BOX, tab.search_buf or tab.search_query or "Search", tab.search_focus, "Search YouTube")
                if tab.results:
                    self._draw_results(d, tab.results, tab.playing)
                else:
                    d.text((40, 210), "Home feed: recommended videos", fill=(90, 90, 96), font=f22)
                if tab.playing:
                    d.text((40, 640), f"Now playing: {tab.playing}", fill=(20, 120, 40), font=f26)
                elif tab.search_query:
                    d.text((40, 640), f"Search results for: {tab.search_query}", fill=(70, 70, 76), font=f22)
                d.text((W - 180, 114), f"scroll y={tab.scroll_y}", fill=(120, 120, 126), font=_FONTS[16])
            elif page == "google":
                d.text((32, 112), "Google", fill=(60, 100, 220), font=f30)
                self._draw_search_box(d, SEARCH_BOX, tab.search_buf or tab.search_query or "Search", tab.search_focus, "Search Google")
                if tab.results:
                    self._draw_results(d, tab.results, tab.playing)
                else:
                    d.text((40, 220), "Google homepage", fill=(90, 90, 96), font=f22)
                if tab.search_query:
                    d.text((40, 640), f"Results for: {tab.search_query}", fill=(70, 70, 76), font=f22)
                d.text((W - 180, 112), f"scroll y={tab.scroll_y}", fill=(120, 120, 126), font=_FONTS[16])
            elif page == "gmail":
                d.text((32, 116), "Gmail  —  Inbox", fill=(200, 40, 40), font=f30)
                d.text((40, 190), "Primary   Promotions   Social", fill=(80, 80, 86), font=f22)
                d.text((40, 250), "Inbox messages appear here.", fill=(90, 90, 96), font=f22)
                d.text((W - 180, 116), f"scroll y={tab.scroll_y}", fill=(120, 120, 126), font=_FONTS[16])
            elif page == "newtab":
                d.text((40, 180), "New Tab", fill=(60, 60, 66), font=f30)
                d.text((40, 240), "Type a site address or search in the address bar.", fill=(90, 90, 96), font=f22)
            else:
                d.text((32, 116), tab.title or "Web page", fill=(40, 40, 46), font=f30)
                for i in range(10):
                    y = 180 + i * 46 - (tab.scroll_y % 46)
                    if 160 <= y <= DOCK_TOP - 40:
                        d.text((44, y), f"Page content line {i + 1}  (scroll y={tab.scroll_y})", fill=(70, 70, 76), font=f22)
                d.text((W - 180, 116), f"scroll y={tab.scroll_y}", fill=(120, 120, 126), font=_FONTS[16])
            return
        if app == "Music":
            m = self.music
            d.rectangle((0, 28, W, 72), fill=(250, 240, 244))
            d.text((24, 36), "Apple Music  —  Music", fill=(200, 30, 60), font=f26)
            bx, by, bw, bh = MUSIC_SEARCH_BOX
            d.rounded_rectangle((bx, by, bx + bw, by + bh), radius=8,
                                outline=(90, 130, 190) if m.search_focus else (190, 190, 196), width=2,
                                fill=(255, 255, 255))
            label = (m.search_buf + ("|" if m.search_focus else "")) if m.search_focus else (m.search_query or "Search Apple Music")
            d.text((bx + 12, by + 10), label[:48], fill=(40, 40, 46), font=f22)
            if m.results:
                for i, title in enumerate(m.results[:6]):
                    cy = RESULT_Y0 + i * RESULT_H
                    d.rounded_rectangle((20, cy, W - 20, cy + RESULT_H - 8), radius=8, fill=(248, 244, 246),
                                        outline=(210, 200, 206))
                    d.text((MUSIC_RESULT_X - 180, cy + 16), f"{i + 1}. {title}", fill=(40, 40, 46), font=f22)
            elif m.search_query:
                d.text((40, 210), f"No results for {m.search_query}", fill=(90, 90, 96), font=f22)
            else:
                d.text((40, 210), "Apple Music home: playlists, artists, songs", fill=(90, 90, 96), font=f22)
            if m.playing:
                d.text((40, 640), f"Now playing: {m.playing}", fill=(20, 120, 40), font=f26)
            elif m.paused:
                d.text((40, 640), f"Paused: {m.paused}", fill=(120, 100, 20), font=f26)
            else:
                d.text((40, 640), "Nothing playing", fill=(90, 90, 96), font=f22)
            return
        if app == "Notes":
            d.rectangle((0, 28, W, 72), fill=(252, 248, 224))
            d.text((24, 36), "Notes", fill=(170, 130, 10), font=f26)
            d.rectangle((0, 72, 260, DOCK_TOP - 2), fill=(250, 248, 240))
            d.text((16, 90), "All iCloud", fill=(60, 60, 66), font=f22)
            d.text((16, 130), "• Note 1", fill=(60, 60, 66), font=f22)
            d.text((280, 96), self.notes_doc or "(empty note)", fill=(30, 30, 36), font=f22)
            return
        if app == "TextEdit":
            d.text((24, 36), "TextEdit", fill=(50, 50, 56), font=f26)
            d.rectangle((20, 80, W - 20, DOCK_TOP - 20), fill=(255, 255, 252), outline=(200, 200, 204))
            d.text((40, 100), self.textedit_doc or "(empty document)", fill=(30, 30, 36), font=f22)
            return
        if app == "Mail":
            d.text((24, 36), "Mail  —  Inbox", fill=(50, 110, 210), font=f26)
            d.text((40, 120), "Subject: Draft", fill=(50, 50, 56), font=f22)
            d.text((40, 170), self.draft_body or "(no draft)", fill=(30, 30, 36), font=f22)
            return
        if app == "Terminal":
            d.rectangle((0, 28, W, DOCK_TOP - 2), fill=(24, 24, 28))
            d.text((24, 48), "Terminal", fill=(200, 200, 206), font=f22)
            d.text((24, 110), "$ " + self.terminal_line, fill=(220, 220, 160), font=f22)
            return
        if app == "Finder":
            d.text((24, 36), "Finder", fill=(40, 110, 220), font=f26)
            d.text((40, 110), f"Files: Desktop, Documents, Downloads  ({self.finder_window or 'Home'})", fill=(40, 40, 46), font=f22)
            return
        d.text((24, 36), app, fill=(40, 40, 46), font=f26)
        d.text((40, 110), f"{app} window", fill=(80, 80, 86), font=f22)

    def _draw_search_box(self, d: ImageDraw.ImageDraw, box: tuple[int, int, int, int], text: str, focused: bool, placeholder: str) -> None:
        x, y, w, h = box
        d.rounded_rectangle((x, y, x + w, y + h), radius=10,
                            outline=(70, 110, 200) if focused else (200, 202, 208), width=2,
                            fill=(255, 255, 255))
        shown = (text if text else placeholder)
        if focused and not shown.endswith("|"):
            shown += "|"
        d.text((x + 14, y + 10), shown[:58], fill=(35, 35, 40), font=_FONTS[22])

    def _draw_results(self, d: ImageDraw.ImageDraw, results: list[str], playing: str) -> None:
        for i, title in enumerate(results[:6]):
            cy = RESULT_Y0 + i * RESULT_H
            d.rounded_rectangle((20, cy, W - 20, cy + RESULT_H - 8), radius=8,
                                fill=(245, 250, 246) if title == playing else (250, 250, 252),
                                outline=(120, 180, 130) if title == playing else (215, 217, 222), width=2)
            d.text((60, cy + 16), f"{i + 1}. {title}", fill=(40, 40, 46), font=_FONTS[22])


def snapshot(mac: HeadlessMac) -> dict:
    """A JSON-safe summary of the visible and hidden state for evidence/checks."""
    tabs = {}
    for app, lst in mac.tabs.items():
        if lst:
            tabs[app] = [
                dict(url=t.url, title=t.title, scroll_y=t.scroll_y, search_query=t.search_query,
                     playing=t.playing, zoom=t.zoom, reloads=t.reloads)
                for t in lst
            ]
    return dict(
        front=mac.front,
        mode=mac.mode,
        running=sorted(mac.running),
        key_target=mac.key_target,
        opens=list(mac.opens),
        dock_clicks=list(mac.dock_clicks),
        tabs=tabs,
        music=dict(search_query=mac.music.search_query, results=list(mac.music.results),
                  playing=mac.music.playing, paused=mac.music.paused),
        notes=mac.notes_doc,
        textedit=mac.textedit_doc,
        mail_sent=mac.mail_sent,
        draft_body=mac.draft_body,
        typed=list(mac.typed),
        unfocused_typed=list(mac.unfocused_typed),
        pressed=list(mac.pressed),
        clicks=list(mac.clicks),
        scrolls=list(mac.scrolls),
        searches=list(mac.searches),
        navigations=list(mac.navigations),
        refused=list(mac.refused),
        screenshots=list(mac.screenshots),
        finder_window=mac.finder_window,
        lines=list(mac.lines),
    )
