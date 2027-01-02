#!/usr/bin/env bash
# Stage the native tarball before linuxdeploy adds shared libraries to AppDir.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
tag=$(python3 packaging/check-version.py)
case ${1:-all} in
  all) packaging/build-flatpak.sh ;;
  --native) ;;
  *) echo "Usage: $0 [--native]" >&2; exit 2 ;;
esac

build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT

CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$build/target}
export CARGO_TARGET_DIR
cargo fetch --locked
packaging/third-party-licenses.py --check
base="TermOrganize-${tag}-x86_64"
app_out="dist/$base.AppImage"
tar_out="dist/$base.tar.gz"
echo "Building ${app_out}"
tools="$build/tools"
mkdir -p "$tools"
linuxdeploy="$tools/linuxdeploy-x86_64.AppImage"
gtk_plugin="$tools/linuxdeploy-plugin-gtk.sh"
curl -fsSL --retry 3 -o "$linuxdeploy" \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
curl -fsSL --retry 3 -o "$gtk_plugin" \
  https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/87d45fbe85bfcb31d885c4c66baba34b26443997/linuxdeploy-plugin-gtk.sh
sha256sum --check <<SUMS
c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  $linuxdeploy
2e5ca25dd35816e963f37f4e98479c928eea841dc75aed1314cb6cccee136207  $gtk_plugin
SUMS
chmod +x "$linuxdeploy" "$gtk_plugin"

appdir="$root/dist/AppDir"
id=org.termorganize.TermOrganize
rm -rf "$appdir"
CARGO_NET_OFFLINE=true packaging/install-app.sh "$appdir/usr"
packaging/verify-install.sh "$appdir/usr"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" \
  --transform="s,^usr,$base," -czf "$tar_out" -C "$appdir" usr
tar -xzf "$tar_out" -C "$build"
packaging/verify-install.sh "$build/$base"
(
  cd "$build"
  TERMORGANIZE_DATA="$build/profile" "$base/bin/termorganize" --search biology > search.txt
  test -s search.txt
)

ln -s "usr/share/icons/hicolor/256x256/apps/$id.png" "$appdir/$id.png"
ln -s "$id.png" "$appdir/.DirIcon"

# appimagetool looks for the old .appdata.xml name. Validate the installed
# .metainfo.xml and its desktop entry together with AppStream instead.
appstreamcli validate-tree --no-net "$appdir"
export LDAI_NO_APPSTREAM=1

# linuxdeploy expects the plugin name on PATH.
export PATH="$tools:$PATH"
export ARCH=x86_64
export LINUXDEPLOY_OUTPUT_VERSION="$tag"
export DEPLOY_GTK_VERSION=4
export APPIMAGE_EXTRACT_AND_RUN=1
export LDAI_OUTPUT="$root/$app_out"
rm -f "$app_out"
(
  # Keep any default-named output separate from other local builds.
  cd "$build"
  "$linuxdeploy" --appimage-extract-and-run \
    --appdir "$appdir" \
    --executable "$appdir/usr/bin/termorganize" \
    --desktop-file "$root/packaging/$id.desktop" \
    --icon-file "$root/packaging/$id.svg" \
    --plugin gtk \
    --output appimage
)
if [[ ! -f "$app_out" ]]; then
  found=$(find "$build" -maxdepth 1 -name '*.AppImage' -print -quit)
  if [[ -z "$found" ]]; then
    echo "linuxdeploy did not write an AppImage" >&2
    exit 1
  fi
  mv "$found" "$app_out"
fi
chmod +x "$app_out"
packaging/verify-install.sh "$appdir/usr"
test -x "$appdir/AppRun"
cmp "$appdir/.DirIcon" "$appdir/usr/share/icons/hicolor/256x256/apps/$id.png"
desktop-file-validate "$appdir/$id.desktop"
# appimagetool adds the package version to the top-level desktop entry.
grep -Fxq "X-AppImage-Version=$tag" "$appdir/$id.desktop"
grep -v '^X-AppImage-Version=' "$appdir/$id.desktop" | cmp - "$appdir/usr/share/applications/$id.desktop"

echo "Built:"
ls -lh "$tar_out" "$app_out"
(
  cd "$build"
  "$root/$app_out" --appimage-extract >/dev/null
)
test -x "$build/squashfs-root/AppRun"
packaging/verify-install.sh "$build/squashfs-root/usr"
# Inspect all ELF files, including plugins outside usr/lib and executables without extensions.
python3 - "$build/squashfs-root" <<'PYTHON'
import os
from pathlib import Path
import re
import subprocess
import sys

versions = set()
for path in Path(sys.argv[1]).rglob("*"):
    if path.is_symlink() or not path.is_file():
        continue
    with path.open("rb") as stream:
        if stream.read(4) != b"\x7fELF":
            continue
    info = subprocess.check_output(
        ["readelf", "--version-info", "--wide", path], env=dict(os.environ, LC_ALL="C")
    )
    for version in re.findall(rb"Name: GLIBC_([0-9.]+)", info):
        versions.add(tuple(map(int, version.split(b"."))))
if not versions:
    sys.exit("No glibc requirements found in the extracted AppImage")
print("AppImage requires glibc", ".".join(map(str, max(versions))))
PYTHON
TERMORGANIZE_DATA="$build/profile" "$build/squashfs-root/AppRun" --search biology > "$build/app-search.txt"
cmp "$build/search.txt" "$build/app-search.txt"
