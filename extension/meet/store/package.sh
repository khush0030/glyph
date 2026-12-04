#!/bin/sh
# Zips the Glyph for Google Meet extension for Chrome Web Store upload.
# Output: extension/meet/store/dist/glyph-meet-<version>.zip (store/ and README excluded)
set -e
cd "$(dirname "$0")/.."
V=$(python3 -c 'import json;print(json.load(open("manifest.json"))["version"])')
mkdir -p store/dist
OUT="store/dist/glyph-meet-$V.zip"
rm -f "$OUT"
zip -X "$OUT" manifest.json *.js *.html icon*.png
echo "Wrote extension/meet/$OUT"
unzip -l "$OUT"
