#!/usr/bin/env bash
# Install the common Flatpak (/app) and AppImage (AppDir/usr) files.
set -euo pipefail

binary=${1:?expected path to termorganize}
prefix=${2:?expected install prefix}
id=org.termorganize.TermOrganize
share="$prefix/share"
data="$share/termorganize"

install -Dm755 "$binary" "$prefix/bin/termorganize"
install -Dm644 data/catalog/term-{202710,202730}.catalog -t "$data/catalog"
install -Dm644 data/legal/LICENSE.txt NOTICE.md THIRD-PARTY-LICENSES.txt -t "$data"
install -Dm644 crates/core/vendor/lzfse/LICENSE "$data/LICENSE-LZFSE.txt"
install -Dm644 "packaging/$id.desktop" "$share/applications/$id.desktop"
install -Dm644 "packaging/$id.metainfo.xml" "$share/metainfo/$id.metainfo.xml"
install -Dm644 "packaging/$id.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
for size in 64 128 256; do
  icons="$share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icons"
  rsvg-convert -w "$size" -h "$size" "packaging/$id.svg" -o "$icons/$id.png"
done
