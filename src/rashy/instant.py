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
and "open X from the dock" are understood. Genuinely multi-step requests
("open YouTube and play Tamil songs", "take a screenshot and open it"),
playback, volume, window/region screenshot requests, and unknown names stay
with the model.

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
from .open_links import SITES, browser_link_error, browser_name, instant_link, link_error, site_url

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
_GO_TO = re.compile(r"^(?:go\s+to|navigate\s+to|take\s+me\s+to)\s+(.+)$", re.I)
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
    "close_tab": r"close(?:\s+(?:the|this|that|current))?\s+tab|cerrar(?:\s+(?:la|esta))?\s+pesta[nñ]a",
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
# in Mail, cmd+f finds in the source, not on a page. They run locally only
# when the app input goes to is a known browser; anywhere else (or when the
# brain does not know the app) the phrase goes to the model. Undo is global.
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
    name = re.sub(r"\.exe$", "", app.strip().lower()).strip()
    return name in _BROWSER_NAMES or bool(_BROWSER_FAMILY.match(name))


def _shortcut_keys(name: str, platform: str | None) -> tuple[str, ...]:
    mac = resolve_platform(platform) == "macos"
    if name == "back":
        return ("cmd", "[") if mac else ("alt", "left")
    if name == "forward":
        return ("cmd", "]") if mac else ("alt", "right")
    if name == "page_top":
        return ("cmd", "up") if mac else ("control", "home")
    if name == "page_bottom":
        return ("cmd", "down") if mac else ("control", "end")
    if name == "reopen_tab":
        return ("cmd", "shift", "t") if mac else ("control", "shift", "t")
    if name == "close_tab":
        return ("cmd", "w") if mac else ("control", "w")
    key = {"find": "f", "reload": "r", "new_tab": "t", "undo": "z"}[name]
    return ("cmd" if mac else "control", key)


_REPEAT = re.compile(
    r"^(?:(again|once\s+more|one\s+more\s+time|keep\s+going|keep\s+scrolling|scroll\s+more|more)"
    r"|((?:a\s+)?(?:little|tiny|bit|wee)(?:\s+bit)?\s+more))$",
    re.I,
)


# ------------------------------------------------- deterministic rungs (1-4)
# Search URLs for the sites with one stable, documented search pattern.
_SEARCH_SITES = {
    "google": "https://www.google.com/search?q={}",
    "youtube": "https://www.youtube.com/results?search_query={}",
    "amazon": "https://www.amazon.com/s?k={}",
    "reddit": "https://www.reddit.com/search/?q={}",
    "github": "https://github.com/search?q={}",
    "wikipedia": "https://en.wikipedia.org/w/index.php?search={}",
}
_SEARCH_WEB_WORDS = {"web": "google", "the web": "google", "internet": "google", "the internet": "google"}
_SITE_WORDS = r"(?:the\s+internet|the\s+web|internet|web|google|youtube|amazon|reddit|github|wikipedia)"
# "google X" is a search unless X starts a Google service ("google maps").
_GOOGLE_SERVICES = frozenset(
    {
        "maps",
        "drive",
        "docs",
        "calendar",
        "sheets",
        "slides",
        "photos",
        "translate",
        "meet",
        "keep",
        "sites",
        "forms",
        "classroom",
        "analytics",
        "ads",
        "cloud",
        "firebase",
        "gemini",
        "play",
        "chrome",
        "earth",
        "news",
        "books",
        "scholar",
        "fonts",
        "groups",
        "it",
        "this",
        "that",
        "them",
        "him",
        "her",
    }
)
# A query carrying a second instruction ("search google for X and open the
# first result") is a task for the model; an ordinary "and" inside a query
# ("mac and cheese") stays a search.
_STEP_VERBS = (
    "open|click|double|right|play|pause|resume|skip|type|press|hold|release|tell|say|show|find|search|go|"
    "scroll|take|send|write|close|copy|paste|save|download|share|like|reply|follow|message|text|email|mail|"
    "call|set|turn|switch|add|create|delete|remove|mute|unmute|next|previous|back|check|read|translate|book|"
    "buy|order|put|start|stop|launch|navigate|fill|submit|select|watch"
)
_MULTI_STEP = re.compile(
    rf"(?:;\s*|\band\s+then\b|\bthen\s+(?:{_STEP_VERBS})\b|\b(?:and|then)\s+(?:please\s+)?(?:{_STEP_VERBS})\b)",
    re.I,
)
_EMAIL = r"[A-Za-z0-9._+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"
_EMAIL_FULL = re.compile(rf"^{_EMAIL}$")
_PHONE = r"\+?[0-9(][0-9 ().-]{3,22}[0-9]"
_TG_USER = r"[A-Za-z][A-Za-z0-9_]{4,31}"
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


def _site_key(word: str) -> str:
    key = " ".join(word.lower().split())
    return _SEARCH_WEB_WORDS.get(key, key)


def _split_browser_suffix(text: str) -> tuple[str, str | None]:
    """Split a trailing "in|with|using|on <browser>" only when it names a browser."""
    for m in reversed(list(_OPEN_IN.finditer(text))):
        tail = text[m.end() :].strip(" .!?,")
        if browser := browser_name(_quoted(tail) or tail):
            return text[: m.start()].rstrip(), browser
    return text, None


def _search_intent(request: str) -> Intent | None:
    """One `open` of a site's own search URL; None for tasks or unknowns."""
    body = request.strip().rstrip(" .!?,;…").strip()
    if not body:
        return None
    body, browser = _split_browser_suffix(body)
    site = query = None
    if m := re.fullmatch(r"(?:search|look\s+up|find)\s+(?:the\s+)?(?:web|internet)\s+for\s+(.+)", body, re.I):
        site, query = "google", m.group(1)
    elif m := re.fullmatch(r"(?:search|look\s+up)\s+(?:on\s+|in\s+)?google\s+for\s+(.+)", body, re.I):
        site, query = "google", m.group(1)
    elif m := re.fullmatch(r"google\s+search\s+for\s+(.+)", body, re.I):
        site, query = "google", m.group(1)
    elif m := re.fullmatch(r"google\s+for\s+(.+)", body, re.I):
        site, query = "google", m.group(1)
    elif m := re.fullmatch(rf"(?:search|look\s+up|find)\s+(?:on\s+|in\s+)?({_SITE_WORDS})\s+for\s+(.+)", body, re.I):
        site, query = _site_key(m.group(1)), m.group(2)
    elif m := re.fullmatch(rf"({_SITE_WORDS})\s+search\s+for\s+(.+)", body, re.I):
        site, query = _site_key(m.group(1)), m.group(2)
    elif m := re.fullmatch(
        rf"(?:search|look\s+up|find)\s+(?:for\s+)?(.+?)\s+on\s+(?:the\s+)?({_SITE_WORDS})", body, re.I
    ):
        site, query = _site_key(m.group(2)), m.group(1)
    elif m := re.fullmatch(r"play\s+(.+)\s+on\s+youtube", body, re.I):
        site, query = "youtube", m.group(1)
    elif m := re.fullmatch(r"google\s+(.+)", body, re.I):
        if m.group(1).split(None, 1)[0].lower() in _GOOGLE_SERVICES:
            return None
        site, query = "google", m.group(1)
    if site is None:
        return None
    query = query.strip().strip("\"'“”").strip()
    if not query or len(query) > 160 or not query.isprintable() or _MULTI_STEP.search(query):
        return None
    url = _SEARCH_SITES[site].format(quote_plus(query, safe=""))
    if len(url) > MAX_LINK_CHARS:
        return None  # one wire line cannot carry it: the planner can use the site's search box
    return Intent("open", text=url, browser=browser)


def _seconds(text: str) -> int | None:
    """Spoken time -> seconds: 1:30, 90s, 1 minute 30 seconds, 1 min 30 sec."""
    t = " ".join(text.strip().lower().replace(",", " ").split())
    if m := re.fullmatch(r"(?:(\d{1,2}):)?(\d{1,2}):(\d{2})", t):
        return int(m.group(1) or 0) * 3600 + int(m.group(2)) * 60 + int(m.group(3))
    if m := re.fullmatch(r"(\d{1,4})\s*(?:s|sec|secs|second|seconds)", t):
        return int(m.group(1))
    if m := re.fullmatch(
        r"(\d{1,3})\s*(?:m|min|mins|minute|minutes)(?:\s*(\d{1,2})\s*(?:s|sec|secs|second|seconds))?", t
    ):
        return int(m.group(1)) * 60 + int(m.group(2) or 0)
    if m := re.fullmatch(
        r"(\d{1,2})\s*(?:h|hr|hrs|hour|hours)(?:\s+(\d{1,3})\s*(?:m|min|mins|minute|minutes))?"
        r"(?:\s+(\d{1,2})\s*(?:s|sec|secs|second|seconds))?",
        t,
    ):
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
    if not re.fullmatch(_PHONE, number) or number.count("+") > 1 or ("+" in number and not number.startswith("+")):
        return None
    digits = re.sub(r"\D", "", number)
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
        if m := re.fullmatch(r"subject\s+(.+?)\s+(?:body|saying)\s+(.+)", rest, re.I | re.S):
            subject, body = m.group(1), m.group(2)
        elif m := re.fullmatch(r"subject\s+(.+)", rest, re.I | re.S):
            subject = m.group(1)
        elif m := re.fullmatch(r"(?:body|saying)\s+(.+)", rest, re.I | re.S):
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
    if m := re.fullmatch(
        rf"(?:send\s+(?:a\s+)?)?(?:whatsapp\s+)?message\s+(?:to\s+)?({_PHONE})\s+on\s+whatsapp"
        r"(?:\s+(?:saying|that\s+says|with(?:\s+the\s+message)?)\s+(.+))?",
        raw,
        re.I | re.S,
    ):
        return _wa_intent(m.group(1), m.group(2))
    if m := re.fullmatch(
        rf"whatsapp\s+({_PHONE})(?:\s*(?::|,)\s*(.+)|\s+(?:saying|with(?:\s+the\s+message)?)\s+(.+))?",
        raw,
        re.I | re.S,
    ):
        return _wa_intent(m.group(1), m.group(2) if m.group(2) is not None else m.group(3))
    if m := re.fullmatch(rf"(?:email|mail)\s+({_EMAIL})(.*)", raw, re.I | re.S):
        return _mail_intent(m.group(1), m.group(2))
    if m := re.fullmatch(
        rf"(?:compose|write|draft)\s+(?:an?\s+)?(?:email|mail)\s+to\s+({_EMAIL})(.*)", raw, re.I | re.S
    ):
        return _mail_intent(m.group(1), m.group(2))
    if not mac:
        return None
    if m := re.fullmatch(rf"(?:open\s+)?telegram\s+(?:chat\s+with\s+|user\s+)?@?({_TG_USER})", raw, re.I):
        return Intent("open", text=f"tg://resolve?domain={m.group(1)}")
    if m := re.fullmatch(r"(?:open\s+)?(?:imessage|i\s+message)\s+(?:to\s+)?(.+)", raw, re.I):
        address = m.group(1).strip()
        if digits := _phone_digits(address):
            return Intent("open", text=f"imessage://+{digits}")
        return Intent("open", text=f"imessage://{address}") if _EMAIL_FULL.fullmatch(address) else None
    if m := re.fullmatch(rf"(?:sms|text\s+message)\s+(?:to\s+)?({_PHONE})", raw, re.I):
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
    media: str = ""  # media: play | pause | playpause | next | previous


def _quoted(s: str) -> str | None:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'“":
        return s[1:-1]
    if len(s) >= 2 and s[0] == "“" and s[-1] == "”":
        return s[1:-1]
    return None


def _app_alias(name: str, platform: str | None, *, explicit_app: bool) -> str | None:
    """The installed app name for how a macOS user says it, or None.

    Only macOS: the Mac client resolves apps by exact bundle identity. The
    alias table is not applied on Windows or Linux, where app names are the
    client's own.
    """
    if resolve_platform(platform) != "macos":
        return None
    key = " ".join(name.lower().split())
    if key == "home" and not explicit_app:
        return None  # "open home" is the home folder; "open Home app" is Home.app
    return _MAC_APP_ALIASES.get(key)


def _names_content(name: str) -> bool:
    """True when `name` starts like a site or app alias but carries extra
    words ("youtube tamil songs", "apple music tamil"): a content request the
    planner should handle, not an app that happens to have that name."""
    words = name.lower().split()
    if len(words) > 1 and words[0] in _SITE_HEADS:
        return True
    low = " ".join(words)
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
) -> Intent | None:
    """The instant command `text` asks for, or None (send it to the model).

    `last_scroll` is (time, dx, dy) of the last scroll that ran in this
    session; "again" and "a little more" match only within 15 s of it.
    `platform` (session.create; None: the brain's own OS): zoom and browser
    page keys use ctrl off macOS, and spoken app aliases apply on macOS only.
    `app` is the app input goes to (the target app, else the frontmost app
    the client reports; None: unknown). Find, back, forward, reload, new tab
    and page top/bottom match only when it is a known browser (BROWSER_ONLY).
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
    # Deterministic rungs: site search, messaging/email deep links, social
    # URLs. Each produces one ordinary `open` line (or none: the model decides).
    if intent := _search_intent(request):
        return intent
    if intent := _compose_intent(request, mac=resolve_platform(platform) == "macos"):
        return intent
    if intent := _social_intent(request):
        return intent
    if match_open := re.fullmatch(r"open\s+(.+)", request, re.I):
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
    is_type = request.split(None, 1)[0].lower() == "type"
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
    verb_match = re.match(r"^(\S+)(?:\s+(.*))?$", s, re.S)
    if verb_match is None:
        return None
    verb = verb_match.group(1).lower()
    rest = (verb_match.group(2) or "").strip()
    low = (verb + (" " + rest if rest else "")).lower()

    # Quoted words are text to act on, never a shortcut ("search 'undo'").
    if not any(q in s for q in "\"'“”‘«»"):
        # Dictation and some keyboards send decomposed accents ("atra" plus a
        # combining acute), which the phrases below never match. Normalise
        # only this copy: the text that gets typed must stay as it was sent.
        m = _SHORTCUT.match(unicodedata.normalize("NFC", low).lstrip("¡¿").strip())
        if m and m.lastgroup:
            if m.lastgroup in BROWSER_ONLY and not is_browser(app):
                # Not here, and not as anything else either: "open the find
                # bar" must not become `open "find bar"`.
                return None
            return Intent("press", keys=_shortcut_keys(m.lastgroup, platform))

    if resolve_platform(platform) == "macos":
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
        name = re.sub(r"(?<!\S)from\s+(?:(?:the|my)\s+)?dock$", "", name, flags=re.I).strip()
        name = re.sub(r"^(?:the|my)\s+", "", name, flags=re.I).strip()
        explicit_folder = bool(re.search(r"(?:^|\s)folder$", name, re.I))
        if not explicit_folder:
            if link := site_url(name):
                return Intent("open", text=link)
            if alias := _app_alias(name, platform, explicit_app=False):
                return Intent("open", text=alias)
        explicit_app = bool(re.search(r"(?:^|\s)(?:app|application)$", name, re.I))
        if explicit_app:
            name = re.sub(r"(?:^|\s)(?:app|application)$", "", name, flags=re.I).strip()
        if not explicit_folder and re.search(r"(?:^|\s)folder$", name, re.I):
            explicit_folder = True
        if re.search(r"(?:^|\s)browser$", name, re.I):
            stem = re.sub(r"(?:^|\s)browser$", "", name, flags=re.I).strip()
            # Only drop the word "browser" when what remains names a browser:
            # "Tor Browser" and "Mullvad Browser" are full app names.
            if stem and browser_name(stem) and stem.lower() != name.lower():
                name = stem
        if explicit_folder:
            name = re.sub(r"(?:^|\s)folder$", "", name, flags=re.I).strip()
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
            if link := site_url(name):
                return Intent("open", text=link)
            if alias := _app_alias(name, platform, explicit_app=explicit_app):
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
        shortcut = "cmd" if resolve_platform(platform) == "macos" else "control"  # ctrl on Windows and Linux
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
        chord = re.sub(r"^(the\s+)", "", rest, flags=re.I)
        chord = re.sub(r"\s(key|keys)$", "", chord, flags=re.I).strip()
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
        return ["open " + quote(intent.text) + (f" in {intent.browser}" if intent.browser else "")]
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
