# Linux changelog

Term Organize is unofficial and is not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.

## 1.1.0 (unreleased)

### Course planning

- Search the Fall 2026 and Spring 2027 snapshots offline. Refresh section details and seat counts from the public Banner class search.
- See how many people are waiting and check College of Professional Studies restrictions. A section with a queue counts as closed.
- Include final exams in calendar exports and skip empty calendars. Changing a duplicate course row leaves its other copies alone.
- Choose a sync folder with the desktop picker and see an error if the copy fails. Exports and sync copies omit student name and ID fields, the imported filename and the sync path.
- Keep the current plans and folder copy when an imported file is malformed, has no schedule or degree plan list or is from a newer app version. Settings shows an error.
- Never replace a folder copy from a newer app version. Folder sync pauses and a banner gives the reason.
- Check for a more recent folder copy at launch before saving adjusted credits, so that save no longer makes the folder copy look older.
- Check for a more recent folder copy before each background seat check. Saving seat results no longer makes the folder copy look older.
- Merge a folder copy changed by another computer before writing to the sync folder. Seat checks in the open app no longer write there.
- Merge a more recent folder copy at launch and before background seat checks instead of replacing local plans. Edits saved while the folder was unavailable are kept.
- Keep the plans in the folder when sync is turned off and on again for the same folder.
- Query the catalog and degree plans through the optional local MCP server built from source. See [MCP.md](docs/MCP.md).

### Banner catalogs and credits (from [#39](https://github.com/AlexmChadwick/term-organize-linux/pull/39))

- A variable-credit course with no default from Banner now starts at the low end of its range instead of 4 credits. Refreshing a course also replaces its stored credit range and default.
- Loading a term adjusts saved credit choices only in schedules and degree-plan terms for that term. Completed courses and unset schedule choices are left alone.
- Selecting another term discards the pending download. A failed download returns the menu to the open term and keeps the other terms available to retry.
- Banner requests are tried up to four times after rate limits, server errors and dropped connections. Incomplete pages or pages for the wrong term stop a refresh before it changes the catalog.
- Course titles and instructor names with doubly encoded characters display correctly. Watched sections take labels from the open catalog only when it is for the same term.

### Distribution

- Build the Flatpak from pinned sources without network access during compilation. The bundle includes Poppler's PDF text extractor.
- Check the installed catalogs, icons, desktop entry and license texts in the Flatpak, AppImage and native tarball. Each includes the Rust standard library notices from its compiler.
- Register the optional GNOME Shell search provider system-wide and install its D-Bus service per user.
- Preserve refreshed catalogs during a reinstall.

See the [draft release notes](docs/RELEASE_NOTES_1.1.0.md) for verification and installation commands.
