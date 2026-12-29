# Parity with the Mac app

Term Organize for Linux is unofficial and is not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox. The software is licensed under [AGPL-3.0-only](LICENSE). See [NOTICE.md](NOTICE.md) for attribution and course data terms.

These tables compare Linux with the [Swift app's features](https://github.com/AlexmChadwick/Northeastern-Term-Organize/blob/c699cf3811d5537a7f979ba54026fdfe92f04cb1/README.md#features) and the window behavior in [`NEUClassSearchMac`](https://github.com/AlexmChadwick/Northeastern-Term-Organize/tree/c699cf3811d5537a7f979ba54026fdfe92f04cb1/NEUClassSearchMac). Shortcuts use Ctrl where the Mac app uses Command.

Status words: **ported** (same behavior, covered by tests or the window), **substituted** (a Linux stand-in for an Apple-only API), **partial** (the core is there and the window does not expose all of it), **gap** (not in this build).

## Window

| Mac | Linux | Status |
| --- | --- | --- |
| Sidebar of Search, Subjects, Saved, Professors, Free Rooms, schedules, degree plans, watchlist | `crates/app/src/ui.rs` areas, `adw::NavigationSplitView`. The split and each page expand so the page fills the window (`--smoke` checks the height) | ported |
| Term menu in the toolbar | Header `DropDown`. Bundled and cached terms open immediately. The menu also lists Banner’s terms (`classSearch/getTerms`) and downloads a missing term with the Banner client, then caches `term-{code}.catalog` | ported |
| Resizable panes | The default left pane shares are 0.32 in Subjects, 0.26 in Schedules and 0.24 in Degree Plans. Dragging below 80 pixels hides the pane. Double-clicking the divider restores the share used when the pane was built. After an external file reload, that can be the preserved share, including zero for a hidden pane | ported |
| Floating sidebar in a narrow window | The navigation sidebar collapses below 860 pixels | substituted |
| Course and professor windows side by side | Clicking a course or professor opens an `adw::Window`. Search stays put, so several courses can be open at once | ported |
| Tables, context menus, Return to open, Delete to remove | Right-click menus on courses, professors, sections, schedule courses, degree-plan courses, the watchlist, and plan lists. Return opens a course or professor (a section row copies its CRN). Delete removes a saved course, a schedule or degree-plan course, a watched section, or a plan. Column buttons sort by code, title, and open seats | ported |
| Drag a degree-audit PDF onto the window | `gtk::DropTarget` on the window, plus File → Import and Ctrl+O | ported |
| Drag courses between semesters, or a code onto a schedule | Semester rows drag by course id (`editing::move_course_at`). A search row or a degree-plan course can be dropped onto a semester or onto the schedule’s course list (`attach_schedule_drop`) | ported |
| Menus and shortcuts (New Schedule, New Degree Plan, Import, Export, Print, Reload, areas 1-8) | Menubar and accelerators in `install_actions`. Print is Ctrl+P | ported |
| Settings: General, Data, iCloud, Notifications, About | Preferences window. Folder sync stands in for iCloud. About uses `adw::AboutWindow` and `crates/core/src/legal.rs` | substituted |
| Dark mode | `adw::StyleManager` Follow system / Light / Dark | ported |
| First-run unofficial notice | The Unofficial dialog shows the affiliation disclaimer and course data notice from `legal.rs` | ported |

## Search

| Swift | Linux | Status |
| --- | --- | --- |
| `Services/SearchEngine.swift`: codes over titles, prefixes, typos, aliases, CRN, every token | `crates/core/src/search.rs` | ported |
| Filters: subjects, NUpath (all must match), level, credits, campus, class type, honors, open seats, instruction, allowed days, starts after, ends before | Same struct. The window exposes each of those, including a class-type dropdown (one type at a time) | ported |
| Course level and restrictions | Undergrad covers numbers below 5000 and Grad covers 5000 and above. The level band combines with prerequisite and corequisite filters. A course is CPS-only when every section is confirmed CPS-only. A CPS-only section alongside an unrestricted or unknown section gives a partial restriction (`cps_level.rs`) | ported |
| Empty query lists courses that pass the filters | Same | ported |
| Sort relevance, number, title, open seats | Header dropdown | ported |

## Courses and Banner

| Swift | Linux | Status |
| --- | --- | --- |
| Course page, credits, NUpath, description | Course page | ported |
| Prerequisite and corequisite trees | `outline.rs` `RequisiteLayout`, drawn as chips (done, grey if the term does not list the course, click opens that course). Spoken description underneath | ported |
| Live sections and cross-lists | Refresh sections queries Banner by term and course and updates the shared index and cached catalog. Empty, wrong-term or failed searches preserve cached sections. Cross-list seat totals take precedence. A queue on a sibling CRN is not included | ported |
| Seats and waitlists | `model/section.rs` formats open seats and waitlist count/capacity. A positive waitlist count makes `open_seats` zero even without a known capacity. Search, scheduling, plan warnings, seat alerts and MCP use this count. MCP exposes `seats_remaining`, `waitlist_count` and `waitlist_capacity` | ported |
| `BannerClient.swift` full session pool and term scrape | `fetch_all_sections` probes `totalCount`, then uses up to four search sessions. Each session fetches the pages `page % sessions`, one request at a time. For HTTP 429, 5xx and transport errors, `perform` makes up to four attempts in total. The three retries wait 1, 2 and 4 seconds, each plus 0 to 0.5 seconds of jitter. The base delay never reaches the general 20-second cap. Sections merge through `catalog::merge`. The app ships `data/catalog/term-202710.catalog` and `data/catalog/term-202730.catalog`. A fresh launch opens the newest bundled term | ported |
| Course page for a course the loaded term does not list | A course found in another bundled term shows from that list ("Not offered in {term}; last listed {term}", never "No longer offered" because retirement is unknown there). Otherwise one worker asks Banner's catalog, one course at a time with 300 ms between requests, and drops courses whose window was closed or whose term changed. The page shows a spinner while loading, then title, credits, description, prerequisites, corequisites and a catalog link. Mutual exclusions, attributes, restrictions and fees are separate sections: each lists its values, is left out when empty, or says "Couldn't load this section" alone. A failed description only adds "Description unavailable". After the first failed request no more are made and the remaining sections say "Not checked". A failed required request shows "{key} · Couldn't check {term}" with the Windows connection message and a "Try again" button; reopening the course also retries. A course the catalog does not list shows "{key} · Not listed in {term}". Course, subject, number and term are percent-encoded. Instructor emails are not part of this page. Covered by core tests (`course_page_lookup.rs`, `course_page.rs`); the GTK page itself is verified by CI build only | ported |
| Save, recents, watch a section, copy CRN | Those actions | ported |

## Schedules

| Swift | Linux | Status |
| --- | --- | --- |
| Plans, primary plan, add and remove courses | `SchedulePlan` and the Schedules pane | ported |
| Section pins and repeated courses | The generator honors pinned CRNs and requires distinct CRNs for repeated course rows. Stable row IDs let edits and removals target one copy (`crn_pin.rs`, `degree_duplicate_rows.rs`) | ported |
| Week calendar | Cairo week drawing. Saturday and Sunday appear when Settings → show weekends is on, or when a meeting falls on them. The hour range follows the calendar start and end hours and stretches to fit the meetings | ported |
| Conflict detection, 5-minute masks, half-term date overlap | `schedule.rs` `ScheduleSlotMask`, `Meeting::overlaps` | ported |
| Generator: DFS, forward checking, optional courses, sampling, best-N | `schedule::generate` | ported |
| Preferences survey | Time-of-day bands, days off and strength, earliest and latest, day layout, gaps, breaks, minimum break, lunch, blocked times (add, enable, strength, remove), format and strength, campus and strength, seats, instructors, credit target, plus the natural-language line. The window uses `AdwClamp`, `AdwPreferencesGroup`, `ComboRow`, `SwitchRow`, and `EntryRow`, with day toggles that wrap | ported |
| Ranking with reasons | List shows CRNs and reason text | ported |
| No-results suggestions | `suggest_relaxations` titles when Generate finds nothing | ported |
| Export .ics | `schedule::ics_export` aligns weekly meetings to the first class day and includes final exams. The window reports skipped entries and avoids saving an empty calendar (`ics_export.rs`) | ported |
| Export an image | `schedule::week_png` | ported |
| Copy CRNs | `schedule::copy_crns` and Ctrl+C | ported |
| Autofill from the degree plan | `planlogic::schedule_suggestions` | ported |
| Apple Intelligence description | `nl.rs` `interpret`, deterministic | substituted |
| EventKit | An `.ics` file you import yourself | substituted |

## Degree plans and the audit

| Swift | Linux | Status |
| --- | --- | --- |
| PDF import of a View Plan export | `pdftotext -layout`, then `degree_format::parse` | ported |
| Edit semesters and courses, checks, totals | Add semester, add a code, drag between semesters, duplicate and prerequisite checks, credit totals, offering line on each course | ported |
| Export PDF in the same layout | `degree_format::pdf` (A4, Helvetica, 115-dash rule, hour labels) | ported |
| Autofill missing catalog courses | Audit leftovers that exist in the snapshot | ported |
| Requirements from catalog.northeastern.edu | “Load requirements” fetches the path and runs `program_parser`. Saved next to user data | ported |
| `DegreeAudit.swift` greedy fill, substitutions, petitions, waivers, rebalance, NUpath, minimums | `degree_audit.rs` and `nupath.rs`. Petition questions (`petition.rs`) are a section on the degree plan: same-as-requirement, any number, or a different minimum, plus near misses | ported |
| Equivalences, renumbered courses, title match | `equivalences.rs` groups, `titles_alike`, `cross_list_equivalent`. Degree Plans asks “Does CS 2510 count as CS 2100?” for a plan course the term does not list (`suggestions.rs`). Yes declares an equivalence. No is remembered in `dismissed-equivalences.txt` | ported |
| Older-term offering history and catalog entries | `offering.rs` and `course_info.rs`. Degree Plans → Check older terms asks Banner, caches the answers, shows offering summaries, and suggests semester moves (`reorder.rs`) | ported |
| Student name and ID | The Mac import sheet lets you discard both fields before saving. Linux saves the imported plan immediately with both fields. PDF and JSON exports omit them unless you enable the export setting. Folder sync always omits them | partial |

## Seats, rooms, professors, Up Next

| Swift | Linux | Status |
| --- | --- | --- |
| Seat alerts every 15 minutes while open | In-app timer (`seat_check_minutes`, default 15) and `notify-send`. Queries Banner for watched sections, then compares against the previous seat check | ported |
| Background refresh | Portal `org.freedesktop.portal.Background.RequestBackground` on startup, and `packaging/termorganize-seat-watch.timer` running `termorganize --seat-watch`. Not a direct BackgroundTasks clone | substituted |
| Free rooms timeline | Cairo bars from 7:00 AM to 10:00 PM (`rooms::Moment::FIRST_CLASS` through `LAST_CLASS`). Green is free, dimmer before the current time when the date is today. Gray blocks are classes, labeled with the course. Day, date, and building search stay | ported |
| Professors | `professors.rs` and a professor page | ported |
| Menu-bar Up Next | Header subtitle via `upnext.rs` when a generated or selected schedule has meetings today | substituted |
| Spotlight | `termorganize --search` and `search_provider.rs` (`org.gnome.Shell.SearchProvider2`) | substituted |

## Links, settings, data

| Swift | Linux | Status |
| --- | --- | --- |
| `termorganize://` and `neuclasssearch://` | `links.rs`, opened from the command line and the `.desktop` MimeType | ported |
| PDF Open With | `MimeType=application/pdf` and a path argument | ported |
| User data JSON, export and import | `store.rs`. Export omits the student unless the setting is on | ported |
| iCloud / CloudKit merge | `ui.rs` writes a JSON snapshot on save and pulls a newer folder copy at startup using `store.rs`. The app restores local color scheme, seat interval and sync settings on pull. No CloudKit | substituted |
| Legal text and disclaimer | `legal.rs`, first-run dialog, About | ported |
| Tests | `crates/core/tests/` includes the prerequisite, schedule, degree and support suites plus focused regressions. The CloudKit stand-ins check that Linux does not consult Apple container IDs or code signatures. The live Banner test is ignored by default | substituted |

## Not carried over

- The iPhone and iPad apps, widgets, and App Intents.
- CloudKit entitlements and code-signature checks.
- Every Mac table column. Header buttons sort by code, title, and open seats.
