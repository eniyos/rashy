"""Decider registry.

Specs:
  local                          offline heuristics (default, no network)
  openai:gpt-6-luna              OpenAI Decisions API
  gemini-decision[:<model>]      Google Gemini Decisions API (gemini-decision-2
                                 by default, or gemini-decision-1); also
                                 spelled gemini:gemini-decision-2
  structured:<provider spec>     JSON answers from any provider, e.g.
                                 structured:openrouter:google/gemini-2.5-flash
  jev[:<model>]                  TypeSafe Jev (optional)
  jev:openrouter:<model>         Jev through OpenRouter's Decisions API,
                                 e.g. jev:openrouter:typesafe/jev-1.14
  nemotron[:<model>]             NVIDIA Nemotron 3.5 Decision on your own
                                 vLLM or SGLang server (text only, no key)
"""

from __future__ import annotations

import importlib
import inspect

from ..config import Config, ConfigError, key_vendor, split_spec
from ..keycheck import auth_rejection
from ..providers import instantiate
from .base import Answer, Decider, Question
from .local import LocalDecider

__all__ = [
    "get_decider",
    "guarded_decider",
    "guard_decider",
    "GuardedDecider",
    "Answer",
    "Decider",
    "Question",
    "DECIDERS",
]

DECIDERS: dict[str, str] = {
    "local": "local",
    "heuristic": "local",
    "none": "local",
    "fake": "fake",
    "openai": "openai_decisions",
    "openai-decisions": "openai_decisions",
    "decisions": "openai_decisions",
    "gemini-decision": "gemini_decisions",
    # gemini:gemini-decision-2, spelled like openai:gpt-6-luna (public #1564, VIKSIT-GARG).
    "gemini": "gemini_decisions",
    "structured": "structured",
    "jev": "jev",
    "typesafe": "jev",
    "nemotron": "nemotron",
}


def get_decider(spec: str, config: Config | None = None) -> Decider:
    config = config or Config()
    kind, rest = split_spec(spec)
    mod_name = DECIDERS.get(kind)
    if mod_name is None:
        raise ConfigError(f"unknown decider {kind!r}; known: {', '.join(sorted(DECIDERS))}")
    try:
        module = importlib.import_module(f"{__name__}.{mod_name}")
    except ModuleNotFoundError as exc:
        raise ConfigError(f"decider {kind!r} is not available in this build ({exc.name})") from exc
    return instantiate(module, "Decider", rest, config)


class GuardedDecider:
    """A decider whose vendor refuses its saved key (HTTP 401/403) falls back
    to the offline checker and stops calling the vendor, as if no key were
    set. Every hosted decider call goes through here: a rejected key must not
    leave step_done and risk returning nothing (an unverified task whose
    cause is lost) or keep sending 401s on every risk check and page.
    `on_reject` is told once, with the vendor and status (it may be async)."""

    def __init__(self, inner: Decider, vendor: str, config: Config, on_reject=None):
        self.inner = inner
        self.vendor = vendor
        self.config = config
        self.on_reject = on_reject
        self.name = getattr(inner, "name", "decider")
        self._fallback = LocalDecider()

    async def decide(self, questions, **kwargs):
        if self.config.rejected_keys.get(self.vendor):
            return await self._fallback.decide(questions, **kwargs)
        try:
            return await self.inner.decide(questions, **kwargs)
        except Exception as exc:
            status = auth_rejection(exc, self.vendor)
            if status is None:
                raise
            first = not self.config.rejected_keys.get(self.vendor)
            self.config.rejected_keys[self.vendor] = status
            self.name = self._fallback.name
            if first and self.on_reject is not None:
                result = self.on_reject(self.vendor, status)
                if inspect.isawaitable(result):
                    await result
            return await self._fallback.decide(questions, **kwargs)


def guard_decider(decider: Decider, spec: str, config: Config, on_reject=None) -> Decider:
    """Wrap an already built decider for the key vendor `spec` reads."""
    vendor = key_vendor(spec)
    if vendor is None:
        return decider
    return GuardedDecider(decider, vendor, config, on_reject=on_reject)


def guarded_decider(spec: str, config: Config | None = None, on_reject=None) -> Decider:
    """get_decider(spec, config), with a saved key the vendor rejects handled
    like a missing one (see GuardedDecider)."""
    config = config or Config()
    return guard_decider(get_decider(spec, config), spec, config, on_reject=on_reject)
