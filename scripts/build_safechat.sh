#!/bin/sh
# Build the SafeChat fixture and install it as ~/Applications/SafeChat.app so
# Rashy's `open "SafeChat"` finds it by name (Rashy looks in /Applications and
# ~/Applications, never inside a checkout).
#
#   scripts/build_safechat.sh            build + install to ~/Applications/SafeChat.app
#   scripts/build_safechat.sh --debug    faster debug build
#   scripts/build_safechat.sh --open     also open SafeChat.app
#   scripts/build_safechat.sh --no-install   build only (build/e2e/SafeChat.app)
#   scripts/build_safechat.sh --uninstall    remove ~/Applications/SafeChat.app
#
# SafeChat has a fixed 900x700 content window, a recipient list (Amma, Appa,
# Test Contact), a message field and a Send button. Sending appends one JSON
# line to ~/Library/Application Support/SafeChat/transcript.jsonl (or
# SAFECHAT_TRANSCRIPT / launch argument --transcript PATH). It never uses the
# network. Closing the window quits it. SAFECHAT_APP_DIR overrides ~/Applications.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONFIG="${RASHY_CONFIG:-release}"
OPEN=0
INSTALL=1
UNINSTALL=0
for arg in "$@"; do
  case "$arg" in
    --debug) CONFIG=debug ;;
    --open) OPEN=1 ;;
    --no-install) INSTALL=0 ;;
    --uninstall) UNINSTALL=1 ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg (see --help)" >&2; exit 2 ;;
  esac
done

DEST_DIR="${SAFECHAT_APP_DIR:-$HOME/Applications}"
DEST="$DEST_DIR/SafeChat.app"
if [ "$UNINSTALL" = 1 ]; then
  rm -rf "$DEST"
  echo "Removed $DEST"
  exit 0
fi

command -v swift >/dev/null 2>&1 || { echo "error: Swift is missing: xcode-select --install" >&2; exit 1; }
cd "$ROOT/app"
swift build -c "$CONFIG" --product SafeChat
BIN="$(swift build -c "$CONFIG" --show-bin-path)"
OUT="${RASHY_E2E_BUILD:-$ROOT/build/e2e}"
APP="$OUT/SafeChat.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/SafeChat" "$APP/Contents/MacOS/SafeChat"
cp "$ROOT/tests/e2e/SafeChat-Info.plist" "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
codesign --force --options runtime --sign - "$APP"
codesign --verify --strict "$APP"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
echo "SafeChat.app built: $APP"

TARGET="$APP"
if [ "$INSTALL" = 1 ]; then
  rm -rf "$DEST"
  mkdir -p "$DEST_DIR"
  ditto "$APP" "$DEST"
  codesign --verify --strict "$DEST"
  echo "Installed: $DEST (Rashy's open \"SafeChat\" finds it here)"
  TARGET="$DEST"
else
  echo "Not installed (--no-install); copy $APP to ~/Applications to open it by name"
fi
echo "Transcript: ~/Library/Application Support/SafeChat/transcript.jsonl"
if [ "$OPEN" = 1 ]; then
  open "$TARGET"
fi
