"""Wave-2 integration checks for cross-seam error messages.

The planner (RASH-33) and the Mac client (RASH-29) emit `background_pointer`
and `background_app_hidden` for honest Background refusals. Instant requests
surface the client error through Session.INSTANT_ERRORS, so both codes need
friendly, actionable entries (mentioning Background mode and Drive mode)
instead of the raw `code: detail` string.
"""

from __future__ import annotations

from rashy.server.session import Session


def test_instant_errors_cover_background_refusals_with_drive_guidance():
    for code in ("background_pointer", "background_app_hidden"):
        message = Session.INSTANT_ERRORS[code]
        low = message.lower()
        assert code not in low, message
        assert "background" in low, message
        assert "drive mode" in low, message
        assert "element line" not in low, message
        assert len(message) <= 120, message
