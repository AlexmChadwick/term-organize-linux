# Linux release decisions

Term Organize is unofficial and is not affiliated with Northeastern University or Sandbox.

This brief is for the owner. It records published facts as of 31 December 2026. It does not submit the app to Flathub, open a distro bug, or change any pull request branch. Runtime versions and store rules can change. Recheck the cited pages before acting.

## What this repository already has

- There is no published release. The README describes a local Flatpak and AppImage build. Version is 1.1.0. Source: `README.md`, `Cargo.toml`.
- `packaging/` already contains a desktop file, AppStream metainfo, SVG icon, GNOME Shell search-provider files, a seat-watch systemd user timer, and a Flatpak manifest.
- The Flatpak ID is `org.termorganize.TermOrganize`. The runtime is `org.gnome.Platform` version `47`, with `org.freedesktop.Sdk.Extension.rust-stable`. Finish args include network, Wayland, fallback X11, DRI, Notifications, and desktop and background portals. Source: `packaging/org.termorganize.TermOrganize.yml`.
- The manifest installs the binary, catalogs, license text, desktop file, metainfo, icon, search provider, and seat-watch units. It does not install license files to `/app/share/licenses/org.termorganize.TermOrganize`. It does not bundle `pdftotext`.
- Metainfo ID matches the Flatpak ID. Name is `Term Organize`. Summary is `Unofficial Northeastern course search and term planner`. License is `AGPL-3.0-only`. There are no screenshots, no brand colors, and no content-rating details beyond an empty OARS tag. Source: `packaging/org.termorganize.TermOrganize.metainfo.xml`.
- The desktop file `GenericName` is `Northeastern term planner`. Keywords include `Northeastern` and `NUpath`. Source: `packaging/org.termorganize.TermOrganize.desktop`.
- `packaging/build-release.sh` vendors crates, builds an x86_64 Flatpak bundle, and builds an x86_64 AppImage with linuxdeploy and the GTK plugin. The AppImage still needs host `pdftotext` for PDF import. Source: `packaging/write-release-notes.sh`.
- `.github/workflows/release.yml` builds those artifacts on `v*` tags, signs `SHA256SUMS` with GPG fingerprint `52763E589A37573E2C755AE2A12052B3ED284C89`, and opens a draft GitHub release. The workflow expects `GPG_PRIVATE_KEY` and `GPG_PASSPHRASE`.
- There is no Debian, Fedora, or AUR packaging in this repository.
- The app calls host `pdftotext` for degree-plan import and `notify-send` for seat alerts. Source: `crates/app/src/ui.rs`, `README.md`.
- `LegalText.SOURCE_CODE_URL` is `https://github.com/AlexmChadwick/term-organize-linux`. Settings show a privacy notice: no accounts, no analytics, local storage, and contact with `nubanner.neu.edu` and `catalog.northeastern.edu` only. Source: `crates/core/src/legal.rs`.
- The public history of this repository starts on 13 October 2026.

## 1. Flathub

### Submission requirements

Flathub accepts graphical desktop apps that are functional, maintained, and redistributable. Console-only tools are not accepted. Host-dependent apps that need host components for core functionality are not accepted, with case-by-case exceptions. End-of-life runtimes are not accepted. The runtime in the manifest must be hosted on Flathub and must be the latest version at the time of submission. Builds have no network access, so every dependency must be listed as a source. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements).

Submission is a pull request against the `new-pr` branch of `flathub/flathub`, after a local build and `flatpak-builder-lint`. Source: [Submission](https://docs.flathub.org/docs/for-app-authors/submission).

This repository already has a manifest that vendors crates for an offline build. That matches the no-network build rule. The current runtime pin does not match the "latest version" rule. See the runtime section below.

PDF import currently shells out to `pdftotext`. Inside a Flatpak, host programs are not available unless the manifest bundles them or the feature is optional and documented. Flathub's host-dependent rule makes a hard `pdftotext` dependency a review risk. Whether reviewers would require Poppler inside the Flatpak is **uncertain**, but the current manifest does not install it.

The seat-watch units are installed under `/app/lib/systemd/user`. Whether those units run usefully from a Flatpak sandbox is **uncertain**. The GUI already has an in-app seat timer.

Flathub also says submissions must show a meaningful development history, and that apps that have existed only a short time are generally not accepted. This repository's public history starts on 13 October 2026. Whether that is enough is **uncertain**.

### App ID

The ID must be reverse-DNS, at least 3 components, and must match the metainfo ID. The submitter must control the domain derived from the ID, or use a code-hosting ID. GitHub apps use `io.github.` and need at least 4 components. The GitHub user or repository component cannot contain a dot. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements).

`org.termorganize.TermOrganize` derives the domain `termorganize.org`. On 31 December 2026 that hostname resolved in DNS, but HTTPS to it failed from this environment. Whether the owner controls `termorganize.org` and can publish a verification file there is **uncertain**. If the owner does not control that domain, Flathub expects a different ID. A GitHub ID that matches this repository would look like `io.github.AlexmChadwick.term_organize_linux`, because a dash in the repository name becomes an underscore in the ID. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements).

Renaming the ID later requires a resubmission. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements), [MetaInfo guidelines](https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines).

The ID is also the Flatpak data path already mentioned in the README: `~/.var/app/org.termorganize.TermOrganize/`. Changing the ID changes that path.

### Verification

Verification proves the publisher controls the domain or code-hosting account behind the app ID. Domain methods are a token at `https://{domain}/.well-known/org.flathub.VerifiedApps.txt` or a DNS TXT record at `_flathub.{domain}`. GitHub IDs can be verified by logging in as the repository owner. Source: [Verification](https://docs.flathub.org/docs/for-app-authors/verification).

Verification is optional for listing, and recommended so users can see that the Flathub build is from the author. Source: [Quality guidelines](https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines/quality-guidelines).

### AppStream metainfo

A metainfo file is mandatory. It must live at `/app/share/metainfo/%{id}.metainfo.xml`, and both AppStream errors and warnings fail validation. Source: [MetaInfo guidelines](https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines), [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements).

This repository already installs that file. Gaps against the published quality guidelines, which are not all submission blockers:

- No screenshots. Quality guidelines ask for at least one English screenshot of the Linux window. Source: [Quality guidelines](https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines/quality-guidelines).
- Summary length: the quality guidelines say a summary should be no longer than 35 characters. The current summary is longer.
- Name length: `Term Organize` is 13 characters, which fits the "shorter than 20" quality rule.
- The metainfo summary and description use "Northeastern". See the naming section.

License files for each module must be installed to `$FLATPAK_DEST/share/licenses/$FLATPAK_ID`. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements). The current manifest installs `LICENSE.txt` under `/app/share/termorganize/`, not under `share/licenses`.

### GTK4 and libadwaita runtime

The app needs GTK 4.14 and libadwaita 1.5. Source: `README.md`. `org.gnome.Platform` is the GNOME runtime that provides those libraries on top of Freedesktop. A GNOME runtime branch is usually supported for about a year and is marked EOL after a newer stable runtime. Source: [Runtimes](https://docs.flathub.org/docs/for-app-authors/runtimes).

Flathub currently publishes [GNOME Application Platform version 51](https://flathub.org/en/apps/org.gnome.Platform). GNOME's release calendar lists 51 as stable and 50 as old stable. Source: [GNOME Release Calendar](https://release.gnome.org/calendar/).

The manifest still pins runtime `47`. Flathub will not accept an EOL runtime, and a new submission must use the latest runtime at submission time. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements). Whether 50 would be accepted while 51 is current is **uncertain**. Plan on 51 unless Flathub says otherwise at submission.

The release workflow installs `org.gnome.Platform//47` and `org.freedesktop.Sdk.Extension.rust-stable//24.08`. Those pins have to move with the runtime.

## 2. AppImage

An AppImage is a single file the user downloads and runs. The AppImage project recommends publishing it on the project download page and on GitHub Releases, and not wrapping it in another archive. The distributor remains responsible for license notices and corresponding source for bundled libraries. Source: [Distributing AppImages](https://docs.appimage.org/packaging-guide/distribution.html).

This repository already builds `TermOrganize-${tag}-x86_64.AppImage` and attaches it to a draft GitHub release. GTK 4 and libadwaita are bundled. `pdftotext` is not. Source: `packaging/build-release.sh`, `packaging/write-release-notes.sh`.

AppImageHub can list a GitHub Releases AppImage after a pull request. Hub rules include a desktop file that passes `desktop-file-validate`, running without extra packages on an old Ubuntu LTS, and preferably an AppStream file. Source: [Distributing AppImages](https://docs.appimage.org/packaging-guide/distribution.html). The Hub page still mentions Ubuntu 16.04 as of 2019 and tells readers to check current LTS status. The current oldest supported Ubuntu LTS is **uncertain** from that page alone.

The current AppImage build is x86_64 only. The linuxdeploy tools are downloaded from GitHub during the release script. That is acceptable for an owner-built GitHub asset. It is not a Flathub build.

GitHub Releases can host the AppImage next to checksums and the GPG signature. Source: [About releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases).

## 3. Distro packages

Debian packages are `.deb` binaries built from source packages. The current packaging tutorial is the [Guide for Debian Maintainers](https://www.debian.org/doc/manuals/debmake-doc/). Package format background is in the [Debian FAQ](https://www.debian.org/doc/manuals/debian-faq/pkg-basics.en.html). Getting a package into Debian requires a Debian maintainer upload path. This repository has no `debian/` directory.

Fedora packages must follow the [Fedora Packaging Guidelines](https://docs.fedoraproject.org/en-US/packaging-guidelines/) and use an allowed SPDX license. AGPL-3.0-only is an OSI license; whether it is on Fedora's current allowed list should be rechecked on [Licensing in Fedora](https://docs.fedoraproject.org/en-US/legal/license-field/) before a spec is written. Fedora also requires trademark caution in Summary and Description. Source: [Packaging Guidelines](https://docs.fedoraproject.org/en-US/packaging-guidelines/), [Licensing Guidelines](https://docs.fedoraproject.org/en-US/packaging-guidelines/LicensingGuidelines/). This repository has no spec file.

The Arch User Repository stores unofficial `PKGBUILD` files, not binaries. Submissions must support x86_64, must not duplicate an official package, and need a license file. AUR packages are not thoroughly vetted. Source: [AUR submission guidelines](https://wiki.archlinux.org/title/AUR_submission_guidelines), [Arch User Repository](https://wiki.archlinux.org/title/Arch_User_Repository). This repository has no `PKGBUILD`.

Distro packages would also need to depend on GTK 4, libadwaita, and `pdftotext` or Poppler, and to install the desktop file, metainfo, and icon. Rust 1.89 and vendored or distro crates are a packaging constraint. Whether Debian or Fedora currently ship a new enough GTK, libadwaita, and Rust for this tree is **uncertain** and has to be checked against the target release.

Native packages are useful after a stable tagged release exists. They are a maintenance load: each distro update is a separate upload. They are not required for a first Linux release.

## 4. Unofficial naming and Northeastern marks, all ports

Northeastern prohibits unauthorized use of its name, logo, seal, and other identifiers for marketing or promotional purposes. The seal may not be used by any other organization. Logo use needs advance approval from Marketing and Communications. Source: [Policy on Endorsements and Use of University Identifiers](https://policies.northeastern.edu/policy116/). The Office of the General Counsel says third parties generally are not allowed to use the university name or logos. Source: [Intellectual Property](https://generalcounsel.northeastern.edu/intellectual-property/).

Whether a descriptive sentence such as "course search for Northeastern University" is allowed without a license is **uncertain**. Ask counsel, or ask `brand@northeastern.edu`, before a public store listing.

Store rules that apply across ports:

- Flathub: the application name and icon must be distinct and must not violate trademarks. Official affiliation must not be implied by using a vendor's name in the application name or icon unless the app is part of that vendor's project. Source: [Requirements](https://docs.flathub.org/docs/for-app-authors/requirements).
- Google Play: no impersonation, and no trademark use likely to confuse users about source. Sources: [Impersonation](https://support.google.com/googleplay/android-developer/answer/9888374?hl=en), [Intellectual Property](https://support.google.com/googleplay/android-developer/answer/9888072?hl=en).
- F-Droid: apps must not infringe trademarks. Source: [Inclusion Policy](https://f-droid.org/docs/Inclusion_Policy/).
- Microsoft Store: a product must not claim to be from a company or other entity without permission, and metadata must not mislead customers about relationships to other products. Source: [Microsoft Store Policies](https://learn.microsoft.com/windows/apps/publish/store-policies).
- Fedora: use trademarks only in a non-ambiguous way. Source: [Fedora Packaging Guidelines](https://docs.fedoraproject.org/en-US/packaging-guidelines/).

Current naming facts:

- Linux app name is `Term Organize`. The desktop `GenericName` and metainfo summary use `Northeastern`. Keywords include `Northeastern` and `NUpath`. The Flatpak ID uses `org.termorganize`, not a Northeastern domain.
- Android launcher name is `Term Organize`. Application ID is `app.termorganize`.
- Windows display name is `Term Organize`. The manifest description says the app is unofficial.
- The Linux icon is an original calendar drawing. No Northeastern seal or wordmark is in `packaging/`.

Safer listing pattern for every store: keep the product name `Term Organize`; put "unofficial" and "not affiliated with Northeastern University or Sandbox" in the summary or first description line; do not put "Northeastern", "NUpath", "Husky", or "official" in the app name or icon; do not use a Northeastern domain as the Flathub ID or Android application ID.

Flathub's name rule is stricter than a descriptive summary. A summary that starts with "Unofficial" and then names Northeastern as the data source may still be reviewed. Whether Flathub would require the summary to drop "Northeastern" is **uncertain**. The desktop `GenericName` `Northeastern term planner` is the higher-risk string, because GenericName is a user-visible class label.

`neuclasssearch://` is registered in the desktop file. Whether that scheme implies a Northeastern product is **uncertain**.

AGPL duties still apply to every Linux artifact. Interactive use needs Appropriate Legal Notices, and binary distribution needs Corresponding Source. A modified network-facing version must offer that source to remote users. Source: [AGPL-3.0](https://opensource.org/license/agpl-3-0), sections 5, 6, and 13. The Linux app already shows a source URL for this repository. Keep `LICENSE` and `NOTICE.md` with every Flatpak, AppImage, and distro package. The AppImage docs also require license compliance for bundled libraries. Source: [Distributing AppImages](https://docs.appimage.org/packaging-guide/distribution.html).

## Recommended path

Ship the existing GitHub draft path first: a signed checksum file, an x86_64 Flatpak bundle, and an x86_64 AppImage. That uses files already in `packaging/` and needs no store account.

Prepare Flathub second, after the runtime is moved to the current GNOME Platform, the app ID domain question is settled, screenshots exist, license files are installed to `share/licenses`, PDF import works inside the sandbox, and the listing strings no longer lean on Northeastern as the product identity.

Leave Debian, Fedora, and AUR packages until a tagged release exists and someone is willing to maintain those packages. Distro packages are optional for a first release.

## Exact steps for the owner

These steps are for the owner. This branch does not perform them.

1. Confirm that the GPG key named in `release.yml` is still the intended release key, and that the two GitHub secrets are present.
2. Tag a version only after `packaging/build-release.sh` produces a Flatpak and AppImage that start on a clean machine. Publish the GitHub release with checksums and the detached signature.
3. Document that AppImage PDF import needs `pdftotext` from the host, or bundle Poppler later.
4. Decide the Flathub ID. If `termorganize.org` is owned and can serve HTTPS, keep `org.termorganize.TermOrganize` and plan domain verification. If not, rename to a GitHub ID before any Flathub submission, and update the desktop file, metainfo, icon name, data path notes, and README together.
5. Move the Flatpak runtime and CI runtime install to the GNOME Platform version Flathub currently requires, then rebuild.
6. Bundle or otherwise provide `pdftotext` inside the Flatpak, or make PDF import fail with a clear in-app message that does not depend on a host binary.
7. Install `LICENSE` and third-party license texts to `/app/share/licenses/org.termorganize.TermOrganize/` or the replacement ID.
8. Add Linux screenshots and shorten the metainfo summary. Change the desktop `GenericName` so it does not read as a Northeastern product name. Keep the unofficial disclaimer in the metainfo description.
9. Run `flatpak-builder-lint` on the manifest, repo, and metainfo. Submit to Flathub only after those checks pass.
10. After Flathub acceptance, verify the app from the Developer Portal.
11. Consider Debian, Fedora, or AUR packaging only after the GitHub release exists and a maintainer is named. Recheck each distro's current GTK, libadwaita, and Rust versions first.
12. Do not submit any store listing whose title or icon uses Northeastern marks, or that omits the unofficial disclaimer.
