# TODO: print multi-sheet document templates on label printers

Goal: a document template (HTML/CSS with placeholders) printed on a thermal
label or receipt printer should emit every sheet — one label/receipt segment
per sheet — instead of being refused or truncated. PDF printers are already
fine and stay untouched.

Decisions made with the user:

- All capture platforms are in scope, Android included.
- ESC/POS cuts after every sheet.
- `MAX_SHEETS_PER_JOB = 200`, matching the layout cap.
- Single-sheet output must remain byte-identical.
- WP2 and WP3 follow WP1; the core planner refactor stays deferred.

Status: in progress. Tick a box only after its change is committed.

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
- [x] 1.6 Update/add tests: trait defaults, slicing, per-language frame
  counts, overflow, cap, and unchanged single-sheet bytes.
- [x] 1.7 Update LIMITATIONS, TROUBLESHOOTING, README, CHANGELOG and the
  TEST_CHECKLIST for the new behavior.

## 2. WP2 — configurable 1-bit conversion

- [x] 2.1 Add `{ mode: threshold | dither, threshold: u8 }` with defaults that
  preserve current bytes; store it on the printer record with a migration and
  matching TS types.
- [x] 2.2 Use `RasterImage::floyd_steinberg` for dither mode and pass the
  setting through every raster path, including Android (the preview still
  uses its own path and is left for a follow-up).
- [x] 2.3 Add binarization controls to the printer edit form with English and
  Japanese strings.

## 3. WP3 — small-label design aids

- [ ] 3.1 Show a 1-bit preview at printer dpi for document templates if one
  does not already exist.
- [ ] 3.2 Warn before printing on unreadably small text or light grays that
  will vanish at the current threshold.
- [ ] 3.3 Add starter document template packs for 40x30 mm labels and 58 mm
  receipts.

## 4. Deferred

- [ ] 4.1 Core planner parity: only with explicit go-ahead.

## Verification notes

- Heavy Rust tests run in Docker (`pnpm test:rust`); `cargo fmt --check` and
  clippy are fine natively. Playwright uses `pnpm e2e:docker`; unit tests use
  `pnpm test`.
- This environment has no Rust toolchain, Docker or installed pnpm deps, so
  code written here can only be statically reviewed; compilation and tests
  must be run where those tools exist.
- No change has been verified on real printer hardware. Every new case goes
  into `docs/TEST_CHECKLIST.md`.
- Reproduce first with `pnpm dev:printer` / `pnpm dev:printer:raw` if a UI or
  backend blocker turns up.
