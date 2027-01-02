#!/usr/bin/env bash
# Exercise the shared installer and verifier in a disposable AppDir.
set -euo pipefail

appdir=$(mktemp -d)
trap 'rm -rf "$appdir"' EXIT
prefix="$appdir/usr"
id=org.termorganize.TermOrganize
source_desktop="packaging/$id.desktop"
desktop="$prefix/share/applications/$id.desktop"

packaging/install-app.sh "$prefix"
packaging/verify-install.sh "$prefix"
appstreamcli validate-tree --no-net "$appdir"

licenses="$prefix/share/termorganize/THIRD-PARTY-LICENSES.txt"
printf 'Incomplete notices\n' >"$licenses"
if packaging/verify-install.sh "$prefix" >"$appdir/result" 2>&1; then
  echo "Verifier accepted changed third-party licenses" >&2
  exit 1
fi
grep -Fq 'THIRD-PARTY-LICENSES.txt' "$appdir/result" || { cat "$appdir/result" >&2; exit 1; }
cp THIRD-PARTY-LICENSES.txt "$licenses"

library="$prefix/share/termorganize/COPYRIGHT-library.html"
mv "$library" "$appdir/library"
if packaging/verify-install.sh "$prefix" >"$appdir/result" 2>&1; then
  echo "Verifier accepted a package without the Rust standard library notices" >&2
  exit 1
fi
grep -Fq 'COPYRIGHT-library.html' "$appdir/result" || { cat "$appdir/result" >&2; exit 1; }
mv "$appdir/library" "$library"

expect_rejection() {
  local key=$1 expected=${2:-"Invalid $1 in [Desktop Entry]"}
  # These entries must pass generic syntax validation.
  desktop-file-validate "$desktop"
  if packaging/verify-install.sh "$prefix" >"$appdir/result" 2>&1; then
    echo "Verifier accepted an invalid $key" >&2
    exit 1
  fi
  if ! grep -Fq "$expected" "$appdir/result"; then
    cat "$appdir/result" >&2
    exit 1
  fi
}

# Only linuxdeploy's AppImage has an AppRun and bundled GTK libraries.
touch "$appdir/AppRun"
for package in libgtk-4-1 libadwaita-1-0; do
  copyright="$prefix/share/doc/$package/copyright"
  mkdir -p "$(dirname "$copyright")"
  touch "$copyright"
  expect_rejection "$package" "$package/copyright"
  echo "Fixture" > "$copyright"
done
packaging/verify-install.sh "$prefix"
rm "$appdir/AppRun"

sed 's/^Exec=.*/# Exec=termorganize %u\nExec=termorganize/' "$source_desktop" >"$desktop"
expect_rejection Exec

sed '/^Exec=/s/$/ --extra/' "$source_desktop" >"$desktop"
expect_rejection Exec

sed 's/^Exec=.*/Exec=termorganize\nActions=Search;/' "$source_desktop" >"$desktop"
cat >>"$desktop" <<'EOF'

[Desktop Action Search]
Name=Search
Exec=termorganize %u
EOF
expect_rejection Exec

sed '/^Icon=/s/$/.other/' "$source_desktop" >"$desktop"
expect_rejection Icon

sed 's/^Comment=.*/Comment=Search courses.\n# &/' "$source_desktop" >"$desktop"
expect_rejection Comment

# An XML comment still matches a text search but is invisible in the store.
cp "$source_desktop" "$desktop"
metainfo="$prefix/share/metainfo/$id.metainfo.xml"
sed -i '/<p>Unofficial\./s/.*/<!-- & -->/' "$metainfo"
appstreamcli validate --no-net "$metainfo"
expect_rejection description "Missing unofficial notice in the AppStream description"
echo "Rejected five invalid launchers and a hidden AppStream notice"
