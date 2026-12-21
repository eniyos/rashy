"""Instant commands: a small English grammar matched before any model call.

    open <app, folder or site> -> open "<name or URL>"
    open <site> in|with|using|on <browser> -> open "<URL>" in <browser>
    go to|navigate to|take me to <site or address> [in <browser>]
                               -> open "<URL>" [in <browser>]
    search google|the web for X | google X | search <site> for X [in <browser>]
                               -> open "<search URL>" [in <browser>]
                                  (sites: google, youtube, amazon, reddit, github, wikipedia)
    play <query> on youtube [in <browser>]
                               -> open "https://www.youtube.com/results?search_query=..." [in <browser>]
    open <user>'s tweet <id>   -> open "https://x.com/<user>/status/<id>"
    open <user>'s <site> profile | open <site> profile <user>
                               -> open "https://<site>/<user>" (x, github, instagram, reddit, linkedin, youtube)
    open youtube video <id> [at <time>] | open <youtube watch link> at <time>
                               -> open "https://www.youtube.com/watch?v=<id>[&t=<seconds>s]"
    whatsapp|message <number> on whatsapp [saying <text>] | whatsapp <number>: <text> [macOS/any]
                               -> open "https://wa.me/<digits>[?text=<encoded>]" (draft composer, never sends)
    email|mail <addr> [subject <s>] [body <b>] | compose an email to <addr> ...
                               -> open "mailto:<addr>[?subject=...&body=...]" (draft only, never sends)
    telegram <username> (macOS) -> open "tg://resolve?domain=<username>"
    imessage <phone|email> (macOS) -> open "imessage://<address>"
    sms <number> (macOS)       -> open "sms:+<digits>"
    media play|pause|playpause|next|previous (macOS)
                               -> media <action> (system media keys)
    scroll up|down [N]         -> scroll X Y 0 DY   (N notches of 3 lines, default 3)
    scroll down a [full] page | page down | scroll up 2 pages | half a page
                               -> scroll X Y 0 DY   (a page is 85% of the frame height)
    scroll to top|bottom | go to top|bottom (browsers only)
                               -> press cmd+up | cmd+down (ctrl+home/end off macOS)
    next tab | previous tab    -> press control+tab | press control+shift+tab
    zoom in | zoom out         -> press cmd+= | press cmd+-   (ctrl on Windows and Linux)
    find | open the find bar | go back | go forward | reload [the|this] page | new tab
    close tab | reopen closed tab | undo
    (and Spanish: buscar en esta página, atrás, adelante, recargar, nueva pestaña,
     cerrar pestaña, reabrir pestaña, deshacer)
                               -> press cmd+f | cmd+[ | cmd+] | cmd+r | cmd+t | cmd+w | cmd+shift+t | cmd+z
                                  (ctrl+f, alt+left, alt+right, ctrl+r, ctrl+t, ctrl+w, ctrl+shift+t, ctrl+z off macOS)
                                  all but undo only in a known browser (is_browser); cmd+w still asks
                                  the safety gate's close confirmation
    press <key chord>          -> press <chord>
    take a screenshot | screenshot | screenshot this
    take a screenshot of the screen (whole-screen variants only)
                               -> press cmd+shift+3 (macOS; refused in Background)
    copy | paste | cut | select all | undo | redo -> press cmd+c | cmd+v | cmd+x | cmd+a | cmd+z | cmd+shift+z
                                  (ctrl off macOS)
    volume up | turn the volume down | mute | unmute -> press volumeup | volumedown | mute
    close tab | close this tab -> press cmd+w (browser only; still confirmed by the safety gate)
    search for X | google X | look up X -> open "https://www.google.com/search?q=X"
    search <site> for X | open <site> and search for X
                               -> open the site's search URL for X (Google, YouTube, YouTube Music, ...)
    play X on YouTube [Music]  -> open the site's search results for X (+ a short say: pick a result)
    open YouTube and search|play X -> open the YouTube results URL for X
    switch to <app>            -> open "<App>" (Drive mode only: Background open never activates an app)
    click | double click | right click   -> at the pointer
    type <text>                -> type "<text>"
    type: <text> | type what I say|exactly|verbatim|this|the following: <text>
    (write what I say: ... too) -> type "<text>" verbatim (no sentence-end stripping)
    wait 2 seconds | wait a second | wait 500 ms -> wait MS (up to 10 s)
    again | a little more      -> within 15 s of a scroll: the same scroll
                                  (a little more: half of it)
    another page | one more page -> the same scroll again within 15 s, else one page down

Leading wake words and politeness ("Hey Rashy, ...", "Hey Siri ...", "please",
"can you ..."), dictation sentence punctuation, spoken site spellings
("you tube"), common app aliases ("open Apple Music", "open chrome" on macOS)
and "open X from the dock" are understood. Whole-screen screenshot requests,
web searches ("search for X", "google X", "search YouTube for X",
"open YouTube in Brave and search for X"), "play X on YouTube" (opens the
results page and says to pick a result), clipboard/editing keys, volume/mute
keys and closing a tab are understood; ambiguous playback ("play Tamil songs",
"open Spotify and play X"), genuinely multi-step requests ("open YouTube,
search for Tamil songs and play the first result", "take a screenshot and
open it"), window/region screenshots, "switch to <app>" outside Drive, and
unknown names stay with the model.

A match becomes ordinary command lines. The session runs them through the
safety gate and its mode (dry-run, background, drive) exactly like lines a
model wrote. Anything else, including a phrase that only looks like one of
these ("open the settings and turn on dark mode", "type a reply to Anna"),
returns None and goes to the model as before. No model, network or key is
needed for a match.
"""

from __future__ import annotations

import math
import re
import unicodedata
from dataclasses import dataclass
from urllib.parse import quote as _urlquote, quote_plus

from .act.keys import parse_combo
from .platforms import resolve_platform
from .commands import MAX_TYPE_CHARS, MAX_WAIT_MS, quote
from .commands import MAX_OPEN_CHARS as MAX_LINK_CHARS
from .open_links import (
    MAX_SEARCH_QUERY,
    SEARCH_HEADS,
    SITES,
    browser_link_error,
    browser_name,
    instant_link,
    link_error,
    search_site,
    search_url,
    site_url,
)

REPEAT_WINDOW_S = 15.0
NOTCH_PX = 120  # one scroll notch: 3 lines of 40 px in screenshot space
DEFAULT_NOTCHES = 3
MAX_NOTCHES = 30
MAX_OPEN_CHARS = 60
PAGE_FRACTION = 0.85  # a page: this much of the frame height, so a little context stays
MAX_PAGES = 10
MEDIA_ACTIONS = ("play", "pause", "playpause", "next", "previous")

# Words that make a phrase a task for the model rather than an instant command.
_TASKY = re.compile(
    r"\b(and|then|in|into|on|onto|to|with|using|via|through|for|from|at|about|after|before|until|so|that|which|if)\b"
    r"|[,;:!?]",
    re.I,
)
_ARTICLE = re.compile(r"^(a|an|the|my|some|this|that|new)\b", re.I)
_OPEN_NAME = re.compile(r"^[\w .'&+~/-]+$")
# Wake words as dictation writes them ("Hey Rashy", "Hey Rashi", "Hey Siri"),
# politeness ("please", "can you ...") and spoken fillers before a command.
_POLITE = re.compile(
    r"^(?:"
    r"(?:please|pls|plz|kindly)[\s,!.…:-]+"
    r"|(?:can|could|would|will)\s+(?:you|u)(?:\s+(?:please|pls))?[\s,!.…:-]+"
    r"|(?:hey|hi|hello|ok|okay|yo)[\s,!.…:-]+(?:rashy|rashi|rushy|siri)[\s,!.…:-]+"
    r"|(?:he|she)[\s,!.…:-]+(?:rashy|rashi|rushy)[\s,!.…:-]+"
    r"|(?:rashy|rashi|rushy|siri)[\s,!.…:-]+"
    r"|(?:um+|uh+|hmm+|er+|ah+|ok|okay|so|now|just)[\s,!.…:-]+"
    r")+",
    re.I,
)
# Trailing politeness. (?<!\S) keeps this linear on long runs of spaces; it
# leaves one trailing comma rule as before ("scroll down,, please" stays a
# task, "scroll down, please" is the scroll).
_PLEASE_SUFFIX = re.compile(r"(?<!\S)(?:please|pls|plz)[.!?,…]*$", re.I)
# Explicit verbatim typing: the body after the separator is kept character
# for character (punctuation, capitals, curly apostrophes, non-English
# scripts), with no task-word, article or politeness rewriting.
_TYPE_VERBATIM = re.compile(
    r"^(?:type|write)\s+(?:exactly|verbatim|this|that|the\s+following(?:\s+text)?|"
    r"what\s+i\s+(?:say|said|wrote|typed|type))(?:\s*[:,]\s*|\s+)(.+)$",
    re.I | re.S,
)
_TYPE_COLON = re.compile(r"^type\s*:\s*(.+)$", re.I | re.S)
_OPEN_IN = re.compile(r"(?<!\s)\s+(?:in|with|using|on)\s+", re.I)
_OPEN = re.compile(r"open\s+(.+)", re.I)
_VERB = re.compile(r"^(\S+)(?:\s+(.*))?$", re.S)
_GO_TO = re.compile(r"^(?:go\s+to|navigate\s+to|take\s+me\s+to)\s+(.+)$", re.I)
_DOCK_FROM = re.compile(r"(?<!\S)from\s+(?:(?:the|my)\s+)?dock$", re.I)
_LEAD_THE_MY = re.compile(r"^(?:the|my)\s+", re.I)
_FOLDER_END = re.compile(r"(?:^|\s)folder$", re.I)
_APP_END = re.compile(r"(?:^|\s)(?:app|application)$", re.I)
_BROWSER_END = re.compile(r"(?:^|\s)browser$", re.I)
_PRESS_THE = re.compile(r"^(the\s+)", re.I)
_PRESS_KEYS = re.compile(r"\s(key|keys)$", re.I)
_PLAY_PREFIX = re.compile(r"^play\s+", re.I)
_NON_SPACE = re.compile(r"[^\S ]")
_EXE_SUFFIX = re.compile(r"\.exe$")
_NUM = {
    "a": 1,
    "an": 1,
    "one": 1,
    "1": 1,
    "two": 2,
    "2": 2,
    "three": 3,
    "3": 3,
    "four": 4,
    "4": 4,
    "five": 5,
    "5": 5,
    "six": 6,
    "6": 6,
    "seven": 7,
    "7": 7,
    "eight": 8,
    "8": 8,
    "nine": 9,
    "9": 9,
    "ten": 10,
    "10": 10,
}
_NUMBER = r"(?:\d{1,3}|one|two|three|four|five|six|seven|eight|nine|ten|an|a)"
_SCROLL = re.compile(
    r"^scroll\s+(up|down)(?:\s+(?:by\s+)?(" + _NUMBER + r")(?:\s+(?:times?|notches?|steps?|lines?|clicks?))?"
    r"|\s+(?:by\s+)?(a\s+(?:little\s+)?bit|a\s+little|a\s+lot|more))?$",
    re.I,
)
_PAGE_SCROLL = re.compile(
    r"^(?:scroll|go|move)\s+(up|down)\s+(?:by\s+)?"
    r"(?:(half)\s+(?:a\s+|of\s+a\s+)?|(a|an|one|two|three|four|five|six|seven|eight|nine|ten|\d{1,2})"
    r"\s+(?:full\s+|whole\s+|entire\s+)?)(?:page|screen)s?$",
    re.I,
)
_PAGE_KEY = re.compile(r"^page\s+(up|down)$", re.I)
_ANOTHER_PAGE = re.compile(r"^(?:another|one\s+more|next)\s+(?:full\s+)?(?:page|screen)$|^another(?:\s+one)?$", re.I)
_TAB = re.compile(r"^(?:(?:go|switch)\s+to\s+)?(?:the\s+)?(next|previous|prev)\s+tab$", re.I)
_ZOOM = re.compile(r"^zoom\s+(in|out)$", re.I)
_CLICK = re.compile(r"^(?:(double|right)[\s-]+)?click(?:\s+on)?(?:\s+(?:here|there|it|that|this))?$", re.I)
_WAIT = re.compile(
    r"^wait(?:\s+for)?\s+(?:"
    r"(half\s+a\s+(?:second|sec))"
    r"|((?:a|an|one)\s+(?:second|sec|moment|bit))"
    r"|(\d{1,5}|one|two|three|four|five|six|seven|eight|nine|ten)\s*"
    r"(milliseconds?|msecs?|ms|seconds?|secs?|s)"
    r")$",
    re.I,
)
# macOS app names the client resolves by exact bundle identity, mapped from
# how people say them. "Music" and "home" are also folder names in the client
# (folder lookup wins), so they open as explicit .app names; "home" only when
# the user said "Home app".
_MAC_APP_ALIASES = {
    "chrome": "Google Chrome",
    "google chrome": "Google Chrome",
    "chrome canary": "Google Chrome Canary",
    "google chrome canary": "Google Chrome Canary",
    "brave": "Brave Browser",
    "brave browser": "Brave Browser",
    "edge": "Microsoft Edge",
    "microsoft edge": "Microsoft Edge",
    "word": "Microsoft Word",
    "microsoft word": "Microsoft Word",
    "excel": "Microsoft Excel",
    "microsoft excel": "Microsoft Excel",
    "powerpoint": "Microsoft PowerPoint",
    "power point": "Microsoft PowerPoint",
    "microsoft powerpoint": "Microsoft PowerPoint",
    "outlook": "Microsoft Outlook",
    "microsoft outlook": "Microsoft Outlook",
    "onenote": "Microsoft OneNote",
    "one note": "Microsoft OneNote",
    "microsoft onenote": "Microsoft OneNote",
    "teams": "Microsoft Teams",
    "microsoft teams": "Microsoft Teams",
    "vs code": "Visual Studio Code",
    "vscode": "Visual Studio Code",
    "visual studio code": "Visual Studio Code",
    "anti gravity": "Antigravity",
    "antigravity": "Antigravity",
    "apple music": "Music.app",
    "music": "Music.app",
    "apple tv": "TV.app",
    "tv": "TV.app",
    "apple maps": "Maps.app",
    "maps": "Maps.app",
    "apple calendar": "Calendar",
    "calendar": "Calendar",
    "apple notes": "Notes",
    "apple reminders": "Reminders",
    "apple photos": "Photos",
    "apple mail": "Mail",
    "imessage": "Messages",
    "settings": "System Settings",
    "system settings": "System Settings",
    "system preferences": "System Settings",
    "email": "Mail",
    "e mail": "Mail",
    "files": "Finder",
    "file manager": "Finder",
    "zoom": "zoom.us",
    "whatsapp": "WhatsApp",
    "what's app": "WhatsApp",
    "whats app": "WhatsApp",
    "home": "Home.app",
}
_ALIAS_PREFIXES = tuple(sorted((k for k in _MAC_APP_ALIASES if " " in k), key=len, reverse=True))
# First words of curated sites: "open youtube tamil songs" asks for content,
# not an app named "youtube tamil songs", so the planner takes it.
_SITE_HEADS = frozenset({name.split()[0] for name in SITES} | {"calendar", "maps"})
# First words of the web recipes and the messaging/email rungs: a phrase that
# cannot start one skips those matchers in the instant lane.
_WEB_HEADS = SEARCH_HEADS | {"open", "search", "google", "look", "play"}
_COMPOSE_HEADS = frozenset(
    "send whatsapp message email mail compose write draft telegram open imessage i sms text".split()
)
# Common app shortcuts, English and Spanish, by exact phrasing only: anything
# longer ("find Jev on this page", "go back to the inbox") goes to the model.
# Each is one key chord, so nothing is typed and no text field is involved.
_SHORTCUT_PHRASES = {
    "find": (
        r"find|find\s+(?:on|in)\s+(?:this\s+|the\s+)?page|(?:open|show)\s+(?:the\s+)?find(?:\s+bar)?"
        r"|search\s+(?:on\s+)?(?:this|the)\s+page"
        r"|abr[ea]\s+(?:la\s+)?barra\s+de\s+b[uú]squeda|buscar\s+en\s+(?:la|esta)\s+p[aá]gina"
    ),
    "back": r"(?:go\s+)?back|go\s+back\s+a\s+page|(?:ir\s+)?atr[aá]s|vuelve\s+atr[aá]s|volver(?:\s+atr[aá]s)?|regresar",
    "forward": r"go\s+forward|(?:ir\s+)?adelante|avanzar",  # a bare "forward" could mean an email
    "reload": (
        r"(?:reload|refresh)(?:\s+(?:(?:the|this)\s+)?page)?"
        r"|(?:recarga|recargar|actualiza|actualizar)(?:\s+(?:la|esta)\s+p[aá]gina)?"
    ),
    "new_tab": r"(?:open\s+)?(?:a\s+)?new\s+tab|(?:abr[ea]\s+)?(?:una\s+)?nueva\s+pesta[nñ]a",
    "reopen_tab": (
        r"reopen(?:\s+(?:the|a|that))?(?:\s+last)?\s+(?:closed\s+)?tab"
        r"|restore(?:\s+(?:the|that))?(?:\s+last)?\s+(?:closed\s+)?tab"
        r"|reabr(?:e|ir)(?:\s+(?:la\s+)?)?pesta[nñ]a(?:\s+cerrada)?"
    ),
    "page_top": (
        r"(?:scroll|jump|go)\s+(?:back\s+)?(?:all\s+the\s+way\s+)?(?:up\s+)?to\s+(?:the\s+)?top"
        r"(?:\s+of\s+(?:the\s+|this\s+)?(?:page|screen))?"
        r"|(?:scroll|go)\s+all\s+the\s+way\s+up"
        r"|(?:the\s+)?top\s+of\s+(?:the\s+|this\s+)?(?:page|screen)"
    ),
    "page_bottom": (
        r"(?:scroll|jump|go)\s+(?:back\s+)?(?:all\s+the\s+way\s+)?(?:down\s+)?to\s+(?:the\s+)?bottom"
        r"(?:\s+of\s+(?:the\s+|this\s+)?(?:page|screen))?"
        r"|(?:scroll|go)\s+all\s+the\s+way\s+down"
        r"|(?:the\s+)?bottom\s+of\s+(?:the\s+|this\s+)?(?:page|screen)"
    ),
    "undo": r"undo(?:\s+(?:that|it|this))?|deshac(?:er|e)(?:\s+eso)?",
    "redo": r"redo(?:\s+(?:that|it|this))?",
    "copy": r"copy(?:\s+(?:that|this|it|the\s+(?:selection|selected\s+text)|selected\s+text))?",
    "paste": r"paste(?:\s+(?:that|this|it|here|it\s+here))?",
    "cut": r"cut(?:\s+(?:that|this|it|the\s+(?:selection|selected\s+text)|selected\s+text))?",
    "select_all": r"select\s+(?:all|all\s+(?:the\s+)?text|everything)",
    "volume_up": (
        r"volume\s+up|turn\s+(?:the\s+)?volume\s+up|turn\s+up\s+(?:the\s+)?volume"
        r"|(?:increase|raise|bump(?:\s+up)?)\s+(?:the\s+)?volume|louder"
    ),
    "volume_down": (
        r"volume\s+down|turn\s+(?:the\s+)?volume\s+down|turn\s+down\s+(?:the\s+)?volume"
        r"|(?:decrease|lower|reduce|drop)\s+(?:the\s+)?volume|quieter"
    ),
    "mute": (r"(?:un)?mute(?:\s+(?:the\s+)?(?:sound|audio|volume|music))?"),
    "close_tab": (
        r"close\s+(?:(?:this|the|that|current|active)\s+){0,2}tab"
        r"|cierr[ae]\s+(?:(?:esta|la)\s+)?pesta[nñ]a|cerrar\s+(?:(?:la|esta)\s+)?pesta[nñ]a"
    ),
}
_SHORTCUT = re.compile("^(?:" + "|".join(f"(?P<{name}>{rx})" for name, rx in _SHORTCUT_PHRASES.items()) + ")$", re.I)
# Whole-screen screenshot requests: the same macOS chord the planner writes
# (`press cmd+shift+3`). Only exact single-step requests for the whole screen
# match; "take a screenshot of this window" (a different target), a region, a
# timer, or anything with a second step ("... and ...") stays with the model.
_SCREEN_CAPTURE = r"screen\s*shot"
_SCREEN_TARGET = r"(?:(?:the|my|this|your)\s+)?(?:(?:whole|entire|full)\s+)?(?:screen|display)"
_SCREENSHOT = re.compile(
    r"^(?:"
    rf"(?:take|grab|capture|get|make|do)\s+(?:(?:me|us)\s+)?(?:a\s+|an\s+)?{_SCREEN_CAPTURE}(?:\s+of\s+{_SCREEN_TARGET})?"
    rf"|{_SCREEN_CAPTURE}(?:\s+(?:this|it|that))?"
    rf"|{_SCREEN_CAPTURE}\s+(?:of\s+)?{_SCREEN_TARGET}"
    rf"|capture\s+{_SCREEN_TARGET}"
    r")(?:\s+(?:now|right\s+now))?$",
    re.I,
)
SCREENSHOT_KEYS = ("cmd", "shift", "3")
# These keys mean something else outside a browser: cmd+r is Run in Xcode and
# Reply in Mail, cmd+[ outdents in code editors, cmd+t opens the Fonts panel
# in Mail, cmd+f finds in the source, not on a page, cmd+w closes a window or
# document in most other apps. They run locally only when the app input goes
# to is a known browser; anywhere else (or when the brain does not know the
# app) the phrase goes to the model. Undo, copy/paste and volume are global.
BROWSER_ONLY = frozenset(
    {"find", "back", "forward", "reload", "new_tab", "close_tab", "reopen_tab", "page_top", "page_bottom"}
)
# Browser app names as the clients report them (macOS localizedName, the
# Windows and Linux target's name), lowercased, without ".exe".
_BROWSER_NAMES = frozenset(
    {
        "chrome",
        "msedge",
        "edge",
        "arc",
        "orion",
        "zen",
        "zen browser",
        "duckduckgo",
        "duckduckgo browser",
        "librewolf",
        "tor browser",
        "mullvad browser",
        "waterfox",
        "floorp",
        "vivaldi",
        "sigmaos",
        "dia",
        "comet",
        "thorium",
        "yandex",
        "whale",
        "naver whale",
        "epiphany",
        "gnome web",
        "konqueror",
    }
)
# Families with channels and editions: "Google Chrome Canary", "Firefox
# Developer Edition", "Safari Technology Preview", "Microsoft Edge Beta".
_BROWSER_FAMILY = re.compile(
    r"^(?:google\s+chrome|chromium|microsoft\s+edge|mozilla\s+firefox|firefox|safari|brave(?:\s+browser)?|opera)"
    r"(?:\s.*)?$"
)


def is_browser(app: str | None) -> bool:
    """True when `app` (a reported or target app name) is a known web browser."""
    if not isinstance(app, str):
        return False
    name = _EXE_SUFFIX.sub("", app.strip().lower()).strip()
    return name in _BROWSER_NAMES or bool(_BROWSER_FAMILY.match(name))


def _shortcut_keys(name: str, mac: bool) -> tuple[str, ...]:
    if name == "back":
        return ("cmd", "[") if mac else ("alt", "left")
    if name == "forward":
        return ("cmd", "]") if mac else ("alt", "right")
    if name == "page_top":
        return ("cmd", "up") if mac else ("control", "home")
    if name == "page_bottom":
        return ("cmd", "down") if mac else ("control", "end")
    if name == "volume_up":
        return ("volumeup",)
    if name == "volume_down":
        return ("volumedown",)
    if name == "mute":
        return ("mute",)
    mod = "cmd" if mac else "control"
    if name == "redo":
        return (mod, "shift", "z")
    if name == "reopen_tab":
        return ("cmd", "shift", "t") if mac else ("control", "shift", "t")
    if name == "close_tab":
        return ("cmd", "w") if mac else ("control", "w")
    key = {
        "find": "f",
        "reload": "r",
        "new_tab": "t",
        "undo": "z",
        "copy": "c",
        "paste": "v",
        "cut": "x",
        "select_all": "a",
    }[name]
    return (mod, key)


# macOS apps "switch to <app>" may open in Drive mode: curated built-ins and
# file names. Aliases in _MAC_APP_ALIASES apply first. Unknown names ("switch
# to dark mode") go to the planner instead of being opened as an app.
_MAC_SWITCH_APPS = {
    "safari": "Safari",
    "finder": "Finder",
    "notes": "Notes",
    "messages": "Messages",
    "mail": "Mail",
    "calendar": "Calendar",
    "music": "Music.app",
    "photos": "Photos",
    "textedit": "TextEdit",
    "terminal": "Terminal",
    "calculator": "Calculator",
    "reminders": "Reminders",
    "maps": "Maps.app",
    "facetime": "FaceTime",
    "contacts": "Contacts",
    "preview": "Preview",
    "system settings": "System Settings",
    "app store": "App Store",
    "books": "Books",
    "podcasts": "Podcasts",
    "tv": "TV.app",
    "activity monitor": "Activity Monitor",
    "console": "Console",
    "keynote": "Keynote",
    "pages": "Pages",
    "numbers": "Numbers",
    "freeform": "Freeform",
    "shortcuts": "Shortcuts",
    "dictionary": "Dictionary",
    "font book": "Font Book",
    "home": "Home.app",
    "stocks": "Stocks",
    "weather": "Weather",
    "clock": "Clock",
    "voice memos": "Voice Memos",
    "xcode": "Xcode",
    "slack": "Slack",
    "discord": "Discord",
    "spotify": "Spotify",
    "telegram": "Telegram",
    "whatsapp": "WhatsApp",
    "visual studio code": "Visual Studio Code",
    "zoom": "zoom.us",
}
_SWITCH_TO = re.compile(r"^switch\s+to\s+(?:the\s+|my\s+)?(.+)$", re.I)
_PLAY_ON = re.compile(r"^play\s+(.+?)\s+on\s+((?:you\s?tube|youtube)(?:\s+music)?)$", re.I)
_OPEN_AND = re.compile(
    r"^open\s+(?P<site>.+?)(?:\s+in\s+(?P<browser>.+?))?\s+and\s+"
    r"(?P<action>search(?:\s+for)?|look\s+up|find|play)\s+(?P<query>.+)$",
    re.I,
)
_SEARCH_FOR = re.compile(r"^search\s+(?:the\s+(?:web|internet)\s+|online\s+|web\s+|internet\s+)?for\s+(.+)$", re.I)
_SEARCH_SITE_FOR = re.compile(r"^search\s+(?:on\s+|in\s+)?(.+?)\s+for\s+(.+)$", re.I)
_SITE_SEARCH_FOR = re.compile(r"^(.+?)\s+search\s+for\s+(.+)$", re.I)
_GOOGLE_FOR = re.compile(r"^google\s+(?:search\s+)?for\s+(.+)$", re.I)
_GOOGLE = re.compile(r"^google\s+(.+)$", re.I)
_LOOK_UP = re.compile(r"^look\s+up\s+(.+)$", re.I)
_BROWSER_PHRASE = re.compile(r"^(?:the|a|my)?\s*browser$", re.I)
_QUOTE = re.compile(r"[\"'“”‘’«»\\]")
_SHORTCUT_QUOTE = re.compile(r"[\"'“”‘«»]")
# Words that make a query look like a truncated or multi-step request rather
# than something to search for. Those go to the planner.
_DANGLING_END = frozenset("a an and at by for from in into of on onto or the then this to with about that it".split())
_ANOTHER_STEP = re.compile(
    r"\b(?:and|then)\s+(?:open|play|click|press|type|search|send|delete|buy|pay|go|show|tell|write|"
    r"select|copy|paste|scroll|wait|take|close|quit|save|call|email|message|put|start|stop|turn|set|"
    r"add|remove|find|look|pick|choose)\b",
    re.I,
)
_PICK_A_TARGET = re.compile(
    r"\b(?:first|top|second|third|next|last|number\s+one|the)\s+(?:result|results|video|videos|song|songs|one|option)\b"
    r"|\bresults?\b",
    re.I,
)


def _switch_target(request: str, mac: bool) -> str | None:
    if not mac:
        return None
    m = _SWITCH_TO.match(request.strip())
    if not m:
        return None
    name = re.sub(r"\s+(?:app|application)$", "", m.group(1).strip(), flags=re.I)
    if not name or len(name) > MAX_OPEN_CHARS or not _OPEN_NAME.match(name) or _TASKY.search(name):
        return None
    if alias := _app_alias(name, mac, explicit_app=False):
        return alias
    return _MAC_SWITCH_APPS.get(" ".join(name.lower().split()))


def _clean_query(text: str, *, targeted: bool = False) -> str | None:
    q = " ".join(text.split()).strip(" ,")
    if not q or len(q) > MAX_SEARCH_QUERY or not q.isprintable():
        return None
    if _QUOTE.search(q) or not any(c.isalnum() for c in q):
        return None
    if q.split()[-1].lower() in _DANGLING_END or _ANOTHER_STEP.search(q):
        return None
    if targeted and _PICK_A_TARGET.search(q):
        return None
    return q


def _split_browser(text: str) -> tuple[str, str | None]:
    """Split a trailing " in|with|using|on <browser>" off `text`; any other suffix stays in it."""
    for m in reversed(list(_OPEN_IN.finditer(text))):
        head = text[: m.start()].strip()
        tail = text[m.end() :].strip()
        if not head:
            continue
        clean = tail.rstrip(" .!?,")
        if _BROWSER_PHRASE.match(clean):
            return head, None
        browser = browser_name(_quoted(clean) or clean)
        if browser:
            return head, browser
    return text.strip(), None


def _split_search_site(text: str) -> tuple[str, str | None]:
    low = text.lower()
    idx = low.rfind(" on ")
    if idx <= 0:
        return text.strip(), None
    head, tail = text[:idx].strip(), text[idx + 4 :].strip()
    site = search_site(tail)
    if site and head:
        return head, site
    return text.strip(), None


def _search_open(rest: str, *, default_site: str = "google", targeted: bool = False) -> Intent | None:
    head, browser = _split_browser(rest)
    query_part, site = _split_search_site(head)
    site = site or default_site
    query = _clean_query(query_part, targeted=targeted)
    if query is None:
        return None
    url = search_url(site, query)
    if url is None:
        return None
    say = ""
    if targeted:
        engine = "YouTube Music" if site == "youtube music" else "YouTube"
        short = query if len(query) <= 60 else query[:57].rstrip() + "..."
        say = f"Opened {engine} search results for {short}. Pick one to play."
    return Intent("open", text=url, browser=browser, say=say)


def _web_recipe(s: str, verb: str) -> Intent | None:
    """Deterministic web-search / play-on-YouTube commands (see the module docstring)."""
    if _QUOTE.search(s):
        return None
    # Spoken requests have single spaces; pasted or padded text with long
    # whitespace runs skips the recipes (the regexes below would backtrack).
    if len(s) > 260 or "  " in s or not s.isprintable() or _NON_SPACE.search(s):
        return None
    # open <site> [in <browser>] and search|look up|find|play <query>
    if verb == "open" and (m := _OPEN_AND.match(s)):
        site = search_site(m.group("site"))
        if site is None:
            return None
        browser = None
        if m.group("browser") is not None:
            browser = browser_name(m.group("browser"))
            if browser is None:
                return None
        action = m.group("action").lower()
        playing = action == "play"
        if playing and site not in ("youtube", "youtube music"):
            return None
        qtext = m.group("query")
        if browser is None:
            qtext, browser = _split_browser(qtext)
        query = _clean_query(qtext, targeted=playing)
        if query is None:
            return None
        url = search_url(site, query)
        if url is None:
            return None
        say = ""
        if playing:
            engine = "YouTube Music" if site == "youtube music" else "YouTube"
            short = query if len(query) <= 60 else query[:57].rstrip() + "..."
            say = f"Opened {engine} search results for {short}. Pick one to play."
        return Intent("open", text=url, browser=browser, say=say)
    # search [on|in] <site> for <query> [in <browser>]
    if verb == "search" and (m := _SEARCH_SITE_FOR.match(s)):
        site = search_site(m.group(1))
        if site is not None:
            qpart, browser = _split_browser(m.group(2))
            query = _clean_query(qpart)
            if query is None:
                return None
            url = search_url(site, query)
            return Intent("open", text=url, browser=browser) if url else None
    # <site> search for <query> [in <browser>] ("youtube search for Tamil songs")
    if verb in SEARCH_HEADS and (m := _SITE_SEARCH_FOR.match(s)):
        site = search_site(m.group(1))
        if site is not None:
            qpart, browser = _split_browser(m.group(2))
            query = _clean_query(qpart)
            if query is None:
                return None
            url = search_url(site, query)
            return Intent("open", text=url, browser=browser) if url else None
    # search [the web|online] for <query> [in <browser>] [on <site>]
    if verb == "search" and (m := _SEARCH_FOR.match(s)):
        return _search_open(m.group(1))
    # google [search] for <query> [in <browser>]
    if verb == "google" and (m := _GOOGLE_FOR.match(s)):
        return _search_open(m.group(1))
    # google <query>; "google maps" / "google photos" open the service itself.
    if verb == "google" and (m := _GOOGLE.match(s)):
        head, browser = _split_browser(m.group(1))
        low = " ".join(head.lower().split())
        if low in {"maps", "drive", "docs", "sheets", "slides", "photos", "calendar"}:
            return Intent("open", text=SITES["google " + low], browser=browser)
        if site := site_url(head):
            return Intent("open", text=site, browser=browser)
        return _search_open(m.group(1))
    # look up <query> [in <browser>] [on <site>]
    if verb == "look" and (m := _LOOK_UP.match(s)):
        return _search_open(m.group(1))
    # play <query> on YouTube [Music] [in <browser>]
    if verb == "play" and _PLAY_PREFIX.match(s):
        head, browser = _split_browser(s)
        if m := _PLAY_ON.match(head):
            site = search_site(m.group(2))
            if site not in ("youtube", "youtube music"):
                return None
            query = _clean_query(m.group(1), targeted=True)
            if query is None:
                return None
            url = search_url(site, query)
            if url is None:
                return None
            engine = "YouTube Music" if site == "youtube music" else "YouTube"
            short = query if len(query) <= 60 else query[:57].rstrip() + "..."
            return Intent(
                "open", text=url, browser=browser, say=f"Opened {engine} search results for {short}. Pick one to play."
            )
        return None
    return None


_REPEAT = re.compile(
    r"^(?:(again|once\s+more|one\s+more\s+time|keep\s+going|keep\s+scrolling|scroll\s+more|more)"
    r"|((?:a\s+)?(?:little|tiny|bit|wee)(?:\s+bit)?\s+more))$",
    re.I,
)


# ------------------------------------------------- deterministic rungs (1-4)
_EMAIL = r"[A-Za-z0-9._+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"
_EMAIL_FULL = re.compile(rf"^{_EMAIL}$")
_PHONE = r"\+?[0-9(][0-9 ().-]{3,22}[0-9]"
_PHONE_FULL = re.compile(rf"^{_PHONE}$")
_NON_DIGITS = re.compile(r"\D")
_TG_USER = r"[A-Za-z][A-Za-z0-9_]{4,31}"
_WA_MESSAGE = re.compile(
    rf"(?:send\s+(?:a\s+)?)?(?:whatsapp\s+)?message\s+(?:to\s+)?({_PHONE})\s+on\s+whatsapp"
    r"(?:\s+(?:saying|that\s+says|with(?:\s+the\s+message)?)\s+(.+))?",
    re.I | re.S,
)
_WA_DIRECT = re.compile(
    rf"whatsapp\s+({_PHONE})(?:\s*(?::|,)\s*(.+)|\s+(?:saying|with(?:\s+the\s+message)?)\s+(.+))?",
    re.I | re.S,
)
_EMAIL_DIRECT = re.compile(rf"(?:email|mail)\s+({_EMAIL})(.*)", re.I | re.S)
_EMAIL_COMPOSE = re.compile(rf"(?:compose|write|draft)\s+(?:an?\s+)?(?:email|mail)\s+to\s+({_EMAIL})(.*)", re.I | re.S)
_TELEGRAM = re.compile(rf"(?:open\s+)?telegram\s+(?:chat\s+with\s+|user\s+)?@?({_TG_USER})", re.I)
_IMESSAGE = re.compile(r"(?:open\s+)?(?:imessage|i\s+message)\s+(?:to\s+)?(.+)", re.I)
_SMS = re.compile(rf"(?:sms|text\s+message)\s+(?:to\s+)?({_PHONE})", re.I)
_MAIL_SUBJECT_BODY = re.compile(r"subject\s+(.+?)\s+(?:body|saying)\s+(.+)", re.I | re.S)
_MAIL_SUBJECT = re.compile(r"subject\s+(.+)", re.I | re.S)
_MAIL_BODY = re.compile(r"(?:body|saying)\s+(.+)", re.I | re.S)
_SECONDS_HMS = re.compile(r"(?:(\d{1,2}):)?(\d{1,2}):(\d{2})")
_SECONDS_S = re.compile(r"(\d{1,4})\s*(?:s|sec|secs|second|seconds)")
_SECONDS_MIN = re.compile(r"(\d{1,3})\s*(?:m|min|mins|minute|minutes)(?:\s*(\d{1,2})\s*(?:s|sec|secs|second|seconds))?")
_SECONDS_HOUR = re.compile(
    r"(\d{1,2})\s*(?:h|hr|hrs|hour|hours)(?:\s+(\d{1,3})\s*(?:m|min|mins|minute|minutes))?"
    r"(?:\s+(\d{1,2})\s*(?:s|sec|secs|second|seconds))?"
)
# Spoken app names that should never become an app called "<head> <rest>"
# when a deep-link phrase did not parse ("open telegram bob").
_COMPOSE_HEAD = re.compile(r"^(?:telegram|imessage|i\s+message|sms|whatsapp|whats\s+app|email|mail|e\s+mail)\s+", re.I)
_MEDIA = re.compile(
    r"^(?:"
    r"(?P<pause>pause(?:\s+(?:the|my))?\s+(?:music|song|track|audio|playback))"
    r"|(?P<play>(?:resume|continue)(?:\s+(?:the|my))?\s+(?:music|song|track|audio|playback)"
    r"|play\s+(?:the|my)\s+(?:music|song|track))"
    r"|(?P<playpause>(?:toggle\s+)?(?:play\s*/\s*pause|play\s+pause|play\s+or\s+pause)"
    r"(?:\s+(?:the|my))?(?:\s+(?:music|song|track|audio|video))?)"
    r"|(?P<next>(?:next|skip(?:\s+(?:this|the|to\s+the\s+next))?)\s+(?:song|track|music))"
    r"|(?P<previous>(?:previous|prev)\s+(?:song|track|music)|(?:go\s+)?back\s+(?:a|one)\s+(?:song|track))"
    r")$",
    re.I,
)
# First words of the macOS-only screenshot and media-key phrases.
_MAC_HEADS = frozenset(
    {
        "take",
        "grab",
        "capture",
        "get",
        "make",
        "do",
        "screenshot",
        "screen",
        "pause",
        "resume",
        "continue",
        "play",
        "play/pause",
        "toggle",
        "next",
        "skip",
        "previous",
        "prev",
        "go",
        "back",
    }
)
_SOCIAL_PROFILES = {
    "x": (re.compile(r"[A-Za-z0-9_]{1,15}"), "https://x.com/{}"),
    "twitter": (re.compile(r"[A-Za-z0-9_]{1,15}"), "https://x.com/{}"),
    "github": (re.compile(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})"), "https://github.com/{}"),
    "instagram": (re.compile(r"[A-Za-z0-9._]{1,30}"), "https://www.instagram.com/{}"),
    "reddit": (re.compile(r"[A-Za-z0-9_-]{3,20}"), "https://www.reddit.com/user/{}"),
    "linkedin": (re.compile(r"[A-Za-z0-9_-]{3,100}"), "https://www.linkedin.com/in/{}"),
    "youtube": (re.compile(r"[A-Za-z0-9._-]{3,100}"), "https://www.youtube.com/@{}"),
}
_YT_VIDEO = re.compile(
    r"^open\s+(?:the\s+)?(?:youtube\s+video\s+|(?:www\.|m\.)?youtube\.com/watch\?v=|youtu\.be/)([A-Za-z0-9_-]{11})"
    r"(?:\s+at\s+(.+))?$",
    re.I,
)
_TWEET = re.compile(
    r"^open\s+(?:the\s+)?@?([A-Za-z0-9_]{1,15})(?:'s|’s)\s+(?:(?:x|twitter)\s+)?(?:tweet|post)"
    r"(?:\s+(?:on\s+(?:x|twitter)|number|no\.?))?\s+#?(\d{1,25})$",
    re.I,
)
_PROFILE_A = re.compile(
    r"^open\s+(?:the\s+)?@?([A-Za-z0-9._-]{1,100})(?:'s|’s)\s+"
    r"(x|twitter|github|instagram|reddit|linkedin|youtube)\s+(?:profile|account|page|channel)$",
    re.I,
)
_PROFILE_B = re.compile(
    r"^open\s+(x|twitter|github|instagram|reddit|linkedin|youtube)\s+(?:profile|account|page|channel)\s+"
    r"(?:for\s+|of\s+)?@?([A-Za-z0-9._-]{1,100})$",
    re.I,
)


def _seconds(text: str) -> int | None:
    """Spoken time -> seconds: 1:30, 90s, 1 minute 30 seconds, 1 min 30 sec."""
    t = " ".join(text.strip().lower().replace(",", " ").split())
    if m := _SECONDS_HMS.fullmatch(t):
        return int(m.group(1) or 0) * 3600 + int(m.group(2)) * 60 + int(m.group(3))
    if m := _SECONDS_S.fullmatch(t):
        return int(m.group(1))
    if m := _SECONDS_MIN.fullmatch(t):
        return int(m.group(1)) * 60 + int(m.group(2) or 0)
    if m := _SECONDS_HOUR.fullmatch(t):
        return int(m.group(1)) * 3600 + int(m.group(2) or 0) * 60 + int(m.group(3) or 0)
    return None


def _social_intent(request: str) -> Intent | None:
    """X posts, profile URLs and timestamped YouTube links."""
    body = request.strip().rstrip(" .!?,;…").strip()
    if not body:
        return None
    if m := _TWEET.fullmatch(body):
        user, tweet_id = m.group(1), m.group(2)
        if int(tweet_id) == 0:
            return None
        return Intent("open", text=f"https://x.com/{user}/status/{tweet_id}")
    m = _PROFILE_A.fullmatch(body)
    if m:
        user, site = m.group(1), m.group(2).lower()
    else:
        m = _PROFILE_B.fullmatch(body)
        if m:
            site, user = m.group(1).lower(), m.group(2)
    if m:
        pattern, template = _SOCIAL_PROFILES[site]
        user = user.lstrip("@")
        return Intent("open", text=template.format(user)) if pattern.fullmatch(user) else None
    if m := _YT_VIDEO.fullmatch(body):
        video = m.group(1)
        url = f"https://www.youtube.com/watch?v={video}"
        if m.group(2) is not None:
            seconds = _seconds(m.group(2))
            if seconds is None:
                return None
            url += f"&t={seconds}s"
        return Intent("open", text=url)
    return None


_CLAIMED_SOCIAL = re.compile(
    r"^open\s+(?:@?[^\s]+(?:'s|’s)\s+(?:tweet|post|x|twitter|github|instagram|reddit|linkedin|youtube)\b"
    r"|(?:x|twitter|github|instagram|reddit|linkedin|youtube)\s+(?:profile|account|page|channel)\b"
    r"|youtube\s+video\b)",
    re.I,
)


def _claimed_social(name: str) -> bool:
    """An `open` name that reads like a post/profile/video link phrase the
    social matcher refused (a bad handle, id or time): the planner decides."""
    return bool(_CLAIMED_SOCIAL.match("open " + name))


def _phone_digits(text: str) -> str | None:
    number = text.strip()
    if not _PHONE_FULL.fullmatch(number) or number.count("+") > 1 or ("+" in number and not number.startswith("+")):
        return None
    digits = _NON_DIGITS.sub("", number)
    return digits if 6 <= len(digits) <= 15 else None


def _content_text(text: str) -> str | None:
    if not text or not text.isprintable() or "\n" in text or "\r" in text:
        return None
    cleaned = " ".join(text.split())
    return cleaned if cleaned and len(cleaned) <= 160 else None


def _wa_intent(number: str, text: str | None) -> Intent | None:
    digits = _phone_digits(number)
    if digits is None:
        return None
    url = f"https://wa.me/{digits}"
    if text is not None:
        clean = _content_text(text)
        if clean is None:
            return None
        url += "?text=" + quote_plus(clean, safe="")
    if len(url) > MAX_LINK_CHARS:
        return None
    return Intent("open", text=url)


def _mail_intent(address: str, tail: str) -> Intent | None:
    rest = tail.strip()
    subject = body = None
    if rest:
        if m := _MAIL_SUBJECT_BODY.fullmatch(rest):
            subject, body = m.group(1), m.group(2)
        elif m := _MAIL_SUBJECT.fullmatch(rest):
            subject = m.group(1)
        elif m := _MAIL_BODY.fullmatch(rest):
            body = m.group(1)
        else:
            return None
    parts: list[str] = []
    if subject is not None:
        clean = _content_text(subject)
        if clean is None:
            return None
        parts.append("subject=" + _urlquote(clean, safe=""))
    if body is not None:
        clean = _content_text(body)
        if clean is None:
            return None
        parts.append("body=" + _urlquote(clean, safe=""))
    url = f"mailto:{address}" + ("?" + "&".join(parts) if parts else "")
    if len(url) > MAX_LINK_CHARS or link_error(url) is not None:
        return None
    return Intent("open", text=url)


def _compose_once(raw: str, *, mac: bool) -> Intent | None:
    if m := _WA_MESSAGE.fullmatch(raw):
        return _wa_intent(m.group(1), m.group(2))
    if m := _WA_DIRECT.fullmatch(raw):
        return _wa_intent(m.group(1), m.group(2) if m.group(2) is not None else m.group(3))
    if m := _EMAIL_DIRECT.fullmatch(raw):
        return _mail_intent(m.group(1), m.group(2))
    if m := _EMAIL_COMPOSE.fullmatch(raw):
        return _mail_intent(m.group(1), m.group(2))
    if not mac:
        return None
    if m := _TELEGRAM.fullmatch(raw):
        return Intent("open", text=f"tg://resolve?domain={m.group(1)}")
    if m := _IMESSAGE.fullmatch(raw):
        address = m.group(1).strip()
        if digits := _phone_digits(address):
            return Intent("open", text=f"imessage://+{digits}")
        return Intent("open", text=f"imessage://{address}") if _EMAIL_FULL.fullmatch(address) else None
    if m := _SMS.fullmatch(raw):
        if digits := _phone_digits(m.group(1)):
            return Intent("open", text=f"sms:+{digits}")
        return None
    return None


def _compose_intent(request: str, *, mac: bool) -> Intent | None:
    """WhatsApp/Telegram/Messages/email drafts. Never sends: the app opens a
    composer or draft; sending stays a separate, confirmed step."""
    raw = request.strip()
    if not raw:
        return None
    trimmed = raw.rstrip(" .!?,;…").strip()
    for candidate in (raw, trimmed) if trimmed and trimmed != raw else (raw,):
        if intent := _compose_once(candidate, mac=mac):
            return intent
    return None


class InstantError(ValueError):
    """A matched command that cannot run here; the message is for the user."""


@dataclass(frozen=True)
class Intent:
    kind: str  # open | scroll | press | click | type | repeat | wait
    text: str = ""  # open: the name; type: the text
    keys: tuple[str, ...] = ()
    dx: int = 0
    dy: int = 0
    button: str = "left"
    count: int = 1
    scale: float = 1.0  # repeat: 1 = again, 0.5 = a little more
    pages: float = 0.0  # scroll: signed pages (down > 0); plan() turns it into pixels of the frame
    browser: str | None = None  # open: canonical browser name, if specified
    ms: int = 0  # wait: milliseconds
    say: str = ""  # open: one short spoken line to follow the command (play-on-site results)
    media: str = ""  # media: play | pause | playpause | next | previous


def _quoted(s: str) -> str | None:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'“":
        return s[1:-1]
    if len(s) >= 2 and s[0] == "“" and s[-1] == "”":
        return s[1:-1]
    return None


def _app_alias(name: str, mac: bool, *, explicit_app: bool) -> str | None:
    """The installed app name for how a macOS user says it, or None.

    Only macOS: the Mac client resolves apps by exact bundle identity. The
    alias table is not applied on Windows or Linux, where app names are the
    client's own.
    """
    if not mac:
        return None
    key = " ".join(name.lower().split())
    if key == "home" and not explicit_app:
        return None  # "open home" is the home folder; "open Home app" is Home.app
    return _MAC_APP_ALIASES.get(key)


def _names_content(name: str) -> bool:
    """True when `name` starts like a site or app alias but carries extra
    words ("youtube tamil songs", "apple music tamil"): a content request the
    planner should handle, not an app that happens to have that name."""
    low = " ".join(name.lower().split())
    if low in _MAC_APP_ALIASES:
        return False  # an exact app alias ("Music"), not a content request
    words = low.split()
    if len(words) == 1:
        return False
    if browser_name(name):
        return False  # an exact browser name ("Google Chrome"), not a content request
    if words[0] in _SITE_HEADS:
        return True
    return any(low.startswith(alias + " ") for alias in _ALIAS_PREFIXES)


def _spoken_link(text: str) -> str | None:
    if (quoted := _quoted(text)) is not None:
        return None if text[0] in quoted or (text[0] == "“" and "”" in quoted) else instant_link(quoted)
    if site := site_url(text.rstrip(" .!?,")):
        return site
    if any(c.isspace() for c in text):
        return None
    link = instant_link(text)
    # Dictation may add one sentence period; never strip it from a URL path, query or fragment.
    if text.endswith(".") and not any(c in text for c in "/#?") and not (link or "").startswith("https://"):
        retry = instant_link(text[:-1])
        if retry and retry.startswith("https://"):
            return retry
    return link


def match(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
    mode: str | None = None,
) -> Intent | None:
    """The instant command `text` asks for, or None (send it to the model).

    `last_scroll` is (time, dx, dy) of the last scroll that ran in this
    session; "again" and "a little more" match only within 15 s of it.
    `platform` (session.create; None: the brain's own OS): zoom and browser
    page keys use ctrl off macOS, and spoken app aliases apply on macOS only.
    `app` is the app input goes to (the target app, else the frontmost app
    the client reports; None: unknown). Find, back, forward, reload, new tab,
    close tab and page top/bottom match only when it is a known browser
    (BROWSER_ONLY). `mode` is the session mode: "switch to <app>" is instant
    only in Drive, where `open "App"` brings the app to the front (Background
    mode leaves it behind, so the planner explains that instead).
    """
    if not isinstance(text, str) or "\n" in text.strip() or len(text) > MAX_TYPE_CHARS + 16:
        return None
    # Do this before stripping sentence punctuation: a final dot or ! may
    # belong to the address. Keep multi-part requests on the planner path.
    request = _POLITE.sub("", text.strip()).strip()
    if not request:
        return None
    # Explicit verbatim typing: keep the body exactly as written (including a
    # final "please", punctuation and curly apostrophes). No trailing
    # politeness stripping, no task-word rejection.
    if (verbatim := _TYPE_VERBATIM.match(request) or _TYPE_COLON.match(request)) is not None:
        body = verbatim.group(1)
        if not body.strip() or len(body) > MAX_TYPE_CHARS or not body.isprintable():
            return None
        return Intent("type", text=body)
    if please := _PLEASE_SUFFIX.search(request):
        request = request[: please.start()].rstrip().removesuffix(",")
        if not request:
            return None
    # Deterministic rungs: messaging/email deep links and social URLs. Each
    # produces one ordinary `open` line (or none: the model decides); site
    # searches run through the web recipes below. The head gate skips each
    # matcher for phrases whose first word cannot start it.
    mac = resolve_platform(platform) == "macos"
    rlow = request.lower()
    head = rlow.split(None, 1)[0]
    if head in _COMPOSE_HEADS and (
        head != "open"
        or "telegram" in rlow
        or "imessage" in rlow
        or "i message" in rlow
        or "sms" in rlow
        or "text message" in rlow
    ):
        if intent := _compose_intent(request, mac=mac):
            return intent
    if head == "open":
        if (
            "'" in request
            or "’" in request
            or "profile" in rlow
            or "account" in rlow
            or "page" in rlow
            or "channel" in rlow
            or "youtu" in rlow
        ) and (intent := _social_intent(request)):
            return intent
        if match_open := _OPEN.fullmatch(request):
            rest = match_open[1].strip()
            if target := _OPEN_IN.search(rest):
                name, app_name = rest[: target.start()].strip(), rest[target.end() :].strip(" .!?,")
                if browser := browser_name(_quoted(app_name) or app_name):
                    if link := _spoken_link(name):
                        return Intent("open", text=link, browser=browser)
            if link := _spoken_link(rest):
                return Intent("open", text=link)
    # Keep a typed text's own apostrophes (don’t, O’Brien): only command
    # phrases are read with straight ones. Trailing sentence . and ! are
    # dictation punctuation on an unquoted phrase, as before.
    is_type = head == "type"
    s = (request if is_type else request.replace("’", "'")).rstrip(" .!").strip()
    if not s:
        return None
    # Trailing ?/…/; is dictation punctuation on a command, not part of it.
    # A typed text keeps every character (except the sentence end . and !
    # stripped above, as before).
    if not is_type:
        s = s.rstrip("?;…").strip()
        if not s:
            return None
    # Split the verb on any whitespace run, not just a literal space: pasted
    # or dictated text may carry a tab or nonbreaking space after the verb
    # ("press\tcmd+t"), which must not send the command to the model (#422).
    verb_match = _VERB.match(s)
    if verb_match is None:
        return None
    verb = verb_match.group(1).lower()
    rest = (verb_match.group(2) or "").strip()
    low = (verb + (" " + rest if rest else "")).lower()

    # Quoted words are text to act on, never a shortcut ("search 'undo'").
    if not _SHORTCUT_QUOTE.search(s):
        # Dictation and some keyboards send decomposed accents ("atra" plus a
        # combining acute), which the phrases below never match. Normalise
        # only this copy: the text that gets typed must stay as it was sent.
        m = _SHORTCUT.match(unicodedata.normalize("NFC", low).lstrip("¡¿").strip())
        if m and m.lastgroup:
            if m.lastgroup in BROWSER_ONLY and not is_browser(app):
                # Not here, and not as anything else either: "open the find
                # bar" must not become `open "find bar"`.
                return None
            return Intent("press", keys=_shortcut_keys(m.lastgroup, mac))

    if not _QUOTE.search(s):
        if mac and mode == "drive":
            if app := _switch_target(s, mac):
                return Intent("open", text=app)
        if verb in _WEB_HEADS:
            if recipe := _web_recipe(s, verb):
                return recipe
    if mac and verb in _MAC_HEADS:
        plain = " ".join(unicodedata.normalize("NFC", low).split())
        if _SCREENSHOT.match(plain):
            return Intent("press", keys=SCREENSHOT_KEYS)
        if m := _MEDIA.match(plain):
            return Intent("media", media=m.lastgroup)

    if verb == "type" and rest:
        q = _quoted(rest)
        if q is not None:
            body = q
        else:
            # Unquoted: literal text only when it does not read like a task
            # ("type a reply to Anna" goes to the model; quote it to type it).
            body = rest
            if _ARTICLE.match(body) or _TASKY.search(body):
                return None
        if not body or len(body) > MAX_TYPE_CHARS or "\n" in body or not body.isprintable():
            return None
        return Intent("type", text=body)

    if verb == "open" and rest:
        name = rest.rstrip(",").strip()
        name = _DOCK_FROM.sub("", name).strip()
        name = _LEAD_THE_MY.sub("", name).strip()
        explicit_folder = bool(_FOLDER_END.search(name))
        if not explicit_folder:
            if link := site_url(name):
                return Intent("open", text=link)
            if alias := _app_alias(name, mac, explicit_app=False):
                return Intent("open", text=alias)
        checked_name = name
        explicit_app = bool(_APP_END.search(name))
        if explicit_app:
            name = _APP_END.sub("", name).strip()
        if not explicit_folder and _FOLDER_END.search(name):
            explicit_folder = True
        if _BROWSER_END.search(name):
            stem = _BROWSER_END.sub("", name).strip()
            # Only drop the word "browser" when what remains names a browser:
            # "Tor Browser" and "Mullvad Browser" are full app names.
            if stem and browser_name(stem) and stem.lower() != name.lower():
                name = stem
        if explicit_folder:
            name = _FOLDER_END.sub("", name).strip()
        if (
            not name
            or len(name) > MAX_OPEN_CHARS
            or len(name.split()) > 4
            or not _OPEN_NAME.match(name)
            or _ARTICLE.match(name)
            or _TASKY.search(name)
            or ("." in name and any(c.isspace() for c in name))  # "YouTube. Play ..." is two sentences
            or name.lower() in {"tab", "window", "it", "this", "that", "up", "browser", "a new tab", "new tab"}
        ):
            return None
        if not explicit_folder:
            if name != checked_name:
                if link := site_url(name):
                    return Intent("open", text=link)
                if alias := _app_alias(name, mac, explicit_app=explicit_app):
                    return Intent("open", text=alias)
            if _names_content(name) or _COMPOSE_HEAD.match(name) or _claimed_social(name):
                return None
            return Intent("open", text=name)
        # Keep the explicit folder marker on the wire: clients resolve
        # "<name> folder" to the folder even when an app has that name
        # ("Music folder" opens ~/Music, never Music.app).
        return Intent("open", text=f"{name} folder")

    m = _WAIT.match(low)
    if m:
        if m.group(1) or m.group(2):
            ms = 500 if m.group(1) else 1000
        else:
            raw = m.group(3).lower()
            n = int(raw) if raw.isdigit() else _NUM.get(raw, 0)
            unit = m.group(4).lower()
            ms = n if unit.startswith("m") else n * 1000
        if not 0 <= ms <= MAX_WAIT_MS:
            return None
        return Intent("wait", ms=ms)

    m = _SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        notches = DEFAULT_NOTCHES
        if m.group(2):
            raw = m.group(2).lower()
            notches = int(raw) if raw.isdigit() else _NUM.get(raw, 0)
            if not 1 <= notches <= MAX_NOTCHES:
                return None
        elif m.group(3):
            word = m.group(3)
            notches = 8 if "lot" in word else DEFAULT_NOTCHES if word == "more" else 1
        return Intent("scroll", dy=sign * notches * NOTCH_PX)

    m = _PAGE_SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        if m.group(2):
            return Intent("scroll", pages=sign * 0.5)
        raw = m.group(3).lower()
        n = int(raw) if raw.isdigit() else _NUM.get(raw, 0)
        if not 1 <= n <= MAX_PAGES:
            return None
        return Intent("scroll", pages=float(sign * n))

    m = _PAGE_KEY.match(low)
    if m:
        return Intent("scroll", pages=1.0 if m.group(1) == "down" else -1.0)

    if _ANOTHER_PAGE.match(low):
        if last_scroll is not None and now is not None:
            t, dx, dy = last_scroll
            if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
                return Intent("repeat", dx=dx, dy=dy)
        if low.startswith("another") and "page" not in low and "screen" not in low:
            return None  # a bare "another" means nothing without a scroll just before
        return Intent("scroll", pages=1.0)

    m = _TAB.match(low)
    if m:
        keys = ("control", "tab") if m.group(1) == "next" else ("control", "shift", "tab")
        return Intent("press", keys=keys)

    m = _ZOOM.match(low)
    if m:
        shortcut = "cmd" if mac else "control"  # ctrl on Windows and Linux
        return Intent("press", keys=(shortcut, "=") if m.group(1) == "in" else (shortcut, "-"))

    if go := _GO_TO.match(s):
        rest_go = go.group(1).strip()
        if target := _OPEN_IN.search(rest_go):
            name, app_name = rest_go[: target.start()].strip(), rest_go[target.end() :].strip(" .!?,")
            if browser := browser_name(_quoted(app_name) or app_name):
                if link := _spoken_link(name):
                    return Intent("open", text=link, browser=browser)
        if link := _spoken_link(rest_go):
            return Intent("open", text=link)
        return None

    if verb == "press" and rest:
        chord = _PRESS_THE.sub("", rest)
        chord = _PRESS_KEYS.sub("", chord).strip()
        words = chord.replace("+", " ").split()
        if not words or len(words) > 5:
            return None
        keys = parse_combo("+".join(words))
        if keys is None:
            return None
        return Intent("press", keys=tuple(keys))

    m = _CLICK.match(low)
    if m:
        modifier = m.group(1)
        if modifier == "double":
            return Intent("click", count=2)
        if modifier == "right":
            return Intent("click", button="right")
        return Intent("click")

    m = _REPEAT.match(low)
    if m and last_scroll is not None and now is not None:
        t, dx, dy = last_scroll
        if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
            return Intent("repeat", dx=dx, dy=dy, scale=0.5 if m.group(2) else 1.0)
    return None


def _scaled(v: int, k: float) -> int:
    """`v` times `k`, at least one 40 px line, same direction."""
    if not v:
        return 0
    return int(math.copysign(max(40, round(abs(v) * k)), v))


def plan(intent: Intent, width: int, height: int, pointer: tuple[int, int] | None = None) -> list[str]:
    """Command lines for `intent` on a frame of `width` x `height` pixels.

    `pointer` is the user's pointer in that frame's pixels, or None when it
    is unknown or outside the frame. Scrolls land at the pointer when known
    (the pointer then does not jump), else at the frame centre. A click
    needs the pointer.
    """
    if width <= 0 or height <= 0:
        raise InstantError("no screen frame yet")
    if pointer is not None and not (0 <= pointer[0] < width and 0 <= pointer[1] < height):
        pointer = None
    x, y = pointer if pointer is not None else (width // 2, height // 2)
    k = intent.kind
    if k == "scroll":
        dy = intent.dy
        if intent.pages:
            dy = int(math.copysign(max(NOTCH_PX, round(abs(intent.pages) * height * PAGE_FRACTION)), intent.pages))
        return [f"scroll {x} {y} {intent.dx} {dy}"]
    if k == "repeat":
        return [f"scroll {x} {y} {_scaled(intent.dx, intent.scale)} {_scaled(intent.dy, intent.scale)}"]
    if k == "press":
        return ["press " + "+".join(intent.keys)]
    if k == "wait":
        if not 0 <= intent.ms <= MAX_WAIT_MS:
            raise InstantError(f"wait must be 0-{MAX_WAIT_MS} ms")
        return [f"wait {intent.ms}"]
    if k == "type":
        return ["type " + quote(intent.text)]
    if k == "media":
        if intent.media not in MEDIA_ACTIONS:
            raise InstantError(f"unknown media action {intent.media!r}")
        return ["media " + intent.media]
    if k == "open":
        error = browser_link_error(intent.text) if intent.browser else link_error(intent.text)
        if error:
            raise InstantError(error)
        if len(intent.text) > MAX_LINK_CHARS:
            raise InstantError(f"open address exceeds {MAX_LINK_CHARS} characters")
        lines = ["open " + quote(intent.text) + (f" in {intent.browser}" if intent.browser else "")]
        if intent.say:
            lines.append("say " + quote(intent.say))
        return lines
    if k == "click":
        if pointer is None:
            raise InstantError(
                "Point at what to click, then hold the talk keys and say “click”: "
                "the pointer is not over the screen Rashy sees."
            )
        if intent.count == 2:
            return [f"double {x} {y}"]
        return [f"click {x} {y}" + (" right" if intent.button == "right" else "")]
    raise InstantError(f"unknown instant command {k!r}")


def pointer_in_frame(gx: float, gy: float, frame, displays: dict) -> tuple[int, int] | None:
    """Global Quartz point -> pixels of `frame`, or None when outside it.

    A cropped frame (target-app capture) carries `region` [x, y, w, h] in
    global points; a whole-display frame maps through its display's origin
    and size from `session.create`.
    """
    if not (isinstance(gx, (int, float)) and isinstance(gy, (int, float)) and math.isfinite(gx) and math.isfinite(gy)):
        return None
    region = frame.meta.get("region")
    if isinstance(region, list) and len(region) == 4 and all(isinstance(v, (int, float)) for v in region):
        ox, oy, w_pt, h_pt = region
    else:
        d = displays.get(frame.meta.get("display"))
        if not d:
            return None
        try:
            ox, oy = float(d["origin"][0]), float(d["origin"][1])
            w_pt, h_pt = float(d["width_pt"]), float(d["height_pt"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
    if not (w_pt > 0 and h_pt > 0):
        return None
    lx, ly = gx - ox, gy - oy
    if not (0 <= lx < w_pt and 0 <= ly < h_pt):
        return None
    return int(lx * frame.width / w_pt), int(ly * frame.height / h_pt)
