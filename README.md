# Term Organize for Linux

Unofficial Northeastern course search, schedule builder, and degree-plan checker for GNOME.

**Term Organize is unofficial. It is not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.**

Course information is copyright Northeastern University. This program is free software under the GNU Affero General Public License, version 3 only (`AGPL-3.0-only`). The license text is [`LICENSE`](LICENSE). Attribution and the SearchNEU derivation are in [`NOTICE.md`](NOTICE.md).

The notices in the app call this an independent Linux adaptation of [SearchNEU](https://github.com/sandboxnu/searchneu). The source offer in the app points at <https://github.com/AlexmChadwick/term-organize-linux>.

## Install on Linux

For now, use the [source build](#build-test-and-run). Version 1.1.0 is in preparation. The [release notes draft](docs/RELEASE_NOTES_1.1.0.md) explains how to verify and run an x86_64 bundle once it is available. Check [GitHub Releases](https://github.com/AlexmChadwick/term-organize-linux/releases) for published files.

| Package | What to install |
| --- | --- |
| Flatpak file | Flatpak and GNOME Platform 51. The file includes the PDF importer. Flathub supplies the runtime. |
| AppImage | Host glibc 2.39 or newer. GTK and libadwaita are included. Install FUSE 2 or use `--appimage-extract-and-run`. |
| Native tarball | GTK 4.14 and libadwaita 1.5 or newer. Keep `bin` and `share` together after extraction. |

The AppImage and native tarball use the host's `pdftotext` for PDF import. All three packages include the desktop app, both snapshots and license texts. Build the optional [MCP server](#local-mcp-server) separately.

## Privacy

An instructor address is kept only when its domain is exactly `northeastern.edu` or `neu.edu`. The comparison is ASCII case-insensitive and does not trim the domain. Any other parsed address is dropped. That includes another domain, a subdomain such as `husky.neu.edu`, `ccs.neu.edu`, or `mail.neu.edu`, and a lookalike: an extra label (`northeastern.edu.evil.com`), a trailing character, or a Unicode confusable in the domain. Obfuscated spellings (bracketed "at" or "dot", or an HTML or percent-encoded `@` that is not an allowed address) fail the check the bundled catalogs have to pass, so those spellings are not kept in the snapshots. Catalog files are scrubbed on read and on write.

The app does not create an account or collect analytics or tracking data. It saves schedules, degree plans and the watchlist locally. If you enable folder sync, it also writes a copy to the folder you choose and keeps the last folder copy it read or wrote beside the local file, for merging. That extra copy is deleted when you turn sync off.

The app processes degree-audit PDFs locally. Imported student name and ID fields stay in the local plan file. PDF and JSON exports, folder sync and MCP responses omit those fields. JSON exports and sync copies also omit the imported filename and sync folder path. Keep personal details out of plan names and other free text.

Course, section, seat, and instructor data comes from Northeastern's public Banner class search at `nubanner.neu.edu` (`StudentRegistrationSsb`). Loading degree requirements reads a page on `catalog.northeastern.edu`.

### Folder sync

In Settings, select **Choose sync folder** and choose a dedicated, writable folder. Turning on **Sync with a folder** writes `user.json` there. Plans already in that file are merged with yours first. This also applies when you turn sync off and on again or change folders, so a plan deleted while sync was off returns if the folder still has it. If both have different versions of a plan, both are kept. At launch and before each background seat check, a folder copy saved more recently than the local file is merged with the plans on this computer. While the app is open, it checks the folder each time it saves a change. If the copy is not the one this app last read or wrote, its changes are merged before the folder is written. A plan edited on both computers keeps the folder version, and this computer's version is saved beside it with `(edited in app)` in its name. Seat results from the open app or a background check are saved only on this computer until the next saved change, and do not make the local file count as more recent. A copy that is malformed or has no schedule or degree plan list is not loaded, and the next saved change replaces it. A copy from a newer app version is neither loaded nor replaced. Folder sync then pauses with a notice until you update this app, choose another folder or move that copy away. A sync error means the folder copy was not updated.

Flatpak uses the desktop folder picker. If the sandbox cannot write to the selected folder, grant access only to that folder, restart the app and select it again. For example, for an existing `TermOrganizeSync` folder in your home directory, run

```bash
flatpak override --user --filesystem="$HOME/TermOrganizeSync" io.github.alexmchadwick.term_organize_linux.TermOrganize
```

## What it does

One window. The sidebar is Search, Subjects, Saved, Professors, Free Rooms, Schedules, Degree Plans, and Watchlist. The header term menu lists bundled snapshots and any catalogs already cached. On a normal launch it also asks Banner for the term list and adds whatever comes back. A fresh launch opens the newest bundled term unless a saved term code is still available.

This repository ships `data/catalog/term-202710.catalog` and `data/catalog/term-202730.catalog` (Fall 2026 and Spring 2027). Those files are enough to search, build schedules, and read sections offline.

**Search.** The box takes a course, a professor, a CRN, or a short name such as "orgo". A linked control filters **All**, **Undergrad**, or **Grad**. Undergrad is a course number below 5000. Grad is 5000 and up. That band combines with the other filters: open seats, honors, no prerequisites, no corequisites, subject, campus, in person or online, NUpath, level, credits, weekdays, and a start or end time. Sort is relevance, course number, title, or open seats.

Course lists and section lists are single-selection list views. Arrow keys move one row while that list has focus, and the selected row scrolls into view. Activating a course opens it. Activating a section copies its CRN. On the saved list, Delete or Backspace removes the selected course.

**Seats and waitlist.** Section rows show available seats and, when waitlist capacity is positive, the number waiting out of that capacity. For example, `0 of 15 open · Waitlist 2/10` means two people are waiting. A section with anyone waiting counts as closed even if seats have just become available. Section details also show enrollment, such as `Enrollment 28 / 40`.

**CPS restriction.** When every section has loaded restrictions and they all limit enrollment to College of Professional Studies students, the course says "Restricted to CPS (College of Professional Studies) students". If some sections are CPS-only and others are unrestricted or still unknown, the course says "Some sections are CPS only". A CPS-only section repeats the longer note. Restrictions that have not been loaded stay blank.

**Variable credits.** A course whose low and high credit values differ is variable credit. Search shows the range. On a schedule row and on a degree-plan semester, that course has a whole-number stepper labeled like `Credits: 4 (1 to 8)`. The value stays inside the catalog range.

**Schedules.** Add courses, mark which ones are required, and generate. The page draws the week. **Export Calendar** writes an `.ics` file for the chosen result, including weekly meetings and final exams. The calendar name is the plan name, a hyphen, and the term (`My Plan - Fall 2026`). **Export Week Image** writes a PNG of the week. **Copy CRNs** copies the selected result.

**Degree plans.** Import a degree-audit "View Plan" PDF, or start an empty plan. You can add semesters, type a course into the last semester, drag a course onto another semester, and set variable credits. **Load requirements** fetches the catalog path you enter and the page runs an audit, listing unmet and partial rules. **Autofill** and **Export PDF** are on the same page.

**Watchlist.** **Watch** on a section adds it. **Check seats** asks Banner for current counts. A **Waitlist** checkbox on a watched row opts in to a waitlist alert. `termorganize --seat-watch` does one pass and calls `notify-send` for each alert. While the app is open it also asks the desktop portal for permission to autostart that command. `packaging/termorganize-seat-watch.timer` runs the same check every 15 minutes if you install it.

**Other pages.** Subjects lists courses in one subject. Professors lists people teaching this term. Free rooms draws each room from 7:00 AM to 10:00 PM (green is free, gray is a class). A course that is not in the open term is looked up from Banner. If Banner does not list it, the page says so and offers a catalog link.

Shortcuts:

| Shortcut | Action |
| --- | --- |
| Ctrl+F | Focus search |
| Ctrl+1 through Ctrl+8 | Switch sidebar areas, in sidebar order |
| Ctrl+N | New schedule |
| Shift+Ctrl+N | New degree plan |
| Ctrl+O | Import a degree-plan PDF |
| Ctrl+E | Export a redacted JSON copy of the local user file |
| Ctrl+P | Print the current view |
| Ctrl+R | Reload |
| Ctrl+, | Settings |
| Ctrl+C | Copy |
| Ctrl+Q | Quit |
| F9 or Ctrl+Alt+0 | Show or hide the sidebar |

## Build, test, and run

You need a C compiler (the catalog decoder compiles the vendored LZFSE sources), pkg-config, GTK 4.14, and libadwaita 1.5. The app crate enables those library versions with the `v4_14` and `v1_5` features. Rust 1.89 or newer is required (the locked `uuid` 1.28.0 declares `rust-version = "1.89.0"`). Continuous integration uses the stable toolchain.

On Ubuntu 24.04 these packages provide GTK 4.14 and libadwaita 1.5:

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev poppler-utils desktop-file-utils python3
export CARGO_TARGET_DIR=$(mktemp -d)
cargo test --locked --workspace
cargo run --locked --release -p termorganize
cargo clean
```

`pdftotext`, from `poppler-utils`, is what imports a degree-audit PDF. It is not required to compile. Seat alerts call `notify-send` when that program is on `PATH`.

CI runs formatting, locked workspace checks, tests, Clippy with warnings denied and a release build. It checks the packaging scripts with ShellCheck, parses the Flatpak manifest, verifies the installation and runs GTK layout and D-Bus tests under Xvfb. See the [release checklist](docs/RELEASE_CHECKLIST.md) for the commands.

Set `TERMORGANIZE_DATA` to choose a data directory. If `<that directory>/catalog` already contains `term-*.catalog` files, those snapshots replace the ones shipped in this repository. With the variable set, `user.json` is stored in that directory. With it unset, the app uses `$XDG_DATA_HOME/termorganize`, or `~/.local/share/termorganize`. Native builds also check `~/.var/app/<ID>/data/termorganize/user.json` for the current Flatpak ID and the earlier `org.termorganize.TermOrganize` ID. The newest accessible file wins. See the [upgrade instructions](docs/RELEASE_NOTES_1.1.0.md#flatpak) before opening a new Flatpak for the first time. The app and `term-organize-mcp` share this file.

## Commands

```text
termorganize                      open the window
termorganize file.pdf             import a degree-plan PDF
termorganize 'termorganize://search?q=orgo'
termorganize --search "fundies"
termorganize --search-provider    GNOME Shell search provider
termorganize --seat-watch         one seat-alert pass
termorganize --smoke              open at 1440x900, require the page to fill the window, then quit
termorganize --version
```

Passing an `.html` file loads it as catalog requirements for the degree plan that is already open. A PDF imports a new plan.

## Desktop files in this repository

The native installation and all three packages use `packaging/install-app.py` (Python 3.11 or newer). It runs a locked release build and installs the binary, bundled catalogs and notices. The Rust dependency licenses and attributions go in `share/termorganize/THIRD-PARTY-LICENSES.txt` under the install prefix. The Rust standard library notices are copied from the toolchain to `COPYRIGHT-library.html` in the same directory. The installer stops if the toolchain lacks that file.

For a per-user install, run these commands from the repository root. The installer requires both bundled catalog files before it starts the build. With the default XDG paths, the app also caches refreshed catalogs in `~/.local/share/termorganize/catalog`. Reinstalling adds missing snapshots and leaves existing terms alone. Make sure your desktop session includes `~/.local/bin` on `PATH`. The service installer quotes the executable path for D-Bus and systemd, including home directories with spaces or ampersands.

```bash
export CARGO_TARGET_DIR=$(mktemp -d)
python3 packaging/install-app.py "$HOME/.local"
cargo clean
install -Dm644 packaging/org.termorganize.TermOrganize.desktop ~/.local/share/applications/org.termorganize.TermOrganize.desktop
install -Dm644 packaging/org.termorganize.TermOrganize.metainfo.xml ~/.local/share/metainfo/org.termorganize.TermOrganize.metainfo.xml
install -Dm644 packaging/org.termorganize.TermOrganize.svg ~/.local/share/icons/hicolor/scalable/apps/org.termorganize.TermOrganize.svg
update-desktop-database ~/.local/share/applications
```

For optional GNOME Shell search, install the provider definition in a system data directory. Shell does not normally discover it under `~/.local/share`. Only the definition needs administrator privileges. The D-Bus service runs as your user and points to your own install. Sign out and back in after installing.

```bash
sudo install -Dm644 packaging/org.termorganize.TermOrganize.search-provider.ini /usr/local/share/gnome-shell/search-providers/org.termorganize.TermOrganize.search-provider.ini
python3 packaging/install-user-service.py search-provider
```

For optional background checks, install `notify-send` (`libnotify-bin` on Ubuntu) and enable the user timer.

```bash
python3 packaging/install-user-service.py seat-watch
systemctl --user daemon-reload
systemctl --user enable --now termorganize-seat-watch.timer
```

The `.desktop` file registers `termorganize://`, `neuclasssearch://`, and opening a PDF with Term Organize.

## Check the Linux packages

With the build dependencies above plus `appstream`, `desktop-file-utils`, `librsvg2-bin`, `file` and `flatpak-builder`, check the manifest and shared installation layout locally.

```bash
export CARGO_TARGET_DIR=$(mktemp -d)
python3 packaging/cargo-sources.py | cmp - packaging/cargo-sources.json
flatpak-builder --show-manifest packaging/io.github.alexmchadwick.term_organize_linux.TermOrganize.yml >/dev/null
packaging/test-install.sh
cargo clean
```

After changing `Cargo.lock`, run `cargo fetch --locked` and then `packaging/third-party-licenses.py` with Python 3.9 or newer. Commit the updated [Rust crate notices](THIRD-PARTY-LICENSES.txt). The generator works offline after the fetch. CI and the release build run `packaging/third-party-licenses.py --check` to catch stale notices.

Run `python3 packaging/test-third-party-licenses.py` to check the embedded notices in `glib` and `icu_provider`, the license text references for `fxhash_32` and the ICU copyright summaries. CI runs these checks after verifying the generated file.

For complete x86_64 builds, follow the [release checklist](docs/RELEASE_CHECKLIST.md). The Flatpak script fetches a pushed Git commit and the archives in `packaging/cargo-sources.json`, then builds with downloads disabled. The native script stages the tarball before running linuxdeploy with the GTK 4 plugin. Both scripts leave unsigned files in `dist/`.

All packages include the AGPL text, `NOTICE.md`, Rust notices and the LZFSE license under `share/termorganize` in their install prefix. The Flatpak installs Poppler's `pdftotext` in `/app/bin` and its notices in `/app/share/licenses/poppler`.

## Local MCP server

`term-organize-mcp` speaks MCP over stdio (protocol `2025-06-18`) for the bundled Fall 2026 and Spring 2027 catalogs and for degree plans in the local user file. It does not use the network, and it does not return a student name or student ID. Tool names and JSON shapes are in [`docs/MCP.md`](docs/MCP.md).

```bash
cargo run -p term-organize-mcp
```

`--read-only`, or `TERM_ORGANIZE_MCP_READONLY=1`, hides the plan write tools. `--data-dir`, or `TERM_ORGANIZE_MCP_DATA`, picks the user-file directory.

A client can launch the binary directly:

```json
{
  "mcpServers": {
    "term-organize": {
      "command": "/path/to/term-organize-mcp"
    }
  }
}
```

## Layout

`crates/core` is the catalog, search, schedule generator, degree audit, plan file, and email filter, and it is what `cargo test` covers along with the other crates. `crates/app` is the GTK 4 / libadwaita window. `crates/mcp` is the local MCP server. [`PARITY.md`](PARITY.md) maps each Swift area to the Rust file that corresponds to it.

## Other platforms

- macOS and iOS (Swift reference): [Northeastern-Term-Organize](https://github.com/AlexmChadwick/Northeastern-Term-Organize)
- Web: [term-organize-web](https://github.com/AlexmChadwick/term-organize-web)
- Android: [term-organize-android](https://github.com/AlexmChadwick/term-organize-android)
- Windows: [term-organize-windows](https://github.com/AlexmChadwick/term-organize-windows)

## License

GNU Affero General Public License v3.0 only. See [`LICENSE`](LICENSE). Course data from Northeastern is not covered by that grant. See [`NOTICE.md`](NOTICE.md).
