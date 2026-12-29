#!/usr/bin/env bash
# Install the common Flatpak (/app) and AppImage (AppDir/usr) files.
set -euo pipefail

prefix=${1:?expected install prefix}
id=org.termorganize.TermOrganize
share="$prefix/share"

python3 packaging/install-app.py "$prefix"
install -Dm644 "packaging/$id.desktop" "$share/applications/$id.desktop"
install -Dm644 "packaging/$id.metainfo.xml" "$share/metainfo/$id.metainfo.xml"
install -Dm644 "packaging/$id.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
for size in 64 128 256; do
  icons="$share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icons"
  rsvg-convert -w "$size" -h "$size" "packaging/$id.svg" -o "$icons/$id.png"
done
