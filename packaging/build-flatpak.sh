#!/usr/bin/env bash
# Fetch the manifest sources once, then deny downloads throughout compilation.
set -euo pipefail
cd "$(dirname "$0")/.."
id=io.github.alexmchadwick.term_organize_linux.TermOrganize
tag=$(python3 packaging/check-version.py)
manifest="$id.yml"
out=dist/flathub
mkdir -p "$out"
python3 packaging/cargo-sources.py | cmp - packaging/cargo-sources.json
cp packaging/cargo-sources.json "$out/"
# Build the reviewed commit. Include the tag only when building a real tag.
commit=$(git rev-parse HEAD)
sed "s/^        commit: .*/        commit: $commit/" "packaging/$manifest" > "$out/$manifest"
if [[ ${GITHUB_REF_TYPE:-} == tag ]]; then
  printf -v ref '        tag: %s' "$tag"
  sed -i "/^        commit: /a $ref" "$out/$manifest"
fi
grep -Fxq "        commit: $commit" "$out/$manifest"
if [[ ${1:-} == --prepare ]]; then
  exit 0
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
builder=(flatpak-builder --user --disable-rofiles-fuse --arch=x86_64
         --state-dir="${FLATPAK_STATE_DIR:-$work/state}")
if [[ ${OFFLINE:-0} != 1 ]]; then
  "${builder[@]}" --download-only "$work/build" "$out/$manifest"
fi
"${builder[@]}" --disable-download --sandbox --force-clean --delete-build-dirs \
  --repo="$work/repo" "$work/build" "$out/$manifest"
packaging/verify-install.sh "$work/build/files" "$id"
test -x "$work/build/files/bin/pdftotext"
test -s "$work/build/files/share/licenses/poppler/COPYING"
flatpak build --runtime "$work/build" /app/bin/pdftotext -v
flatpak build --runtime "$work/build" /app/bin/termorganize --search biology > "$work/results"
test -s "$work/results"
flatpak build-bundle --arch=x86_64 "$work/repo" "dist/TermOrganize-$tag-x86_64.flatpak" "$id"
