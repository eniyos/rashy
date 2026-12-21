#!/bin/sh
# Build Rashy.app and FixtureApp.app into app/build/.
#
#   scripts/bundle.sh                  release build, ad-hoc signature
#   RASHY_CONFIG=debug scripts/bundle.sh debug build (faster, smaller disk use)
#   RASHY_SIGN_ID="Developer ID Application: Name (TEAMID)" scripts/bundle.sh
#                                      Developer ID signature with hardened runtime
#                                      and a secure timestamp (ready to notarize)
#   RASHY_SIGNING=stable scripts/bundle.sh
#                                      a stable identity, so macOS keeps the app's
#                                      privacy permissions across rebuilds (this Mac
#                                      only). `make app` uses this (public #831).
#                                      Which identity: the local one if this Mac
#                                      already has it (from an earlier build), else
#                                      your Apple Development identity when there is
#                                      exactly one, else a self-signed one that
#                                      local-identity.sh creates in its own keychain.
#                                      RASHY_LOCAL_SIGN=1 is the older name.
#   RASHY_SIGNING=adhoc (the default here, and `make app-adhoc`)
#                                      ad-hoc signature: every rebuild drops the
#                                      permissions. The DMG build (scripts/build_dmg.sh)
#                                      never uses a local identity.
#
# Notarization is a separate, manual step (xcrun notarytool); this script never
# uploads anything.
set -eu
cd "$(dirname "$0")/.."

CONFIG="${RASHY_CONFIG:-release}"
SIGN_ID="${RASHY_SIGN_ID:-}"
OUT="build"
# A secure timestamp needs a certificate Apple's timestamp server accepts; a local one has none.
TIMESTAMP="--timestamp"
SIGN_KC=""
# The user's keychain search list, one path per line, without the quotes
# `security list-keychains` prints around each.
keychains() { security list-keychains -d user | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//'; }
# Set the search list to the paths on stdin, each one argument (never eval).
set_keychains() {
  set --
  while IFS= read -r kc; do
    [ -n "$kc" ] && set -- "$@" "$kc"
  done
  security list-keychains -d user -s "$@"
}
# Which stable identity. Reads `security find-identity -v -p codesigning` on
# stdin; $1 is 1 when the local signing keychain already exists. Prints
# "local", or "dev <SHA-1> <name>" for the only Apple Development identity.
# The local one wins when it exists: switching identity would drop the grants
# it already holds once more.
sign_choice() {
  if [ "$1" = 1 ]; then cat >/dev/null; echo local; return; fi
  devs="$(grep -E '^[[:space:]]*[0-9]+\) [0-9A-F]{40} "Apple Development: [^"]+"$' || true)"
  if [ -n "$devs" ] && [ "$(printf '%s\n' "$devs" | wc -l | tr -d ' ')" = 1 ]; then
    printf '%s\n' "$devs" | sed -E 's/^[[:space:]]*[0-9]+\) ([0-9A-F]{40}) "(.*)"$/dev \1 \2/'
  else
    echo local
  fi
}

SIGNING="${RASHY_SIGNING:-adhoc}"
[ "${RASHY_LOCAL_SIGN:-0}" = 1 ] && SIGNING=stable
case "$SIGNING" in
  adhoc|stable) ;;
  *) echo "error: RASHY_SIGNING must be adhoc or stable, not $SIGNING" >&2; exit 2 ;;
esac
# identity.json at the repo root is the only place the bundle identifiers live.
BUNDLE_ID="$(plutil -extract bundle_id raw -o - ../identity.json)"
FIXTURE_BUNDLE_ID="$(plutil -extract fixture_bundle_id raw -o - ../identity.json)"
LOCAL_KC="$HOME/Library/Keychains/rashy-signing.keychain-db"
SIGNED_WITH=""
if [ -n "$SIGN_ID" ]; then
  SIGNED_WITH="the identity in RASHY_SIGN_ID"
elif [ "$SIGNING" = stable ]; then
  have_local=0
  [ -f "$LOCAL_KC" ] && have_local=1
  choice="$(security find-identity -v -p codesigning 2>/dev/null | sign_choice "$have_local")"
  TIMESTAMP="--timestamp=none"  # a local build needs no secure timestamp (and no network)
  case "$choice" in
    dev\ *)
      SIGN_ID="$(printf '%s\n' "$choice" | cut -d' ' -f2)"
      SIGNED_WITH="your Apple Development identity ($(printf '%s\n' "$choice" | cut -d' ' -f3-))"
      ;;
    *)
      # Read before local-identity.sh: creating its keychain adds it to the list.
      OLD_KCS="$(keychains)"
      trap 'printf "%s\n" "$OLD_KCS" | set_keychains' EXIT
      SIGN_ID="$(scripts/local-identity.sh)"
      SIGN_KC="$LOCAL_KC"
      SIGNED_WITH="the local identity \"Rashy Local Signing\" (its own keychain, $LOCAL_KC)"
      # codesign only finds identities on the user's keychain search list, so add
      # the signing keychain while this script runs; the trap puts the list back.
      printf '%s\n%s\n' "$OLD_KCS" "$SIGN_KC" | set_keychains
      echo "    While it builds, this keychain is added to your keychain search list (security list-keychains);"
      echo "    your list is put back when the build ends."
      ;;
  esac
fi

sign() {
  if [ -n "$SIGN_KC" ]; then codesign --keychain "$SIGN_KC" "$@"; else codesign "$@"; fi
}

echo "==> swift build -c $CONFIG (RashyApp, FixtureApp, rashy-client)"
swift build -c "$CONFIG" --product RashyApp
swift build -c "$CONFIG" --product FixtureApp
swift build -c "$CONFIG" --product rashy-client
BIN="$(swift build -c "$CONFIG" --show-bin-path)"

make_app() {
  name="$1"; exe="$2"; plist="$3"; ents="$4"; icon="${5:-}"
  app="$OUT/$name.app"
  rm -rf "$app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$BIN/$exe" "$app/Contents/MacOS/$name"
  cp "$plist" "$app/Contents/Info.plist"
  if [ "$name" = Rashy ]; then
    plutil -replace CFBundleIdentifier -string "$BUNDLE_ID" "$app/Contents/Info.plist"
  else
    plutil -replace CFBundleIdentifier -string "$FIXTURE_BUNDLE_ID" "$app/Contents/Info.plist"
  fi
  if [ -n "$icon" ]; then
    cp "$icon" "$app/Contents/Resources/$(basename "$icon")"
  fi
  if [ "$name" = Rashy ]; then
    # The benchmark's model picks (best overall, best value, best local per
    # provider), read by the app for its defaults and the Models page.
    cp ../src/rashy/model_picks.json "$app/Contents/Resources/model_picks.json"
    # Plain license text, shown from Settings > About and shipped with the app.
    cp ../LICENSE ../NOTICE "$app/Contents/Resources/"
    # SwiftPM resource bundle (companion cursor PNG frames), found via Bundle.module.
    if [ -d "$BIN/Rashy_RashyClient.bundle" ]; then
      cp -R "$BIN/Rashy_RashyClient.bundle" "$app/Contents/Resources/"
    else
      echo "error: missing $BIN/Rashy_RashyClient.bundle" >&2
      exit 1
    fi
  fi
  printf 'APPL????' > "$app/Contents/PkgInfo"
  if [ -n "$SIGN_ID" ]; then
    sign --force --options runtime "$TIMESTAMP" --entitlements "$ents" --sign "$SIGN_ID" "$app"
  else
    codesign --force --options runtime --entitlements "$ents" --sign - "$app"
  fi
  codesign --verify --strict "$app"
  echo "    built $app ($(codesign -dv "$app" 2>&1 | grep -E '^(Identifier|Signature)' | tr '\n' ' '))"
}

mkdir -p "$OUT"
make_app "Rashy" RashyApp Resources/Rashy-Info.plist Resources/Rashy.entitlements Resources/AppIcon.icns
make_app "FixtureApp" FixtureApp Resources/FixtureApp-Info.plist Resources/FixtureApp.entitlements
# Headless client next to the apps, same signature.
cp "$BIN/rashy-client" "$OUT/rashy-client"
# Its own SwiftPM resource bundle (cursor frames) travels beside it.
if [ -d "$BIN/Rashy_RashyClient.bundle" ]; then
  rm -rf "$OUT/Rashy_RashyClient.bundle"
  cp -R "$BIN/Rashy_RashyClient.bundle" "$OUT/Rashy_RashyClient.bundle"
fi
if [ -n "$SIGN_ID" ]; then
  sign --force --options runtime "$TIMESTAMP" --sign "$SIGN_ID" "$OUT/rashy-client"
else
  codesign --force --options runtime --sign - "$OUT/rashy-client"
fi

plutil -lint "$OUT/Rashy.app/Contents/Info.plist" "$OUT/FixtureApp.app/Contents/Info.plist" >/dev/null
echo "==> done: $OUT/Rashy.app $OUT/FixtureApp.app $OUT/rashy-client"
if [ -z "$SIGN_ID" ]; then
  echo "    signing: ad hoc. Each rebuild drops macOS permissions (Screen Recording, Accessibility, Microphone)."
  echo "    make app signs with a stable identity so they stay; RASHY_SIGN_ID signs with a Developer ID (docs/app.md)."
elif [ "$SIGNING" = stable ] && [ "$SIGNED_WITH" != "the identity in RASHY_SIGN_ID" ]; then
  echo "    signing: $SIGNED_WITH."
  echo "    Why: macOS ties Screen Recording, Accessibility and Microphone to the signature, so with a stable"
  echo "    one they survive rebuilds. Builds signed this way run only on this Mac."
  echo "    Undo: make app-adhoc (ad-hoc signature, permissions drop on each rebuild)."
  if [ -n "$SIGN_KC" ]; then
    echo "    Remove the local identity: make forget-signing (then allow Rashy again after the next build)."
  fi
fi
