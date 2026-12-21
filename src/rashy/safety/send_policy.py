"""Explicit-send policy (user playbook 2026-12-21).

Sending a message or email the user explicitly told Rashy to send does not
need an extra confirmation, provided the recipient and the content were both
verified:

- the user's own instruction names one unambiguous recipient and the exact
  text to send (quoted, after "saying", or after a colon). Draft/write
  requests, vague recipients ("him", "the team"), "send this email" and
  instructions touching money, credentials, deleting or public posting never
  qualify;
- the current accessibility table shows the recipient in the thread header /
  To field / window title (outside the text being composed), and the composer
  field's value equals the requested text exactly.

Anything the gate cannot verify this way keeps the existing confirmation.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Iterable, Sequence

from ..commands import element_names
from ..decide.local import risky

MAX_CONTENT_CHARS = 200
MAX_RECIPIENT_CHARS = 64
SEND_BUTTON_NAMES = re.compile(
    r"(?i)^(?:send|send message|send email|send e-?mail|send mail|send sms|send text|"
    r"send imessage|send now|send it|send reply|send draft)$"
)
_TEXT_ROLES = {
    "AXTextField",
    "AXTextArea",
    "AXSearchField",
    "AXComboBox",
    "AXSecureTextField",
    "field",
    "combobox",
    "document",
}
# Payload words in the instruction itself (the requested content is checked
# separately) that make an explicit-send task ineligible.
_OTHER_RISK = re.compile(
    r"(?i)(?:\b(?:money|cash|amount|pay|pays|paying|payment|transfer|wire|invoice|bank|"
    r"iban|swift|credit|debit|card|bitcoin|btc|crypto|wallet|seed|password|passcode|"
    r"passphrase|otp|pin|code|secret|token|delete|remove|erase|trash|format|post|tweet|"
    r"publish|story|purchase|buy|order|refund|donate|deposit|withdraw)\b|[$€£₹¥])"
)
_BANNED_RECIPIENTS = {
    "him",
    "her",
    "them",
    "they",
    "it",
    "this",
    "that",
    "these",
    "those",
    "someone",
    "somebody",
    "anyone",
    "anybody",
    "everyone",
    "everybody",
    "whoever",
    "whomever",
    "people",
    "team",
    "group",
    "chat",
    "thread",
    "channel",
    "all",
    "us",
    "me",
    "myself",
    "you",
    "yourself",
    "nobody",
    "other",
    "others",
}
_VAGUE_CONTENT = {"this", "it", "that", "this email", "this message", "the message", "the email", "the draft", "them"}

_PREFIX = re.compile(
    r"^(?:(?:hey\s+|ok(?:ay)?\s+|hi\s+)?rashy[\s,]+)?(?:please\s+)?"
    r"(?:(?:can|could|would|will)\s+you\s+(?:please\s+)?)?",
    re.I,
)
_SEND_VERB = re.compile(r"^(?P<verb>send|text|message|email|e-mail|whatsapp|imessage|reply)\b(?P<rest>.*)$", re.I)
_TO_RECIPIENT = re.compile(
    r"\bto\s+(?P<rec>.+?)(?=\s+(?:saying|that\s+says|that\s+said|with|about|regarding|subject|body|message)\b|"
    r"\s*[:,]|$)",
    re.I,
)
_LEAD_RECIPIENT = re.compile(
    r"^\s+(?P<rec>.+?)(?=\s+(?:saying|that\s+says|that\s+said|with|about|regarding|subject|body|message)\b|"
    r"\s*[:,]|$)",
    re.I,
)
_QUOTED = re.compile(r'"([^"]+)"|“([^”]+)”|‘([^’]+)’')
_AFTER_TRIGGER = re.compile(
    r"\b(?:saying|that\s+says|that\s+said|with\s+(?:the\s+)?(?:message|body|text)|body)\b[:\s]+(?P<c>.+)$",
    re.I,
)
_AFTER_COLON = re.compile(r":\s*(?P<c>.+)$")


@dataclass(frozen=True)
class SendIntent:
    verb: str
    recipient: str
    content: str


@dataclass(frozen=True)
class SendContext:
    """What the gate needs to judge an explicit send: the parsed user intent
    and a snapshot of the current accessibility elements."""

    intent: SendIntent
    elements: tuple[dict, ...] = ()


def _is_secure(el: dict) -> bool:
    return "secure" in f"{el.get('role') or ''} {el.get('subrole') or ''}".lower()


def _is_text_input(el: dict) -> bool:
    return not _is_secure(el) and str(el.get("role") or "") in _TEXT_ROLES


def _clean_recipient(raw: str) -> str | None:
    rec = " ".join(raw.strip().strip("\"'“”‘’").split())
    rec = rec.rstrip(".,;:!?").strip()
    if not rec or len(rec) > MAX_RECIPIENT_CHARS:
        return None
    words = [w.strip(".,;:!?\"'()[]{}").lower() for w in rec.split()]
    if not all(words):
        return None
    if any(w in _BANNED_RECIPIENTS for w in words):
        return None
    low = f" {' '.join(words)} "
    if any(tok in low for tok in (" and ", " or ", "&", ",", "/", ";")):
        return None
    if any(w in {"the", "a", "an"} for w in words) and len(words) <= 2:
        return None
    for w in words:
        if not any(ch.isalnum() or ch in "@.+-_'" for ch in w):
            return None
    return rec


def _clean_content(raw: str) -> str | None:
    text = raw.strip()
    if len(text) >= 2 and text[0] == text[-1] and text[0] in "\"'“”‘’":
        text = text[1:-1].strip()
    if not text or len(text) > MAX_CONTENT_CHARS:
        return None
    if text.lower().strip(".!?") in _VAGUE_CONTENT:
        return None
    if text.startswith("..."):
        return None
    return text


def _extract_content(rest: str) -> str | None:
    quotes = [next(g for g in m.groups() if g is not None) for m in _QUOTED.finditer(rest)]
    if quotes:
        # The last quoted span is the message body when a recipient line has none quoted.
        content = _clean_content(quotes[-1])
        if content:
            return content
    m = _AFTER_TRIGGER.search(rest)
    if m:
        content = _clean_content(m.group("c"))
        if content:
            return content
    m = _AFTER_COLON.search(rest)
    if m:
        content = _clean_content(m.group("c"))
        if content:
            return content
    return None


def parse_send_intent(task: str) -> SendIntent | None:
    """A narrow imperative instruction to send one message or email with an
    explicit recipient and explicit text, else None.

    Draft/write/compose requests, public posting, "send this email", pronouns,
    groups and multiple recipients never parse: those keep the confirmation.
    """
    if not isinstance(task, str):
        return None
    text = " ".join(task.strip().split())
    if not text:
        return None
    if re.match(r"(?i)^(?:draft|write|compose|prepare)\b", text):
        return None
    prefix = _PREFIX.match(text)
    body = text[prefix.end() :] if prefix else text
    m = _SEND_VERB.match(body)
    if not m:
        return None
    verb = m.group("verb").lower()
    rest = m.group("rest")
    rec_m = _TO_RECIPIENT.search(rest) or _LEAD_RECIPIENT.search(rest)
    if not rec_m:
        return None
    recipient = _clean_recipient(rec_m.group("rec"))
    if recipient is None:
        return None
    content = _extract_content(rest)
    if content is None:
        return None
    instruction = text
    if content in instruction:
        instruction = instruction.replace(content, " ")
    if _OTHER_RISK.search(instruction):
        return None
    # The content must not be the same text as the recipient token (typing the
    # name into a field is not a message).
    if content.strip().lower() == recipient.strip().lower():
        return None
    return SendIntent(verb=verb, recipient=recipient, content=content)


def _mentions(haystack: str, recipient: str) -> bool:
    if not haystack or not recipient:
        return False
    rec = recipient.strip()
    if "@" in rec:
        pat = r"(?<![\w.@-])" + re.escape(rec.casefold()) + r"(?![\w.-])"
        return re.search(pat, haystack.casefold()) is not None
    digits = re.sub(r"\D", "", rec)
    if len(digits) >= 3 and not re.search(r"[^\W\d_]", rec, re.UNICODE):
        hay_digits = re.sub(r"\D", "", haystack)
        return digits in hay_digits
    pattern = r"(?<!\w)" + r"\s+".join(re.escape(p) for p in rec.split()) + r"(?!\w)"
    return re.search(pattern, haystack, re.I) is not None


def _element_texts(el: dict) -> list[str]:
    out = []
    for key in ("title", "label", "value", "ancestor", "dialog", "placeholder"):
        v = el.get(key)
        if isinstance(v, str) and v.strip():
            out.append(v.strip())
    return out


def _contains_content(haystack: str, content: str) -> bool:
    c = " ".join(content.split()).casefold()
    if len(c) < 4:
        return False
    return c in " ".join(haystack.split()).casefold()


def content_verified(intent: SendIntent, elements: Iterable[dict]) -> bool:
    """The composer (a non-secure text input in the accessibility table) holds
    exactly the requested text. AX values are capped at 200 characters, so a
    longer message cannot be verified this way."""
    want = intent.content.strip()
    if not want or len(want) > MAX_CONTENT_CHARS:
        return False
    for el in elements:
        if not isinstance(el, dict) or not _is_text_input(el):
            continue
        value = el.get("value")
        if isinstance(value, str) and value.strip() == want:
            return True
    return False


def recipient_verified(intent: SendIntent, elements: Iterable[dict]) -> bool:
    """Some element outside the composed body shows the recipient: the thread
    header, a contact chip, the window title, or the To field's value."""
    content = intent.content
    for el in elements:
        if not isinstance(el, dict) or _is_secure(el):
            continue
        texts = _element_texts(el)
        if not texts:
            continue
        if _is_text_input(el) and (el.get("value") or "").strip() == content.strip():
            continue  # the composer itself
        if any(_contains_content(t, content) for t in texts):
            continue  # a message body, not a header
        if any(_mentions(t, intent.recipient) for t in texts):
            return True
    return False


def explicit_send_verified(ctx: SendContext | None) -> bool:
    if ctx is None:
        return False
    return recipient_verified(ctx.intent, ctx.elements) and content_verified(ctx.intent, ctx.elements)


def is_send_button(el: object) -> bool:
    """A plain Send button (not in a dialog, not named for anything else)."""
    if not isinstance(el, dict):
        return False
    role = str(el.get("role") or "")
    if role not in ("AXButton", "AXMenuItem") and "button" not in role.lower():
        return False
    if el.get("dialog"):
        return False
    # "Send" is a risky word by design; the exact-name allowlist above is
    # what makes this a pure send button (not "Send money", "Delete", ...).
    return any(SEND_BUTTON_NAMES.fullmatch(" ".join(str(name).split())) for name in element_names(el))


def field_is_plain_composer(el: object) -> bool:
    """A non-secure text input whose own names carry no risk or credential word."""
    if not isinstance(el, dict) or not _is_text_input(el):
        return False
    if el.get("dialog"):
        return False
    return not any(risky(n) or "secure" in n.lower() for n in element_names(el))


def snapshot_elements(table) -> tuple[dict, ...]:
    """A compact tuple of element dicts from an ElementTable (or None)."""
    if table is None:
        return ()
    els = getattr(table, "elements", None)
    if isinstance(els, dict):
        return tuple(dict(e) for e in els.values() if isinstance(e, dict))
    if isinstance(els, Sequence):
        return tuple(dict(e) for e in els if isinstance(e, dict))
    return ()


__all__ = [
    "SendContext",
    "SendIntent",
    "content_verified",
    "explicit_send_verified",
    "field_is_plain_composer",
    "is_send_button",
    "parse_send_intent",
    "recipient_verified",
    "snapshot_elements",
]
