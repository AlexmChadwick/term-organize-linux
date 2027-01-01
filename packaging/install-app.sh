#!/usr/bin/env bash
# Install the common Flatpak (/app) and AppImage (AppDir/usr) files.
set -euo pipefail

prefix=${1:?expected install prefix}
native=org.termorganize.TermOrganize
id=${2:-$native}
share="$prefix/share"

python3 packaging/install-app.py "$prefix"
install -Dm644 "packaging/$native.desktop" "$share/applications/$id.desktop"
install -Dm644 "packaging/$native.metainfo.xml" "$share/metainfo/$id.metainfo.xml"
install -Dm644 "packaging/$native.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
if [[ "$id" != "$native" ]]; then
  # Flatpak exports only integration files named for its own application ID.
  provider="$share/gnome-shell/search-providers/$id.search-provider.ini"
  service="$share/dbus-1/services/$id.SearchProvider.service"
  install -Dm644 "packaging/$native.search-provider.ini" "$provider"
  install -Dm644 "packaging/$native.SearchProvider.service" "$service"
  sed -i "s/$native/$id/g; s|/usr/bin/termorganize|/app/bin/termorganize|g" \
    "$share/applications/$id.desktop" "$share/metainfo/$id.metainfo.xml" "$provider" "$service"
  install -Dm644 LICENSE "$share/termorganize/"{LICENSE-LZFSE.txt,THIRD-PARTY-LICENSES.txt,COPYRIGHT-library.html} \
    -t "$share/licenses/$id/termorganize"
  install -Dm644 "$share/licenses/poppler/"{AUTHORS,COPYING,COPYING3} -t "$share/licenses/$id/poppler"
fi
for size in 64 128 256; do
  icons="$share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icons"
  rsvg-convert -w "$size" -h "$size" "packaging/$native.svg" -o "$icons/$id.png"
done
