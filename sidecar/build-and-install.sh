#!/usr/bin/env bash
# Build the Swift audiocap sidecar (release) and install it as the Tauri
# externalBin for the host target triple. Run this after changing any Swift
# source under sidecar/audiocap/. The resulting binary is committed so a plain
# `pnpm tauri dev` works without this step.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/.." && pwd)"

triple="$(rustc -Vv | grep '^host:' | cut -d' ' -f2)"
echo "building audiocap for ${triple}..."

cd "$here/audiocap"
swift build -c release

mkdir -p "$root/src-tauri/binaries"
dest="$root/src-tauri/binaries/audiocap-$triple"
cp ".build/release/audiocap" "$dest"

# Sign with the hardened runtime + audio-input entitlement so the sidecar can
# open the mic / system-audio tap under the hardened runtime (M9). Uses the
# Developer ID when present (needed for notarized builds), ad-hoc otherwise.
sign_id="${GLYPH_SIGN_ID:-Developer ID Application: Khush Mutha (K9GRC3HUFG)}"
security find-identity -v -p codesigning | grep -qF "$sign_id" || sign_id="-"
codesign --force --timestamp --options runtime \
  --entitlements "$here/audiocap.entitlements" \
  --sign "$sign_id" "$dest"
codesign --verify --verbose=2 "$dest"

echo "installed + signed → src-tauri/binaries/audiocap-$triple"
