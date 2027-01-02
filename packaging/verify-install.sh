#!/usr/bin/env bash
# Check the staged installation shared by all three packages.
set -euo pipefail

prefix=${1:?expected install prefix}
id=${2:-org.termorganize.TermOrganize}
share="$prefix/share"
data="$share/termorganize"
desktop="$share/applications/$id.desktop"
metainfo="$share/metainfo/$id.metainfo.xml"
icon="$share/icons/hicolor/scalable/apps/$id.svg"
notice="Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox."

require_text() {
  if ! grep -Fq -- "$1" "$2"; then
    echo "Missing '$1' in $2" >&2
    exit 1
  fi
}

test -x "$prefix/bin/termorganize"
if [[ -f "$prefix/../AppRun" ]]; then
  for package in libgtk-4-1 libadwaita-1-0; do
    copyright="$share/doc/$package/copyright"
    if [[ ! -s "$copyright" ]]; then
      echo "Missing or empty $copyright" >&2
      exit 1
    fi
  done
fi
desktop-file-validate "$desktop"
# Comments, translations and separate desktop actions cannot supply these keys.
awk -F= -v id="$id" -v notice="$notice" '
  function invalid(key) {
    print "Invalid " key " in [Desktop Entry] of " FILENAME
    exit 1
  }
  /^[[:space:]]*\[/ { entry = ($0 == "[Desktop Entry]"); next }
  entry { fields[$1] = $0 }
  END {
    if (fields["Exec"] != "Exec=termorganize %u") invalid("Exec")
    if (fields["Icon"] != "Icon=" id) invalid("Icon")
    if (!index(fields["Comment"], notice)) invalid("Comment")
  }
' "$desktop" >&2

appstreamcli validate --no-net "$metainfo"
require_text "<id>$id</id>" "$metainfo"
require_text "<launchable type=\"desktop-id\">$id.desktop</launchable>" "$metainfo"
require_text "<project_license>AGPL-3.0-only</project_license>" "$metainfo"
python3 - "$metainfo" "$notice" <<'PY'
import sys
import xml.etree.ElementTree as ET

path, notice = sys.argv[1:]
paragraphs = ET.parse(path).findall("description/p")
if not any(
    not p.get("{http://www.w3.org/XML/1998/namespace}lang")
    and notice in " ".join("".join(p.itertext()).split())
    for p in paragraphs
):
    sys.exit(f"Missing unofficial notice in the AppStream description of {path}")
PY

cmp packaging/org.termorganize.TermOrganize.svg "$icon"
for size in 64 128 256; do
  png="$share/icons/hicolor/${size}x${size}/apps/$id.png"
  if ! LC_ALL=C file -b "$png" | grep -q "^PNG image data, $size x $size,"; then
    echo "Invalid or missing icon $png" >&2
    exit 1
  fi
done

if [[ -n ${2:-} ]]; then
  provider="$share/gnome-shell/search-providers/$id.search-provider.ini"
  service="$share/dbus-1/services/$id.SearchProvider.service"
  require_text "DesktopId=$id.desktop" "$provider"
  require_text "BusName=$id.SearchProvider" "$provider"
  require_text "Name=$id.SearchProvider" "$service"
  require_text "Exec=/app/bin/termorganize --search-provider" "$service"
  cmp THIRD-PARTY-LICENSES.txt "$share/licenses/$id/termorganize/THIRD-PARTY-LICENSES.txt"
  cmp LICENSE "$share/licenses/$id/termorganize/LICENSE"
  cmp "$data/COPYRIGHT-library.html" "$share/licenses/$id/termorganize/COPYRIGHT-library.html"
  cmp "$share/licenses/poppler/COPYING" "$share/licenses/$id/poppler/COPYING"
fi
# This file comes from the toolchain that built the app, so its text varies by version.
library="$data/COPYRIGHT-library.html"
require_text "<h1>Copyright notices for The Rust Standard Library</h1>" "$library"
require_text 'id="out-of-tree-dependencies"' "$library"
cmp LICENSE "$data/LICENSE.txt"
cmp NOTICE.md "$data/NOTICE.md"
cmp THIRD-PARTY-LICENSES.txt "$data/THIRD-PARTY-LICENSES.txt"
cmp crates/core/vendor/lzfse/LICENSE "$data/LICENSE-LZFSE.txt"
require_text "$notice" "$data/NOTICE.md"
for catalog in data/catalog/term-*.catalog; do
  cmp "$catalog" "$data/catalog/${catalog##*/}"
done
