# Linux changelog

Term Organize is unofficial and is not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.

## 1.1.0 (unreleased)

### Course planning

- Search the Fall 2026 and Spring 2027 snapshots offline. Refresh section details and seat counts from the public Banner class search.
- See how many people are waiting and check College of Professional Studies restrictions. A section with a queue counts as closed.
- Include final exams in calendar exports and skip empty calendars. Changing a duplicate course row leaves its other copies alone.
- Choose a sync folder with the desktop picker and see an error if the copy fails. Exports and sync copies omit student name and ID fields, the imported filename and the sync path.
- Query the catalog and degree plans through the optional local MCP server built from source. See [MCP.md](docs/MCP.md).

### Distribution

- Build the Flatpak from pinned sources without network access during compilation. The bundle includes Poppler's PDF text extractor.
- Check the installed catalogs, icons, desktop entry and license texts in the Flatpak, AppImage and native tarball.
- Register the optional GNOME Shell search provider system-wide and install its D-Bus service per user.
- Preserve refreshed catalogs during a reinstall.

See the [draft release notes](docs/RELEASE_NOTES_1.1.0.md) for verification and installation commands.
