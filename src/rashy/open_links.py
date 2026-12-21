"""URL rules for open. No DNS, network calls or application lookup."""

from __future__ import annotations

import re
from urllib.parse import quote_plus, unquote, urlsplit

from .tlds import TLDS

SCHEME = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")
# Never infer a web address from an absolute path or an application suffix.
_DOMAIN = re.compile(r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}", re.I | re.ASCII)
REFUSED = "open_scheme_refused: use an HTTP or HTTPS link or a mailto draft"
INVALID = "open_invalid_url: check the address and encode spaces as %20"
WEB_ONLY = "open_browser_requires_web_link: specify an HTTP or HTTPS link or a known site"
BROWSER_OPEN_CAPABILITY = "open.browser"
# Schemes a link line may carry. Web links and mailto drafts as before, plus the
# three messaging links the playbook uses (deterministic-rung deep links):
# tg://resolve?domain=<username>, imessage://<phone|email> and sms:<phone>.
ALLOWED_SCHEMES = frozenset({"http", "https", "mailto", "tg", "sms", "imessage"})
_TG_LINK = re.compile(r"^tg://resolve\?domain=[A-Za-z][A-Za-z0-9_]{4,31}$", re.ASCII)
_SMS_LINK = re.compile(r"^sms:\+?[0-9]{6,15}$", re.ASCII)
_IMESSAGE_LINK = re.compile(r"^imessage://(?:\+?[0-9]{6,15}|[^@/:,;?&%]+@[\w.-]+)$")
BROWSERS = ("brave", "chrome", "safari", "firefox", "edge", "arc", "opera", "vivaldi", "chromium")
_BROWSER_ALIASES = {
    "google chrome": "chrome",
    "google chrome browser": "chrome",
    "mozilla firefox": "firefox",
    "microsoft edge": "edge",
    "brave browser": "brave",
    "chrome browser": "chrome",
    "safari browser": "safari",
    "firefox browser": "firefox",
    "edge browser": "edge",
    "opera browser": "opera",
    "vivaldi browser": "vivaldi",
    "arc browser": "arc",
    "chromium browser": "chromium",
}
SITES = {
    "gmail": "https://mail.google.com",
    "youtube": "https://www.youtube.com",
    "youtube music": "https://music.youtube.com",
    "github": "https://github.com",
    "x": "https://x.com",
    "twitter": "https://x.com",
    "google": "https://www.google.com",
    "google calendar": "https://calendar.google.com",
    "google drive": "https://drive.google.com",
    "drive": "https://drive.google.com",
    "google maps": "https://maps.google.com",
    "google docs": "https://docs.google.com",
    "google sheets": "https://docs.google.com/spreadsheets",
    "google slides": "https://docs.google.com/presentation",
    "google photos": "https://photos.google.com",
    "reddit": "https://www.reddit.com",
    "linkedin": "https://www.linkedin.com",
    "amazon": "https://www.amazon.com",
    "whatsapp web": "https://web.whatsapp.com",
    "netflix": "https://www.netflix.com",
    "instagram": "https://www.instagram.com",
    "facebook": "https://www.facebook.com",
    "flipkart": "https://www.flipkart.com",
    "prime video": "https://www.primevideo.com",
    "hotstar": "https://www.hotstar.com",
    "jiohotstar": "https://www.jiohotstar.com",
    "chatgpt": "https://chatgpt.com",
    "gemini": "https://gemini.google.com",
}
# Sites whose own search page takes the query in the URL: a spoken "search
# YouTube for X" or "play X on YouTube" opens the results page directly with
# no UI round trips. {q} is percent-encoded (quote_plus).
SEARCH_URLS = {
    "google": "https://www.google.com/search?q={q}",
    "youtube": "https://www.youtube.com/results?search_query={q}",
    "youtube music": "https://music.youtube.com/search?q={q}",
    "amazon": "https://www.amazon.com/s?k={q}",
    "github": "https://github.com/search?q={q}",
    "reddit": "https://www.reddit.com/search/?q={q}",
    "netflix": "https://www.netflix.com/search?q={q}",
    "google maps": "https://www.google.com/maps/search/?api=1&query={q}",
    "google drive": "https://drive.google.com/drive/search?q={q}",
    "google photos": "https://photos.google.com/search/{q}",
    "flipkart": "https://www.flipkart.com/search?q={q}",
    "x": "https://x.com/search?q={q}",
    "linkedin": "https://www.linkedin.com/search/results/all/?keywords={q}",
    "wikipedia": "https://en.wikipedia.org/w/index.php?search={q}",
}
_SEARCH_ALIASES = {
    "twitter": "x",
    "web": "google",
    "the web": "google",
    "internet": "google",
    "the internet": "google",
}
MAX_SEARCH_QUERY = 120
# The `open "URL"` command line accepts at most commands.MAX_OPEN_CHARS.
_MAX_SEARCH_URL = 190
# Dictation spells some site names as two words ("you tube", "git hub").
_SPOKEN_SITES = {
    "you tube": "youtube",
    "you tube music": "youtube music",
    "git hub": "github",
    "g mail": "gmail",
    "linked in": "linkedin",
    "face book": "facebook",
    "insta gram": "instagram",
    "flip kart": "flipkart",
    "hot star": "hotstar",
    "jio hotstar": "jiohotstar",
    "chat gpt": "chatgpt",
    "primevideo": "prime video",
    "whats app web": "whatsapp web",
    "what's app web": "whatsapp web",
}


def site_url(name: str) -> str | None:
    """The curated URL for a site name (including spoken spellings), or None."""
    key = " ".join(name.lower().split())
    return SITES.get(_SPOKEN_SITES.get(key, key))


def search_site(name: str) -> str | None:
    """The canonical searchable site for a spoken name ("you tube" -> "youtube"), or None."""
    key = " ".join(str(name).lower().split())
    key = _SPOKEN_SITES.get(key, key)
    key = _SEARCH_ALIASES.get(key, key)
    return key if key in SEARCH_URLS else None


# First words of every searchable site spelling: the instant matcher skips its
# web recipes for a phrase whose verb cannot start one.
SEARCH_HEADS = frozenset(
    name.split()[0] for name in (*SEARCH_URLS, *_SEARCH_ALIASES, *_SPOKEN_SITES) if search_site(name)
)


def search_url(site: str, query: str) -> str | None:
    """The site search URL for `query`, or None when the site/query is unsafe or too long."""
    key = search_site(site)
    q = " ".join(str(query).split())
    if key is None or not q or len(q) > MAX_SEARCH_QUERY or not q.isprintable():
        return None
    url = SEARCH_URLS[key].format(q=quote_plus(q))
    if len(url) > _MAX_SEARCH_URL:
        return None
    return url


def browser_name(name: str) -> str | None:
    words = " ".join(name.lower().split())
    while True:
        before = words
        words = re.sub(r"^(?:my|the) ", "", words)
        words = re.sub(r" (?:browser|app|application)$", "", words)
        if words == before:
            break
    browser = _BROWSER_ALIASES.get(words, words)
    return browser if browser in BROWSERS else None


def instant_link(name: str) -> str | None:
    """Recognize explicit schemes even when invalid, so the planner never retries them.

    A bare name becomes an HTTPS link if it is a curated site name or a host
    whose top-level domain is real (IANA root zone). "budget.csv" and "Notes"
    stay names for the client to resolve as an app or folder.
    """
    if site := site_url(name):
        return site
    host = re.split(r"[/#?]", name, maxsplit=1)[0]
    domain, _, port = host.partition(":")
    # Preserve bundle identifiers and common local names such as Notes.app.
    local = domain.lower().startswith(("com.", "org.", "net.", "io.")) and domain.count(".") >= 2
    local |= domain.lower().endswith((".app", ".exe", ".txt", ".md", ".pdf", ".docx", ".xlsx"))
    real = domain.rpartition(".")[2].lower() in TLDS
    if not local and real and _DOMAIN.fullmatch(domain) and (not port or port.isdecimal()):
        return "https://" + name
    if SCHEME.match(name):
        return name
    return None


def browser_link_error(name: str) -> str | None:
    error = link_error(name)
    if error is not None:
        return error
    if name.partition(":")[0].lower() not in {"http", "https"} or not SCHEME.match(name):
        return WEB_ONLY
    return None


def link_error(name: str) -> str | None:
    """Plain app and folder names are resolved by the client as before."""
    name = name.strip()
    if not SCHEME.match(name):
        return None
    scheme = name.partition(":")[0].lower()
    if scheme not in ALLOWED_SCHEMES:
        return REFUSED
    if re.search(r'[\s\\"<>]|%(?![0-9a-fA-F]{2})', name) or not unquote(name).isprintable():
        return INVALID
    if scheme == "tg":
        return None if _TG_LINK.fullmatch(name) else INVALID
    if scheme == "sms":
        return None if _SMS_LINK.fullmatch(name) else INVALID
    if scheme == "imessage":
        return None if _IMESSAGE_LINK.fullmatch(name) else INVALID
    try:
        url = urlsplit(name)
        if url.scheme == "mailto":
            # Only ordinary draft fields. Never allow arbitrary mail-client options.
            if name[7:].startswith("//") or "#" in name or not re.fullmatch(r"[^@/:,;?&%]+@[\w.-]+", url.path):
                return INVALID
            if url.query and any(
                field.partition("=")[0].lower() not in {"subject", "body"} or "=" not in field
                for field in url.query.split("&")
            ):
                return INVALID
        elif not url.hostname or "@" in url.netloc or "%" in url.netloc or url.port == 0 or url.netloc.endswith(":"):
            return INVALID
    except ValueError:
        return INVALID
    return None
