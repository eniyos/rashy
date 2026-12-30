#!/bin/sh
# Create the self-signed "Rashy Local Signing" code-signing certificate in the login keychain.
# Local builds signed with it share a stable certificate-based designated requirement, so macOS
# keeps Accessibility, Screen Recording and Microphone grants across rebuilds. Run once per Mac.
set -eu
[ "$(uname -s)" = Darwin ] || { echo "macOS only" >&2; exit 1; }
name="${LOCAL_SIGN_IDENTITY-Rashy Local Signing}"
keychain="${KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}"
[ -n "$name" ] || { echo "LOCAL_SIGN_IDENTITY is empty" >&2; exit 1; }

if security find-identity -p codesigning "$keychain" 2>/dev/null | grep -Fq "\"$name\""; then
    echo "\"$name\" already exists in $keychain:"
    security find-identity -p codesigning "$keychain" | grep -F "\"$name\""
    exit 0
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/rashy-signing.XXXXXX")
trap 'rm -rf "$work"' EXIT
umask 077
openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 3650 \
    -keyout "$work/key.pem" -out "$work/cert.pem" \
    -subj "/CN=$name" \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" \
    -addext "subjectKeyIdentifier=hash" 2>/dev/null
pass=$(openssl rand -hex 16)
openssl pkcs12 -export -inkey "$work/key.pem" -in "$work/cert.pem" -out "$work/identity.p12" \
    -name "$name" -passout "pass:$pass" 2>/dev/null
security import "$work/identity.p12" -k "$keychain" -f pkcs12 -P "$pass" \
    -T /usr/bin/codesign -T /usr/bin/security

echo "Created \"$name\" in $keychain:"
security find-identity -p codesigning "$keychain" | grep -F "\"$name\""
echo "TCC uses the certificate-based designated requirement, so the certificate need not be trusted."
echo "To also list it under 'security find-identity -v -p codesigning', trust it once for Code"
echo "Signing in Keychain Access (requires Touch ID or password)."
