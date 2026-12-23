# Quill roadmap: milestones and what's next

> **Last reviewed:** 2026-12-23 · **Last updated:** 2026-12-23 · **Change:** minor (math pipeline split into internal AST, parser, notation normalization, validation and Maxima code generation; Unicode operators, roots, superscripts and degrees are parsed directly instead of rewritten as a string; previously minor: persistent per-session Maxima service with version check, framed requests, timeout/cancel, restart, reset and cached definitions; previously minor: gap #5 closed: drag-and-drop moves, move options and tracked style/table/section changes landed; focus narrowed to open gaps #2–#4 and #6–#7 (~70–115 h + owner decisions); gap #1 corpus closed; content controls, move tracking and direct printing landed, 19 UI languages and 4 proofing languages, v1.2.0 and open PR #3, milestones and alpha gate refreshed; readiness estimates retained from 2026-10-10; previously minor: Group/Ungroup #267 reflected in M4 and M11; previously minor: release 1.1.0) · **Target:** Microsoft Word (Microsoft 365) for Mac 16.113.4

Forward-looking plan. The summary is [`ROADMAP.md`](../ROADMAP.md); the ranked work list is
[`gaps.md`](gaps.md); the numbers are in [`target-app-parity.md`](target-app-parity.md). Hours are
Opus 5.5 agent wall-clock.

## Current focus (toward beta, ~70–115 h plus owner decisions)

1. **Review and land open PR #3** (Quill 1.2 release line; owner decisions remain: Aptos-metric font, Danish dictionary source and native review, crate names, signing secrets, release branch). The tracker has 0 open issues and 1 open PR on 2026-12-22; the ~45 open PRs from the 2026-10-10 review are gone.
2. **Preserve remaining native ink and close object gaps** (gap #2, 4–8 h; gap #10, 20–30 h): drawing-level native ink, charts, SmartArt, OLE and drawing canvases are kept on save; direct run-level and nested ink remain unread, charts/SmartArt from Word stay read-only (gap #13, 35–55 h, after beta), and rotated text box editing, 3-D effects, automatic connector routing and canvas member dragging remain. Gap #1 closed 2026-11-17: the 71 Apache POI files in `corpus/docx/` round-trip with zero losses and the 26 Word-refused files remain refused.
3. **Stability sweep** (gap #3, 20–30 h): verify the October crash, hang and Windows write-failure reports remain fixed on real hardware (the tracker is clean on 2026-12-22), and add the missing autosave/recovery soak test; hangs and GPU faults still need coverage beyond the panic guard.
4. **Pagination fidelity** (gap #4, 30–50 h + owner font decision): columns balance before continuous section breaks (#350) and long footnotes continue (#352); remaining: Aptos-metric font, legacy `w:compat` options mostly untested, and a page-by-page Word comparison harness.
5. **Remaining beta gaps**: print dialog depth (#6, 5–8 h: driver tray/options and pages per sheet; direct desktop printing through craft-print has landed), and dialog depth (#7, 11–19 h: 56 modal dialogs vs Word's ~100). Gap #5 (tracking edge cases) closed 2026-12-22: drag-and-drop moves, move options and tracked style/table/section changes landed.

## Alpha gate (core workflows)

The core-workflow gate from the craftrules progress-docs standard: what a typical Word user does
every day, checked end to end on the main platform (macOS desktop), including save and reopen.
"Partial" here means rough but not blocking: the workflow completes.

| Core workflow | Works end to end? | Evidence | Hours to pass |
|---|---|---|---|
| Write and format a document: type, fonts, paragraph formatting, styles, lists, undo, find/replace; save as .docx and reopen | yes | 689 engine commands (source count), typing parity pinned by `tests_typing.rs`, DOCX round-trip tests (`crates/docx/tests/roundtrip.rs`) | 0 |
| Open a .docx someone sent, edit it, send back a .docx Word opens | yes | Word opens our files; the real-world corpus (71 files) opens, rounds through read→write→read and diffs clean with zero losses; 26 Word-refused files remain refused; charts/SmartArt/OLE are kept on save (charts/SmartArt from Word read-only); move tracking and content controls landed; remaining beta fidelity gap #2 | 0 (beta work: 9–16) |
| Build a structured document: tables, pictures, headers/footers, page numbers, sections, columns | yes | Tables with row splitting and floating tables (#137), floating pictures (#136), first/odd/even headers; columns balance before continuous section breaks (#350); long footnotes continue (#352) | 0 |
| Review with others: comments, track changes, accept/reject, compare | yes | Margin balloons, tracked insert/delete incl. paragraph marks (#125, #244), formatting revisions (#41), move tracking with drag-and-drop and move options (#400, #5), tracked style/table/section changes (#5), content controls (#381), compare | 0 |
| References for reports and papers: TOC, footnotes, citations and bibliography, captions | yes | Updatable TOC field (#52), notes with continuation (#352), all 12 bibliography styles (#383), Zotero (#189); bibliography sources not yet saved in DOCX (#169, gap #15) | 0 |
| Share or print: export PDF, print | yes | PDF export solid (krilla); desktop File › Print submits through craft-print with printer choice, copies, collation, duplex and grayscale (#641); web prints through the browser; print dialog depth remains gap #6 | 0 |

**Result: passes.** Every core workflow completes on macOS and the work saves and reopens; residual
items are fidelity gaps (beta work), not broken workflows. Quill stays **alpha**.

## Milestones

| # | Milestone | State | Remaining |
|---|---|---|---|
| M0 | Skeleton and vertical slice (model, layout, render, engine, Word-style UI, CLI, MCP, web) | done | — |
| M1 | DOCX I/O | done; real-world corpus in place (`corpus/docx/`, 71 files) and round-trips with zero losses; content controls, formatting revisions (including style definitions) and move tracking round-trip; charts, SmartArt and OLE from Word kept on save (charts/SmartArt read-only); agile `.docx` encryption open/save (#281), RC4/XOR refused (#55) | 45–75 h |
| M2 | Home tab | done; Home catalog 103/103; Clipboard pane (#264), Manage Styles (#270), Style Inspector (#236) and Asian typography (#271) landed; kerning/ligature/stylistic-set options remain | 5–10 h |
| M3 | Insert tab | mostly done; equations (#191), icons (#309), SmartArt (#497) and charts (#409) landed; 7 of 53 Insert catalog entries remain missing (Blank Page, Online Pictures, 3D Models, Screenshot, Get Add-ins, Online Video, Ink Equation) | 50–80 h |
| M4 | Layout and Design tabs | done; Layout 22/22 and Design 10/10; pagination fidelity remains under gap #4 (Aptos-metric font, legacy compat, Word comparison harness) | 30–50 + owner |
| M5 | Tables | done; tables catalog 76%; custom table styles (#256), Draw Table and Eraser (#303), cell selection, resizing, rulers, context menu and vertical merged-cell layout landed; nested-table and vertical-merge edge polish remain | 6–10 h |
| M6 | References | first version done (TOC fields, cross-references, Zotero); footnote continuation (#352), Footnote/Endnote options (#385) and all 12 bibliography styles (#383) landed; bibliography sources not yet saved in DOCX (#169) | 15–25 h |
| M7 | Review | done; formatting revisions (#41), move tracking (#400), content controls (#381) and tracking edge cases (#5: drag-and-drop moves, move options, tracked style/table/section changes) landed; multilingual proofing covers English, Polish, Portuguese and Thai (spelling only); more proofing languages (#8) remain | 35–60 h |
| M8 | View | mostly done; Side by Side, Synchronous Scrolling, Arrange All and Switch Windows are registered, stateful and exposed in the View ribbon; native multi-window orchestration remains limited (#27) | 3–5 h |
| M9 | Mailings | done (first version); CSV/TSV/text, typed lists and Excel/OpenDocument sheets supported (#334); Outlook/Contacts, Access/database sources and email merge missing (#21) | 4–8 h |
| M10 | File/Backstage | mostly done; direct desktop printing through craft-print (#641), Options panes (#485) and agile `.docx` encryption (#281) landed; print dialog depth (#6, 5–8 h) and dialog depth (#7, 11–19 h) remain | 16–27 h |
| M11 | Draw and objects | text wrap, text boxes, canvas handles, rotation (#332), ink pens and eraser (#307), contour wrap (#354), grouping (#267), Lasso Select (move, recolour, delete), Add Pen, Ink to Shape including arrow heads and Ink Replay (#395), WordArt and glued connectors (#416) done; Ink to Math (#29), pressure, rendering/editing Word InkML and #10 object gaps remain | 35–55 h |
| M12 | Formats breadth (PDF, ODT, RTF, HTML, MD, TXT, LaTeX, `.doc`) | done (first versions); `.doc` writing saves text and paragraph breaks (t081/t127); formatting, styles, tables and pictures remain read-only for `.doc` write, Word 6/95 refused, RC4/XOR encryption refused (#55), minor formats missing | 60–100 h |
| M13 | Performance budgets | on track; 1,096-page one-table document opens and lays out in 0.99–1.78 s with ~2.4 ms idle / ~4.5 ms scroll frames; 501-page/2,000-picture document opens and lays out in ~0.85 s | 10–20 h |
| M14 | 1.0 polish, packaging, signing | v1.2.0 published (2026-11-04, macOS universal DMG and CLI zip); current `main` workspace version is 1.1.0 with Unreleased 1.2 work; open PR #3 is the Quill 1.2 release line; packaged platforms include macOS, Windows, Linux, FreeBSD and web | — |
| M15 | Localization (12 key languages, RTL interface, proofing languages) | 19 UI languages (English plus 18 catalogs); proofing: English, Polish, Portuguese (pt-BR) and Thai (spelling only); 5 key languages missing (ar, hi, id, ko, vi) plus pt-PT; no native-speaker review or mirrored RTL interface | 70–115 h + native review |
| M16 | Right-to-left and East Asian typography | RTL paragraphs (#207), tables and sections (#362) done; document grid (#391), vertical text (#491), Phonetic Guide (#288), Enclose Characters (#297) and Asian typography flags landed; kashida, RTL in HTML/ODT/RTF, mirrored UI and older RTL report re-verification remain | 30–45 h |

## Next after beta

Charts and SmartArt editing from Word, remaining Draw depth (Ink to Math, pressure, native ink
rendering/editing), `.doc` writing depth, PDF Reflow depth, remaining interface and proofing
languages, screen-reader testing, ecosystem decisions (VBA, add-ins, co-authoring), an in-app
assistant.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-22 | minor | Persistent Maxima service per document session with version check, framed requests, timeout/cancel, restart, reset and cached definitions; readiness estimates retained from 2026-10-10 |
| 2026-12-22 | minor | Gap #5 closed: drag-and-drop moves, move options in Track Changes Options, and tracked style-definition, table/row/cell and section changes landed; beta focus narrowed to gaps #2–#4 and #6–#7 (~70–115 h plus owner decisions); readiness estimates retained from 2026-10-10 |
| 2026-12-22 | minor | Quill naming and current status refresh: focus narrowed to open gaps #2–#7 (~75–125 h + owner decisions); gap #1 corpus closed; direct printing, content controls, move tracking, 19 UI / 4 proofing languages, v1.2.0 and PR #3 reflected in milestones and alpha gate; estimates retained from 2026-10-10 |
| 2026-11-23 | trivial | M4 and M11: grouping and ungrouping floating pictures, shapes and text boxes are implemented; remaining object gaps are listed in `gaps.md` #10 |
| 2026-10-21 | minor | Release 1.1.0: Nextcloud (a new `wordcraft-cloud` crate; the Navigation pane's Nextcloud tab connects, browses, opens, saves, shares and searches a server; a file that changed there is not overwritten), Obsidian with a backlinks view, a tags view and Insert › Link, Focus mode that really hides the interface, and the cleanup ritual (`cargo xtask test` removes what the run left behind). The roadmap's focus is unchanged: the beta list (gaps #1–#7) comes first |
| 2026-10-12 | minor | M15: Portuguese proofing (pt-BR spelling from the installed VERO dictionary, suggestions, grammar, hyphenation; Review › Language gains Português (Brasil)) |
| 2026-10-11 | trivial | M15: Polish interface and Polish proofing landed |
| 2026-10-11 | trivial | M3: icons landed (#309) |
| 2026-10-11 | trivial | M11: contour (Tight/Through) wrap done (#354) |
| 2026-10-11 | minor | Native drawing-level ink and its picture fallback survive DOCX edits and repeated saves; rendering and editing InkML remain missing |
| 2026-10-11 | trivial | M6: the eight missing bibliography styles landed (#383) |
| 2026-10-11 | trivial | M7: formatting revisions landed (#41) |
| 2026-10-11 | trivial | Omitted `w:pPrDefault` stays omitted across saves; explicit empty/default properties and later spacing edits remain writable. Synthetic preservation checks only; readiness estimates unchanged |
| 2026-10-10 | trivial | M5: Draw Table and Eraser landed (#303) |
| 2026-10-10 | trivial | Merged main: PRs that landed removed from the Current focus list |
| 2026-10-10 | minor | Current focus heading back to ~150–230 h to beta: full number restored to the additive weighted sum (~60%), method aligned with the standard, no new evidence |
| 2026-10-10 | minor | Alpha gate table added (core-workflow gate from the progress-docs standard): all six workflows pass, stage stays alpha |
| 2026-10-10 | major | Created: milestones moved from ROADMAP.md with remaining hours; Current focus from gaps.md; M15–M16 added |
| 2026-10-10 | trivial | M11: ink pens and eraser landed (#307) |
| 2026-10-11 | trivial | M11: lasso, Add Pen, Ink to Shape and Ink Replay landed (#395) |
