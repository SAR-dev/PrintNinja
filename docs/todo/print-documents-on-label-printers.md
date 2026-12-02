# TODO: print multi-sheet document templates on label printers

Goal: a document template (HTML/CSS with placeholders) printed on a thermal
label or receipt printer should emit every sheet — one label/receipt segment
per sheet — instead of being refused or truncated. PDF printers are already
fine and stay untouched.

Decisions made with the user:

- All capture platforms are in scope, Android included.
- ESC/POS cuts after every sheet.
- `MAX_SHEETS_PER_JOB = 200`, matching the layout cap. In practice the 16,000 px
  capture surface is reached first on tall labels (about 13 sheets at
  100 × 150 mm, 203 dpi), so jobs above that are refused up front with the
  per-job figure.
- Single-sheet output must remain byte-identical.
- WP2 and WP3 follow WP1; the core planner parity work (4.1) was approved later.

Status: all work packages done; hardware verification outstanding. Tick a box only after its change is committed.

## 1. WP1 — multi-sheet jobs

- [x] 1.1 Add `rasterize_sheets` to `JobRenderer` with a default that wraps
  `rasterize`; have `render_for_language` call it and concatenate one encoded
  frame per sheet.
- [x] 1.2 Decode one PNG into N thresholded sheet bitmaps (`png_to_rasters`)
  and capture a tall viewport in the persistent-CDP renderer, using the
  browser's post-pagination sheet count.
- [x] 1.3 Give one-shot Edge/Chromium multi-sheet capture: size the window to
  all static sheets, then find the post-pagination count (a `--dump-dom` pass)
  before capturing. Refuse if the count cannot be established; never drop
  sheets silently.
- [x] 1.4 Extend the Android plugin: scripts on for thermal raster, wait for
  pagination, draw and threshold every sheet, return a response that carries
  all sheets while keeping the old fields working. Wire the Rust wrapper to
  read all sheets.
- [x] 1.5 Add the 200-sheet cap, verify transport pacing, and narrow the
  multi-sheet refusal to captures that are genuinely impossible.
  Pacing finding: Bluetooth chunking and pauses work per byte, not per frame,
  so a multi-frame payload is paced like any other and needs no change. The
  fixed 30 s raw-send deadline did not scale with payload, so raw TCP and
  direct Bluetooth now add one second per 32 KiB above 512 KiB
  (`payload_send_allowance`). Not verified on a real printer.
- [x] 1.6 Update/add tests: trait defaults, slicing, per-language frame
  counts, overflow, cap, and unchanged single-sheet bytes (a byte-for-byte
  comparison against one encoder frame, plus a `rasterize_sheets` default
  test).
- [x] 1.7 Update LIMITATIONS, TROUBLESHOOTING, README, CHANGELOG and the
  TEST_CHECKLIST for the new behavior.

## 2. WP2 — configurable 1-bit conversion

- [x] 2.1 Add `{ mode: threshold | dither, threshold: u8 }` with defaults that
  preserve current bytes; store it on the printer record and add matching TS
  types. It lives under the `binarization` key of `default_settings_json`
  (`set_printer_binarization`), so no schema migration is needed; this
  replaces the earlier "with a migration" wording.
- [x] 2.2 Use `RasterImage::floyd_steinberg` for dither mode and pass the
  setting through every raster path, including Android and the peer-render
  endpoint (the request carries it as an optional field; an older provider
  ignores it). The preview still uses its own path and is left for a
  follow-up.
- [x] 2.3 Add binarization controls to the printer edit form with English and
  Japanese strings.

## 3. WP3 — small-label design aids

- [x] 3.1 1-bit preview: the Print page draws the preview as the selected
  command-language printer will print it. A threshold is exact (an SVG filter
  with the Rust luminance weights and a 256-entry table); dither can only be
  approximated, so it is shown in gray and says so. It reads the printer's
  `binarization` and `dpi` from the saved row.
- [x] 3.2 Readability warnings: `analyzeReadability` reads the rendered
  document's `<style>` rules and inline styles (resolving Tailwind 4's
  `var()` and `oklch()`) and warns about text under 18 dots tall at the
  printer's dpi, and about grays the threshold turns white. It is static and
  errs towards silence.
- [x] 3.3 Starter packs: `label40x30` and `receipt58`, solid black type only,
  nothing under 9 CSS px. Both pass the readability check in a test.
- [x] 3.4 The old "a multi-page job prints only its first page" warning was
  stale after WP1; it is replaced by a warning only when the job's sheet
  count is over what one job can carry (`maxSheetsPerJob`, mirroring the Rust
  limits).

## 4. Core planner parity

- [x] 4.1 The core planner routes an `html` template on label or roll media to
  a new `OutputPath::DocumentRaster` when the printer speaks a thermal
  language (browser capture, one sheet per label or receipt segment, the
  printer's binarization, one unit per sheet), and to the browser PDF with a
  recorded reason when it speaks `pdf`. `Template::validate` no longer refuses
  `html` on thermal media (`HtmlOnThermalMedia` is gone), and the fake agent
  mirrors both. `label_pipeline` runs the new path through the app's own
  capture, with a 200-sheet cap and the same short-capture refusal. Not
  exercised against a real browser or printer.

## Verification notes

- Heavy Rust tests run in Docker (`pnpm test:rust`); `cargo fmt --check` and
  clippy are fine natively. Playwright uses `pnpm e2e:docker`; unit tests use
  `pnpm test`.
- The core crates (`pn-planner`, `pn-scene`) and the frontend were compiled and
  tested natively when WP3 and 4.1 were done. The `src-tauri` golden tests and
  anything needing Chromium, Docker or a printer still have to run where those
  exist.
- No change has been verified on real printer hardware. Every new case goes
  into `docs/TEST_CHECKLIST.md`.
- Reproduce first with `pnpm dev:printer` / `pnpm dev:printer:raw` if a UI or
  backend blocker turns up.
