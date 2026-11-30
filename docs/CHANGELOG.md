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

## [2026.1129.0] - 2026-11-29

### Added

- **Custom fonts on labels.** Pick any font you uploaded in Settings → General for a label's text, and it prints and previews in that font. Use TrueType or OpenType files.
- **More barcodes on labels.** EAN-8 and Codabar join Code 128/39/93, EAN-13, UPC-A, ITF and QR in the label designer.
- **Five more symbologies.** UPC-E, ITF-14, Data Matrix, PDF417 and Aztec are now available too; the two-dimensional codes keep their proper shape in the preview and on paper.
- **Label text wraps.** Long text folds into the next line inside its box instead of being cut off; the preview shows what the printer will draw.
- **Take your labels with you.** Export a label to a file and import it on another computer, complete with its sample data and notes.
- **Label print options.** Choose orientation, margins and black-and-white for a label, alongside the fit setting you already had.
- **Smarter label data.** Use nested fields such as `&#123;&#123;customer.name&#125;&#125;`, helpers like `currency`, `date` and `padLeft`, and repeat a block for every row with `&#123;&#123;#each&#125;&#125;`.
- **Finer text control.** Set line height, letter spacing and vertical position for label text; frames keep their contents inside padded borders.
- **Share your labels.** Publish a label for other people, save theirs, restore an earlier version, and keep everything in sync between your PCs.
- **A documentation site.** Browse the guides in English or 日本語 at `/docs/`, with a searchable sidebar and the same language switcher as the landing page.
- **API demo connection check.** The demo now tells you whether it can reach your print server and disables the form when it can't.

### Changed

- **A simpler, monochrome site.** The landing page, API demo and documentation use black, white and greys instead of colour — with the familiar app icon back in the header.
- **Smaller downloads.** Release builds are stripped and optimised. The Android installer dropped from about 48 MB to 32 MB.

### Fixed

- **Uploaded fonts on this PC.** Fonts you uploaded now appear in document prints from this PC, not only when another PC does the printing. Previews show them too.
- **PDF417 looks right.** Rectangular codes no longer get squashed; the preview and the printed symbol keep the same proportions.
- **The current guide is easier to spot.** The docs sidebar now marks the page you are reading.
- **No surprise theme switch.** The public pages stay light even when your device is set to dark mode.

## [2026.1127.2] - 2026-11-27

### Changed

- **One workspace for both template kinds.** Label templates now open in the same resizable workspace as documents: page setup, sample data and data fields on the left, Elements / Properties / README / Preview tabs beside a zoomable canvas. The layout toggle works for labels too.
- **Same designer on tablets and phones.** Tablets get the label tabs and settings sheet documents already had; phones get a read-only section picker for the label preview, sample data and README.

### Fixed

- **Prepared label previews keep up.** Choose the printer beside the canvas, turn on Prepared preview and the dots refresh as you edit; pages are labelled, sized in millimetres, and large labels no longer lose their preview.

## [2026.1127.0] - 2026-11-27

### Added

- **Starter label templates.** When you create a label template you can now start from a ready-made layout — Shipping label, Product price, Address, Asset tag or Name badge — or pick Blank, just like document templates. Each starter comes with sample data, so your label looks filled in right away.
