#!/bin/sh
# Capture Rashy UI screenshots into ../.scratch/ui/, each cropped to a
# Rashy-owned window (the demo stage or an app window), never the desktop.
#
#   scripts/ui-shots.sh [overlay|windows|all]
#
# Windows and the buddy-state sheet are drawn by the app itself into a PNG
# (`--shot NAME --out FILE`), so they need no screen recording grant. The live
# overlay states use `rashy-client overlay-demo` over its own backdrop and are
# captured with `screencapture`, so those few files do need that one grant.
set -eu
cd "$(dirname "$0")/.."
OUT="../.scratch/ui"
mkdir -p "$OUT"
RASHY_CLIENT=".build/debug/rashy-client"
APP=".build/debug/RashyApp"
WHAT="${1:-all}"
FRAME="$(mktemp -t ffframe)"

shot_overlay() {  # state theme delay
  "$RASHY_CLIENT" overlay-demo --state "$1" --theme "$2" --seconds "$(echo "$3 + 1.5" | bc)" --frame-file "$FRAME" >/dev/null 2>&1 &
  pid=$!
  sleep "$3"
  screencapture -x -R "$(cat "$FRAME")" "$OUT/overlay-$1-$2.png"
  wait "$pid" 2>/dev/null || true
  echo "$OUT/overlay-$1-$2.png"
}

shot_sheet() {  # theme
  "$APP" --shot companion --theme "$1" --out "$OUT/buddy-states-$1.png" >/dev/null
  echo "$OUT/buddy-states-$1.png"
}

shot_window() {  # name theme
  "$APP" --shot "$1" --theme "$2" --out "$OUT/$1-$2.png" >/dev/null
  echo "$OUT/$1-$2.png"
}

if [ "$WHAT" = overlay ] || [ "$WHAT" = all ]; then
  for theme in light dark; do shot_sheet "$theme"; done
  shot_overlay listening light 1.6
  shot_overlay thinking light 1.6
  shot_overlay working light 1.05
  shot_overlay waiting light 2.4
  shot_overlay waiting dark 2.4
  shot_overlay paused light 1.6
  shot_overlay error light 1.0
  shot_overlay done light 2.0
fi
if [ "$WHAT" = windows ] || [ "$WHAT" = all ]; then
  for theme in light dark; do
    for w in popover popover-demo onboarding onboarding-model onboarding-share onboarding-permissions onboarding-voice onboarding-modes onboarding-try disclosure settings settings-safety history; do shot_window "$w" "$theme"; done
  done
fi
rm -f "$FRAME"
