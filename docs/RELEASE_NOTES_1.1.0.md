# Term Organize v1.1.0 for Linux

**Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.**

Plan a semester offline using the Fall 2026 and Spring 2027 catalogs. Section rows show how many people are waiting. With a positive waitlist capacity, `Waitlist 2/10` means two people are waiting out of a possible ten. A section with anyone waiting counts as closed. Search also marks College of Professional Studies restrictions. Calendar exports include final exams. Refresh seats online before relying on a snapshot.

The [source for this build](https://github.com/AlexmChadwick/term-organize-linux/tree/v1.1.0) is available under AGPL-3.0-only. Course information is © Northeastern University and is outside that grant.

## Verify the download

Choose one x86_64 package below. Download it with `SHA256SUMS`, `SHA256SUMS.asc` and `term-organize-release-key.asc` to a clean directory. Check the signing fingerprint with the maintainer before trusting the key. Stop if any command fails.

```bash
(
  set -eu
  export GNUPGHOME
  GNUPGHOME=$(mktemp -d)
  trap 'rm -rf "$GNUPGHOME"' EXIT
  fingerprint=52763E589A37573E2C755AE2A12052B3ED284C89
  gpg --batch --import term-organize-release-key.asc
  test "$(gpg --batch --with-colons --fingerprint | awk -F: '$1=="fpr" {print $10; exit}')" = "$fingerprint"
  gpg --batch --export "$fingerprint" > "$GNUPGHOME/release.gpg"
  gpgv --keyring "$GNUPGHOME/release.gpg" SHA256SUMS.asc SHA256SUMS
  sha256sum --check --ignore-missing SHA256SUMS
)
```

Confirm your chosen filename appears with `OK`. Only files present in the directory are checked.

## Flatpak

The Flatpak ID now uses the project's GitHub repository. If you used the earlier `org.termorganize.TermOrganize` bundle, close both versions first. Before the first launch, copy your local data on the same computer. The commands skip the copy if the destination already exists. Keep the original until you have verified your plans.

```bash
old="$HOME/.var/app/org.termorganize.TermOrganize/data/termorganize"
new="$HOME/.var/app/io.github.alexmchadwick.term_organize_linux.TermOrganize/data"
if [ -d "$old" ] && [ ! -e "$new/termorganize" ]; then
  mkdir -p "$new" && cp -a "$old" "$new/"
fi
```

The bundle includes `pdftotext` for PDF import. Install the GNOME 51 runtime from Flathub and the app from the downloaded file.

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user flathub org.gnome.Platform//51
flatpak install --user ./TermOrganize-v1.1.0-x86_64.flatpak
flatpak run io.github.alexmchadwick.term_organize_linux.TermOrganize
```

### Folder sync

Use **Settings > Choose sync folder** to select a dedicated folder through the desktop picker. Enabling **Sync with a folder** writes `user.json` there. Plans already in that file are merged with yours first. This also applies when you turn sync off and on again or change folders, so a plan deleted while sync was off returns if the folder still has it. If both have different versions of a plan, both are kept. At launch and before each background seat check, a folder copy saved more recently than the local file is merged with the plans on this computer. While the app is open, it checks the folder each time it saves a change. If the copy is not the one this app last read or wrote, its changes are merged before the folder is written. A plan edited on both computers keeps the folder version, and this computer's version is saved beside it with `(edited in app)` in its name. Seat results from the open app or a background check are saved only on this computer until the next saved change, and do not make the local file count as more recent. A copy that is malformed or has no schedule or degree plan list is not loaded, and the next saved change replaces it. A copy from a newer app version is neither loaded nor replaced. Folder sync then pauses with a notice until you update this app, choose another folder or move that copy away. If the app reports a sync failure, check permissions and free space. Flatpak has no general home access. If needed, grant only the chosen folder, restart the app and select it again. Replace the example folder with your own.

```bash
flatpak override --user --filesystem="$HOME/TermOrganizeSync" io.github.alexmchadwick.term_organize_linux.TermOrganize
```

PDF and JSON exports and the synced copy omit student name and ID fields. The imported filename and sync folder path stay local. Remove personal information from plan names and other free text before sharing.

## AppImage

The Ubuntu 24.04 build requires host glibc 2.39 or newer. GTK and libadwaita are bundled. On Ubuntu 24.04, install `libfuse2t64` for mounting and `poppler-utils` for PDF import. To run without FUSE, use `--appimage-extract-and-run`.

```bash
chmod +x TermOrganize-v1.1.0-x86_64.AppImage
./TermOrganize-v1.1.0-x86_64.AppImage
```

## Native tarball

Keep the extracted `bin` and `share` directories together. The binary uses the host GTK 4.14 and libadwaita 1.5 or newer. On Ubuntu 24.04 run

```bash
sudo apt install libgtk-4-1 libadwaita-1-0 poppler-utils
tar -xzf TermOrganize-v1.1.0-x86_64.tar.gz
./TermOrganize-v1.1.0-x86_64/bin/termorganize
```

Install `libnotify-bin` for native seat notifications. These desktop packages do not include the optional MCP server.
