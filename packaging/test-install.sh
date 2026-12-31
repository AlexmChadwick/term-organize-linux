#!/usr/bin/env bash
# Exercise the shared installer and verifier in a disposable AppDir.
set -euo pipefail

binary=${1:?expected path to termorganize}
appdir=$(mktemp -d)
trap 'rm -rf "$appdir"' EXIT
prefix="$appdir/usr"
id=org.termorganize.TermOrganize
source_desktop="packaging/$id.desktop"
desktop="$prefix/share/applications/$id.desktop"

packaging/install-app.sh "$binary" "$prefix"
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

expect_rejection() {
  local key=$1
  # These entries must pass generic syntax validation.
  desktop-file-validate "$desktop"
  if packaging/verify-install.sh "$prefix" >"$appdir/result" 2>&1; then
    echo "Verifier accepted an invalid $key" >&2
    exit 1
  fi
  if ! grep -Fq "Invalid $key in [Desktop Entry]" "$appdir/result"; then
    cat "$appdir/result" >&2
    exit 1
  fi
}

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
