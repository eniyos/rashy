#!/bin/sh
# Build Rashy.app, the zip used by the updater and a disk image.
# SIGN_IDENTITY="Developer ID Application: …" signs for distribution. NOTARY_PROFILE names a
# `notarytool store-credentials` profile. Without SIGN_IDENTITY the app is signed with the local
# "Rashy Local Signing" certificate from the login keychain when present (see
# scripts/setup-local-signing.sh), so the designated requirement and macOS permissions survive
# rebuilds. Without that certificate it is signed ad-hoc for this Mac only.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -m)" = arm64 ] || { echo "Build on an Apple Silicon Mac" >&2; exit 1; }

cargo build --locked --release -p rashy-app --bin rashy
release="${CARGO_TARGET_DIR:-target}/release"
version=$("$release/rashy" --version | cut -d' ' -f2)
stage="$release/macos"
app="$stage/Rashy.app"
rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$stage/icon.iconset"
cp "$release/rashy" "$app/Contents/MacOS/rashy"

for size in 16 32 128 256 512; do
    sips -z $size $size assets/logo.png --out "$stage/icon.iconset/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) assets/logo.png --out "$stage/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$stage/icon.iconset" -o "$app/Contents/Resources/rashy.icns"

sed "s/@VERSION@/$version/g" scripts/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# The hardened runtime is required for notarization. The entitlements allow the microphone and
# the voice libraries, which are downloaded after installation.
#
# A local identity is certificate-based (not cdhash-based), so macOS keeps TCC grants across
# rebuilds. It needs no timestamp; set LOCAL_SIGN_IDENTITY= (empty) to force ad-hoc signing.
sign_identity="${SIGN_IDENTITY:-}"
local_signing=0
local_identity="${LOCAL_SIGN_IDENTITY-Rashy Local Signing}"
if [ -z "$sign_identity" ] && [ -n "$local_identity" ]; then
    if security find-identity -p codesigning 2>/dev/null | grep -Fq "\"$local_identity\""; then
        sign_identity="$local_identity"
        local_signing=1
    fi
fi
if [ "$local_signing" = 1 ]; then
    echo "Signing with local identity \"$sign_identity\""
    codesign --force --options runtime --entitlements scripts/entitlements.plist --sign "$sign_identity" "$app"
elif [ -n "$sign_identity" ]; then
    codesign --force --timestamp --options runtime --entitlements scripts/entitlements.plist --sign "$sign_identity" "$app"
else
    echo "Signing ad-hoc (no SIGN_IDENTITY and no local signing certificate)"
    codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"

zip="$release/Rashy-macOS-arm64.zip"
dmg="$release/Rashy-macOS-arm64.dmg"
rm -f "$zip" "$dmg"
if [ -n "${NOTARY_PROFILE:-}" ]; then
    ditto -c -k --keepParent "$app" "$stage/notarize.zip"
    xcrun notarytool submit "$stage/notarize.zip" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
fi
ditto -c -k --keepParent "$app" "$zip"
mkdir "$stage/dmg"
ditto "$app" "$stage/dmg/Rashy.app"
ln -s /Applications "$stage/dmg/Applications"
hdiutil create -quiet -volname "Rashy" -srcfolder "$stage/dmg" -format UDZO "$dmg"
shasum -a 256 "$zip" "$dmg"
