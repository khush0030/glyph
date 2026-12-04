#!/usr/bin/env bash
# Build Glyph (release), install it to /Applications, and produce a drag-install .dmg.
# Usage: ./scripts/rebuild-install.sh
#
# Default: signs with the Developer ID below and notarizes + staples both the
# .app and the .dmg (needs the "notary" keychain profile, see README).
# Override with GLYPH_SIGN_ID / GLYPH_NOTARY_PROFILE, or GLYPH_ADHOC=1 to skip
# Developer ID signing and notarization (contributors without the cert).
set -euo pipefail

SIGN_ID="${GLYPH_SIGN_ID:-Developer ID Application: Khush Mutha (K9GRC3HUFG)}"
NOTARY_PROFILE="${GLYPH_NOTARY_PROFILE:-notary}"
if [ "${GLYPH_ADHOC:-0}" = "1" ]; then SIGN_ID="-"; fi

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO"
export PATH="$HOME/.cargo/bin:$PATH"

APP="$REPO/src-tauri/target/release/bundle/macos/Glyph.app"
VERSION="$(grep -m1 '"version"' "$REPO/src-tauri/tauri.conf.json" | sed -E 's/.*"version" *: *"([^"]+)".*/\1/')"
DMG="$REPO/src-tauri/target/release/bundle/dmg/Glyph_${VERSION}_aarch64.dmg"

echo "==> Quitting any running Glyph…"
osascript -e 'quit app "glyph"' 2>/dev/null || true
pkill -f "/Applications/Glyph.app" 2>/dev/null || true

echo "==> Building Glyph.app (release)…"
# Tauri's dmg target drives Finder via AppleScript and is flaky in automation —
# build only the .app here and make the dmg ourselves with hdiutil below.
SIDECAR="$REPO/src-tauri/binaries/audiocap-aarch64-apple-darwin"
if [ "$SIGN_ID" != "-" ]; then
  security find-identity -v -p codesigning | grep -qF "$SIGN_ID" \
    || { echo "!! Signing identity not found: $SIGN_ID (set GLYPH_ADHOC=1 to build unsigned)" >&2; exit 1; }
  xcrun notarytool history --keychain-profile "$NOTARY_PROFILE" >/dev/null 2>&1 \
    || { echo "!! Notary profile '$NOTARY_PROFILE' missing. Run: xcrun notarytool store-credentials $NOTARY_PROFILE --team-id K9GRC3HUFG" >&2; exit 1; }
  echo "==> Signing audiocap sidecar with Developer ID…"
  codesign --force --timestamp --options runtime \
    --entitlements "$REPO/sidecar/audiocap.entitlements" --sign "$SIGN_ID" "$SIDECAR"
  export APPLE_SIGNING_IDENTITY="$SIGN_ID"
fi
pnpm tauri build --bundles app

[ -d "$APP" ] || { echo "!! Build did not produce $APP" >&2; exit 1; }

notarize() { # $1 = file to submit, $2 = thing to staple
  echo "==> Notarizing $(basename "$2")…"
  local out
  out="$(xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait 2>&1)" || true
  echo "$out" | tail -3
  grep -q "status: Accepted" <<<"$out" \
    || { echo "!! Notarization failed. Check: xcrun notarytool log <id> --keychain-profile $NOTARY_PROFILE" >&2; exit 1; }
  xcrun stapler staple "$2"
}

if [ "$SIGN_ID" != "-" ]; then
  ZIP="$(mktemp -d)/Glyph.zip"
  ditto -c -k --keepParent "$APP" "$ZIP"
  notarize "$ZIP" "$APP"
  rm -f "$ZIP"
fi

echo "==> Installing to /Applications…"
rm -rf "/Applications/Glyph.app"
ditto "$APP" /Applications/Glyph.app
xattr -dr com.apple.quarantine "/Applications/Glyph.app" 2>/dev/null || true

echo "==> Building drag-install .dmg…"
STAGE="$(mktemp -d)"
ditto "$APP" "$STAGE/Glyph.app"
ln -s /Applications "$STAGE/Applications"
mkdir -p "$(dirname "$DMG")"
rm -f "$DMG"
hdiutil create -volname "Glyph" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
rm -rf "$STAGE"
if [ "$SIGN_ID" != "-" ]; then
  codesign --sign "$SIGN_ID" --timestamp "$DMG"
  notarize "$DMG" "$DMG"
  spctl -a -vv /Applications/Glyph.app
fi

echo
echo "✅ Installed: /Applications/Glyph.app"
echo "📦 DMG:       $DMG"
echo
echo "Credentials (not in repo):"
echo "  ~/Library/Application Support/ai.oltaflock.glyph/.env        (API keys)"
echo "  ~/Library/Application Support/ai.oltaflock.glyph/secrets.json (OAuth tokens)"
echo
echo "Launch:  open -a Glyph"
