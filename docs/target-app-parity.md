# Quill parity with Microsoft Word

> **Last reviewed:** 2026-12-23 · **Last updated:** 2026-12-23 · **Change:** minor (structured math-engine errors: MathError/MathErrorKind, MaximaError/MaximaErrorKind and CmdError::Math let the UI distinguish syntax, policy, limits, input, units, solver and Maxima service failures while messages and security gates stay intact; measured counts refreshed (496/506 catalog, 689 commands, 2,304 tests, 215,601 lines, 56 dialogs, 142 commands / 177 key combinations, 19 UI / 4 proofing languages, 0 issues / 1 PR, v1.2.0); previously minor: math pipeline split into internal AST, parser, notation normalization, validation and Maxima code generation; Unicode operators, roots, superscripts and degrees are parsed directly instead of rewritten as a string; previously minor: persistent per-session Maxima service with version check, framed requests, timeout/cancel, restart, reset and cached definitions landed; previously minor: gap #5 closed: move options, drag-and-drop moves and tracked style/table/section changes landed; remaining beta narrowed to gaps #2–#4 and #6–#7 (~70–115 h + owner decisions); previously minor: Quill naming and current state: stale open-PR, corpus, printing and language evidence corrected; duplicate rows and duplicate Accessibility sentence cleaned; readiness estimates retained from 2026-10-10; previously trivial: Chart Design value-axis gridline visibility; objects grouping/ungrouping; previously minor: formatting revisions landed; previously major: full re-measure against Word for Mac 16.113.4) · **Target:** Microsoft Word (Microsoft 365) for Mac 16.113.4

The authoritative assessment of how close Quill is to Microsoft Word. [`ROADMAP.md`](../ROADMAP.md)
summarizes it; [`gaps.md`](gaps.md) itemizes every shortfall; the deep checklists are
[`file-format-parity.md`](file-format-parity.md), [`layout-parity.md`](layout-parity.md),
[`typing-parity.md`](typing-parity.md), [`ui-parity.md`](ui-parity.md),
[`hardware-parity.md`](hardware-parity.md) and [`localization-parity.md`](localization-parity.md).
The generated ribbon checklist is [`parity-checklist.md`](parity-checklist.md).

## Headline (measured 2026-12-22; readiness estimates 2026-10-10)

| Number | Value | Kind |
|---|---|---|
| Ribbon/menu catalog coverage | **496 / 506 (98.0%)** | **measured**: `cargo xtask parity` (catalog in `crates/engine/src/catalog.rs` compared with live command registry; identical to the generated `parity-checklist.md`) |
| Feature breadth (weighted, beyond the ribbon: dialog options, citation styles, proofing languages, chart types, UI languages) | **~80%** | estimated (retained from 2026-10-10) |
| Feature depth (weighted by use, table below) | **~68%** | estimated (retained from 2026-10-10) |
| **Ready for real work** (full target) | **~60%** (range 55–63%) | estimated: weighted sum over the dimension table ([By dimension](#by-dimension)) |
| **Mainstream practitioner** | **~55%** | estimated, same method |
| **Essentials user** | **~63%** | estimated, same method |
| Remaining effort to beta | **~70–115 h** of Opus 5.5 agent wall-clock plus owner decisions: the open blocking beta list ([gaps.md](gaps.md) #2–#4 and #6–#7; gaps #1 and #5 closed) | estimated |
| Remaining effort to full parity with Word desktop | **~750–1,250 h** to ~100% (~650–1,100 h reaches ~95%, per the audience table) | estimated |
| Commands | **689 engine commands** (+ `ui.*` commands in the front end) | measured (source count, 2026-12-22) |
| Tests | **2,304 `#[test]` functions + 5 `proptest!` blocks** | measured (source count, `cargo xtask stats`, 2026-12-23) |
| Code | **215,601 lines of Rust in 22 workspace packages** | measured (`cargo xtask stats`, 2026-12-23) |
| Releases | **v1.2.0** published 2026-11-04 (latest GitHub release; macOS universal DMG and CLI zip); `main` workspace version is 1.1.0 with Unreleased 1.2 work; open PR #3 is Quill 1.2 | measured (GitHub, `Cargo.toml`, 2026-12-22) |
| Tracker | **0 open issues · 1 open PR** (#3) | measured (GitHub, 2026-12-22) |

**Stage: alpha.** All six core workflows pass the [alpha gate](roadmap.md#alpha-gate-core-workflows); see [`ROADMAP.md`](../ROADMAP.md) for why it isn't beta, and the distance. The parity percentages and hours below are the 2026-10-10 estimates retained for comparability; measured counts and evidence notes are current to 2026-12-22.

## What we measured against

- **Microsoft Word for Mac 16.113.4** (Microsoft 365 subscription build, installed on the owner's Mac
  at `/Applications/Microsoft Word.app`; version read with `mdls`, bundle modified 2026-10-06).
- Inspected black-box, by **file listing only**, as `AGENTS.md` § Clean room requires (no bundle file
  was opened or read): 31 `.lproj` folders (30 interface languages plus Base), 120 proofing tools
  under `SharedSupport/Proofing Tools` (spellers, grammars, hyphenators and thesauri for ~50
  languages), 12 bibliography styles under `Resources/Style` (APA 6th, Chicago, GB 7714, GOST name
  and title, Harvard Anglia, IEEE, ISO 690 author-date and numerical, MLA 7th, SIST02, Turabian),
  11 Quick Style sets plus Word 2010, Office themes, a PDF print-dialog extension (`WordPDE.plugin`),
  ink rendering (`InkRender.bundle`), a Copilot backstage bundle, and text converters (Excel 2.x–11,
  Recover Text).
- Word's file formats, ribbon, dialogs and keyboard shortcuts from Microsoft's public documentation
  and our knowledge of Word for Windows and Mac (Microsoft 365). Windows-only features (PDF Reflow
  open, Works/WordPerfect import) are counted, because a Word user on Windows expects them.
- Quill as it is on origin/main today (refreshed 2026-12-22): source (catalog, command registry,
  readers/writers, layout), tests, the i18n catalogs, 0 open issues and 1 open PR (#3), git history.
  At the 2026-10-10 baseline the tracker had 62 open issues and ~45 open PRs.
- **Corpus status:** the 2026-10-10 re-measure did not open real-world `.docx` files in both apps.
  The 71-file Apache POI corpus has since landed (`corpus/docx/`, fetched separately) and passes
  read→write→read with zero losses (gap #1 closed 2026-11-17); 26 Word-refused files remain
  refused. A page-by-page Word comparison harness remains open under gap #4.

## Feature areas

Percent is depth and fidelity against Word, not presence. Weight is our estimate of the share of a
typical Word user's time spent in the area (sums to 100). Hours are Opus 5.5 agent wall-clock to
full parity for the area. Parity and hours are the 2026-10-10 estimates retained for comparability;
the Evidence column is current to 2026-12-22.

| Area | Weight | Parity | Was (2026-10-06) | Hours | Evidence and what's missing |
|---|---|---|---|---|---|
| Typing, selection, clipboard, undo, find/replace | 12 | 85% | 85% | 8–12 | Typing parity pinned by `tests_typing.rs` ([typing-parity.md](typing-parity.md)). Paste Special (#235), Advanced Find (#234), Column Selection (#237) and the Clipboard pane (#264) landed; 142 commands are bound to 177 key combinations (live registry, `quill-cli commands --json`, 2026-12-22). |
| Character and paragraph formatting | 11 | 82% | 85% | 8–12 | Nearly every property, Font/Paragraph dialogs, character border, Phonetic Guide (#288), Enclose Characters (#297). Asian typography options landed (#271); missing: kerning/ligature/stylistic-set options in the Font dialog's Advanced tab. |
| Styles and themes | 8 | 74% | 75% | 8–12 | Gallery, pane, create/modify, style sets, themes. Style Inspector (#236) and Manage Styles (#270) landed. Missing: style separators, linked-style edge cases; Word ships 11 Quick Style sets plus dozens of themes, we ship our own smaller set. |
| Lists | 6 | 78% | 75% | 5–8 | Bullets, numbering, multilevel, restart, `w:lvlOverride` levels (#134), Word's list AutoFormat and Enter/Backspace behaviour. Missing: Define New Multilevel List dialog depth, list styles, legal numbering edge cases. |
| Tables | 8 | 76% | 72% | 10–16 | Merge/split, styles (cell text takes style formatting, #104), custom table styles saved in the .docx (#256), Word 2013 edge, floating tables, rows split across pages, sort, formula, cell gridlines (#243), Draw Table and Eraser (#303). Missing: splitting or erasing around vertically merged cells, nested-table polish. Dragging column and row borders and the resize handle on the page (#217) and the column and row markers on the rulers (#700) landed, with Word's Ctrl, Alt, left-edge and selected-cells drags (#711), and so did selecting columns, rows and cells, the "+" insert buttons, the move handle and double-click AutoFit on the page, Select Column, and drags and Shift+arrows over cells selecting whole cells; right-clicking a cell offers the table's commands, following the selection as in Word (Delete Cells, Rows, Columns or Table, Merge and Split Cells, Distribute, AutoFit, Text Direction, Insert Caption…, Table Properties…); cell text direction landed (#245). |
| Page layout and sections | 7 | 70% | 72% | 12–20 | Margins, size, columns, breaks, page borders, line numbers, vertical alignment, drop caps, hyphenation. Columns balance before continuous section breaks (#350); RTL tables and sections (#362) and vertical sections (tbRl/btLr, #491) landed. Remaining pagination gaps are in gap #4 and [layout-parity.md](layout-parity.md). |
| Headers, footers, page numbers, fields | 5 | 70% | 70% | 8–12 | First/even/odd, link to previous, TOC as an updatable field (#52), cross-references to real bookmarks (#227). Field coverage is a subset of Word's ~90 field codes; Field dialog and field-code editing landed (#321, #339). |
| Footnotes and endnotes | 3 | 60% | 60% | 3–5 | Placed and editable, numbers from Word files (#103); long notes continue onto the next page under the continuation separator (#352). Footnote and Endnote dialog with options per section: below text, end of section, number format, start at, restart each section or page, custom mark, convert (#385). |
| References (TOC, citations, bibliography, captions, index, TOA) | 5 | 65% | 60% | 12–20 | Working first versions, Zotero integration (#189), Zotero/Mendeley `ADDIN` fields round-trip. Caption, Index, Mark Entry, Custom TOC and Create/Edit Source dialogs; updates honour the TOC (`\o \u \t \f \n \p \h`), INDEX (`\c \e \h \r`), XE (`\b \i \t \r`) and SEQ/STYLEREF chapter switches (#402). All 12 of Word's bibliography styles (APA, MLA, Chicago, IEEE, Harvard, ISO 690 author-date and numerical, Turabian, GB/T 7714, GOST name and title sort, SIST02; #383); bibliography sources not yet in DOCX (#169). |
| Review (proofing UI, comments, track changes, compare, protect) | 8 | 72% | 75% | 15–25 | Comment balloons, tracked insert/delete incl. paragraph marks (#244, #125), Compare / Combine with comparison settings (case, white space, formatting, tables, word or character level, #412), Restrict Editing pane with formatting and editing restrictions, exceptions for everyone and a password (#412). Formatting revisions (#41): kept in DOCX, recorded while tracking, accepted/rejected, "Formatted: …" balloons and change bars; tracked changes in style definitions (`styles.xml`), tables, rows, cells and sections are recorded, listed, saved and resolved (#5). Moves (#400): kept in DOCX, recorded on a tracked cut and paste and on dragging selected text, accepted/rejected at either end, green markup and "Moved from/to" balloons; Track Changes Options sets Track moves and the moved-from/to marks and colours (#5). Show revisions in balloons takes tracked deletions in the body out of the text into "Deleted: …" balloons (insertions stay inline, as in Word; deletions in headers, footers, notes and text boxes, and in print and PDF, stay inline). Missing: insert/delete balloons, Translate, Block Authors, modern comment threads/mentions. |
| Proofing (spelling, grammar, thesaurus, languages) | 5 | 42% | (in Review) | 20–40 | English, Polish, Portuguese (pt-BR) and Thai (spelling only), chosen per run from its language (`w:lang`): English word list (Moby plus our supplement of modern words such as "desktop", #520) and rule-based grammar; Polish against the installed Hunspell dictionary through a Hunspell-style affix engine, Polish grammar rules and TeX hyphenation patterns (2026-10-10); Portuguese (pt-BR) against the installed VERO Hunspell dictionary — the affix engine reads its `FLAG UTF-8` flags, continuation classes and forbidden spellings — with accent-first suggestions, conservative grammar rules and TeX patterns (2026-10-12). Thai spelling landed 2026-11-23 (#25); Thai grammar and hyphenation remain unsupported. Other languages are left unmarked. The custom dictionary persists across sessions (#40). Word ships 120 proofing tools for ~50 languages plus Editor (style refinements, similarity). Issues #25, #40, #100. |
| Pictures, shapes, text boxes, WordArt | 6 | 60% | 60% | 20–30 | Insert, crop, recolour, styles, floating placement like Word (#136), wrap (square/top-bottom/behind/front and contour #354), text boxes edit and overflow (#46), VML text boxes (#242), free rotation and flips (#332), text direction/alignment and linked text boxes (#369), group/ungroup floating pictures, shapes and text boxes (#267), WordArt fills, outline, shadow, glow, reflection and Transform warps (#416), shape effects, and connectors glued and re-routed when shapes move (#416). Drawing Canvas and original Icons (#309, #344). Missing: editing text inside a freely rotated text box, 3-D shape/WordArt effects, automatic connector routing around shapes, dragging members inside a Drawing Canvas, online pictures, screenshot. |
| Mailings | 2 | 70% | 70% | 6–10 | Mail merge from CSV/TSV/text files, typed lists, and Excel/OpenDocument sheets; fields, rules (IF, SKIPIF, NEXT, NEXTIF, evaluated alike in preview and merge), fields in headers/footers (one section per letter), preview, envelopes and labels. Select Recipients reads .csv/.tsv/.txt (#247) or a sheet of an Excel (.xlsx/.xlsm) or OpenDocument (.ods) workbook, with Select Table to pick the sheet (#334); no Outlook/Contacts/Access or database sources, no email merge. |
| Equations | 1 | 75% | 20% (with Draw) | 4–8 | OMML read/write, OpenType MATH layout, in-place editor with an Equation tab (#191). Missing: ink equations (#29); long display equation line breaking landed (#326). |
| Charts, SmartArt, Draw/ink, 3D models, icons | 4 | 3% | (20% with equations) | 70–110 | Icons landed (#309; an original library drawn in code). Draw: pens, pencil, highlighter, stroke eraser and Hide Ink (#307), ink saved as DrawingML freeforms; Lasso Select (move, recolour, delete and UI interaction), Add Pen gallery, Ink to Shape (line, rectangle, ellipse, triangle, polygon; one-stroke arrow heads, 2026-11-23) and Ink Replay (#395); Ink to Math, pressure and Word's own InkML missing; charts: Insert › Chart makes column, bar (clustered and stacked), line, area, pie, doughnut and scatter charts with Chart Design (change type, Edit Data grid, title, legend, data labels, value-axis gridline visibility) and saves them as real chart parts (#409); charts from Word are drawn (#292) and kept on save (#319) but stay read-only; SmartArt is drawn and kept (#292, #319); Insert › SmartArt (#497) creates and edits list, process, cycle, hierarchy, pyramid, radial, matrix and Venn graphics with our own layouts, a Text Pane and the SmartArt Design tab, saved as diagram parts with the drawing; SmartArt from other programs stays read-only. |
| View (modes, zoom, panes, windows) | 3 | 72% | 70% | 6–10 | Print/web/draft/read/focus, dark page (#194), pages side by side when zoomed out (#251), navigation pane; Outline view with the Outlining tab (#493). View Side by Side, Synchronous Scrolling, Arrange All and Switch Windows are registered, stateful and exposed in the View ribbon; native multi-window orchestration, Master Document and Immersive Reader depth remain limited. |
| Backstage, printing, options | 3 | 58% | 55% | 12–20 | New/Home pages (#254), save prompts (#151), web printing via the browser (#209); Options panes landed (#485). Desktop File › Print submits PDF jobs through craft-print with printer choice, copies, collation, duplex and grayscale (#641); driver tray/options and pages per sheet remain (gap #6), and dialog depth remains gap #7. |
| Right-to-left and complex scripts | 1 | 50% | 55% | 15–25 | UAX #9, Arabic shaping, RTL paragraphs (#207), RTL tables and sections (#362). Missing: kashida justification, RTL in HTML/ODT/RTF and a mirrored UI; older RTL reports (#215, #211, #199, #66, #63, #48, #19) still need re-testing against #207. |
| East Asian typography | 1 | 25% | not rated | 13–22 | IME input works (winit fixes pending, #155–#164). Vertical text in sections, text boxes and cells with upright ideographs (#491; no `vert` glyph alternates). Ruby/Phonetic Guide with DOCX round trip (#288); document grid (lines per page, characters per line, #391); Enclose Characters (#297) and Asian typography flags (kinsoku, line-break and spacing options) land in dialog and round-trip. |
| Accessibility | 1 | 50% | not rated | 10–18 | AccessKit enabled in eframe. Alt Text pane for pictures, shapes, text boxes, groups, charts and tables with Mark as decorative, all round-tripping in DOCX (#386). The Accessibility pane groups errors, warnings and tips with jump-to and one-click fixes; rules for alt text, heading order, header rows, blank table rows/columns, merged cells, low contrast (WCAG ratio), floating objects and blank paragraphs. Screen-reader access to the document canvas is untested with real screen readers (#18, gaps.md); no reading-order tools. |
| Agent control (CLI, MCP, control channel, macro record/playback) | 0 | beyond Word | 100%+ | — | Every action is a command id usable from CLI, MCP and a keyed control port. Word has VBA and Office.js instead (see Ecosystem). |

Weighted feature depth: **~68%** (Σ weight × parity / 100 over the table).

## Readiness numbers: full, mainstream practitioner, essentials user

Three numbers, each with its own hours (craftrules `standards/progress-docs.md`, "Numbers"). The
**full** number is the additive weighted sum over the dimension table below. **Mainstream** and
**essentials** average depth over the areas in scope, then multiply by written-down discounts for
what still stops real work. The stage follows the full number and the core-workflow gate.

| Audience | Ready | Opus 5.5 agent wall-clock hours to ~95% | Work that dominates |
|---|---|---|---|
| Full target (ready for real work) | **~60%** | **~650–1,100 h** (70–80% parallelizes) | Breadth: charts/SmartArt/Draw, localization and proofing languages, East Asian and RTL typography, `.doc` writing, PDF Reflow, ecosystem; plus everything below |
| Mainstream practitioner | **~55%** | **~300–500 h** (~65% parallelizes) | DOCX real-world fidelity and preserving charts/SmartArt, pagination fidelity, formatting revisions, dialog depth, objects, stability |
| Essentials user | **~63%** | **~90–140 h** (~50% parallelizes) | Install/launch stability, opening files people send (corpus subset, chart fallbacks), native printing, picture handling, English spelling depth |

Hours are calibrated as in [Calibration](#calibration-of-hours-from-this-repos-history) and are
subsets: essentials ⊂ mainstream ⊂ full. Mainstream to ~95%: its areas' depth (~180–280 h) plus
the file-exchange, stability and interaction work behind the discounts (~135–225 h). Essentials to
~95%: launch/install stability (15–25 h), opening received files (30–50 h), native printing (6–10
h), pictures and tables (12–18 h), spelling depth (8–12 h), polish (10–20 h).

### The discounts (evidence)

| Discount | Mainstream | Essentials | Evidence |
|---|---|---|---|
| Interaction fidelity | ×0.93 | — | Typing pinned to Word (`tests_typing.rs`), ribbon, keytips, mini-toolbar, ribbon/keyboard customization; but 56 modal dialogs against Word's ~100, 142 commands bound to 177 key combinations (~250 Word shortcuts), picture/shape handling reports (#82, #142), lines wrap differently without an Aptos-metric font |
| Discoverability and UI clarity | — | ×0.95 | Word-style ribbon a Word user already knows, command search, keytips; some newer pane strings and tooltips terse or untranslated |
| Stability on real machines | ×0.90 | ×0.90 (launch and install) | Never-crash standard, hostile-param fuzzing, panic guard; the October reports of a startup crash on Intel UHD (#170), freezes (#77, #59, #31) and Windows write failure without admin (#218) are closed (0 open issues, 1 open PR on 2026-12-22) but fixes need real-hardware verification; no soak test; field history since 2026-10-05 |
| Exchanging files with Word users | ×0.90 | ×0.92 (opening files people send) | Word opens our `.docx`; the 71-file real-world corpus round-trips with zero losses (gap #1 closed 2026-11-17); charts/SmartArt/OLE are kept on save (charts/SmartArt from Word read-only); pagination differs (Aptos metrics, legacy compat mostly untested); legacy RC4/XOR encryption is refused (#55). Simple documents come through well; double-click open on macOS is fixed on main (#223, #279) |
| Product | **×0.753** | **×0.787** | |

### Full target (ready for real work): ~60%

The additive weighted sum over the [dimension table](#by-dimension): **0.30·68 + 0.20·60 + 0.15·55 +
0.10·65 + 0.10·50 + 0.05·75 + 0.04·28 + 0.03·95 + 0.01·40 + 0.02·15 ≈ 60%** (range 55–63%). No
multiplicative discounts: stability, file formats, layout and UI are weighted dimensions here.

### Mainstream practitioner: ~55%

The typical professional Word user (office, legal, academic, writing) in their own language, weekly
work only. Left out: equations, mail merge, Draw/ink, East Asian and right-to-left typography,
accessibility tools, proofing in other languages, add-ins/VBA, Copilot, cloud and co-authoring,
dictation and pens.

| Area | Weight | Depth |
|---|---|---|
| Typing, selection, clipboard, undo, find/replace | 17 | 85% |
| Character and paragraph formatting | 16 | 82% |
| Styles | 9 | 74% |
| Tables | 9 | 76% |
| Review (comments, track changes) | 9 | 72% |
| Lists | 8 | 78% |
| Page layout and sections | 6 | 70% |
| Headers, footers, page numbers, fields | 5 | 70% |
| Proofing in the user's language (English) | 5 | 55% |
| Pictures, shapes, text boxes | 5 | 60% |
| References (TOC, captions, citations) | 4 | 65% |
| Footnotes | 2 | 60% |
| Charts and SmartArt (pasted from Excel or received) | 2 | 3% |
| Print and PDF | 2 | 65% |
| View | 1 | 72% |

Base ≈ **73%**; **73% × 0.753 ≈ 55%**.

### Essentials user: ~63%

Someone who uses only the core of Word: create or open a document, type and format it, a list, a
picture, a simple table, spelling, undo, save, PDF or print, default settings. Advanced options,
professional workflows and file-exchange edge cases are left out, as is everything left out of
mainstream.

| Feature | Weight | Depth |
|---|---|---|
| Typing, selection, copy/paste, undo | 20 | 85% |
| Font, size, bold/italic/underline, colour, highlight | 15 | 88% |
| New, open, save, AutoSave, templates | 12 | 80% |
| Alignment, line spacing, indents | 8 | 85% |
| Bullets and numbering | 8 | 85% |
| Spelling (English) | 8 | 65% |
| Insert, move and resize a picture | 7 | 65% |
| Simple table | 6 | 78% |
| Heading styles from the gallery | 5 | 78% |
| Print and export PDF | 5 | 70% |
| Find and replace | 3 | 85% |
| Page numbers and a simple header | 3 | 75% |

Base ≈ **80%**; **80% × 0.787 ≈ 63%**.

### User evidence (GitHub, 2026-10-10; no issue was filed by a storytold org member)

**Tracker at 2026-12-22:** 0 open issues, 1 open PR (#3, Quill 1.2); the evidence below is from the
2026-10-10 re-measure, retained as the baseline for the readiness discounts.

- **120 issues** filed by 80+ outside users in 5 days; about 60 closed, most fixed within a day.
- **Praise:** 4 issues or comments ("Awesome job guys!" #28, "amazing how much it advanced" #146,
  "appreciate the repo" #57, thanks in #73/#51). **"Switched from Word" reports: 0.**
- **Open issues by kind** (hand-classified, ~56 open at classification): **~21 core-path bugs**
  (install/launch: #64, #73, #106, #51, #47, #170, #218; hangs: #77, #59, #31; editing: #82, #142,
  #44, #45, #217, #95; files and saving: #187, #195, #279, #18; printing #15; several may already
  be fixed on main), **~11 right-to-left and language** reports (#19, #48, #63, #66, #199, #211,
  #215, #25, #40, #56, #100), **~24 feature requests or minor bugs** (catalog parity, macros,
  passwords, cloud, theming).
- Reading: people are trying Quill as a Word replacement and report core-path problems more
  than niche ones; the install and stability discount is earned.

## By dimension

Weights are our estimate of how much each dimension decides whether a professional can switch from
Word. Their weighted sum is the **full ready for real work** number.

| Dimension | Weight | Parity | Hours to full | Doc | Evidence |
|---|---|---|---|---|---|
| Features (depth, table above) | 30% | 68% | 210–335 | this file | Weighted table above. Hours: the area table sums to 290–460 h; the Page layout, Footnotes, RTL and East Asian rows (~50–85 h) are counted under Layout and the Proofing row (25–45 h) under Localization, so they aren't counted twice |
| File formats (DOCX fidelity first) | 20% | 60% | 185–300 | [file-format-parity.md](file-format-parity.md) | DOCX opens in Word and the 71-file real-world corpus round-trips with zero losses (#1 closed 2026-11-17); content controls, formatting revisions (including style definitions) and move revisions round-trip; charts/SmartArt/OLE from Word are kept on save (charts/SmartArt read-only); agile-encrypted `.docx` open and save (#281), legacy RC4/XOR refused (#55); `.doc` writing saves text and paragraph breaks (t081/t127) |
| Layout and pagination fidelity | 15% | 55% | 90–145 | [layout-parity.md](layout-parity.md) | Aptos has no metric-matched substitute; compatibility modes are read (`w:compat` 12/15) but the ~60 legacy options are mostly untested; no page-by-page Word harness. Columns balance before continuous section breaks (#350), long footnotes continue (#352), and document grid/vertical text landed (#391, #491) |
| UI/UX fidelity | 10% | 65% | 65–100 | [ui-parity.md](ui-parity.md) | Ribbon, keytips, mini-toolbar, Backstage, 56 modal dialogs against Word's ~100, 142 commands bound to 177 key combinations; ribbon, Quick Access Toolbar and keyboard customization landed (#376, #379, #368) |
| Stability | 10% | 50% | 25–45 | [gaps.md](gaps.md) | Never-crash standard, hostile-param fuzzing and panic guard in place; 0 open issues and 1 open PR on 2026-12-22 (October crash/hang/Windows write reports closed); fixes need real-hardware verification and no soak test exists; field history since 2026-10-05 |
| Performance | 5% | 75% | 10–20 | [layout-parity.md](layout-parity.md) | 61 ms cold layout and 1.4 ms relayout on a 188-page document (measured 2026-10-06); 1,096-page one-table document opens/lays out in 0.99–1.78 s with ~2.4 ms idle / ~4.5 ms scroll frames; 501-page/2,000-picture document opens/lays out in ~0.85 s |
| Localization | 4% | 28% | 70–115 + native review | [localization-parity.md](localization-parity.md) | 19 UI languages in the picker (English + 18 catalogs; Word 30); proofing English, Polish, Portuguese (pt-BR) and Thai (spelling only); 5 of the 12 key languages missing (ar, hi, id, ko, vi) plus pt-PT; no native-speaker review or mirrored RTL interface |
| Platforms | 3% | 95% | 5–10 | [ROADMAP.md](../ROADMAP.md) | macOS (universal, signed), Windows x64/x86/arm64, Linux (AppImage/deb/rpm/Flatpak), FreeBSD, web. Beyond Word on Linux, BSD and the web; Word's iPad/iPhone/Android apps are out of scope |
| Hardware | 1% | 40% | 20–40 | [hardware-parity.md](hardware-parity.md) | Dictation command/session contract and transcript insertion are present; native microphone capture and speech-recognition backends remain. GPU drawing and HiDPI are fine; direct printing through craft-print landed, driver tray/options and pages per sheet remain (#6). Ink hours are in the Features row (Draw tab) |
| Ecosystem and plugins | 2% | 15% | 40–80 | [gaps.md](gaps.md) | Zotero built in, macros record/play commands, `.docm` macros preserved (#172), Nextcloud server storage and Obsidian vault (1.1.0). No VBA execution, Office add-ins, EndNote/Mendeley plugins, co-authoring, or OneDrive/Google Drive/Dropbox |
| AI features | 15% | 40% | 15–30 | [gaps.md](gaps.md) | Beyond Word for external agents (MCP, CLI). A local `tools.assistant` command provides bounded draft, rewrite and summarize actions without network access; provider-backed Copilot-style chat, generation and model configuration remain open. Weight 0: Copilot is a paid add-on and not what decides a switch |

**Ready for real work ≈ 0.30·68 + 0.20·60 + 0.15·55 + 0.10·65 + 0.10·50 + 0.05·75 + 0.04·28 +
0.03·95 + 0.01·40 + 0.02·15 ≈ 60%.**

## Methodology

- **Measured** numbers come from the source on origin/main: the catalog/registry diff (`cargo
  xtask parity`), `#[test]` counts (`cargo xtask stats`), i18n catalog rows, reader/writer element
  coverage (`grep` over `crates/docx`, `crates/docbin`, `crates/formats`) and the Word bundle
  listing. The 2026-10-10 pass was source-only (disk budget); counts and evidence were refreshed on
  2026-12-22, and `cargo xtask parity` / `cargo xtask stats` were run for the measured headline
  numbers.
- **Estimated** numbers are judgements from that evidence plus Word's documented feature set. The
  previous estimate (~62% "real feature parity", 2026-10-06) measured feature depth only. This pass
  splits it into feature depth (67%, up: equations, .doc import, RTL, text boxes, Zotero landed) and
  ready-for-real-work (60%, additive weighted sum), which adds file fidelity, stability,
  localization and the rest. A multiplicative version (~47%) was briefly used the same day and
  reverted to align with the standard; no new evidence.
- **Why the hours went up** from "120–150 h to 100%" (2026-10-06): that figure left out
  localization, multilingual proofing, ecosystem, hardware, PDF Reflow and `.doc` writing, and
  priced DOCX corpus fidelity at 10 h. The new evidence is the Word bundle inventory (30 UI
  languages, 120 proofing tools, 12 bibliography styles), the 62 open issues at the 2026-10-10
  baseline (crashes, freezes, RTL reports; 0 open on 2026-12-22) and the size of comparable work
  actually done (below).

### Calibration of hours (from this repo's history)

At the 2026-10-10 measurement the repo was five days old (first commit 2026-10-05 20:23): 124
commits, 95 merged PRs, ~85,600 lines of Rust. These PR timings remain the calibration baseline:
PRs are written by agents, so their size and open-to-merge time bound the agent time:

| PR | Work | Lines added | PR open → merged |
|---|---|---|---|
| #191 | Equations: OMML import/export, math layout, editor and Equation tab | 9,666 | 5.2 h |
| #145 | Word 97-2003 `.doc` reader (spec-based) | 4,488 | 10.2 h |
| #189 | Zotero integration with a ribbon tab | 3,043 | 4.7 h |
| #207 | Right-to-left and Persian text (bidi, shaping, DOCX) | 2,048 | 4.2 h |
| #46 | Text boxes and floating objects (edit, drag, wrap, overflow) | 2,628 | 36.1 h (incl. review wait) |
| #136 | Place floating objects the way Word does (fidelity work) | 574 | 10.8 h |

Rule of thumb used: **a new, self-contained subsystem runs ~600–1,000 tested lines per agent hour**
(equations, Zotero, RTL: 4–10 h each); **fidelity work against Word's observed behaviour runs
~5–10× slower per line** (#136, #138, #104: 0.5–1 h per 100 lines, mostly comparing and testing).
Most of the remaining gap is the second kind, which is why the hours are high relative to the
code already written. About 70–80% of the hours parallelize across agents by area (formats, layout,
objects, localization, proofing are independent crates). Human time is needed for: native-speaker
review of translations, owner decisions (cloud/co-authoring scope, AI provider, VBA scope), a
licensed or commissioned metric-compatible Aptos substitute. The real-world DOCX corpus is now
fetched separately and tested, so it is no longer an owner decision.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-23 | minor | Structured math-engine errors: MathError/MathErrorKind, MaximaError/MaximaErrorKind and CmdError::Math let the UI distinguish syntax, policy, limits, input, units, solver and Maxima service failures; existing messages and security gates retained; measured counts refreshed (2,285 tests, 214,808 lines); readiness estimates retained from 2026-10-10 |
| 2026-12-23 | minor | Math pipeline split into internal AST, parser, notation normalization, validation and Maxima code generation; measured counts refreshed (2,266 tests, 214,154 lines); readiness estimates retained from 2026-10-10 |
| 2026-12-22 | minor | Persistent per-session Maxima service (version check, framed requests, timeout/cancel, restart, reset, serialized access, cached definitions); measured counts refreshed (2,247 tests, 212,450 lines); readiness estimates retained from 2026-10-10 |
| 2026-12-22 | minor | Gap #5 closed: tracked edge cases (move options, drag-and-drop moves, tracked style/table/section changes and style-definition revisions); measured counts refreshed (689 commands, 2,233 tests, 211,526 lines); remaining beta narrowed to gaps #2–#4 and #6–#7 (~70–115 h + owner decisions); readiness estimates retained from 2026-10-10 |
| 2026-12-22 | minor | Quill naming and current state: measured counts refreshed (496/506, 688 commands, 2,225 tests, 210,641 lines, 56 dialogs, 142 commands / 177 key combinations, 19 UI / 4 proofing languages, 0 issues / 1 PR, v1.2.0); shortcut counts corrected from the live registry; open-PR, corpus, printing, language and stability evidence corrected; duplicate Mailings/Pictures rows and duplicate Accessibility sentence removed; Localization 28% / 70–115 h and Hardware 40% aligned; readiness estimates otherwise retained from 2026-10-10 |
| 2026-11-23 | trivial | Chart Design can toggle value-axis major gridlines for editable charts; chart types, Word-origin chart editing and series formatting remain open |
| 2026-11-23 | trivial | Objects: group/ungroup implementation and DOCX round-trip are reflected in the object parity assessment; remaining gaps are in `gaps.md` #10 |
| 2026-10-11 | trivial | Tables: Ctrl, Alt, left-edge and selected-cells border drags (#711); Tables row updated, no percentage change |
| 2026-10-11 | trivial | Tables: column and row markers on the rulers (#700); Tables row updated, no percentage change |
| 2026-10-11 | trivial | Tables: the table context menu, its items following the selection as in Word (Delete Cells, Rows, Columns or Table, Merge and Split Cells, Distribute, AutoFit, Text Direction, Insert Caption…, Table Properties…); Tables row updated, no percentage change |
| 2026-10-11 | trivial | Tables: ordinary drags, Shift+arrows and Shift+click over cells select whole cells, as in Word; Tables row updated, no percentage change |
| 2026-10-11 | trivial | Tables: selection areas for columns, rows and cells, "+" insert buttons, the move handle and double-click AutoFit on the page; Select Column (catalog 484/499); Tables row updated, no percentage change |
| 2026-10-12 | minor | Portuguese proofing (pt-BR spelling from the installed VERO dictionary, accent-first suggestions, grammar, hyphenation; Review › Language gains Português (Brasil)): Proofing 40% → 42%; other dimensions unchanged at this precision |
| 2026-10-12 | trivial | Proofing: custom dictionary persists across sessions (#40); no percentage change |
| 2026-10-11 | trivial | Proofing: runs in a language without a dictionary are skipped instead of flagged against the English dictionary (#100); no percentage change |
| 2026-10-11 | minor | Polish interface (13 UI languages) and Polish proofing with per-run languages: Proofing 35% → 40% (25–45 h → 20–40 h), Localization 25% → 27%; feature depth and readiness unchanged at this precision |
| 2026-10-11 | trivial | Tables: column and row borders and the resize handle drag on the page (#217); Tables row and interaction-fidelity evidence updated, no percentage change |
| 2026-10-11 | trivial | Review: Show revisions in balloons takes tracked deletions in the body out of the text into "Deleted: …" balloons (it drew like the comments-and-formatting mode before); Review row updated, no percentage change |
| 2026-10-11 | trivial | Insert › SmartArt (#497): charts/SmartArt row updated; catalog 429/451 → 437/458 (95.4%); no percentage change |
| 2026-10-11 | trivial | Outline view depth (#493): View row updated; catalog 428/450 → 441/463 (95.2%) with the Outlining tab rows |
| 2026-10-11 | trivial | Screen readers can read the document canvas (#488): Accessibility row updated; no percentage change |
| 2026-10-11 | trivial | Compare settings, Restrict Editing pane and AutoCorrect Options (#412): Review row updated; no percentage change |
| 2026-10-11 | trivial | Pictures, shapes, text boxes, WordArt: WordArt text effects and Transform warps, connectors glued to shapes (#416); catalog 423/448 → 428/453 (94.5%); no percentage change |
| 2026-10-11 | trivial | Content controls kept, shown and edited, Developer › Controls (#381); catalog +11 rows, all live (402/434 → 413/445, 92.8%); no percentage change |
| 2026-10-11 | trivial | Insert › Chart (#409): charts row updated, catalog 408/439; no percentage change |
| 2026-10-11 | trivial | Accessibility 35% → 50%: Alt Text pane for every object and tables, decorative flag, deeper checker with an Accessibility pane (#386); weight 1, headline unchanged |
| 2026-10-11 | trivial | References: Caption, Index, Mark Entry, Custom Table of Contents and Create/Edit Source dialogs, with the field switches they write honoured on update (#402); no percentage change |
| 2026-10-11 | trivial | Move tracking (#400): Review row updated; no percentage change |
| 2026-10-11 | trivial | Footnotes and endnotes: Footnote and Endnote dialog, options per section (position, format, start, restart each section/page), convert notes (#385); no percentage change |
| 2026-10-11 | trivial | Pictures, shapes, text boxes: text direction, Align Text and linked text boxes (Create Link / Break Link), DOCX `bodyPr` `vert`/`anchor` and `wps:linkedTxbx` (#369); no percentage change |
| 2026-10-10 | trivial | Drawing Canvas (#344): Insert › Shapes › New Drawing Canvas and Draw › Drawing Canvas live; catalog 402/434 → 404/434 (93.1%) |
| 2026-10-11 | trivial | Mailings: Excel and OpenDocument spreadsheets as recipient lists (#334); score unchanged |
| 2026-10-11 | trivial | Insert › Icons (#309): catalog 402/434 → 403/434 (92.9%); moved from missing to done under pictures and shapes |
| 2026-10-11 | trivial | Enclose Characters (#297): catalog 402/434 → 403/434 (92.9%) |
| 2026-10-11 | trivial | Phonetic Guide (ruby) landed (#288): catalog +1 feature |
| 2026-10-11 | trivial | Shortcut count 101 → 125 (#330) |
| 2026-10-11 | trivial | Equation fixes: removing numbers keeps every row (#444), caret moves keep imported OMML (#446), build-up on a caret move is an undoable edit (#447), LaTeX `\text{}` keeps its spaces (#448); no percentage change |
| 2026-10-11 | trivial | English spelling (#520): common modern words ("desktop", "download", "email"…) recognised via our supplement list; Proofing row updated, no percentage change |
| 2026-10-11 | trivial | References: all 12 of Word's bibliography styles (eight more: Harvard, ISO 690 ×2, Turabian, GB/T 7714, GOST ×2, SIST02) (#383); no percentage change |
| 2026-10-11 | trivial | Mail merge fixes (#427–#430): SKIPIF drops matching records, NEXT advances later fields, IF previews, header/footer fields merge; Mailings row updated, no percentage change |
| 2026-10-11 | trivial | Formatting revisions (#41): Review row updated; no percentage change |
| 2026-10-11 | trivial | #395: Lasso Select, Add Pen, Ink to Shape and Ink Replay; catalog 423/448 → 427/448 (95.3%) |
| 2026-10-10 | trivial | #307: Draw tab pens, eraser and Hide Ink; catalog 384/430 → 390/430 (90.7%) |
| 2026-10-11 | trivial | Vertical sections (#491): Page layout and East Asian rows updated; no percentage change |
| 2026-10-10 | trivial | Draw Table and Eraser (#303): catalog 384/430 → 387/430 (90.0%) |
| 2026-10-10 | trivial | Pictures, shapes, text boxes: free rotation and flips, rotation handle, rotated wrap bounds, DOCX `a:xfrm` rot/flipH/flipV (#332); no percentage change |
| 2026-10-10 | minor | Merged main (12 PRs): Paste Special, Advanced Find, Column Selection, Style Inspector, custom table styles, gridlines, zoom buttons, touchpad scrolling, File Info fields, Serbian. Catalog 378/428 → 384/430 (89.3%); typing 82→85%, styles 72→74%, tables 74→76%; feature depth 67→68%; mainstream 54→55%; full stays ~60%, essentials ~63% |
| 2026-10-10 | minor | Readiness table: hours to ~95% per audience (full ~650–1,100 h, mainstream ~300–500 h, essentials ~90–140 h). Full number restored to the additive weighted sum, ~47% → ~60%: method aligned with the standard, no new evidence; beta distance back to ~15 points and ~150–230 h |
| 2026-10-11 | trivial | East Asian typography 15% → 25%: document grid (#391); kinsoku and Asian Typography options already landed |
| 2026-10-10 | minor | Added mainstream practitioner (~54%) and essentials user (~63%) numbers with written weights and discounts; full ready-for-real-work recomputed with the same multiplicative discounts: 60% → ~47% (method change, not new product evidence; stage stays alpha: above 40% and the gate passes); beta now ~450–700 h to the 75% bar; user-evidence counts from GitHub |
| 2026-10-10 | minor | Stage checked against the core-workflow alpha gate: passes, stays alpha |
| 2026-10-10 | major | Created from ROADMAP.md's "Parity by area" and "Estimate to 100%" sections; full re-measure against Word for Mac 16.113.4 (bundle listing, catalog diff from source, issue tracker); split into feature depth (67%) and ready for real work (60%); added proofing, East Asian, accessibility areas and the dimension table; hours re-calibrated from PR history |
| 2026-10-06 | major | First estimate in ROADMAP.md: ~62% real feature parity, 120–150 h to 100% |
