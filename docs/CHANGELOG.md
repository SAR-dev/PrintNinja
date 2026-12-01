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

- **Publish templates from your phone.** Open a template, tap **More** in the header and switch it to Public (or back to Private). Version history is there too.

## [2026.1130.7] - 2026-11-30

### Added

- **Render documents on this phone.** In **Devices**, switch it on and your phone prepares document templates itself, so you can print documents — long ones included — without a PC nearby. Fonts and spacing can differ a little from a PC, so check the preview.

## [2026.1130.6] - 2026-11-30

### Fixed

- **Barcode and QR previews no longer crash when a value cannot be encoded.** The failure message now renders without breaking the canvas.

## [2026.1130.5] - 2026-11-30

### Fixed

- **Switching labels no longer crashes the canvas.** Labels whose frames hold a different number of elements now render correctly.

## [2026.1130.4] - 2026-11-30

### Fixed

- **Label previews fit your phone.** The canvas now scales to the screen instead of clipping the right edge, and a label opens with its own saved sample data so its fields are filled in. Switch templates from the phone header.

## [2026.1130.3] - 2026-11-30

### Added

- **See your sample values on a phone.** The label preview now switches between filled sample data and the raw template fields, so you can see what each value fills in.
