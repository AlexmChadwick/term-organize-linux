# Linux 1.1.0 release checklist

**Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.**

**Unreleased.** [Draft #47](https://github.com/AlexmChadwick/term-organize-linux/pull/47) is stacked on [#44](https://github.com/AlexmChadwick/term-organize-linux/pull/44) (`test/linux-flatpak-appimage-verify`). It also contains all five commits of [#39](https://github.com/AlexmChadwick/term-organize-linux/pull/39) (`test/linux-banner-catalog-parity`), merged in `45bdd3f`. #39 is a separate draft against `main`, is not part of #44 and needs its own review before this draft can merge. Use the [checks for the current PR head](https://github.com/AlexmChadwick/term-organize-linux/pull/47/checks) and compare the SHA before signing off. All applicable checks on the release commit must pass. The tag-only `draft` job is skipped on PRs.

| Check | What to verify |
| --- | --- |
| 1. Release inputs | The workspace, three local packages in the lockfile, Flatpak build version and newest AppStream entry agree on 1.1.0. Review the [changelog](../CHANGELOG.md) and [draft notes](RELEASE_NOTES_1.1.0.md). |
| 2. [CI](../.github/workflows/ci.yml) on push and PR | Check the workspace tests, live lookups on release PRs, portal test, formatting, all targets, Clippy, ShellCheck, release build, installers, D-Bus provider activation and GTK layout. |
| 3. Desktop and store | Verify both app IDs, icons, the active launcher and visible unofficial notices. The two reviewed 1440 x 900 screenshots match their pinned downloads and show no student personal data. |
| 4. [Linux packages](../.github/workflows/release.yml) on this PR | The `native` job compares searches from the extracted tarball and AppImage. Check that the reported glibc minimum matches the README and release notes. The `flatpak` job builds and checks the third package. The `flathub` job lints the manifest, builds locally and lints the resulting repository. |

**Alex's approval is still required.** Steps 5 through 8 cover redistribution rights and final copy, the approved source and signing key, the signed GitHub draft and a separate Flathub submission. The unsigned jobs do not test tag triggers, artifact transfer, signing, draft creation or installation on a clean desktop. Leave the existing `v1.1.0-rc.1` draft alone.

## 1. Check the release inputs

For steps 1 through 4, use Bash in a clean, pushed x86_64 checkout. Keep the same shell and stop on any failure. The commands assume Ubuntu 24.04, stable Rust via rustup, Python 3.11 or newer, Git and GitHub CLI. Unsigned builds need no signing material or store account.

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
export RELEASE_TAG=v1.1.0
native_id=org.termorganize.TermOrganize
id=io.github.alexmchadwick.term_organize_linux.TermOrganize
git status --short
git rev-parse HEAD
gh pr view 47 --json baseRefName,baseRefOid,headRefOid,isDraft
gh run list --commit "$(git rev-parse HEAD)" --json databaseId,event,workflowName,status,conclusion
python3 packaging/check-version.py
python3 packaging/test-release.py
if RELEASE_TAG=v0.0.0 python3 packaging/check-version.py; then
  echo "Release preflight accepted a mismatched tag" >&2
  exit 1
fi
python3 packaging/cargo-sources.py | cmp - packaging/cargo-sources.json
packaging/write-release-notes.sh "$RELEASE_TAG" | cmp - docs/RELEASE_NOTES_1.1.0.md
cmp LICENSE data/legal/LICENSE.txt
```

If dependencies change, regenerate with `python3 packaging/cargo-sources.py > packaging/cargo-sources.json` and review the diff. Never edit catalog snapshots by hand.

## 2. Run tests and linters

```bash
cargo fetch --locked
packaging/third-party-licenses.py --check
python3 packaging/test-third-party-licenses.py
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --release
shellcheck packaging/*.sh
python3 packaging/test-install.py
packaging/test-install.sh
dbus-run-session -- xvfb-run -a -s "-screen 0 1440x900x24" \
  cargo test --locked -p termorganize -- --ignored --test-threads=1
TERMORGANIZE_DATA="$(mktemp -d)" GDK_BACKEND=x11 GSK_RENDERER=cairo \
  xvfb-run -a -s "-screen 0 1440x900x24" "$CARGO_TARGET_DIR/release/termorganize" --smoke
gh pr checks 47 --watch
```

The live lookups contact public Banner and academic catalog services. CI runs them on PRs from `release/` branches.

```bash
cargo test --locked -p termorganize-core --lib -- --ignored --test-threads=1
```

## 3. Verify AppStream and screenshots

```bash
desktop-file-validate "packaging/$native_id.desktop"
appstreamcli validate "packaging/$native_id.metainfo.xml"
flatpak-builder --show-manifest "packaging/$id.yml" >/dev/null
```

For an offline metadata check add `--no-net` to `appstreamcli validate`. The version check verifies local PNG dimensions, captions and commit-pinned URL format. Download each source image from the [metainfo](../packaging/org.termorganize.TermOrganize.metainfo.xml) and compare its bytes with [Search](screenshots/search.png) and [Subjects](screenshots/subjects.png).

Only when replacing screenshots, use the bundled catalog and the capture script's temporary profile. Inspect each PNG for personal data, legibility and the unofficial notice. The current images use Cairo for Search and GL for Subjects. Commit approved PNGs first, then pin the metainfo URLs to their full Git commit.

```bash
cargo build --locked --release -p termorganize
shots=$(mktemp -d /tmp/termorganize-screenshots.XXXXXXXX)
for renderer in cairo gl; do
  GSK_RENDERER="$renderer" LIBGL_ALWAYS_SOFTWARE=1 \
    dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1000x24" \
    packaging/capture-screenshots.sh "$shots/$renderer"
done
echo "Review the screenshots in $shots"
```

## 4. Build and verify unsigned packages

The checked-in [Flatpak manifest](../packaging/io.github.alexmchadwick.term_organize_linux.TermOrganize.yml) pins a Git source revision. Run `packaging/build-flatpak.sh --prepare` to generate the manifest and Cargo sources in `dist/flathub/` for the current HEAD without compiling. The full build fetches that commit from GitHub, so push it first. A tag build also records its tag.

The Flatpak script prefetches the source, Poppler and the locked crates, then compiles with `--disable-download --sandbox` and offline Cargo. The native script uses the checkout and downloads checksum-verified linuxdeploy tools. For only the native packages use `packaging/build-release.sh --native` and skip the Flatpak steps.

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
export FLATPAK_STATE_DIR="$(mktemp -d /tmp/termorganize-flatpak.XXXXXXXX)"
packaging/build-release.sh
OFFLINE=1 packaging/build-flatpak.sh
ls -lh dist/TermOrganize-v1.1.0-x86_64.{AppImage,tar.gz,flatpak}
```

The extra `OFFLINE=1` pass above reuses the cached sources and installed runtimes. CI runs the prefetch and sandboxed compilation once in the `flatpak` job. It checks the staged files, runs `pdftotext -v` and searches for biology under the GNOME 51 runtime before bundling. This leaves PDF import through the UI untested.

All three packages include `NOTICE.md`, the AGPL text, LZFSE license, Rust dependency notices and the Rust standard library's `COPYRIGHT-library.html` in `share/termorganize` under their install prefix. The Flatpak includes Poppler's `/app/bin/pdftotext` and notices in `/app/share/licenses/poppler`. Its build disables JPEG 2000 decoding. The AppImage and native tarball use the host's `pdftotext`. The tarball also needs GTK 4.14 and libadwaita 1.5 or newer.

## 5. Alex's review

- Confirm that Northeastern's terms permit redistribution of the Fall 2026 and Spring 2027 snapshots. Course data is outside the project's AGPL grant. Check the source offer, [NOTICE.md](../NOTICE.md), license texts and unofficial wording in the app, README, release notes, desktop entry and store description.
- Check the instructor address policy. The only accepted domains are exactly `northeastern.edu` and `neu.edu`, ignoring ASCII case. Subdomains, trailing dots and whitespace fail validation.
- Check waitlist wording against [the section model](../crates/core/src/model/section.rs). `Waitlist 2/10` shows the queue size and a positive capacity. A queue without a positive capacity shows only the count. The shared `open_seats()` helper returns zero when anyone is waiting.
- Review the [Flatpak ID requirements](https://docs.flathub.org/docs/for-app-authors/requirements), screenshot captions and release date. Before tagging, set the AppStream release date to the approved UTC tag date and rerun validation. Tag builds reject a mismatch.
- Try the [install instructions](RELEASE_NOTES_1.1.0.md) on a clean desktop. Test migration from the earlier Flatpak ID with synthetic data. Open Search offline, switch terms, check About and test notifications. Use a synthetic PDF for local import and export. Check that PDF and JSON exports and the folder copy omit student name, ID, imported filename and sync path. Revoke write access and verify that the app reports a sync failure. Import a malformed file and one containing only `{"saved":[]}`. Verify that each error opens over Settings and that the plans and folder copy stay the same. With two synthetic profiles on one sync folder, leave the first open with a watched section, save a plan from the second and wait for a seat check. Verify that the second profile's plan survives, and that it appears in the first after its next change. Turn sync off in the first, delete a plan, then turn sync on for the same folder. Verify that the plan returns and that the folder still has it. Never use a student's plan.

```bash
git diff origin/test/linux-flatpak-appimage-verify...HEAD -- README.md PARITY.md NOTICE.md LICENSE Cargo.toml Cargo.lock crates data packaging docs .github CHANGELOG.md
git diff 45bdd3f^1 45bdd3f  # the changes merged from #39
git log -1 --format='%H %s'
gh pr view 47 --web
```

## 6. Alex's signing and source approval

Review #39 first, then #44 and this stacked draft, including the installer and service changes reused from #37. Confirm the intended source is on main before selecting a release commit. The tag workflow expects an ASCII-armored release secret key in `GPG_PRIVATE_KEY` and its passphrase in `GPG_PASSPHRASE`. Listing the names cannot verify their values. The expected public fingerprint is `52763E589A37573E2C755AE2A12052B3ED284C89`. The draft job uses GitHub's automatic token with `contents: write`.

```bash
gh secret list --json name --jq '.[].name'
git fetch origin main
git rev-parse origin/main
gh run list --branch main --workflow ci.yml --limit 3
```

Confirm the signing fingerprint independently. Keep credentials out of Git and build logs.

## 7. Alex only, after approval

Set `APPROVED_SHA` to the reviewed full main commit. The following commands create a remote tag and trigger [the draft workflow](../.github/workflows/release.yml). Never move an existing release tag.

```bash
test "$(git rev-parse origin/main)" = "${APPROVED_SHA:?supply the reviewed main SHA}" &&
  git tag -a v1.1.0 "$APPROVED_SHA" -m "Term Organize for Linux 1.1.0" &&
  git push origin refs/tags/v1.1.0
gh run list --workflow release.yml --branch v1.1.0 --limit 1
```

Set `RUN_ID` to that tag run. Only the tag workflow uploads the unsigned packages and Flatpak build inputs as Actions artifacts. Its draft job downloads the packages, signs the checksum file and creates a GitHub draft with six assets. Require all three packages, `SHA256SUMS`, its detached signature and the public key. Stop before publication if any signature, checksum, source or install check fails.

```bash
gh run watch "${RUN_ID:?supply the tag run ID}" --exit-status
gh release view v1.1.0 --json isDraft,tagName,assets
verify_dir=$(mktemp -d)
gh release download v1.1.0 --dir "$verify_dir"
gh run download "$RUN_ID" -n flatpak-build-inputs -D "$verify_dir/flathub"
gh release view v1.1.0 --web
```

Follow the [signature and install checks](RELEASE_NOTES_1.1.0.md) in the download directory. After authenticating the signature, run `sha256sum --check SHA256SUMS` there to require all four listed files. Compare the release source link with the approved commit. Publication requires a separate decision by Alex.

## 8. Separate Flathub handoff

The [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements#generative-ai-policy) prohibit AI-assisted submission manifests. The tagged `flatpak-build-inputs` artifact is for reproducing the GitHub build only. Alex must independently author the submission manifest, disclose the affected parts and approximate extent of generated material across the whole application and its packaging, and handle submission and review personally. Generate dependency inputs from the approved lockfile using independently selected upstream tooling.

The PR tests the GitHub build with Flathub tools. To repeat those checks on the tagged build inputs, confirm the Git source contains both `tag: v1.1.0` and the reviewed commit.

```bash
flatpak install --user -y flathub org.flatpak.Builder
(
  set -eu
  cd "$verify_dir/flathub"
  grep -F "commit: $APPROVED_SHA" "$id.yml"
  grep -F 'tag: v1.1.0' "$id.yml"
  flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest "$id.yml"
  flatpak run --command=flathub-build org.flatpak.Builder "$id.yml"
  flatpak run --command=flatpak-builder-lint org.flatpak.Builder repo repo
)
```

Wait for a stable release and repeat the [official submission checks](https://docs.flathub.org/docs/for-app-authors/submission) with the independently prepared files. Keep the unofficial disclaimer visible in any store description. The sandbox requests networking for public course and degree lookups, Wayland and fallback X11 with shared IPC for the UI, DRI for rendering and notification access for seat alerts. It requests no general home directory access. Test folder selection through the desktop portal and the [folder-specific permission](RELEASE_NOTES_1.1.0.md#folder-sync) if needed. Local lint and build checks do not establish Flathub approval.
