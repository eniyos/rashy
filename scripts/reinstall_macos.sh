#!/bin/sh
# Clean reinstall of Rashy on this Mac from HEAD (macOS, Apple silicon).
#
#   scripts/reinstall_macos.sh                    build dist/Rashy.dmg, check, clean-install, launch
#   scripts/reinstall_macos.sh --no-build         use the existing dist/Rashy.dmg
#   scripts/reinstall_macos.sh --dmg PATH         use an existing DMG (no build)
#   scripts/reinstall_macos.sh --keep-data        keep prefs, state, logs and models (replace app only)
#   scripts/reinstall_macos.sh --reset-permissions  also run: tccutil reset All ai.rashy.app
#   scripts/reinstall_macos.sh --skip-check       skip scripts/check_dmg.sh
#   scripts/reinstall_macos.sh --no-launch        install and verify without launching
#   scripts/reinstall_macos.sh --dry-run          print the plan and change nothing
#
# Removes only Rashy's own installed app, preferences, logs and state:
#   /Applications/Rashy.app
#   ~/Library/Preferences/ai.rashy.app*.plist
#   ~/Library/Preferences/rashy.tests.*.plist
#   ~/Library/Application Support/Rashy  (keeps signing-keychain.pass when present)
#   ~/Library/Logs/Rashy
#   ~/.rashy
# Keeps the Keychain item(s) for service ai.rashy.app and the local signing
# keychain ~/Library/Keychains/rashy-signing.keychain-db untouched. Never
# reads or prints keychain secrets, and never touches ~/rashy clones or
# unrelated files. The installed app is verified (codesign, Info.plist,
# bundled brain manifest version and commit) and then launched; when the Mac
# is already onboarded the script waits for the bundled brain to listen.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
APP_DEST="/Applications/Rashy.app"
BUNDLE_ID="$(plutil -extract bundle_id raw -o - "$ROOT/identity.json" 2>/dev/null || true)"
[ -n "$BUNDLE_ID" ] || { echo "error: cannot read bundle_id from $ROOT/identity.json" >&2; exit 1; }
PREFS_DIR="$HOME/Library/Preferences"
PREFS_PLIST="$PREFS_DIR/ai.rashy.app.plist"
SUPPORT="$HOME/Library/Application Support/Rashy"
LOGS="$HOME/Library/Logs/Rashy"
STATE="$HOME/.rashy"
BRAIN_LOG="$LOGS/brain.log"
BRAIN_PORT=8765
BRAIN_TIMEOUT="${RASHY_BRAIN_TIMEOUT:-30}"
DMG=""
NO_BUILD=0
KEEP_DATA=0
RESET_PERMISSIONS=0
SKIP_CHECK=0
NO_LAUNCH=0
DRY_RUN=0

step() { printf '\n==> %s\n' "$1"; }
say() { printf '    %s\n' "$1"; }
fail() { printf '\nerror: %s\n' "$1" >&2; exit 1; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dmg)
      [ "$#" -ge 2 ] || fail "--dmg needs a path"
      DMG="$2"
      shift 2
      ;;
    --no-build) NO_BUILD=1; shift ;;
    --keep-data) KEEP_DATA=1; shift ;;
    --reset-permissions) RESET_PERMISSIONS=1; shift ;;
    --skip-check) SKIP_CHECK=1; shift ;;
    --no-launch) NO_LAUNCH=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) sed -n '2,25p' "$0"; exit 0 ;;
    *) fail "unknown option: $1 (see --help)" ;;
  esac
done

[ "$(uname -s)" = Darwin ] || fail "Rashy runs on macOS only."
[ "$(uname -m)" = arm64 ] || fail "the bundled runtime is Apple silicon only; run this on an Apple silicon Mac."

if [ -n "$DMG" ]; then
  case "$DMG" in
    /*) ;;
    *) DMG="$(pwd)/$DMG" ;;
  esac
  [ -f "$DMG" ] || fail "no DMG at $DMG"
  BUILD_NEEDED=0
elif [ "$NO_BUILD" = 1 ]; then
  DMG="$ROOT/dist/Rashy.dmg"
  [ -f "$DMG" ] || fail "no DMG at $DMG (run scripts/build_dmg.sh or pass --dmg PATH)"
  BUILD_NEEDED=0
else
  DMG="$ROOT/dist/Rashy.dmg"
  BUILD_NEEDED=1
fi

installed_pids() {
  ps -axo pid=,command= | awk -v app="$APP_DEST" '
    $2 == app "/Contents/MacOS/Rashy" || index($2, app "/Contents/Resources/brain/") == 1 { print $1 }'
}
installed_app_pid() {
  ps -axo pid=,command= | awk -v exe="$APP_DEST/Contents/MacOS/Rashy" '$2 == exe { print $1; exit }'
}
installed_brain_pids() {
  ps -axo pid=,command= | awk -v dir="$APP_DEST/Contents/Resources/brain/" 'index($2, dir) == 1 { print $1 }'
}

if [ "$DRY_RUN" = 1 ]; then
  step "Dry run (nothing will be changed)"
  if [ "$BUILD_NEEDED" = 1 ]; then
    say "would build from HEAD $(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown): $DMG"
  else
    say "would use DMG: $DMG"
  fi
  if [ -f "$DMG" ] && command -v shasum >/dev/null 2>&1; then
    say "DMG sha256: $(shasum -a 256 "$DMG" | awk '{print $1}')"
  fi
  if [ -d "$APP_DEST" ]; then
    now_version="$(plutil -extract CFBundleShortVersionString raw -o - "$APP_DEST/Contents/Info.plist" 2>/dev/null || echo unknown)"
    now_commit="$(plutil -extract rashy.commit raw -o - "$APP_DEST/Contents/Resources/brain/manifest.json" 2>/dev/null || echo unknown)"
    say "installed now: $APP_DEST (version $now_version, brain commit $now_commit)"
  else
    say "installed now: none at $APP_DEST"
  fi
  pids="$(installed_pids)"
  if [ -n "$pids" ]; then
    say "would quit installed Rashy process(es): $(printf '%s' "$pids" | tr '\n' ' ')"
  else
    say "no installed Rashy process is running"
  fi
  if [ "$SKIP_CHECK" = 0 ]; then
    say "would run: scripts/check_dmg.sh $DMG"
  else
    say "would skip scripts/check_dmg.sh (--skip-check)"
  fi
  if [ "$KEEP_DATA" = 1 ]; then
    say "would remove only $APP_DEST (--keep-data keeps prefs, logs and state)"
  else
    say "would remove $APP_DEST"
    prefs_found=0
    for f in "$PREFS_DIR"/ai.rashy.app*.plist "$PREFS_DIR"/rashy.tests.*.plist; do
      [ -e "$f" ] || continue
      say "would remove $f"
      prefs_found=1
    done
    [ "$prefs_found" = 1 ] || say "no Rashy preference files matched in $PREFS_DIR"
    if [ -d "$SUPPORT" ]; then
      say "would clean $SUPPORT except signing-keychain.pass (when present)"
    else
      say "$SUPPORT is not present"
    fi
    say "would remove $LOGS (if present)"
    say "would remove $STATE (if present)"
  fi
  if [ "$RESET_PERMISSIONS" = 1 ]; then
    say "would run: tccutil reset All $BUNDLE_ID"
  fi
  say "would keep untouched: Keychain items for service $BUNDLE_ID and ~/Library/Keychains/rashy-signing.keychain-db"
  say "would install via ditto from $DMG to $APP_DEST"
  if [ -d "$APP_DEST" ] || [ -f "$DMG" ]; then
    say "would verify: codesign --verify --strict --deep, Info.plist version, brain manifest version + commit == HEAD"
  fi
  if [ "$NO_LAUNCH" = 1 ]; then
    say "would not launch (--no-launch)"
  else
    say "would launch $APP_DEST and wait for brain listening on ws://127.0.0.1:$BRAIN_PORT/v1/session (when onboarded)"
  fi
  exit 0
fi

# ---------------------------------------------------------------- build + check
if [ "$BUILD_NEEDED" = 1 ]; then
  step "Build $DMG from HEAD"
  START=$(date +%s)
  "$ROOT/scripts/build_dmg.sh"
  END=$(date +%s)
  say "built in $((END - START)) s"
fi
[ -f "$DMG" ] || fail "no DMG at $DMG"

if [ "$SKIP_CHECK" = 0 ]; then
  step "Check $DMG"
  "$ROOT/scripts/check_dmg.sh" "$DMG"
else
  step "Check $DMG"
  say "skipped (--skip-check)"
fi

# ---------------------------------------------------------------- stop old app
step "Quit Rashy and its bundled brain"
pids="$(installed_pids)"
if [ -n "$pids" ]; then
  # Terminate only processes started from /Applications/Rashy.app; the app
  # keeps its settings and history on disk as it changes.
  # shellcheck disable=SC2086
  kill -TERM $pids 2>/dev/null || true
  i=0
  while [ -n "$(installed_pids)" ] && [ "$i" -lt 40 ]; do
    sleep 0.25
    i=$((i + 1))
  done
  pids="$(installed_pids)"
  if [ -n "$pids" ]; then
    # shellcheck disable=SC2086
    kill -KILL $pids 2>/dev/null || true
    sleep 0.5
  fi
  [ -z "$(installed_pids)" ] || fail "could not stop installed Rashy (pids: $(installed_pids | tr '\n' ' '))"
  say "stopped installed Rashy"
else
  say "Rashy is not running"
fi

# ---------------------------------------------------------------- clean
step "Remove installed Rashy app and state"
say "keeping: Keychain items for service $BUNDLE_ID and ~/Library/Keychains/rashy-signing.keychain-db (untouched)"
if [ "$KEEP_DATA" = 1 ]; then
  if [ -e "$APP_DEST" ]; then
    rm -rf "$APP_DEST"
    say "removed $APP_DEST"
  else
    say "$APP_DEST was not installed"
  fi
  say "kept prefs, logs and state (--keep-data)"
else
  if [ -e "$APP_DEST" ]; then
    rm -rf "$APP_DEST"
    say "removed $APP_DEST"
  else
    say "$APP_DEST was not installed"
  fi
  defaults delete "$BUNDLE_ID" >/dev/null 2>&1 || true
  removed_any=0
  for f in "$PREFS_DIR"/ai.rashy.app*.plist "$PREFS_DIR"/rashy.tests.*.plist; do
    [ -e "$f" ] || continue
    rm -f "$f"
    say "removed $f"
    removed_any=1
  done
  [ "$removed_any" = 1 ] || say "no Rashy preference files to remove"
  if [ -d "$SUPPORT" ]; then
    for entry in "$SUPPORT"/* "$SUPPORT"/.[!.]* "$SUPPORT"/..?*; do
      [ -e "$entry" ] || [ -L "$entry" ] || continue
      base="${entry##*/}"
      if [ "$base" = "signing-keychain.pass" ]; then
        say "kept $entry (local signing keychain password file)"
        continue
      fi
      rm -rf "$entry"
      say "removed $entry"
    done
    rmdir "$SUPPORT" 2>/dev/null || true
  else
    say "$SUPPORT was not present"
  fi
  if [ -e "$LOGS" ]; then
    rm -rf "$LOGS"
    say "removed $LOGS"
  else
    say "$LOGS was not present"
  fi
  if [ -e "$STATE" ]; then
    rm -rf "$STATE"
    say "removed $STATE"
  else
    say "$STATE was not present"
  fi
fi
if [ "$RESET_PERMISSIONS" = 1 ]; then
  step "Reset macOS permissions for $BUNDLE_ID"
  tccutil reset All "$BUNDLE_ID" || true
  say "tccutil reset All $BUNDLE_ID"
fi

# ---------------------------------------------------------------- install
step "Install to $APP_DEST"
MNT="$ROOT/build/reinstall/mnt"
rm -rf "$MNT"
mkdir -p "$MNT"
cleanup_mount() {
  hdiutil detach -quiet "$MNT" 2>/dev/null || hdiutil detach -quiet -force "$MNT" 2>/dev/null || true
}
trap cleanup_mount EXIT INT TERM
hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$MNT" "$DMG"
[ -d "$MNT/Rashy.app" ] || fail "the DMG has no Rashy.app at its root"
ditto "$MNT/Rashy.app" "$APP_DEST"
cleanup_mount
trap - EXIT INT TERM
say "installed $APP_DEST"

# ---------------------------------------------------------------- verify
step "Verify installed app"
[ -d "$APP_DEST" ] || fail "no app at $APP_DEST"
codesign --verify --strict --deep "$APP_DEST" || fail "codesign --verify failed for $APP_DEST"
SIG="$(codesign -dv "$APP_DEST" 2>&1 | grep -E '^(Identifier|Signature|Authority)=' | tr '\n' ' ' || true)"
VERSION="$(plutil -extract CFBundleShortVersionString raw -o - "$APP_DEST/Contents/Info.plist" 2>/dev/null || true)"
GOT_ID="$(plutil -extract CFBundleIdentifier raw -o - "$APP_DEST/Contents/Info.plist" 2>/dev/null || true)"
[ -n "$VERSION" ] || fail "Info.plist has no CFBundleShortVersionString"
[ "$GOT_ID" = "$BUNDLE_ID" ] || fail "Info.plist bundle id is '$GOT_ID', expected $BUNDLE_ID"
MANIFEST="$APP_DEST/Contents/Resources/brain/manifest.json"
[ -f "$MANIFEST" ] || fail "no bundled brain manifest at $MANIFEST"
BRAIN_VERSION="$(plutil -extract rashy.version raw -o - "$MANIFEST" 2>/dev/null || true)"
BRAIN_COMMIT="$(plutil -extract rashy.commit raw -o - "$MANIFEST" 2>/dev/null || true)"
PY_VERSION="$(plutil -extract runtime.python raw -o - "$MANIFEST" 2>/dev/null || true)"
[ -n "$BRAIN_COMMIT" ] || fail "the bundled brain manifest has no rashy.commit"
[ "$BRAIN_VERSION" = "$VERSION" ] || fail "app version $VERSION differs from bundled brain version $BRAIN_VERSION"
HEAD_COMMIT="$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || true)"
if [ -n "$HEAD_COMMIT" ] && [ "$BRAIN_COMMIT" != "$HEAD_COMMIT" ]; then
  fail "bundled brain commit $BRAIN_COMMIT does not match HEAD $HEAD_COMMIT (rebuild the DMG from HEAD)"
fi
[ -x "$APP_DEST/Contents/Resources/brain/python/bin/python3" ] || fail "no bundled Python runtime in $APP_DEST"
say "codesign: $SIG"
say "version: $VERSION (brain $BRAIN_VERSION, Python $PY_VERSION)"
say "brain commit: $BRAIN_COMMIT (matches HEAD)"

# ---------------------------------------------------------------- launch
if [ "$NO_LAUNCH" = 1 ]; then
  step "Launch skipped (--no-launch)"
  exit 0
fi
step "Launch Rashy"
LOG_ID_BEFORE=""
LOG_SIZE_BEFORE=0
if [ -f "$BRAIN_LOG" ]; then
  LOG_ID_BEFORE="$(stat -f '%d:%i' "$BRAIN_LOG" 2>/dev/null || true)"
  LOG_SIZE_BEFORE="$(wc -c < "$BRAIN_LOG" | tr -d ' ')"
fi
open "$APP_DEST"
i=0
APP_PID=""
while [ "$i" -lt 60 ]; do
  APP_PID="$(installed_app_pid)"
  [ -n "$APP_PID" ] && break
  sleep 0.25
  i=$((i + 1))
done
[ -n "$APP_PID" ] || fail "Rashy did not start (no $APP_DEST/Contents/MacOS/Rashy process)"

ONBOARDED="$(plutil -extract onboarded raw -o - "$PREFS_PLIST" 2>/dev/null || true)"
case "$ONBOARDED" in
  1|true|TRUE|yes|YES) IS_ONBOARDED=1 ;;
  *) IS_ONBOARDED=0 ;;
esac

if [ "$IS_ONBOARDED" = 0 ]; then
  sleep 1
  APP_PID="$(installed_app_pid)"
  [ -n "$APP_PID" ] || fail "Rashy exited right after launch (see $BRAIN_LOG)"
  step "Status"
  say "app:         pid $APP_PID ($APP_DEST)"
  say "version:     $VERSION; brain commit $BRAIN_COMMIT"
  say "onboarding:  not complete — Rashy shows the first-run setup and starts its brain after it"
  say "next:        finish onboarding, then the brain listens on ws://127.0.0.1:$BRAIN_PORT/v1/session"
  say "logs:        $LOGS"
  exit 0
fi

step "Wait for the bundled brain on 127.0.0.1:$BRAIN_PORT"
ready=0
limit=$((BRAIN_TIMEOUT * 4))
i=0
while [ "$i" -lt "$limit" ]; do
  APP_PID="$(installed_app_pid)"
  if [ -z "$APP_PID" ]; then
    break
  fi
  fresh=0
  if [ -f "$BRAIN_LOG" ]; then
    NOW_ID="$(stat -f '%d:%i' "$BRAIN_LOG" 2>/dev/null || true)"
    NOW_SIZE="$(wc -c < "$BRAIN_LOG" | tr -d ' ')"
    if [ "$NOW_ID" != "$LOG_ID_BEFORE" ] || [ "$NOW_SIZE" -gt "$LOG_SIZE_BEFORE" ]; then
      fresh=1
    fi
  fi
  if [ "$fresh" = 1 ] && grep -q "brain listening on ws://127.0.0.1:$BRAIN_PORT/" "$BRAIN_LOG" 2>/dev/null; then
    for lp in $(lsof -nP -iTCP:"$BRAIN_PORT" -sTCP:LISTEN -t 2>/dev/null || true); do
      lcmd="$(ps -p "$lp" -o command= 2>/dev/null | sed 's/^[[:space:]]*//' || true)"
      case "$lcmd" in
        "$APP_DEST/Contents/Resources/brain/"*)
          ready=1
          ;;
      esac
    done
    [ "$ready" = 1 ] && break
  fi
  sleep 0.25
  i=$((i + 1))
done
if [ "$ready" != 1 ]; then
  if [ -f "$BRAIN_LOG" ]; then
    printf '\n--- last lines of %s ---\n' "$BRAIN_LOG"
    tail -n 20 "$BRAIN_LOG" || true
  fi
  fail "the bundled brain did not listen on 127.0.0.1:$BRAIN_PORT within ${BRAIN_TIMEOUT}s (is onboarding complete and the model set?)"
fi

step "Status"
APP_PID="$(installed_app_pid)"
BRAIN_PIDS="$(installed_brain_pids | tr '\n' ' ' | sed 's/ $//')"
READY_LINE="$(grep -m1 "brain listening on ws://127.0.0.1:$BRAIN_PORT/" "$BRAIN_LOG" || true)"
say "app:         pid $APP_PID ($APP_DEST)"
say "brain:       pid ${BRAIN_PIDS:-unknown}"
say "listening:   $READY_LINE"
say "version:     $VERSION (brain $BRAIN_VERSION, Python $PY_VERSION); commit $BRAIN_COMMIT"
if [ -f "$SUPPORT/readiness.json" ]; then
  R_PROVIDER="$(plutil -extract provider raw -o - "$SUPPORT/readiness.json" 2>/dev/null || true)"
  R_KEY="$(plutil -extract model_key raw -o - "$SUPPORT/readiness.json" 2>/dev/null || true)"
  R_AX="$(plutil -extract accessibility raw -o - "$SUPPORT/readiness.json" 2>/dev/null || true)"
  R_SCREEN="$(plutil -extract screen_recording raw -o - "$SUPPORT/readiness.json" 2>/dev/null || true)"
  R_MIC="$(plutil -extract microphone raw -o - "$SUPPORT/readiness.json" 2>/dev/null || true)"
  say "readiness:   provider ${R_PROVIDER:-?}, model_key ${R_KEY:-?}, accessibility ${R_AX:-?}, screen_recording ${R_SCREEN:-?}, microphone ${R_MIC:-?}"
fi
say "logs:        $LOGS"
