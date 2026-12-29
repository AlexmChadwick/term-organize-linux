#!/usr/bin/env bash
# Render the reviewed Markdown from the repository, even when called from dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=$(RELEASE_TAG=${1:?expected version tag} python3 packaging/check-version.py)
version=${tag#v}
version=${version%%-rc.*}
sed "s/v${version//./\\.}/$tag/g" "docs/RELEASE_NOTES_$version.md"
