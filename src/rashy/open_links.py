"""URL rules for open. No DNS, network calls or application lookup."""

from __future__ import annotations

import re
from urllib.parse import unquote, urlsplit

from .tlds import TLDS

SCHEME = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")
# Never infer a web address from an absolute path or an application suffix.
_DOMAIN = re.compile(r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}", re.I | re.ASCII)
REFUSED = "open_scheme_refused: use an HTTP or HTTPS link or a mailto draft"
INVALID = "open_invalid_url: check the address and encode spaces as %20"
WEB_ONLY = "open_browser_requires_web_link: specify an HTTP or HTTPS link or a known site"
BROWSER_OPEN_CAPABILITY = "open.browser"
BROWSERS = ("brave", "chrome", "safari", "firefox", "edge", "arc", "opera", "vivaldi", "chromium")
_BROWSER_ALIASES = {"google chrome": "chrome", "mozilla firefox": "firefox", "microsoft edge": "edge"}
SITES = {
    "gmail": "https://mail.google.com",
    "youtube": "https://www.youtube.com",
    "github": "https://github.com",
    "x": "https://x.com",
    "twitter": "https://x.com",
    "google": "https://www.google.com",
    "calendar": "https://calendar.google.com",
    "drive": "https://drive.google.com",
    "maps": "https://maps.google.com",
    "reddit": "https://www.reddit.com",
    "linkedin": "https://www.linkedin.com",
    "amazon": "https://www.amazon.com",
    "whatsapp web": "https://web.whatsapp.com",
    "netflix": "https://www.netflix.com",
}


def browser_name(name: str) -> str | None:
    words = " ".join(name.lower().split())
    words = re.sub(r"^(?:my|the) ", "", words)
    words = re.sub(r" (?:browser|app|application)$", "", words)
    browser = _BROWSER_ALIASES.get(words, words)
    return browser if browser in BROWSERS else None


def instant_link(name: str) -> str | None:
    """Recognize explicit schemes even when invalid, so the planner never retries them.

    A bare name becomes an HTTPS link if it is a curated site name or a host
    whose top-level domain is real (IANA root zone). "budget.csv" and "Notes"
    stay names for the client to resolve as an app or folder.
    """
    if site := SITES.get(" ".join(name.lower().split())):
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
    if name.partition(":")[0].lower() not in {"http", "https", "mailto"}:
        return REFUSED
    if re.search(r'[\s\\"<>]|%(?![0-9a-fA-F]{2})', name) or not unquote(name).isprintable():
        return INVALID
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
