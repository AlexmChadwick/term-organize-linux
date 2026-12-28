# Notice

**Term Organize** is an unofficial Linux app for searching Northeastern
University courses, building class schedules, planning degrees, and getting seat alerts.

Copyright (C) 2026 Term Organize contributors. Source code:
<https://github.com/AlexmChadwick/term-organize-linux>.

This program is free software: you can redistribute it and/or modify it under the terms
of the GNU Affero General Public License as published by the Free Software Foundation,
version 3 (SPDX: `AGPL-3.0-only`).

This program is distributed in the hope that it will be useful, but **WITHOUT ANY
WARRANTY**; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A
PARTICULAR PURPOSE. See the GNU Affero General Public License for more details. The full
license text is in the repository's [`LICENSE`](https://github.com/AlexmChadwick/term-organize-linux/blob/main/LICENSE). Linux packages include
the same text as `share/termorganize/LICENSE.txt` under their install prefix.
**About Term Organize** identifies the license and links to the source repository.
If you distribute this app, make the complete corresponding source available to
recipients under the same license (AGPL-3.0 §6). For a modified build, update
`SOURCE_CODE_URL` in `crates/core/src/legal.rs` to point to the corresponding source.

## Based on SearchNEU

This app is a modified work based on **SearchNEU** (<https://github.com/sandboxnu/searchneu>).
SearchNEU is copyright (C) Sandbox at Northeastern University and the SearchNEU contributors
and is licensed under the GNU Affero General Public License v3. Upstream revision consulted:
`3ffa0f2402054ffe1115178b92bb3b99da1bdcba` (2026-09-30).

The table traces the Linux port through the
[Swift project at `c699cf3`](https://github.com/AlexmChadwick/Northeastern-Term-Organize/tree/c699cf3811d5537a7f979ba54026fdfe92f04cb1)
to SearchNEU.
The following parts were ported from SearchNEU's TypeScript sources to Swift and modified
on 2026-10-02 to 2026-10-05. Each file carries a notice naming its upstream source files, the upstream
copyright holder, the license, and the date and nature of the modification.

| Swift source | Derived from (SearchNEU) | Modifications |
| --- | --- | --- |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Banner/BannerParsers.swift` | `packages/scraper/src/generate/steps/reqs.ts` (`parsePrereqs`, `parseCoreqs`), `packages/scraper/src/generate/steps/courseNames.ts` | Ported to Swift; tolerant of unknown subjects and score-less tests; college/department parsing added |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Banner/CatalogBuilder.swift` | `packages/scraper/src/generate/marshall.ts` (`arrangeCourses`) | Ported to Swift; merge logic for on-device refreshes added |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Banner/BannerClient.swift` | `packages/scraper/src/generate/endpoints.ts`, `packages/scraper/src/generate/fetch.ts`, `packages/scraper/src/generate/steps/sections.ts`, `packages/scraper/src/generate/steps/terms.ts`, `packages/scraper/src/generate/steps/campuses.ts` | Endpoint usage, cookie-pool and retry approach re-implemented with URLSession (smaller session pool); per-course live refresh, attribute lookups and course-detail merging added |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Banner/BannerModels.swift` | `packages/scraper/src/schemas/banner/*.ts`, `packages/scraper/src/generate/marshall.ts` (`parseMeetingTimes`) | Lenient Decodable models; meeting times converted to minutes after midnight and dates to ISO format |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Models/Requisite.swift` | `packages/scraper/src/types.ts`, `packages/scraper/src/generate/steps/reqs.ts` (`getAllPrereqsForSingleCourse`, `mergeSameConditionTypes`) | Requisite tree as a Swift enum; satisfaction checks, summary and compact Codable encoding added |
| `TermOrganizeKit/Sources/TermOrganizeKit/Core/Models/TermCatalog.swift` | `packages/scraper/src/generate/steps/reqs.ts` (`populatePostReqs`) | `recomputePostreqs()` ported to Swift; postrequisites stored as a sorted course list |
| `Tools/CatalogSnapshot/main.swift` | `packages/scraper/src/generate/main.ts` | Same scrape flow, lower request concurrency, writes the app's catalog format |
| `NEUClassSearchiOS/Features/Course/RequisiteTreeView.swift` | `apps/searchneu/components/catalog/Requisites.tsx` | Reimplemented natively in SwiftUI |
| `NEUClassSearchMac/Catalog/MacRequisiteTreeView.swift` | `apps/searchneu/components/catalog/Requisites.tsx` | Reimplemented natively in SwiftUI for the Mac: courses are buttons that open course windows, with hover states and context menus |
| `TermOrganizeKit/Sources/TermOrganizeKit/Logic/Schedule/ScheduleScoring.swift` | `apps/searchneu/lib/scheduler/binaryMeetingTime.ts`, `apps/searchneu/lib/scheduler/filters.ts` | Interval and measurement code ported to Swift (split out of the generator); scores weighted by the student's preferences added |
| `TermOrganizeKit/Sources/TermOrganizeKit/Logic/Schedule/ScheduleGenerator.swift` | `apps/searchneu/lib/scheduler/generateSchedules.ts`, `apps/searchneu/lib/scheduler/binaryMeetingTime.ts`, `apps/searchneu/lib/scheduler/filters.ts` | Ported to Swift; odometer replaced by a depth-first search with forward checking, maximal optional-course combinations, scoring and sort options, sampling of very large search spaces |
| `TermOrganizeKit/Sources/TermOrganizeKit/Logic/Watchlist/WatchlistComparison.swift` | `packages/scraper/src/update/main.ts` (seat-change rules) | Reimplemented as a pure function feeding on-device notifications instead of SMS |

**Swift provenance.** The SwiftUI interface, widgets, storage, notifications, rooms
and calendar export in the Swift project are original work under the same license.
SearchNEU inspired the course and rooms pages and the on-device search in
`TermOrganizeKit/Sources/TermOrganizeKit/Services/SearchEngine.swift`
(compare `apps/searchneu/lib/catalog/use-catalog-search.ts`). The Swift authors
implemented those features independently.

"SearchNEU" and "Sandbox" are names of their respective owners. This project is **not
affiliated with, endorsed by, or sponsored by Sandbox or Northeastern University**.

## Course data

Course, section, seat and instructor information is retrieved from Northeastern
University's public class search (<https://nubanner.neu.edu/StudentRegistrationSsb>),
the same source SearchNEU uses. Course titles, descriptions and other catalog content are
© Northeastern University. The Linux app bundles Fall 2026 and Spring 2027 snapshots in
`data/catalog/term-202710.catalog` and `data/catalog/term-202730.catalog`.
The instructor email filter allows only the exact domains `northeastern.edu`
and `neu.edu`. It excludes subdomains. This data belongs to Northeastern
University and is **not** covered by this project's AGPL license grant. "Northeastern
University" and "NUpath" are used only descriptively; no Northeastern logos or other marks
are included.

SearchNEU's separate cache repository (`sandboxnu/searchneu-cache`) was **not** used or
redistributed, because it does not carry a license.

Degree requirements are read on the device from Northeastern's public academic catalog
(<https://catalog.northeastern.edu>) for the catalog year and program the user picks, and kept
on the device. Like the class search data, catalog content is © Northeastern University; none
of it is bundled with the app, and it is shown only to the user who looked it up.

### Degree audit plans

The degree plan importer reads, and the exporter reproduces, the text layout of the PDF that
Northeastern's degree audit planner creates with *View Plan* (header fields, “Completed
Courses”, semester headings and course lines, on A4 pages in Helvetica). The layout was
reimplemented from a sample export; no code, templates or other material from the degree
audit system are included. Linux imports text using Poppler's `pdftotext` and writes PDFs
with `crates/core/src/degree_format.rs`. Optional folder sync writes plan data without
the student name and ID. PDF and JSON exports omit those fields by default.

## Linux port

The GNOME build in this tree (`crates/core`, `crates/app`, `crates/mcp`) is a further modification of the
Swift sources above, released under the same AGPL-3.0-only terms. Search, schedule generation,
degree audit, NUpath matching, requisite parsing, and seat comparison follow those Swift
files, which themselves follow SearchNEU where the table says so. The window uses GTK 4 and
libadwaita. Folder sync uses JSON. GNOME Shell provides desktop search. Schedule
descriptions are parsed on the device by `crates/core/src/nl.rs` and are not sent to a model.

## Third-party software

Native, Flatpak and AppImage installs include `share/termorganize/RUST-NOTICES.txt`
under the install prefix. It lists the versions, attributions and license texts
for the Rust crates used in the locked desktop build, including build dependencies.
The installer reads these notices from the crate sources reported by Cargo.

The bundled catalog snapshots use LZFSE compression. Apple's C library in
`crates/core/vendor/lzfse` has its own BSD-style license. Packages include it as
`share/termorganize/LZFSE-LICENSE.txt`. The Rust crates and LZFSE are separate
third-party components outside the SearchNEU grant.

The unofficial notice is unchanged: this program is not affiliated with, endorsed by, or
sponsored by Northeastern University or Sandbox.
