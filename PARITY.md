# Parity with the Mac app

Term Organize for Linux is unofficial and is not affiliated with Northeastern University or Sandbox. The spec is the Swift app in [Northeastern-Term-Organize](https://github.com/AlexmChadwick/Northeastern-Term-Organize), especially the README section “On the Mac”. Shortcuts use Ctrl where the Mac app uses Command.

Status words: **ported** (same behavior, covered by tests or the window), **substituted** (a Linux stand-in for an Apple-only API), **partial** (the core is there and the window does not expose all of it), **gap** (not in this build).

## Window

| Mac | Linux | Status |
| --- | --- | --- |
| Sidebar of Search, Subjects, Saved, Professors, Free Rooms, schedules, degree plans, watchlist | `crates/app/src/ui.rs` areas, `adw::NavigationSplitView`. The split and each page expand so the page fills the window (`--smoke` checks the height) | ported |
| Term menu in the toolbar | Header `DropDown`. Bundled and cached terms open immediately. The menu also lists Banner’s terms (`classSearch/getTerms`) and downloads a missing term with `CatalogBuilder` (`catalog.rs`), then caches `term-{code}.catalog` | ported |
| Resizable panes; small window floats the sidebar | Subjects, Schedules, and Degree Plans use `gtk::Paned` with both children resizing, so the divider keeps a share of the width (0.28, 0.26, 0.24). Dragging it under 80px hides that pane. Double-click restores the share. The sidebar collapses under 860px | ported |
| Course and professor windows side by side | Clicking a course or professor opens an `adw::Window`. Search stays put, so several courses can be open at once | ported |
| Tables, context menus, Return to open, Delete to remove | Right-click menus on courses, professors, sections, schedule courses, degree-plan courses, the watchlist, and plan lists. Return opens a course or professor (a section row copies its CRN). Delete removes a saved course, a schedule or degree-plan course, a watched section, or a plan. Column buttons sort by code, title, and open seats | ported |
| Drag a degree-audit PDF onto the window | `gtk::DropTarget` on the window, plus File → Import and Ctrl+O | ported |
| Drag courses between semesters, or a code onto a schedule | Semester rows drag by course id (`editing::move_course_at`). A search row or a degree-plan course can be dropped onto a semester or onto the schedule’s course list (`attach_schedule_drop`) | ported |
| Menus and shortcuts (New Schedule, New Degree Plan, Import, Export, Print, Reload, areas 1-8) | Menubar and accelerators in `install_actions`. Print is Ctrl+P | ported |
| Settings: General, Data, iCloud, Notifications, About | Preferences window. Folder sync stands in for iCloud. About uses `adw::AboutWindow` and `crates/core/src/legal.rs` | substituted |
| Dark mode | `adw::StyleManager` Follow system / Light / Dark | ported |
| First-run unofficial notice | Alert dialog with the same sentence as the Mac app | ported |

## Search

| Swift | Linux | Status |
| --- | --- | --- |
| `Services/SearchEngine.swift`: codes over titles, prefixes, typos, aliases, CRN, every token | `crates/core/src/search.rs` | ported |
| Filters: subjects, NUpath (all must match), level, credits, campus, class type, honors, open seats, instruction, allowed days, starts after, ends before | Same struct. The window exposes each of those, including a class-type dropdown (one type at a time) | ported |
| Empty query lists courses that pass the filters | Same | ported |
| Sort relevance, number, title, open seats | Header dropdown | ported |

## Courses and Banner

| Swift | Linux | Status |
| --- | --- | --- |
| Course page, credits, NUpath, description | Course page | ported |
| Prerequisite and corequisite trees | `outline.rs` `RequisiteLayout`, drawn as chips (done, grey if the term does not list the course, click opens that course). Spoken description underneath | ported |
| Live sections, seats, waitlists | “Refresh sections” searches Banner by term and exact course, merges sections into the shared search and schedule index, and saves the term catalog. Cross-list CRNs are fetched and cross-list seat totals take precedence. Empty results, wrong-term results, and errors preserve cached sections. Course windows fetch missing faculty and restrictions, and load description, requisites and catalog details for stubs. Failed detail requests preserve cached values. A section row reads "N of CAP open" ("N seats" when the capacity is unknown), prefixed "Full" at 0 seats, then "Waitlist count/capacity" when `waitCapacity` > 0 (as on web); the detail pane shows the same text in its summary line and its Enrollment line has no waitlist half. Absent wait fields decode as 0 (bundled and cached catalogs). A section with `waitCount` > 0 is Waitlist (orange row and summary text), not open: it is left out of "N of M open", the Open Seats filter, and seat alerts. One helper `open_seats` (0 while `waitCount` > 0) feeds every openness read: stats and seat sort, row text, generator hide-full, min-seats and ranking, preference rules (a queued section is full even with an unknown capacity), plan full warning (`is_full` = not open), watch seeding (`WatchItem::seed`) and alerts, MCP `seats_remaining`. MCP also returns `waitlist_count` and `waitlist_capacity`. Live refresh updates count and capacity. A queue with capacity 0 reads "Waitlist n" and is still not open. Cross-listed sections do not aggregate `waitCount` (a queue on a sibling is not seen). Core tests cover the row text, style class and watch seed, stats, generator ranking, plan warning, Open Seats filter, live parsing and merge, and MCP JSON; the GTK widgets that call them (`ui.rs`) have no tests and are verified by the CI build only. | ported |
| `BannerClient.swift` full session pool and term scrape | `fetch_all_sections` probes `totalCount`, then uses up to four search sessions. Each session fetches the pages `page % sessions`, one request at a time. `perform` retries HTTP 429, 5xx, and transport errors four times: delay starts at 1s, doubles, and stops at 20s, plus 0-0.5s of jitter. Sections merge through `catalog::merge`. The app ships `data/catalog/term-202710.catalog` and `data/catalog/term-202730.catalog`. A fresh launch opens the newest bundled term | ported |
| Course page for a course the loaded term does not list | A course found in another bundled term shows from that list ("Not offered in {term}; last listed {term}", never "No longer offered" because retirement is unknown there). Otherwise one worker asks Banner's catalog, one course at a time with 300 ms between requests, and drops courses whose window was closed or whose term changed. The page shows a spinner while loading, then title, credits, description, prerequisites, corequisites and a catalog link. Mutual exclusions, attributes, restrictions and fees are separate sections: each lists its values, is left out when empty, or says "Couldn't load this section" alone. A failed description only adds "Description unavailable". After the first failed request no more are made and the remaining sections say "Not checked". A failed required request shows "{key} · Couldn't check {term}" with the Windows connection message and a "Try again" button; reopening the course also retries. A course the catalog does not list shows "{key} · Not listed in {term}". Course, subject, number and term are percent-encoded. Instructor emails are not part of this page. Covered by core tests (`course_page_lookup.rs`, `course_page.rs`); the GTK page itself is verified by CI build only | ported |
| Save, recents, watch a section, copy CRN | Those actions | ported |

## Schedules

| Swift | Linux | Status |
| --- | --- | --- |
| Plans, primary plan, add and remove courses | `SchedulePlan` and the Schedules pane | ported |
| Week calendar | Cairo week drawing. Saturday and Sunday appear when Settings → show weekends is on, or when a meeting falls on them. The hour range follows the calendar start and end hours and stretches to fit the meetings | ported |
| Conflict detection, 5-minute masks, half-term date overlap | `schedule.rs` `ScheduleSlotMask`, `Meeting::overlaps` | ported |
| Generator: DFS, forward checking, optional courses, sampling, best-N | `schedule::generate` | ported |
| Preferences survey | Time-of-day bands, days off and strength, earliest and latest, day layout, gaps, breaks, minimum break, lunch, blocked times (add, enable, strength, remove), format and strength, campus and strength, seats, instructors, credit target, plus the natural-language line. The window uses `AdwClamp`, `AdwPreferencesGroup`, `ComboRow`, `SwitchRow`, and `EntryRow`, with day toggles that wrap | ported |
| Ranking with reasons | List shows CRNs and reason text | ported |
| No-results suggestions | `suggest_relaxations` titles when Generate finds nothing | ported |
| Export .ics | `schedule::ics`, same VTIMEZONE and UID shape, final exams, weekly meetings aligned to first class day | ported |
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
| `MacDegreeRequirementsSetupSheet.swift` | Degree Plans → Load requirements opens a draft for the displayed plan. Pick a year, search programs by name, degree or campus, and choose a concentration or Decide later. The initial year is the plan's own catalog year, else the year suggested by completed credits. An older Linux audit never sets the initial year. Setup prefers the plan's program. Otherwise it uses the program path from an older Linux audit, ignoring any archive year in that path. With neither, a unique program match from the audit code is suggested even across campuses or after opening an HTML file. Changing years matches a program by path then title and a concentration by ID then name. Save requires a readable rules page. Cancel leaves the plan unchanged. Turning checks off requires confirmation and keeps substitutions and petitions. A manually entered archive path must match the selected year. Covered by `program_setup.rs` and the Xvfb dialog tests in `ui/requirements.rs` | ported |
| `ProgramCatalogRepository.swift` and `ProgramCatalogStore.swift` | `program_catalog.rs` reads editions, the selected year's A to Z index, program rules and available universitywide minimums from catalog.northeastern.edu. Opening setup refreshes current pages after a week. Archived pages are reused. Older Linux audits always show that the year is unconfirmed. If the selected catalog pages are missing, an older audit can still open when the program paths match across editions. Saving a program or turning off checks in Load requirements retires that plan's old copy. Linux uses the default undergraduate minimums page only for undergraduate programs. Offline fixtures cover edition changes, failed reads and cache reuse | ported |
| `DegreeAudit.swift` greedy fill, substitutions, petitions, waivers, rebalance, NUpath, minimums | `degree_audit.rs` and `nupath.rs`. Petition questions (`petition.rs`) are a section on the degree plan: same-as-requirement, any number, or a different minimum, plus near misses | ported |
| Equivalences, renumbered courses, title match | `equivalences.rs` groups, `titles_alike`, `cross_list_equivalent`. Degree Plans asks “Does CS 2510 count as CS 2100?” for a plan course the term does not list (`suggestions.rs`). Yes declares an equivalence. No is remembered in `dismissed-equivalences.txt` | ported |
| Older-term offering history and catalog entries | `offering.rs` and `course_info.rs`. Degree Plans → Check older terms asks Banner, caches the answers, shows offering summaries, and suggests semester moves (`reorder.rs`) | ported |
| Student name and ID | Kept only when present in an import. Left out of exports and folder sync unless Settings includes them | ported |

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
| iCloud / CloudKit merge | `sync.rs` last-write-wins folder sync. Device-only fields (color scheme, seat interval) stay local. No CloudKit | substituted |
| Legal text and disclaimer | `legal.rs`, first-run dialog, About | ported |
| Tests | All 373 Swift `@Test`s are ported under `crates/core/tests/` (`prerequisite_data.rs` 99, `schedule_suites.rs` 120, `degree_suites.rs` 66, `support_suites.rs` 88), plus `parity.rs` and `ics_export.rs`. CloudKit container, entitlement, and code-signature checks assert the Linux stand-in: merge does not read a container id or a signature. Three live service tests in `banner.rs` and `program_catalog.rs` are opt-in | ported |

## Not carried over

- The iPhone and iPad apps, widgets, and App Intents.
- CloudKit entitlements and code-signature checks.
- A split pane that floats over the other view when the window is too narrow for both. The sidebar collapses under 860px instead.
- Every Mac table column. Header buttons sort by code, title, and open seats.
