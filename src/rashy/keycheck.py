"""A saved API key the vendor rejects is treated like a missing one.

The app checks a pasted key before saving it (app/Sources/RashyCore/KeyCheck.swift);
a key saved by an older install, or one revoked later, was never checked
again. One free request (GET /models; /key for OpenRouter) reports 401/403
when the vendor refuses the key. Such a key is not handed to the safety
checker or speech-to-text: the brain runs the offline checker and speech on
this Mac instead (or its own speech-to-text does if it can) and says why.
No screenshot is sent, nothing is billed, and an unreachable vendor changes
nothing.
"""

from __future__ import annotations

import asyncio
import re

import httpx

VENDOR_LABELS = {
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Google",
    "openrouter": "OpenRouter",
    "deepseek": "DeepSeek",
    "groq": "Groq",
    "typesafe": "TypeSafe",
}


def label(vendor: str) -> str:
    return VENDOR_LABELS.get(vendor, vendor)


def _bearer(key: str) -> dict[str, str]:
    return {"authorization": f"Bearer {key}"}


# vendor -> (default base URL, check path, headers). Mirrors KeyCheck.swift.
_ROUTES = {
    "openai": ("https://api.openai.com/v1", "/models", _bearer),
    "openrouter": ("https://openrouter.ai/api/v1", "/key", _bearer),
    "anthropic": (
        "https://api.anthropic.com/v1",
        "/models",
        lambda key: {"x-api-key": key, "anthropic-version": "2023-06-01"},
    ),
    "gemini": ("https://generativelanguage.googleapis.com/v1beta", "/models", lambda key: {"x-goog-api-key": key}),
    "deepseek": ("https://api.deepseek.com", "/models", _bearer),
    "groq": ("https://api.groq.com/openai/v1", "/models", _bearer),
}


def request(vendor: str, key: str, base_url: str | None = None) -> tuple[str, dict[str, str]] | None:
    """The check request (url, headers) for a vendor key; None when this
    vendor has no check or no key was given."""
    route = _ROUTES.get(vendor)
    if route is None or not key or not key.strip():
        return None
    base, path, headers = route
    return (base_url or base).rstrip("/") + path, headers(key.strip())


def refusal(vendor: str, status: int) -> int | None:
    """The rejected status, or None when it does not say the key is bad."""
    if status in (401, 403):
        return status
    if vendor == "gemini" and status == 400:  # Gemini answers 400 API_KEY_INVALID
        return status
    return None


async def key_refused(
    vendor: str,
    key: str,
    base_url: str | None = None,
    *,
    timeout: float = 3.0,
    transport: httpx.AsyncBaseTransport | None = None,
) -> int | None:
    """HTTP status when `vendor` rejects `key` (401/403, Gemini 400);
    None when it accepts it, is unreachable or answers something else."""
    req = request(vendor, key, base_url)
    if req is None:
        return None
    url, headers = req
    try:
        async with httpx.AsyncClient(timeout=timeout, transport=transport) as client:
            response = await client.get(url, headers=headers)
    except Exception:
        return None
    return refusal(vendor, response.status_code)


async def refused_keys(cfg, specs) -> dict[str, int]:
    """Probe the key vendors named by `specs` (planner, decider, speech...)
    whose key is present; {vendor: HTTP status} for the ones refused."""
    from .config import key_vendor

    wanted: dict[str, tuple[str, str | None]] = {}
    for spec in specs:
        vendor = key_vendor(spec)
        if vendor is None or vendor in wanted or vendor not in _ROUTES:
            continue
        key = cfg.api_key(vendor)
        if not key:
            continue
        try:
            base = cfg.base_url(vendor) or None
        except Exception:
            base = None
        wanted[vendor] = (key, base)
    if not wanted:
        return {}
    results = await asyncio.gather(*(key_refused(vendor, key, base) for vendor, (key, base) in wanted.items()))
    return {vendor: status for vendor, status in zip(wanted, results) if status is not None}


def auth_rejection(exc: BaseException, vendor: str | None = None) -> int | None:
    """The HTTP status when `exc` says the vendor refused the API key.

    Reads httpx errors, ProviderError.status and the "HTTP 401" text in a
    RuntimeError or MalformedDecision from the deciders and speech-to-text.
    """
    status = getattr(exc, "status", None)
    if type(status) is not int and isinstance(exc, httpx.HTTPStatusError):
        status = exc.response.status_code
    if type(status) is not int:
        match = re.search(r"\bHTTP\s+(\d{3})\b", str(exc))
        if match:
            status = int(match.group(1))
    if type(status) is not int:
        return None
    if status in (401, 403):
        return status
    if vendor == "gemini" and status == 400:
        return status
    return None


class STTKeyRejected(RuntimeError):
    """Speech-to-text is not attempted: its vendor rejected the saved key."""

    def __init__(self, vendor: str, status: int):
        self.vendor, self.status = vendor, status
        super().__init__(f"{label(vendor)} rejected the saved API key (HTTP {status})")


def rejection_notice(jobs: dict[str, tuple[str, int]]) -> str | None:
    """One plain sentence for the app's What happened card, or None."""
    if not jobs:
        return None
    groups: dict[tuple[str, int], list[str]] = {}
    for job, key in (("decider", "the safety check uses the offline checker"), ("stt", "speech-to-text uses this Mac")):
        if job in jobs:
            groups.setdefault(jobs[job], []).append(key)
    clauses = []
    for (vendor, status), fallbacks in groups.items():
        clauses.append(
            f"{label(vendor)} rejected the saved API key (HTTP {status}); " + " and ".join(fallbacks) + " instead"
        )
    return ". ".join(clauses) + ". Replace or remove the key in Settings > Models."
