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
license text is in `LICENSE` in the source tree and in `share/termorganize/LICENSE.txt`
alongside this notice in the Flatpak, AppImage and native tarball.

If you distribute this app you must make its complete corresponding source code available
to recipients under the same license (AGPL-3.0 §6). The Linux About window and Settings
use `SOURCE_CODE_URL` in `crates/core/src/legal.rs` for the source link.

## Swift sources behind the Linux port

This app is a modified work based on **SearchNEU** (<https://github.com/sandboxnu/searchneu>).
SearchNEU is copyright (C) Sandbox at Northeastern University and the SearchNEU contributors
and is licensed under the GNU Affero General Public License v3. Upstream revision consulted:
`3ffa0f2402054ffe1115178b92bb3b99da1bdcba` (2026-09-30).

The following parts were ported from SearchNEU's TypeScript sources to Swift and modified
on 2026-10-02 to 2026-10-05. Each file carries a notice naming its upstream source files, the upstream
copyright holder, the license, and the date and nature of the modification.

| This project | Derived from (SearchNEU) | Modifications |
| --- | --- | --- |
| `NEUClassSearch/Core/Banner/BannerParsers.swift` | `packages/scraper/src/generate/steps/reqs.ts` (`parsePrereqs`, `parseCoreqs`), `packages/scraper/src/generate/steps/courseNames.ts` | Ported to Swift; tolerant of unknown subjects and score-less tests; college/department parsing added |
| `NEUClassSearch/Core/Banner/CatalogBuilder.swift` | `packages/scraper/src/generate/marshall.ts` (`arrangeCourses`) | Ported to Swift; merge logic for on-device refreshes added |
| `NEUClassSearch/Core/Banner/BannerClient.swift` | `packages/scraper/src/generate/endpoints.ts`, `packages/scraper/src/generate/fetch.ts`, `packages/scraper/src/generate/steps/sections.ts`, `packages/scraper/src/generate/steps/terms.ts`, `packages/scraper/src/generate/steps/campuses.ts` | Endpoint usage, cookie-pool and retry approach re-implemented with URLSession (smaller session pool); per-course live refresh, attribute lookups and course-detail merging added |
| `NEUClassSearch/Core/Banner/BannerModels.swift` | `packages/scraper/src/schemas/banner/*.ts`, `packages/scraper/src/generate/marshall.ts` (`parseMeetingTimes`) | Lenient Decodable models; meeting times converted to minutes after midnight and dates to ISO format |
| `NEUClassSearch/Core/Models/Requisite.swift` | `packages/scraper/src/types.ts`, `packages/scraper/src/generate/steps/reqs.ts` (`getAllPrereqsForSingleCourse`, `mergeSameConditionTypes`) | Requisite tree as a Swift enum; satisfaction checks, summary and compact Codable encoding added |
| `NEUClassSearch/Core/Models/TermCatalog.swift` | `packages/scraper/src/generate/steps/reqs.ts` (`populatePostReqs`) | `recomputePostreqs()` ported to Swift; postrequisites stored as a sorted course list |
| `Tools/CatalogSnapshot/main.swift` | `packages/scraper/src/generate/main.ts` | Same scrape flow, lower request concurrency, writes the app's catalog format |
| `NEUClassSearchiOS/Features/Course/RequisiteTreeView.swift` | `apps/searchneu/components/catalog/Requisites.tsx` | Reimplemented natively in SwiftUI |
| `NEUClassSearchMac/Catalog/MacRequisiteTreeView.swift` | `apps/searchneu/components/catalog/Requisites.tsx` | Reimplemented natively in SwiftUI for the Mac: courses are buttons that open course windows, with hover states and context menus |
| `NEUClassSearch/Logic/Schedule/ScheduleScoring.swift` | `apps/searchneu/lib/scheduler/binaryMeetingTime.ts`, `apps/searchneu/lib/scheduler/filters.ts` | Interval and measurement code ported to Swift (split out of the generator); scores weighted by the student's preferences added |
| `NEUClassSearch/Logic/Schedule/ScheduleGenerator.swift` | `apps/searchneu/lib/scheduler/generateSchedules.ts`, `apps/searchneu/lib/scheduler/binaryMeetingTime.ts`, `apps/searchneu/lib/scheduler/filters.ts` | Ported to Swift; odometer replaced by a depth-first search with forward checking, maximal optional-course combinations, scoring and sort options, sampling of very large search spaces |
| `NEUClassSearch/Logic/Watchlist/WatchlistComparison.swift` | `packages/scraper/src/update/main.ts` (seat-change rules) | Reimplemented as a pure function feeding on-device notifications instead of SMS |

The rest of the app (SwiftUI interface, widgets, storage, notifications, rooms, calendar
export) is original work released under the same license. Some of it was designed after
SearchNEU's features: the on-device search in `NEUClassSearch/Services/SearchEngine.swift`
(compare `apps/searchneu/lib/catalog/use-catalog-search.ts`), the course page and the
rooms page. These are independent implementations, not translations of SearchNEU's code.

"SearchNEU" and "Sandbox" are names of their respective owners. This project is **not
affiliated with, endorsed by, or sponsored by Sandbox or Northeastern University**.

## Course data

Course, section, seat and instructor information is retrieved from Northeastern
University's public class search (<https://nubanner.neu.edu/StudentRegistrationSsb>),
the same source SearchNEU uses. Course titles, descriptions and other catalog content are
© Northeastern University. This data is **not** covered by this project's AGPL license
grant. The app uses "Northeastern University" and "NUpath" only descriptively and
includes no Northeastern logos or other marks.

The original Swift project generated its Fall 2026 snapshot on 2026-10-03 with
`Tools/build-catalog-snapshot.sh`.

Linux ships the Fall 2026 and Spring 2027 snapshots from `data/catalog`. They include
public instructor names and retain instructor email addresses only when the ASCII domain
matches `northeastern.edu` or `neu.edu` exactly, ignoring ASCII case. Subdomains,
trailing dots and whitespace are rejected.

SearchNEU's separate cache repository (`sandboxnu/searchneu-cache`) was **not** used or
redistributed, because it does not carry a license.

When you load degree requirements, the app fetches the path you enter from
Northeastern's public academic catalog (<https://catalog.northeastern.edu>) and
caches the parsed requirements locally. These requirements are © Northeastern
University and are separate from the two bundled course snapshots.

### Degree audit plans

Term Organize reads and writes the layout of Northeastern's *View Plan* PDF. The layout
was reimplemented from a sample export without including any code or templates from
the degree audit system.

Linux processes PDFs locally. It uses `pdftotext` for import and writes PDFs in Rust.
The local plan can contain an imported student name and ID. PDF and JSON exports
and the optional folder sync copy omit those fields. The imported filename and
the selected sync folder path also stay on the device. Plan names and other
user-entered text remain in the shared data.

## Software in the original Apple app

No third-party libraries or assets are used; the only third-party code is the
SearchNEU-derived code listed above. The app uses only Apple system frameworks (such as
SwiftUI, WidgetKit, EventKit, UserNotifications, BackgroundTasks, AppIntents, CoreSpotlight,
CloudKit, FoundationModels, NaturalLanguage, PDFKit, UniformTypeIdentifiers and Foundation).
Apple Intelligence (FoundationModels) runs on the device; nothing typed into the schedule
description is sent anywhere. SF Symbols are used in the interface under Apple's terms; the
app icon is an original vector drawing and does not use SF Symbols.

## Linux port

The GNOME build in this tree (`crates/core`, `crates/app`) is a further modification of the
Swift sources above, released under the same AGPL-3.0-only terms. Search, schedule generation,
degree audit, NUpath matching, requisite parsing, and seat comparison follow those Swift
files, which themselves follow SearchNEU where the table says so. The window uses GTK 4 and
libadwaita. Folder sync uses a JSON file. The app provides GNOME Shell search. Schedule
descriptions are parsed on the device by `crates/core/src/nl.rs` and are not sent to a model.

The catalog snapshots are LZFSE-compressed. The decoder is the vendored C library in
`crates/core/vendor/lzfse`, which is Apple's LZFSE under its own BSD-style license
(`crates/core/vendor/lzfse/LICENSE`). All three packages include the full Apple notice in
`share/termorganize/LICENSE-LZFSE.txt`. HTTP uses the `ureq` crate. Neither is covered by the
SearchNEU grant. All three packages list the app's Rust dependencies, versions, copyright
notices and license texts in `share/termorganize/THIRD-PARTY-LICENSES.txt`.
The `glib` crate adapts its `function_name!` macro from `stdext` (MIT). In
`icu_provider`, the `fxhash_32` function comes from `rust-lang/rustc-hash`
(Apache-2.0 OR MIT).

The compiled programs include the Rust standard library. It is copyright the
Rust project developers and is available under the MIT license or the Apache
License 2.0. The toolchain ships those texts as `share/doc/rust/LICENSE-MIT`
and `share/doc/rust/LICENSE-APACHE`:
<https://github.com/rust-lang/rust/blob/master/LICENSE-MIT> and
<https://github.com/rust-lang/rust/blob/master/LICENSE-APACHE>.

The AppImage bundles GTK 4, libadwaita, GLib and other shared libraries.
Their distribution copyright and license files are under
`usr/share/doc/<package>/copyright` in the extracted AppImage.

The Flatpak includes `pdftotext` from [Poppler](https://poppler.freedesktop.org/).
The executable is in `/app/bin` and its author list and GPL texts are in
`/app/share/licenses/poppler`. The Flatpak manifest identifies the exact source
archive and build options. The AppImage and native tarball use the host's
`pdftotext` for PDF import.

Unofficial. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox.
