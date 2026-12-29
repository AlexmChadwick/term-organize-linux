# Linux 1.1.0 release checklist

**Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.**

This is a preparation checklist. The commands in the final approval sections are for Alex only. No store account, payment or signing material is needed for the unsigned checks. Use Bash from a clean, pushed checkout on x86_64. Run the blocks in order in the same shell.

| Step | Status | Evidence or decision |
| --- | --- | --- |
| 1. Review source and release copy | done | Workspace, lockfile and newest AppStream entry use 1.1.0. [Changelog](../CHANGELOG.md) and [draft notes](RELEASE_NOTES_1.1.0.md) cover the Linux packages. |
| 2. Verify the workspace | done | CI runs formatting, all-target checks, locked tests, Clippy, the release build, D-Bus and GTK smoke checks. |
| 3. Check store metadata | done | The desktop entry and metainfo include the unofficial notice. Both screenshots were reviewed and the hosted PNGs match the checked-in files. |
| 4. Rehearse packaging | done | The [unsigned rehearsal](https://github.com/AlexmChadwick/term-organize-linux/actions/runs/52569252752) built the AppImage, tarball and sandboxed Flatpak and skipped signing. |
| 5. Confirm rights and final copy | needs Alex | Review the repository-based Flatpak ID, catalog redistribution permission, the release date and screenshot captions. |
| 6. Authorize the release commit and signing key | needs Alex | Review the stacked changes and verify the approved commit on main. Both CI secret names exist. Only the authorized tag run can test their values. |
| 7. Create the tag, verify the signed draft and publish | needs Alex | No v1.1.0 tag or release was created during preparation. Leave the existing v1.1.0-rc.1 draft alone. |
| 8. Submit to Flathub | blocked | Requires an independently human-authored manifest, disclosure, a stable release and a human submission under the linked Flathub requirements. |

## 1. Check the release inputs

Use stable Rust with rustfmt and Clippy, Python 3.11 or newer, Git, GitHub CLI and Ubuntu 24.04. These packages cover both workflows.

```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libgtk-4-dev libadwaita-1-dev python3 \
  libglib2.0-bin poppler-utils xvfb dbus xdg-desktop-portal xdg-desktop-portal-gtk \
  appstream desktop-file-utils file shellcheck flatpak flatpak-builder elfutils dpkg-dev \
  librsvg2-bin librsvg2-dev gobject-introspection patchelf curl ca-certificates gnupg \
  xdotool imagemagick
rustup component add clippy rustfmt
export CARGO_HOME="$(mktemp -d /tmp/termorganize-cargo.XXXXXXXX)"
export CARGO_TARGET_DIR="$(mktemp -d /tmp/termorganize-target.XXXXXXXX)"
export BUILD_LOCK=/workspace/.native-build.lock
export RELEASE_TAG=v1.1.0
native_id=org.termorganize.TermOrganize
id=io.github.alexmchadwick.term_organize_linux.TermOrganize
git status --short
git rev-parse HEAD
python3 packaging/check-version.py
python3 packaging/cargo-sources.py | cmp - packaging/cargo-sources.json
packaging/write-release-notes.sh "$RELEASE_TAG" | cmp - docs/RELEASE_NOTES_1.1.0.md
cmp LICENSE data/legal/LICENSE.txt
```

Use the shared lock above in the build workspace. On a standalone developer machine without that workspace set `export BUILD_LOCK=/tmp/termorganize-native.lock`. Keep this target directory exclusive to this checkout. If dependencies change, regenerate with `python3 packaging/cargo-sources.py > packaging/cargo-sources.json` and review the diff. Never edit snapshots by hand.

## 2. Run tests and linters

```bash
flock "$BUILD_LOCK" bash -euo pipefail <<'SH'
trap 'cargo clean' EXIT
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --release
shellcheck packaging/*.sh
python3 packaging/test-install.py
dbus-run-session -- xvfb-run -a -s "-screen 0 1440x900x24" \
  cargo test --locked -p termorganize -- --ignored --test-threads=1
TERMORGANIZE_DATA="$(mktemp -d)" GDK_BACKEND=x11 GSK_RENDERER=cairo \
  xvfb-run -a -s "-screen 0 1440x900x24" "$CARGO_TARGET_DIR/release/termorganize" --smoke
SH
gh pr checks 47 --watch
```

Release PRs also run the two live tests. They contact the public Banner and academic catalog services. Run separately with network access.

```bash
flock "$BUILD_LOCK" bash -euo pipefail <<'SH'
trap 'cargo clean' EXIT
cargo test --locked -p termorganize-core --lib -- --ignored --test-threads=1
SH
```

## 3. Verify AppStream and screenshots

```bash
desktop-file-validate "packaging/$native_id.desktop"
appstreamcli validate "packaging/$native_id.metainfo.xml"
flatpak-builder --show-manifest "packaging/$id.yml" >/dev/null
```

For an offline metadata check add `--no-net` to `appstreamcli validate`. Before replacing screenshots, capture the app with the bundled catalog and an empty user profile. Inspect each PNG for personal data and legibility. Commit approved PNGs first, then point the metainfo at their full Git commit so a branch rename cannot break the links.

```bash
flock "$BUILD_LOCK" bash -euo pipefail <<'SH'
trap 'cargo clean' EXIT
cargo build --locked --release -p termorganize
dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" \
  packaging/capture-screenshots.sh /tmp/termorganize-screenshots
SH
```

## 4. Build and verify unsigned packages

The Flatpak input must be available from the public repository. The script pins the pushed HEAD in `dist/flathub/`. It prefetches the source, Poppler and the locked crates, then uses `--disable-download --sandbox` and offline Cargo. The native script uses the checked-out source and fetches hash-checked linuxdeploy tools. No step here installs or uploads a release.

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
export FLATPAK_STATE_DIR="$(mktemp -d /tmp/termorganize-flatpak.XXXXXXXX)"
flock "$BUILD_LOCK" bash -euo pipefail <<'SH'
trap 'cargo clean' EXIT
packaging/build-release.sh
SH
OFFLINE=1 flock "$BUILD_LOCK" packaging/build-flatpak.sh
ls -lh dist/TermOrganize-v1.1.0-x86_64.{AppImage,tar.gz,flatpak}
```

The last Flatpak pass reuses the same sources and installed runtimes. To prepare the two manifest files without compiling, run `packaging/build-flatpak.sh --prepare`. The checked-in pin is a known application snapshot. The tag workflow replaces it with the approved SHA and adds the release tag. The tarball needs the host GTK and libadwaita libraries. For only the native packages use `packaging/build-release.sh --native` inside the same locked block. Alex should review the [install instructions](RELEASE_NOTES_1.1.0.md) on a clean desktop as part of final approval. Open Search offline, switch terms and check the About notice. Use a synthetic PDF for import. Do not use a student's plan.

## 5. Alex's review

Check the source offer, [NOTICE.md](../NOTICE.md), licenses and the unofficial notice in the app, README, release notes, desktop entry and store description. Confirm the [Flathub ID requirements](https://docs.flathub.org/docs/for-app-authors/requirements) for `io.github.alexmchadwick.term_organize_linux.TermOrganize` and permission to redistribute the two university snapshots. The existing metainfo date is the candidate date, 2026-10-20. Set the approved date before tagging if it changes and rerun validation.

```bash
git diff origin/main -- README.md NOTICE.md LICENSE data/catalog packaging docs CHANGELOG.md
git log -1 --format='%H %s'
gh pr view 47 --web
```

## 6. Alex's signing and source approval

Review #44 and this stacked draft, including the installer and service changes reused from #37. Confirm the intended source is on main before selecting a release commit. The workflow requires the existing ASCII-armored release secret key in `GPG_PRIVATE_KEY` and its passphrase in `GPG_PASSPHRASE`. The expected public fingerprint is `52763E589A37573E2C755AE2A12052B3ED284C89`. The draft job uses GitHub's automatic token with `contents: write`. No personal token, password file, keystore or certificate belongs in Git.

```bash
gh secret list --json name --jq '.[].name'
git fetch origin main
git rev-parse origin/main
gh run list --branch main --workflow ci.yml --limit 3
```

Only if replacing credentials, use a trusted terminal with the key already in Alex's keyring. Check the fingerprint first. Supply the passphrase through the hidden GitHub CLI prompt.

```bash
gpg --fingerprint 52763E589A37573E2C755AE2A12052B3ED284C89
gpg --armor --export-secret-keys 52763E589A37573E2C755AE2A12052B3ED284C89 | gh secret set GPG_PRIVATE_KEY
gh secret set GPG_PASSPHRASE
```

## 7. Alex only, after approval

Set `APPROVED_SHA` to the reviewed full main commit. The following commands create a remote tag and trigger [the draft workflow](../.github/workflows/release.yml). Never move an existing release tag.

```bash
test "$(git rev-parse origin/main)" = "${APPROVED_SHA:?supply the reviewed main SHA}" &&
  git tag -a v1.1.0 "$APPROVED_SHA" -m "Term Organize for Linux 1.1.0" &&
  git push origin refs/tags/v1.1.0
gh run list --workflow release.yml --branch v1.1.0 --limit 1
```

Set `RUN_ID` to that tag run. Require all three packages, `SHA256SUMS`, its detached signature and the public key. On failure, inspect the job logs. Stop before publication if any signature, checksum, source or install check fails.

```bash
gh run watch "${RUN_ID:?supply the tag run ID}" --exit-status
gh release view v1.1.0 --json isDraft,tagName,assets
verify_dir=$(mktemp -d)
gh release download v1.1.0 --dir "$verify_dir"
gh run download "$RUN_ID" -n flatpak-build-inputs -D "$verify_dir/flathub"
(cd "$verify_dir" && sha256sum --check SHA256SUMS)
gh release view v1.1.0 --web
```

Follow the [signature and install checks](RELEASE_NOTES_1.1.0.md) in the download directory. Compare the release source link with the approved commit. Alex can then press **Publish release** on the verified GitHub draft.

## 8. Separate Flathub handoff

The [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements#generative-ai-policy) prohibit AI-assisted submission manifests. The tagged `flatpak-build-inputs` artifact is for reproducing the GitHub build only. Alex must independently author the submission manifest, disclose generated material and its approximate extent, and handle the submission and review personally. This preparation involved the Linux packaging scripts, CI, metadata, release documentation and app ID integration. Generate dependency inputs from the approved lockfile using independently selected upstream tooling.

The PR tests the GitHub build with Flathub tools. To repeat those checks on the tagged build inputs, confirm the Git source contains both `tag: v1.1.0` and the reviewed commit.

```bash
flatpak install --user -y flathub org.flatpak.Builder
(
  set -eu
  cd "$verify_dir/flathub"
  grep -F "commit: $APPROVED_SHA" "$id.yml"
  grep -F 'tag: v1.1.0' "$id.yml"
  flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest "$id.yml"
  flock "$BUILD_LOCK" flatpak run --command=flathub-build org.flatpak.Builder "$id.yml"
  flatpak run --command=flatpak-builder-lint org.flatpak.Builder repo repo
)
```

Repeat the [official submission checks](https://docs.flathub.org/docs/for-app-authors/submission) with the independently prepared files. Keep the unofficial disclaimer visible in any store description. The sandbox requests networking for public course refreshes, Wayland and fallback X11 with shared IPC for the UI, DRI for rendering and notification access for seat alerts. No home directory permission is needed. Flathub review and publication are independent of the GitHub release.
