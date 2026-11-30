# What's new in PrintNinja

A plain-English record of what changed, newest first. If you use PrintNinja, this page is for you. 🙂

---

## ✍️ How to write this page (for the team)

This page is read by **customers**, not developers. Write so that anyone can understand it in one pass, without knowing how the app is built.

**The simple rules**

- Say what the person can now **do**, or what got **better for them** — not what code changed.
- One short bullet per change. Start with a **bold headline** in everyday words (2–6 words) that people can scan, then add at most one short sentence of detail.
- Write about "you" and "your". Talk like you're telling a friend what's new.
- Leave out code, file names, settings keys, API fields, database changes, internal tests and build fixes. If a customer would never notice it, don't list it at all.
- Use the app's own words for things — for example "History", "Settings → Profile", "Print". Keep it friendly, not clever.

**Pick one heading per change**

- `### Added` — something new people can use.
- `### Changed` — something works differently or better.
- `### Fixed` — something that was broken now works.

Only use the headings you actually have entries for.

**A good entry looks like this**

- **Print from your phone.** Pair a phone with this PC, then send jobs to it from anywhere in the house.
- **Clearer error messages.** If a print fails, you'll see why — like "out of paper" — right in the app.

**Not like this**

- Refactored the render pipeline to use the new queue adapter.
- Fixed a null pointer in `PrinterSchema::validate`.

**Where new entries go**

- Add new entries under **Unreleased** below as the work lands.
- When we release, that section becomes a dated `## [version] - date` heading and a fresh empty **Unreleased** opens on top. `pnpm release` does this for you.
- Keep the version in sync in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` (`pnpm version:set`).
- Once a section is released it is the release notes. Don't go back and rewrite it; at a release `pnpm release` keeps only the five newest dated sections and removes older ones.

---

## Unreleased

### Fixed

- **Switching labels no longer crashes the canvas.** Labels whose frames hold a different number of elements now render correctly.

## [2026.1130.4] - 2026-11-30

### Fixed

- **Label previews fit your phone.** The canvas now scales to the screen instead of clipping the right edge, and a label opens with its own saved sample data so its fields are filled in. Switch templates from the phone header.

## [2026.1130.3] - 2026-11-30

### Added

- **See your sample values on a phone.** The label preview now switches between filled sample data and the raw template fields, so you can see what each value fills in.

## [2026.1130.2] - 2026-11-30

### Added

- **Create templates on your phone.** Tap **Templates → New** to start a label or document template right on the phone, without going back to a computer.

## [2026.1130.1] - 2026-11-30

### Added

- **Small edits on your phone.** You can now change a label's text or barcode value from the phone, and edit document HTML/CSS in plain text fields. Everything else still stays on a computer.

## [2026.1130.0] - 2026-11-30

### Fixed

- **Nested label fields work when you print.** Names like `customer.name`, formatting helpers and repeating blocks now reach the printed label, not just the sample data.
- **No accidental double prints.** Retrying a print request with the same key reports the original job instead of printing the label again.
- **Barcode output is correct.** 2-D codes keep their shape, and QR codes sent to receipt printers are framed properly.
- **Deep-link data prints as entered.** Labels opened from a link use that link's records rather than the template's sample data.
- **Sharing and settings stay in sync.** Fewer stale screens after switching templates, safer account recovery, and clearer errors when a server can't be reached.
