# Code review — PrintNinja

**Date:** 2026-11-29
**Scope:** whole repository — Rust workspace (`Cargo.toml`, `core/*`, `src-tauri/**`, `plugins/**`), TypeScript service (`server/**`), frontend and e2e harness (`src/**`, `e2e/**`), tooling/docs (`scripts/**`, `docs/**`, `.github/workflows/ci.yml`, Dockerfiles, configs).
**Method:** knowledge-graph query first (`graphify query`), then targeted source reads; four parallel area reviews (Rust, server, frontend, tooling/docs), followed by spot verification of the highest-impact claims. No code was changed.

Severity: **P0** = can lose data, print wrong output, or break a core flow; **P1** = latent bug or security/robustness gap; **P2** = performance/build-time; **P3** = convention, maintainability, docs and test gaps.

## Progress

- **P0 complete** (branch `code-review-fixes`): R-01, R-02, R-03, R-04, F-01, S-01, T-01, T-02, T-03 — commits `c6f47c0` and `326f851`.
- **P1 started**: S-02 (import auth token) fixed in `326f851`.
- **Recheck pass**: aligned Rust `binding_names` with the TS parser and the runtime substitution (R-01 follow-up); fixed F-02, F-03, F-05, F-08 and F-10, and clarified F-07's hash behaviour in its docstring.
- **Second recheck pass**: S-04/S-05 (ETag includes changeSeq; `If-None-Match` allowed cross-origin), F-04 (cancelled template metadata fetch), F-06 (no fake success when server creation fails), F-11 (visibility toggle errors handled).
- **Fourth pass**: R-06 (atomic invite redemption + concurrent test), R-07 (capped callback body and UTF-8-safe log host), R-11 (hostname resolution for raw TCP), R-14 (single-label hosts no longer "private"), S-06 (stale metadata edits no longer silently replayed), S-10 (more remote-reference carriers blocked), S-12 (cleanup uses the injected clock).
- **Fifth pass**: R-13 (signal deaths no longer downgrade the browser sandbox), R-15 (no dead `tls/` directory), R-16 (accurate FontSet docs), S-07 (unsave tombstones even when the template is gone), S-11 (duplicate printer profiles map to a validation error, not a 428 loop), F-09 (service URL normalised to origin), T-20 (docs index generated from README instead of duplicated).
- **Sixth pass**: R-08 (constant-time recovery-code comparison; sessions revoked before the password change), S-11 follow-up (business-key check without Prisma `meta.target`).
- Still open / deliberately deferred: R-05, R-09/R-10/R-12, S-03/S-08/S-09/S-13, and the larger P2 refactors (polling consolidation, per-pixel fills, duplicate renders). These need design decisions or hardware verification rather than a local fix.

> This is a working backlog, not a verdict. Each finding lists the evidence; confirm the current line numbers before editing, since the tree is moving.

## Executive summary

The architecture is sound: a plain-Rust core (scene/render/planner/encoders/transport/job) shared by desktop and mobile, a domain/ports-separated TypeScript service with one error seam and a single OpenAPI source, and an agent boundary that lets the web preview run without native code. Golden-byte tests and a Docker-based Rust/e2e setup are unusually disciplined for a project this size.

The main risks are concentrated in four places:

1. **The two template tracks are not equally covered.** Scene (label) jobs skip idempotency and failure callbacks that document jobs have; deep-link scene data is silently replaced by sample data; the scene expansion path still uses an older substitution function that drops the nested paths/helpers added to the document path.
2. **Printer output correctness is pinned to bytes, not meaning.** PDF images are missing `/Decode [1 0]`, and ESC/POS QR framing omits two command bytes and truncates at 255 — both survive byte-golden tests.
3. **Async and serverless state management is fragile.** Sync can stall on a cursor that never advances, rate limits are per-process, several frontend hooks apply stale async results, and a scheduler cannot be restarted after `stop()`.
4. **Convention enforcement is weak.** Biome has no rules enabled, ESLint has dependencies but no config, docs sources are outside all checks, and release/version tooling disagrees with itself.

| Area | P0 | P1 | P2 | P3 |
|---|---:|---:|---:|---:|
| Rust core / Tauri | 4 | 14 | 9 | 7 |
| Server | 3 | 13 | 8 | 9 |
| Frontend / e2e | 2 | 14 | 6 | 12 |
| Tooling / docs | 3 | 5 | 5 | 13 |

---

## P0 — fix before the next release

### R-01 · Scene expansion drops dotted paths and helpers
`core/scene/src/expand.rs:517-544` defines its own `substitute_bindings`: it accepts only `[A-Za-z0-9_]` and requires `}}` immediately after the name. Scene elements are expanded through this function (`expand.rs:451`), so `{{customer.name}}`, `{{upper name}}` and `{{#each …}}` are printed literally even though `core/scene/src/lib.rs` implements them and `core/scene/src/records.rs:189-190` documents dotted flattening. `binding_names` in `lib.rs` now recognises them, but expansion does not.
**Fix:** make `expand.rs` call the single substitution implementation in `lib.rs`; delete the duplicate. Add an expansion-level test (currently only `lib.rs:1965-2000` covers the document path).

### R-02 · Scene jobs ignore `Idempotency-Key`
`src-tauri/src/api/routes.rs:763-823` builds `LabelJobRun` without forwarding the caller's idempotency key; `LabelJobRun` (`src-tauri/src/commands/label.rs:491-500`) has no such field, and `begin_label_job` never reserves a key. The document path does (`commands/print.rs:2269-2316`). A retried `POST /v1/print` for a scene template **prints a second copy**.
**Fix:** carry the key into `LabelJobRun` and reuse the document job's reservation logic; add a scene-job test mirroring `tests/api_routes.rs::duplicate_idempotency_key_does_not_create_a_second_job`.

### R-03 · PDF image polarity is inverted
`core/render/src/pdf.rs:122-129` emits `/ColorSpace /DeviceGray /BitsPerComponent 1` without `/Decode [1 0]`. PDF maps sample `0` to black, but `Bitmap` uses `1` for black ink (`core/render/src/bitmap.rs:48-58`). The rendered PDF should therefore be a black page with white marks. Golden tests pin compressed bytes, never decoded pixels.
**Fix:** add `/Decode [1 0]`, and add a semantic test that inflates the Flate stream and asserts ink polarity.

### R-04 · ESC/POS QR command length is wrong and truncates
`core/encoders/src/escpos.rs:183-186` writes `pL/pH = payload.len() as u8`; the `GS ( k` length covers `cn + fn + data`, i.e. two extra bytes. Long payloads are silently truncated. The `GS k` barcode length at line 167 has the same cast issue, with no guard in `core/encoders/src/lib.rs:256-298`.
**Fix:** compute `2 + payload.len()`, reject values above the 16-bit limit, and add a long-payload test.

### F-01 · Deep-link scene records are printed as sample data
`src/pages/print/usePrintActions.ts:286` sets `test: store.useTestData || !store.dataUrl.trim()`. A scene deep link stores inline `dataJson` and clears `dataUrl` (`src/lib/deeplink.tsx:234-238`), so `test` becomes `true`; `src-tauri/src/commands/label.rs:666-671` then returns `req.records` verbatim and ignores `req.data`. The preview correctly prefers `dataJson` (`usePrintPreview.ts:177-180`), so preview and printed labels disagree.
**Fix:** base `test` on whether inline data exists (`!inline`), and add a test that seeds `dataJson` and asserts the `data`/`test` fields sent to `label_print`.

### S-01 · Sync can loop forever on a page of filtered-out saved mirrors
`server/src/infra/db/sync.ts:188-201, 234, 250, 367-371` reads `savedTemplate` rows but only emits a candidate when the joined template is still published. If a page consists entirely of unpublished/deleted templates, `trimmed` is empty while `streamHasMore` is true, so the response has `nextCursor = query.cursor` and `has_more = true`; the client re-requests the identical cursor indefinitely. Unpublish does not stamp saver rows (`domain/templates/templates.ts:249-254`), so the precondition is reachable.
**Fix:** advance the cursor past filtered rows inside the read loop, or emit a tombstone/no-op candidate for them.

### T-01 · Version numbers drift between manifests
`Cargo.toml:45` pins the workspace version to `2026.1124.0` (inherited by all `core/*` and `tests/*` crates), `src-tauri/Cargo.toml:3` and `package.json:4` were at `2026.1127.2` on `develop` while `main` carries `2026.1129.0`. `scripts/release.mjs`, `scripts/set-version.mjs` and the CI version check never touch the root workspace version or the `Cargo.lock` entries for the vendored crates.
**Fix:** make the release tooling the single source of truth for every manifest, including workspace and lock entries; add a drift assertion to CI.

### T-02 · Windows signing key is not ignored
`docs/SIGNING.md:23-24` claims `scripts/certs/windows.pfx` is ignored and suggests `git check-ignore`; `.gitignore:50-51` only covers `*.keystore` and `*.jks`. Verified: `git check-ignore scripts/certs/windows.pfx` reports **not ignored**. A private key can be committed accidentally.
**Fix:** add `scripts/certs/` to `.gitignore` and verify with the documented command.

### T-03 · `RUN_MIGRATIONS=false` cannot reach the container
`server/docker-entrypoint.sh:11` reads it and `docs/ENV.md:95-97` recommends it for multi-replica deployments, but `server/docker-compose.yml:24-50` does not pass it and `server/env.example` does not document it. The compose comment claims every documented variable is forwarded.
**Fix:** add the variable to compose and `env.example`.

---

## P1 — correctness and robustness

### Rust / Tauri

- **R-05 · Failed scene jobs never dispatch callbacks.** `api/routes.rs:788-823` dispatches only in the `Ok` branch; the `Err` branch returns an `ApiRejection` without a callback, while the document path dispatches on both outcomes (lines 909-924).
- **R-06 · Guest invite redemption race.** `api/pair_routes.rs:228-248, 511-512`: `invite_usable` and `spend_invite` are separate operations, and the `UPDATE` lacks a `uses_left > 0` guard. Two concurrent claims can both succeed and drive the counter negative.
- **R-07 · Callback body cap is not enforced.** `api/callback.rs:319-333` buffers the entire response before checking `MAX_RESPONSE_BYTES`. `log_host` (`:160-179`) slices a UTF-8 path at byte 64 and can panic inside the spawned task.
- **R-08 · Recovery flow is not atomic and not constant-time.** `server/src/domain/auth/recovery.ts:52-59` writes password, code and session revocation separately; `:43-48` compares hashes with `!==` while `routes/internal.ts:62-67` already uses `timingSafeEqual`.
- **R-09 · P2 schema rebuild drops columns.** `src-tauri/src/db/mod.rs:1004-1038` copies a fixed column list that omits `pdf_data`, `requested_by_device_id` and `template_revision`; the fixture in `tests/db_p2_checks.rs:60-69` omits them too, so the loss is untested.
- **R-10 · Native delivery reports zero bytes and no status.** `label_pipeline.rs:896-925` always returns `bytes_written: 0` on error and `status_reply: None`, so `core/job/src/run.rs:184-200` cannot apply partial-delivery rules and app jobs can never be `Confirmed`.
- **R-11 · `TcpTransport::connect` rejects DNS names.** `core/transport/src/tcp.rs:17-22` parses `"{host}:{port}"` as `SocketAddr`, so `printer.local` fails. All tests use IP literals (`:158-301`).
- **R-12 · PDF input is not validated as PDF.** `commands/print.rs:756-795, 2046-2055` checks only emptiness/size/conflicts and passes arbitrary bytes to a PDF-language printer.
- **R-13 · Browser crash is mistaken for sandbox refusal.** `core/browser/src/lib.rs:343-348` retries unsandboxed whenever `status.code().is_none()`, including SIGSEGV/OOM-kill.
- **R-14 · Single-label hostnames count as private.** `api/peer_consume.rs:436` accepts any host without a dot, gating both pairing and callback URL validation (`api/callback.rs:128`).
- **R-15 · Unused TLS directory.** `api/cert.rs:123-134` creates `dir/tls`, but the file helpers at `:46-57` write into `dir`.
- **R-16 · Misleading `FontSet::chain` docs.** `core/render/src/fonts.rs:202-212` says primary first, but filters it out and appends it last; `text.rs:74-78` compensates.

### Server

- **S-02 · Import drops the auth token.** `server/scripts/import-v1.ts:210-216` calls `createDbClient(databaseUrl)` without `DATABASE_AUTH_TOKEN`, unlike `seed-dev.ts:86-93` and `migrate.ts:119-122`; remote Turso imports cannot authenticate.
- **S-03 · Registration/login "one transaction" comments are false.** `domain/auth/register.ts:20-25, 46-64` and `login.ts:51-69` create a user, then separately create a session and prune old ones; a mid-failure leaves a user with no session.
- **S-04 · ETag goes stale on metadata-only writes.** `http/routes/templates.ts:139-145` derives the ETag from `revision`, but publish/unpublish (`:220-258`) and `recordUse` (`domain/templates/templates.ts:133-150`) only bump `changeSeq`/`useCount`.
- **S-05 · `If-None-Match` is not CORS-allowed.** `src/app.ts:90` allows only `content-type` and `authorization`, making the ETag endpoints unreachable cross-origin.
- **S-06 · Stale replay drops metadata edits.** `domain/templates/put.ts:148-158` compares only body/css/track/sceneJson, so a changed name/summary/readme/page size is answered `200 replayed` and discarded; same shape in `versions.ts:88-98`.
- **S-07 · Unsave leaves a stale mirror.** `infra/db/saved.ts:67-90` writes no tombstone when the template row is already gone, and author deletion writes no saver tombstones (`templates.ts:275-277`).
- **S-08 · Cross-author saver fan-out can deadlock.** `infra/db/templates.ts:190, 425-436` takes the author's `user_sync` lock then each saver's lock; two authors who saved each other's templates can acquire A→B and B→A.
- **S-09 · Rate limits are per-process.** `src/app.ts:98-110` configures no shared store, so Vercel cold starts multiply the documented limits.
- **S-10 · Remote-reference filter has bypasses.** `domain/templates/shared.ts:124-226` checks `src`/`href`/`url()`/`@import` but not `srcset`, `<object data>`, `video poster` or `meta refresh`; the `@import` heuristic also false-positives on `//` anywhere in the text.
- **S-11 · Profile business-key collision maps to a 428 loop.** `infra/db/profiles.ts:85-92` translates P2002 on `(ownerId, templateId, printerName)` into `RevisionRequiredError`; retrying as an update with the new UUID cannot find a row.
- **S-12 · Cleanup ignores the injected clock.** `http/routes/internal.ts:71-74` calls `new Date()` although `deps.clock` exists, so fake-clock tests cannot assert retention.
- **S-13 · Legacy saved rows get an unusable sync cursor.** `prisma/migrations/20261101000000_saved_template_seq/migration.sql:4-7` defaults `change_seq` to 1 for all existing rows, below any live cursor.

### Frontend / e2e

- **F-02 · Downloaded private templates show as published.** `src/lib/share/sync.ts:87-93` sets `published_at: remote.updated_at` unconditionally, unlike `save.ts:183,392`. The fixture in `test/downloadToLocal.test.ts:19-31` omits `published_at`, so no test catches it.
- **F-03 · Onboarding can fail to complete.** `src/App.tsx:298` writes localStorage without the try/catch used nearby, so a throw prevents `setOnboardingComplete(true)` at `:307`. The fallback timer (`:282-285`) also leaves `onboardingComplete === null`, showing onboarding to a completed user when IPC never resolves.
- **F-04 · Stale template metadata overwrite.** `useDesignerDocument.ts:147-160` fires an uncancelled `get_template`; switching templates quickly lets the older response set readme/remoteId/publishedAt/origin on the new template.
- **F-05 · Scheduler cannot restart and can hang waiters.** `sync/scheduler.ts:203` sets `disposed = true` permanently and `start()` never resets it; when disposed, `drainWaiters` is skipped (`:164`) so a joined `refreshNow()` never resolves.
- **F-06 · New-template failures look like success.** `useNewTemplate.ts:106-135` treats *any* `createTemplateOnServer` error as "web mode" and falls back to an in-memory row; `Designer.tsx:85-90` only updates React state, so the template vanishes on reload with no toast.
- **F-07 · Font hash verification is skippable.** `share/client.ts:811-825` only throws when a hash is present and wrong; a missing ETag returns the computed hash as if verified.
- **F-08 · Failed CSS compile keeps another template's stylesheet.** `useCompiledCss.ts:15-17` ignores results with an empty key; `compileTemplateCss.ts:218-221` returns an empty key on failure, so stale CSS persists.
- **F-09 · Service URL normalizer accepts path/query/fragment.** `share/session.ts:35-45` validates with `new URL` but returns the original string; `api/client.ts:42` concatenates `${base}${path}` and produces malformed URLs.
- **F-10 · `g`+key shortcut consumes typing.** `shell/useGlobalShortcuts.ts:44-48` does not re-check `isTypingTarget` for the second key.
- **F-11 · Visibility toggle can throw outside its try.** `useTemplateSync.ts:161-163` awaits `getLocalTemplate` and calls `isReadOnly` before `setPending` and before the `try` at `:184`.
- **F-12 · Community list/preview races.** `Templates.tsx:306-329` and `:571-591` have no request ids; older responses can overwrite newer results.

---

## P2 — performance and build time

| ID | Finding | Evidence |
|---|---|---|
| R-19 | `Renderer::fill` calls `Bitmap::set` per dot, re-checking bounds each time; a 300-dpi A4 fill is ~8.7M iterations | `core/render/src/draw.rs:62-75`, `bitmap.rs:48-59` |
| R-20 | Every scene page is rendered twice — raster units, then identical pages for the preview bitmap | `src-tauri/src/label_pipeline.rs:455-465, 506-521` |
| R-21 | Native encoding runs twice: feasibility check discards `Ok(_)`, then the job encodes again | `core/planner/src/lib.rs:114-123`, `label_pipeline.rs:454, 555-562` |
| R-22 | Process-global capability/failure/trust maps are never pruned; `Box::leak` per fetched cert | `api/peer_consume.rs:71-90, 108-115, 517` |
| R-23 | One-shot Chromium has no render deadline on desktop (`core/browser` has a 90 s deadline) | `src-tauri/src/render/mod.rs:710, 800, 845-863` |
| R-24 | Callback retries hold tasks for 5+25+125 s per failed job | `api/callback.rs:297-299, 386-388` |
| R-25 | Android plugin commands other than `html_to_pdf` call a blocking bridge on Tokio workers | `plugins/tauri-plugin-android-print/src/commands.rs:18-98` |
| R-26 | Port pre-check is TOCTOU; a late TLS bind failure leaves UI reporting a running server | `commands/api.rs:255-262, 359-362, 415` |
| R-27 | Font bytes are `Box::leak`ed per distinct upload, never evicted | `core/render/src/fonts.rs:129-151` |
| S-14 | Full-table pagination in memory for five entity types (up to ~128 MB read for a 20-row page) | `domain/datasets.ts:195-201`, `profiles.ts:178-183`, `fonts.ts:197-202`, `settings.ts:115-119`, `templates/saved.ts:107-110` |
| S-15 | N+1 tombstone lookups in the saved manifest (one `findFirst` per row, quota 1,000) | `infra/db/saved.ts:118-126` |
| S-16 | `stampSavers` holds the author's write lock across two queries per saver | `infra/db/templates.ts:430-436` |
| S-17 | Landing and demo HTML are re-read from disk on every request | `http/routes/root.ts:13-23`, `demo.ts:15-29` |
| S-18 | Built docs assets are served without `maxAge` | `http/routes/docs.ts:26-30` |
| S-19 | Version pruning does count→findMany→deleteMany on every content write | `infra/db/templates.ts:469-491` |
| T-13 | Server tests run twice in CI (`test` then `test:coverage`) | `.github/workflows/ci.yml:194-195`, `server/package.json:14` |
| T-14 | Both Dockerfiles install the whole workspace, including docs/playwright tooling | `server/Dockerfile:25-28`, `e2e/Dockerfile:56-59` |
| T-15 | Android cmdline-tools bootstrap and Gradle pre-fetch are copy-pasted twice | `.github/workflows/ci.yml:358-371, 405-417, 618-631, 675-687` |
| T-16 | Local checks use `--manifest-path src-tauri/Cargo.toml`, skipping the 10 `core/*` crates that CI covers | `scripts/check.mjs:38, 60-65`, `release-local.mjs:231-233`, `ci.yml:117-118, 145` |
| F-17 | Four independent API-status pollers (5 s interval + early timers) | `lib/apiServer.ts:45-69`; consumers `DevicesCard.tsx:236`, `ApiServerPanel.tsx:67`, `useShellStatus.ts:78`, `ApiExplorer.tsx:217` |
| F-18 | `useShareStatus` polls `fetchMe` per consumer, up to five times per focus | `lib/shell/useShareStatus.ts:14, 28-78`; `Layout.tsx:83,120,319`, `Designer.tsx:71`, `SyncStatusCard.tsx:22` |
| F-19 | LAN permission state is per-hook despite the "shared" comment; seven consumers each IPC | `lib/android/useLocalNetworkPermission.ts:19-35` + seven call sites |
| F-20 | `JSON.stringify(records)` runs during render to build a preview cache key | `lib/hooks/useRenderedPages.ts:40` |
| F-21 | Saved-tab withdrawal checks re-run after every sync pull due to array identity dependency | `Templates.tsx:342-346, 369-405` |
| F-22 | Shell status double-fetches on every route change | `lib/shell/useShellStatus.ts:78-84` |

---

## P3 — conventions, maintainability, documentation

### Tooling and repository hygiene

- **T-18 · Biome linting is effectively disabled.** `biome.json:23-31` sets `"preset": "none"` and turns `noUnusedImports` **off**; no rules are enabled. `pnpm lint` is a formatting check only.
- **T-19 · ESLint installed but not configured.** `package.json:86, 99-113` includes ESLint and React-hooks plugins, but no `eslint.config.*`/`.eslintrc*` exists. `eslint-disable` comments in source refer to a linter that never runs.
- **T-20 · Two copies of the docs index.** `docs/README.md` and `docs/index.md` are byte-identical (34 lines); one is linked from the repo README, the other is served by VitePress.
- **T-21 · Two indentation conventions.** `biome.json:17-22` requires 2 spaces and `CONTRIBUTING.md:167` says so, but every `scripts/*.mjs` file uses tabs; `scripts/**` is excluded from Biome.
- **T-22 · VitePress sources are outside all checks.** `docs/.vitepress/config.mts`, `theme/index.ts`, `theme/LangSwitch.vue`, `theme/mono.css` are excluded from Biome and from `tsconfig.json` (`include: ["src"]`); only the build catches errors.
- **T-23 · `.gitattributes` misses `.mts`, `.vue`, `.mjs`, `Dockerfile.test`.** LF is pinned for `.ts`/`.tsx`/`*.yml` but not the newer file types (`gitattributes:1-21`).
- **T-24 · Dangling references.** `Cargo.toml:4` cites `../LABEL_PRINTING_PLAN.md`; `ci.yml:565` cites `docs/IMPROVEMENTS.md §5`; `server/Dockerfile:2` and `.gitignore:53` cite `REFACTORING.md`. None exist.
- **T-25 · "Contributing" docs link is a stub.** `docs/README.md:34` and `docs/index.md:34` label `./project-overview.md` as Contributing, but that file contains only two GitHub links.
- **T-26 · `--share-url` contradiction.** `release-local.mjs:52` says an empty value disables the flag; `:121-122` dies on an empty value.
- **T-27 · Windows dummy `DATABASE_URL`.** `release-local.mjs:217` produces `file:C:\…`; `check.mjs:37` already normalises backslashes for the same purpose.
- **T-28 · Stale CI comments.** `release.mjs:11-13` and `release-local.mjs:2-5` say there is no hosted CI, but `ci.yml:506,542,577,791` builds and publishes on tags. The header at `ci.yml:9-10` claims a `refactoring` head guard on every job, but `server-image` and `app-e2e` lack it.
- **T-29 · Docker e2e comments describe nonexistent screenshot baselines.** `e2e/Dockerfile:5-7,12-13` and `e2e/docker-compose.e2e.yml:4-6`; `CONTRIBUTING.md:204` explicitly says assertions are DOM/metric-based.
- **T-30 · Release guides disagree on target path.** `docs/SIGNING.md:65,77` uses `src-tauri\target\...`; `docs/RELEASE.md:111`, `release-local.mjs:260` and `ci.yml:531` use `target/release/bundle/msi`.
- **T-31 · Impossible dates accepted.** `scripts/lib/version.mjs:45-54` validates month/day ranges independently, so `2026.0231.0` is "valid".
- **T-32 · `SKIP_DOCS_BUILD` undocumented.** Implemented in `server/scripts/build.mjs:25-33` and mentioned in `docs/DEVELOPMENT.md:143-146`, but absent from `docs/ENV.md` (which claims to list every variable) and `server/env.example`.
- **T-33 · Mixed Prisma versions.** `server/package.json:36-37,52` pins client/adapter `7.10.1` with CLI `8.1.0-dev.9`; `docs/DEVELOPMENT.md:79` says "Prisma 7". Generated client metadata already declares the preview version.
- **T-34 · Divergent pnpm bootstrap.** `server/Dockerfile:22` pins pnpm 10.34.7 via corepack; `e2e/Dockerfile:35-39` installs floating `pnpm@10` via npm; CI floats `version: 10`.
- **T-35 · Temporary workspace workaround without tracking.** `pnpm-workspace.yaml:18-21` excludes `pkg-types@2.4.0` from `minimumReleaseAge` with no issue link or removal date.
- **T-36 · Orphaned screenshot script.** `scripts/capture-readme-screens.mjs` writes three `assets/*.png` files, but no package script references it and the README does not use them.
- **T-37 · Screenshots flag table incomplete.** `docs/SCREENSHOTS.md:35-46` omits `--index`, used by `package.json:36`.
- **T-38 · Layout docs omit half the workspace.** `docs/DEVELOPMENT.md:42-51` lists no `core/` or `tests/`, though both are workspace members and CI runs `--workspace`.
- **T-39 · `docs/CI.md` omits Docker runners.** No mention of `pnpm test:rust`, `test:rust:report` or `e2e:docker`, though other guides document them.
- **T-40 · Changelog rules undercount version files.** `docs/CHANGELOG.md:41` lists three; `release.mjs:36-45` manages six.

### Server conventions

- **S-25 · Dependency wiring duplicated.** `server/src/server.ts:25-58` and `src/boot.ts:34-60` contain two copies of `buildStack()`.
- **S-26 · `bumpSeq`, `isUniqueViolation`, `toView` duplicated in five repositories** (`datasets.ts:39-58`, `profiles.ts:41-60`, `settings.ts:32-51`, `fonts.ts:40-59`, exported copy in `templates.ts:444-454`).
- **S-27 · Fragile CLI guards.** `import-v1.ts:200` and `seed-dev.ts:236-239` compare raw `process.argv[1]` strings; `migrate.ts:104-106` uses a robust `resolve()` comparison.
- **S-28 · Production script imports a test helper.** `scripts/openapi-generate.ts:6` imports `fakeDeps` from `../test/helpers.js`, but the Dockerfile deletes `test/` from the deploy tree.
- **S-29 · Generated-client runtime contract is unverified.** `scripts/build.mjs:35-41` copies only `package.json`; `tsc` does not copy `.mjs`/`.wasm` files referenced by the generated client exports.
- **S-30 · Repeated unreachable auth guards** in ~20 handlers (e.g. `routes/auth.ts:175-177, 202-204, 233-235`), each explicitly commented as unreachable after `preHandler: requireAuth`.
- **S-31 · Path-bearing CORS origins silently never match.** `config.ts:34-58` accepts `https://host/path` via `new URL`, but Fastify CORS compares scheme+host+port only.

### Frontend conventions

- **F-23 · `webGuard.ts` is dead code with `undefined as any`.** `src/lib/webGuard.ts:12-20` has no importers and duplicates `isWebMode` from `settings.ts:17` and `tauriGuard.ts:12,21`.
- **F-24 · Vite placeholder favicon.** `index.html:5` references `/vite.svg`, which is byte-identical to `/public/favicon.svg`.
- **F-25 · Dark theme not reflected in document chrome.** `index.html:12-13` hardcodes light `color-scheme`/`theme-color` while `PrefsProvider.tsx:128-130` sets `data-theme="dark"`.
- **F-26 · Sonner toaster hardcoded to light.** `components/ui/sonner.tsx:16`.
- **F-27 · Fixture spread can override the minted token.** `e2e/support/fixtures.ts:119-122` spreads `...seed.settings` after `share_session_token: auth.token`.
- **F-28 · a11y/i18n e2e visits nonexistent routes.** `e2e/tests/a11yI18n.e2e.ts:72-80` uses `/designer` and `/uikit`; the app defines `/` and `/__ui` (`App.tsx:151-177`), so those iterations test the redirect.
- **F-29 · Playwright project naming breaks on non-Chromium selections.** `e2e/playwright.config.ts:7-31` names every non-firefox project `"chromium"`, so `webkit,chromium` produces duplicate names and `webkit` alone still runs Chrome. Mobile projects lack the 60 s timeout.
- **F-30 · e2e TypeScript is never type-checked.** Root `tsconfig.json:23` includes only `src`; `e2e/package.json` has no typecheck script.

### Rust conventions

- **R-28 · Dead parameter.** `api/routes.rs:69-74` discards `lan_access` with `let _ = lan_access;`; remove it from the signature and callers (`commands/api.rs:350`).
- **R-29 · Unused `AppHandle` field** in the desktop plugin (`plugins/tauri-plugin-android-print/src/desktop.rs:16`).
- **R-30 · `#[cfg(test)] mod tests` inside an integration test** adds no isolation (`tests/unit_tests.rs:1-2`).
- **R-31 · Silent `filter_map(Result::ok)`** drops unreadable profile files (`core/profiles/src/load.rs:73-84`) and failed job rows (`api/routes.rs:1226-1245`).
- **R-32 · Two unbounded per-printer maps** with no removal path (`core/job/src/queue.rs:13-36`, `src-tauri/src/queue.rs:49-92`).
- **R-33 · Misleading error text.** `api/routes.rs:719-723` produces `` `format: 'scene'` `` with a stray quote.

---

## Cross-cutting test gaps

1. **Docs build is not in the fast check.** `scripts/check.mjs:38-57` and CI `server-check` (`ci.yml:183-203`) never run `docs:build`; the output is gitignored (``.gitignore:97`), so a broken VitePress config is caught only by `server-image` (PRs to main/tags) or Vercel. The docs-route test skips when output is absent (`server/test/root.test.ts:55-71`). Add a docs build step to `check.mjs`.
2. **Golden tests pin bytes, not semantics** — PDF polarity (R-03), barcode decoding beyond short values (R-04), and scene expansion (R-01) all survive byte-for-byte fixtures.
3. **Scene jobs are absent from API e2e** — idempotency and callback tests exist only for document jobs (`tests/api_routes.rs`).
4. **Static demo page behaviour is untested** beyond string greps (`server/test/demo.test.ts:14-32`); client-side reachability logic is unverified.
5. **Serverless entry and process lifecycle are untested** — `api/index.ts`, `boot.ts` and `server.ts:59-120` have no coverage.
6. **Coverage gate measures only `src/domain/**`** (`vitest.config.ts:16-24`), excluding `http/**` and `infra/**`.
7. **Agent contract tests only match literal command strings** (`src/test/agentContract.test.ts:32-38`); dynamic commands are invisible and the fake agent returns `null` for unknown ones.
8. **Concurrency tests are missing** for invite redemption, community list/preview, sync scheduler restart, and scene-job callbacks.

## Recommended order of work

1. **Week 1 — printing correctness:** R-01, R-02, R-03, R-04, F-01, plus semantic tests for each.
2. **Week 1 — secrets/process:** T-01, T-02, T-03, S-02 (all cheap, high consequence).
3. **Week 2 — sync and serverless:** S-01, S-09, S-04/S-05, S-08, F-05.
4. **Week 2 — async/UI races:** F-02, F-04, F-06, F-11, F-12.
5. **Week 3 — convention enforcement:** T-18 (enable Biome rules), T-19 (remove or configure ESLint), T-20 (dedupe docs index), T-22 (typecheck VitePress), add docs build to `check.mjs`.
6. **Week 3 — performance:** R-19, R-20, R-21, S-14, S-15, F-17/F-18/F-19 (share polling state).
7. **Ongoing:** close the test gaps above; add a scene-job e2e suite; add semantic PDF/barcode decode assertions.

## Strengths worth preserving

- Plain-Rust core with golden byte tests and a shared renderer/encoder definition of every symbol; decoder round-trip tests in `pn-render`.
- Domain/ports separation on the server, single error envelope, Zod schemas shared with generated OpenAPI and typed clients.
- Docker-based Rust and Playwright suites with memory/job caps and a named target volume; global `CARGO_PROFILE_*_DEBUG=0`.
- Release helpers are pure and unit-tested (`src/test/releaseVersion.test.ts`, `src/test/changelog.test.ts`); base image pinned by digest with content-identity republish check.
- `always()` gates preserve branch protection on the split Rust jobs; changelog is frozen into each tag.
- Monochrome docs site and both locales build from one Markdown tree with the same segmented language switcher as the landing page.
