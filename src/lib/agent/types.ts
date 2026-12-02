/**
 * Canonical IPC row shapes (REFACTORING.md P18). These mirror the Rust
 * structs in src-tauri/src/commands/ field for field — one definition
 * instead of a copy per screen — and the fake agent speaks them too.
 * Server data is NOT here: that comes from the generated OpenAPI types
 * in src/lib/api/schema.d.ts.
 */

export interface TemplateRow {
  id: number;
  name: string;
  page_w_mm: number;
  page_h_mm: number;
  orientation: string;
  html: string;
  css: string;
  compiled_css: string;
  compiled_key: string;
  /** The print track (LABEL_PRINTING_PLAN.md): `html` (the mustache
   * document track) or `scene` (the label track). */
  track: string;
  /** The scene template's JSON payload; null for `html` rows. */
  scene_json: string | null;
  readme: string;
  summary: string;
  remote_id: string | null;
  /** The sync identity; the only id pushes may use. */
  server_id: string | null;
  published_at: string | null;
  origin: string;
  origin_owner: string | null;
  withdrawn: boolean;
  /** The server revision this copy was last synced at. Saves send it as
   * a guard; null means the server has never seen this row. */
  base_revision: number | null;
  /** `synced` | `dirty` | `deleted_pending` | `conflict`. A `dirty`
   * row is a draft: edits not yet saved to the server. */
  sync_state: string;
  created_at: string;
  updated_at: string;
}

export interface DirtyRow {
  id: number;
  server_id: string | null;
  name: string;
  summary: string;
  page_w_mm: number;
  page_h_mm: number;
  readme: string;
  html: string;
  css: string;
  base_revision: number | null;
}

export interface DiscoveredPrinter {
  name: string;
  host: string;
  port: number;
  kind: string;
  resource_path?: string | null;
  fullname: string;
}

export interface DiscoveredPeer {
  host: string;
  port: number;
  provider_id: string;
  platform: string;
  protocol: number;
  version: string;
  name: string;
  fullname: string;
}

export interface SyncStateRow {
  account_handle: string | null;
  server_url: string | null;
  cursor: string;
  last_pull_at: string | null;
  last_error: string | null;
}

export interface ConflictedRow {
  id: number;
  server_id: string | null;
  name: string;
}

export interface QueuedUseRow {
  server_template_id: string;
  count: number;
}

export interface HistoryJob {
  id: number;
  batch_id: number | null;
  record_index: number | null;
  template_id: number | null;
  printer_id: number | null;
  source: "ui" | "api" | "deeplink" | "batch" | "test";
  source_url: string | null;
  status: "queued" | "printing" | "success" | "failed" | "cancelled";
  error: string | null;
  copies: number;
  settings_json: string | null;
  rendered_html: string | null;
  idempotency_key: string | null;
  is_test: boolean;
  started_at: string | null;
  finished_at: string | null;
  duration_ms: number | null;
  /** JSON of `StageTimings`; null for a job that has not run or predates timings. */
  timings_json: string | null;
  /** Paired phone that asked for this print; null for local prints. */
  requested_by_device_id: string | null;
  /** Template `server_revision` that printed; null for raw HTML or old rows. */
  template_revision: number | null;
  /** Paired PC that printed this job; null when printed locally. */
  printed_by: string | null;
  /** The job's printer type; null when the printer was deleted. */
  printer_type: string | null;
  /** The job's printer's `via_driver` flag; null when the printer is gone. */
  via_driver: boolean | null;
  /** The label track's honest delivery word (LABEL_PRINTING_PLAN.md,
   *  WP5): `confirmed`, `sent_unconfirmed`, `partially_printed`,
   *  `failed` or `wrong_mode_suspected`. Null for document jobs and
   *  for label jobs that died before delivery. */
  result:
    | "confirmed"
    | "sent_unconfirmed"
    | "partially_printed"
    | "failed"
    | "wrong_mode_suspected"
    | null;
}

export interface BatchSummary {
  id: number;
  template_id: number | null;
  printer_id: number | null;
  total: number;
  done: number;
  failed: number;
  mode: "single_job" | "per_record";
  status: "queued" | "printing" | "success" | "failed" | "cancelled";
  created_at: string;
}

export interface ApplyReport {
  applied_upserts: number;
  applied_deletes: number;
  skipped_dirty: number;
}

export interface PrinterRow {
  id: number;
  name: string;
  address: string;
  printer_type: string;
  language: string;
  paper_width_mm?: number | null;
  dpi?: number | null;
  /** TSPL media gap in mm; null means the built-in default (2 mm). */
  label_gap_mm?: number | null;
  /** IPP sign-in user; null means the built-in `PrintNinja`. */
  username?: string | null;
  /**
   * A stored IPP password exists. The value itself is never sent to the
   * UI — add/update receive it transiently in the request instead.
   */
  has_password?: boolean;
  /** Accept self-signed certificates on this printer's TLS endpoint. */
  skip_tls_verification?: boolean;
  /**
   * Manual Bluetooth mode: print through the OS driver queue (Windows
   * spooler / CUPS) instead of the driverless raw wire. Absent = false.
   */
  via_driver?: boolean;
  /**
   * The label track (LABEL_PRINTING_PLAN.md, WP3): the bundled profile's
   * id this row prints scene jobs with; null means the language-based
   * default applies.
   */
  label_profile?: string | null;
  /**
   * Per-printer tuning JSON (TSPL gap, Bluetooth pacing) as stored on the
   * row; null when nothing was tuned. Read, never written, by the form.
   */
  default_settings_json?: string | null;
  /** UI-only: last test-print outcome, not stored server-side. */
  status?: string;
}

/**
 * What a printer told us about itself before its row is saved.
 * `detected: false` is the honest "unknown" — a silent or refusing
 * printer is not an error, the form keeps its default language.
 * Mirrors `ProbeCapabilities` in
 * `src-tauri/src/transport/capabilities.rs`.
 */
export interface ProbeCapabilitiesResult {
  detected: boolean;
  /** One of the app's language values, or null when unknown. */
  suggested_language: string | null;
  /** `printer-make-and-model` (IPP) or the device's reported name. */
  make_and_model: string | null;
  /** `printer-info` (IPP). */
  printer_info: string | null;
  /** Document/content MIME formats the printer reported (IPP only). */
  document_formats: string[];
}

/**
 * The raw console's send report (developer tools). `ok: false` means the
 * send failed — `error` names why, `bytesSent` is what got out before it
 * stopped. Timings and effective options are `null`/absent for stages that
 * never ran; `effectiveOptions` is what the backend actually applied after
 * clamping.
 */
export interface RawSendReport {
  ok: boolean;
  error?: string;
  bytesSent: number;
  timingsMs: {
    open?: number | null;
    write?: number | null;
    settle?: number | null;
    close?: number | null;
  };
  effectiveOptions: {
    chunkBytes?: number | null;
    chunkPauseMs?: number | null;
    settleMs?: number | null;
  };
}

export interface AddPrinterReq {
  name: string;
  printer_type: string;
  address: string;
  language: string;
  paper_width_mm?: number;
  dpi?: number;
  /** TSPL media gap in mm; undefined leaves the built-in default (2 mm). */
  label_gap_mm?: number;
  /** IPP sign-in user; undefined leaves the built-in `PrintNinja`. */
  username?: string;
  /**
   * Transient credential, sent to the backend and never back. Add:
   * undefined/blank stores no password. Edit: undefined keeps the stored
   * password, a blank string clears it.
   */
  password?: string;
  /** Accept self-signed certificates on this printer's TLS endpoint. */
  skip_tls_verification?: boolean;
  /**
   * Manual Bluetooth mode: `true` prints through the OS driver queue
   * instead of the driverless raw wire; absent stores `false`.
   */
  via_driver?: boolean;
}

export interface SystemPrinterRow {
  id: string;
  name: string;
  address: string;
  printer_type: string;
  language: string;
  status?: string;
  /**
   * Windows spooler queues only: the queue's print processor offers a
   * `PDF` datatype. `false` — the offered list is readable but has no
   * PDF entry, so the driver *may* be GDI-only and a PDF job goes out as
   * RAW; `null`/absent — unknown (other platforms, remote shares, or the
   * list could not be read).
   */
  pdf_datatype?: boolean | null;
}

export interface PrintHtmlReq {
  printer_name: string;
  html: string;
  page_width_mm?: number | null;
  page_height_mm?: number | null;
  orientation?: string | null;
  copies?: number | null;
  /** Pages per print: a single object repeats this many times (max 500). Arrays ignore it. */
  records?: number | null;
  margin_top?: number | null;
  margin_right?: number | null;
  margin_bottom?: number | null;
  margin_left?: number | null;
  fit_mode?: string | null;
  page_range?: string | null;
  grayscale?: boolean | null;
  template_id?: number | null;
  data?: unknown;
  data_url?: string | null;
  http_method?: string | null;
  test?: boolean | null;
  source?: string | null;
  idempotency_key?: string | null;
}

/** Where one print job's time went, in ms per pipeline stage (0 = not reached). */
export interface StageTimings {
  fetch_ms: number;
  template_ms: number;
  layout_ms: number;
  render_ms: number;
  send_ms: number;
  history_ms: number;
  total_ms: number;
}

export interface PrintResponse {
  success: boolean;
  job_id: string;
  duration_ms: number;
  error: string | null;
  /** Null when the job failed before any stage ran. */
  timings?: StageTimings | null;
  /** Paired provider that rendered the document, if shared rendering was used. */
  rendered_by?: string | null;
  /** Non-fatal warnings: the job went out, but the output may be wrong
   * (a PDF on a raw wire, a GDI-only Windows queue). */
  warnings?: string[];
}

/** One guest invite. The code itself is shown once and never listed. */
export interface PairingInvite {
  id: string;
  expires_at: string;
  /** Remaining redemptions; null means unlimited. */
  uses_left: number | null;
  can_print: boolean;
  created_at: string;
  created_by: string | null;
}

/** A minted invite, including its one-time code. */
export interface NewPairingInvite {
  id: string;
  expires_at: string;
  uses_left: number | null;
  can_print: boolean;
  created_at: string;
  created_by: string | null;
  code: string;
}

/** One print through a paired PC (see `remote_print`). Field names mirror
 * the local print request; `template_id` is this phone's local id, absent
 * when printing a PC-listed template with no local counterpart. */
export interface RemotePrintArgs {
  template_id?: number | null;
  /** Explicit identity from the PC's own listing; skips the local lookup. */
  template_name?: string | null;
  template_server_id?: string | null;
  template_server_revision?: number | null;
  printer_name: string;
  data?: unknown;
  data_url?: string;
  http_method?: string;
  copies?: number;
  records?: number;
  orientation?: string;
  fit_mode?: string;
  page_range?: string;
  grayscale?: boolean;
  /** Page margins in millimetres, one field per side like the local
   * print request. Absent stays absent — the PC keeps the template
   * default for that side. */
  margin_top?: number;
  margin_right?: number;
  margin_bottom?: number;
  margin_left?: number;
  /** Page size in millimetres, one field per axis like the local request. */
  page_width_mm?: number | null;
  page_height_mm?: number | null;
  test?: boolean;
  /** Caller-generated key; retries of one attempt reuse it. */
  idempotency_key?: string;
  /** Which PC by provider id; defaults to the stored choice or the only pair. */
  pair_id?: string;
}

/** Outcome of one print through a paired PC. `code` carries a 409
 * `template_missing`/`template_stale` for the Sync-templates action. */
export interface RemotePrintResult {
  success: boolean;
  status: string;
  pc_job_id: string | null;
  duration_ms: number;
  error: string | null;
  code: string | null;
  pc_name: string;
  /** The PC's non-fatal warnings for the job, forwarded from its reply. */
  warnings?: string[];
}

/** One PC printer, as its `GET /v1/printers` reports it. */
export interface PcPrinterInfo {
  name: string;
  printer_type: string;
  language: string;
}

export interface RemotePrintersResult {
  printers: PcPrinterInfo[];
  /** True when the PC did not answer and this is the last good list. */
  cached: boolean;
}

/** One printable PC template: name plus the sync identity, never a body. */
export interface PcTemplateInfo {
  name: string;
  server_id: string;
  server_revision: number | null;
}

export interface PcTemplatesResult {
  templates: PcTemplateInfo[];
  /** True when the PC did not answer and this is the last good list. */
  cached: boolean;
}

export interface FontRow {
  id: number;
  family: string;
  style: string;
  weight: string;
  file_path: string;
  format: string;
  created_at: string;
  /** The sync identity; every row has one. */
  server_id: string;
  sync_state: string;
  /** Hex SHA-256 of the stored bytes; empty until bytes land. */
  sha256: string;
  size_bytes: number;
  /** Download state: pending | ready | error. */
  state: string;
}

export interface UploadFontReq {
  file_name: string;
  file_data: number[];
  family?: string | null;
}

export interface ProfileRow {
  id: number;
  /** Local linkage, resolved from the server key. Null when this PC
   * has no such printer or template: the row is dormant, not broken. */
  printer_id: number | null;
  template_id: number | null;
  /** The sync identity; every row has one. */
  server_id: string;
  template_server_id: string;
  /** Lowercase printer name: the server key. */
  printer_name: string;
  settings_json: string;
  created_at: string;
  updated_at: string;
}

export interface SyncedDatasetRow {
  id: number;
  /** The sync identity; every row has one. */
  server_id: string;
  name: string;
  data_json: string;
  server_revision: number | null;
  base_revision: number | null;
  sync_state: string;
  created_at: string;
  updated_at: string;
}

export interface SaveDatasetReq {
  id?: number | null;
  name: string;
  data_json: string;
}

export interface DirtyDatasetRow {
  server_id: string;
  name: string;
  data_json: string;
  base_revision: number | null;
}

export interface DirtyProfileRow {
  server_id: string;
  template_id: string;
  printer_name: string;
  settings_json: string;
  base_revision: number | null;
}

export interface DirtySettingRow {
  key: string;
  value: string;
  tombstone: boolean;
}

export interface DirtyFontRow {
  server_id: string;
  name: string;
  base_revision: number | null;
}

export interface FontDownloadReport {
  downloaded: number;
  failed: number;
}

/** Counts from a full local wipe: everything the app owned on this PC. */
export interface ResetReport {
  templates: number;
  template_versions: number;
  print_jobs: number;
  fonts: number;
  datasets: number;
  profiles: number;
  printers: number;
  batches: number;
}

export interface SaveProfileReq {
  printer_id: number;
  template_id: number;
  settings_json: string;
}

/**
 * Whether the browser the renderer needs is installed: Edge on Windows, a
 * Chromium-family browser on Linux. Mirrors `RenderEngineStatus` in
 * src-tauri/src/render/mod.rs.
 */
export interface RenderEngineStatus {
  platform: "windows" | "linux" | "other";
  available: boolean;
  /** The browser that will be used, when one was found. */
  path: string | null;
  /**
   * How it was chosen: `env` (operator override) | `shell` (downloaded
   * headless shell) | `system` (installed browser) | `custom` (user path).
   * `null` when no browser was found.
   */
  source: string | null;
  /** Locations (Windows) or executable names (Linux) that were tried. */
  searched: string[];
  /** Linux: `ID` then `ID_LIKE` from /etc/os-release, lowercase. */
  distro: string[];
  distro_name: string | null;
  /** Linux: running from an AppImage (never bundles a browser). */
  appimage: boolean;
}

/**
 * What the one-click print repair did, one field per step. Mirrors
 * `FixReport` in src-tauri/src/render/fix.rs.
 */
export interface FixReport {
  /** Edge was found in one of the known install locations. */
  edge_found: boolean;
  edge_path: string | null;
  /** At least one msedge.exe process was running when it started. */
  edge_was_running: boolean;
  /** The repair closed the running Edge processes. */
  edge_closed: boolean;
  /**
   * The kill was verified against the process table. When false, at least
   * one msedge.exe survived the repair — the UI must say so, because a new
   * headless launch will hand off to it.
   */
  edge_verified_dead: boolean;
  /** How many taskkill rounds the verification loop used (0 = no kill). */
  edge_kill_rounds: number;
  /** Render profiles removed from the cache dir. */
  profiles_removed: string[];
  /** The persistent-browser connection and failure cooldown were reset. */
  cooldown_reset: boolean;
  /** The test render produced a real PDF. */
  test_render_ok: boolean;
  test_render_error: string | null;
  /**
   * PrintNinja itself is running elevated (administrator). While true,
   * Edge cannot print at all, so the repair cannot succeed — the UI must
   * point at a normal restart instead of implying a broken pipeline.
   */
  elevated: boolean;
}

/**
 * Device-local status of the opt-in headless browser (Chrome for Testing's
 * `chrome-headless-shell`, the Windows fallback when a running Edge session
 * takes headless launches). Mirrors `BrowserShellStatus` in
 * src-tauri/src/render/browser_download.rs.
 */
export interface BrowserShellStatus {
  /** `absent` (never downloaded) | `downloading` | `ready` | `error`. */
  state: "absent" | "downloading" | "ready" | "error";
  version: string;
  /** The installed executable, when ready. */
  path: string | null;
  /** The last failure, when state is `error`. */
  error: string | null;
}

export interface ApiStatus {
  running: boolean;
  address: string;
  /** The phone-facing port. When Wi-Fi access is on it serves TLS for
   *  phones; the PC's own UI talks to `local_port` instead. */
  port: number;
  /** The plain loopback port the PC's own UI talks to. Equals `port`
   *  unless Wi-Fi access is on, where it is `port + 1`. Optional only
   *  because the Rust side defaults it for older serialized statuses. */
  local_port?: number;
  lan_access: boolean;
}

/** One loopback HTTP round-trip from the `api_request` command. */
export interface ApiHttpResponse {
  status: number;
  text: string;
}

/** Render-sharing provider state (see docs/architecture/PHONE_AND_PC_SHARING.md). */
export interface RenderShareStatus {
  enabled: boolean;
  secret_set: boolean;
  port: number;
  lan_access: boolean;
  /** The local API server is up. Sharing only works while it is. */
  running: boolean;
  /** Phones currently paired with this PC. */
  paired_count: number;
}

/** The PC's open pairing window: the code to show, seconds left, and the
 * PC's address for the manual-address fallback. */
export interface PairingState {
  open: boolean;
  /** The 8-character code to show, e.g. `K7QM4XPD`. Empty when no window is open. */
  code: string;
  expires_in: number;
  host: string;
  port: number;
}

/** One row of the PC's "Paired phones" list. `display_name` is the PC
 * user's rename and wins over the phone-reported `name`. */
export interface PairedDevice {
  id: string;
  name: string;
  display_name: string | null;
  platform: string;
  paired_at: string;
  last_seen_at: string;
  can_print: boolean;
  /** Account both devices were signed in to at claim time, if any. */
  account_id: string | null;
  /** `owner` or `guest` (guests pair by invite, need no account). */
  role: string;
  /** Invite expiry for guests (RFC-3339); null never expires. */
  expires_at: string | null;
}

/** One paired render provider (stored as JSON in the `render_pairs` setting).
 *
 * `secret` holds the per-device token minted by the claim (the name is
 * kept so nothing else changes). Newer fields are optional so pairs
 * stored by older versions still load — they fail auth until re-paired.
 */
export interface RenderPair {
  id: string;
  name: string;
  host: string;
  port: number;
  secret: string;
  fingerprint: string;
  /** The PC's stable id: re-pairing it replaces the old entry. */
  provider_id?: string;
  /** The PC's platform. */
  platform?: string;
  /** RFC-3339 timestamp of the claim. */
  paired_at?: string;
  /** This phone's id, as the PC has it. */
  device_id?: string;
  /** True when this claim replaced a differently-identified entry for
   * the same address (reset/reinstalled PC): announce it. */
  replaced_stale?: boolean;
}

/** Provider capability advertisement from `peer_capabilities`. */
export interface PeerCapabilities {
  protocol: number;
  can_render: boolean;
  score: number;
  cores: number;
  platform: string;
  max_concurrent_renders: number;
}

/** Arguments for a one-off peer render (mirrors the Rust struct). */
export interface PeerRenderArgs {
  host: string;
  port: number;
  secret: string;
  html: string;
  paper_w_mm: number;
  paper_h_mm: number;
  orientation: string;
  language: string;
  dpi: number;
  /** 1-bit conversion for command languages; the threshold default when omitted. */
  binarization?: { mode: "threshold" | "dither"; threshold: number };
}

/** One bought render (mirrors the provider's response shape). */
export interface PeerRenderResult {
  bytes_b64: string;
  mime: string;
  render_ms: number;
}

/** `printninja://print?...` parameters, one per deep-link key.
 *  Garbage drops to `null`, the deep-link convention for typed values
 *  (a bad `copies` drops too), so `null` always means "not set — keep
 *  the app default". */
export interface DeeplinkPrint {
  preset: string | null;
  /** Template name (unique in the app), not a row id. */
  template: string | null;
  /** Printer name, as shown in the Print page's picker. */
  printer: string | null;
  url: string | null;
  /** The track the print must run on (WP5): `html` or `scene`, raw
   *  like `orientation` — the print screen is the gate. Null: the
   *  template's own track decides. */
  format: string | null;
  /** The scene job's records as JSON (WP5), raw like `url`: the print
   *  screen parses it when the template is a scene template. */
  data: string | null;
  copies: number | null;
  orientation: string | null;
  fit: string | null;
  page_range: string | null;
  grayscale: boolean | null;
  margin_top: number | null;
  margin_right: number | null;
  margin_bottom: number | null;
  margin_left: number | null;
  test: boolean;
  confirm: boolean;
  callback: string | null;
}

/**
 * The wire shape of `parse_deeplink` — serde's externally tagged
 * `DeepLinkAction` enum (src-tauri/src/deeplink.rs), pinned by
 * e2e/tests/deeplink.e2e.ts. Exactly one key is present.
 */
export type DeeplinkResult =
  | { Print: DeeplinkPrint }
  | { Open: string }
  | { Template: string };

// ─────────────────────────────────────────────────────────────────────
// The label track (LABEL_PRINTING_PLAN.md, WP2–WP4). These mirror the
// Rust shapes in src-tauri/src/label_pipeline.rs and
// src-tauri/src/commands/label.rs field for field.
// ─────────────────────────────────────────────────────────────────────

/**
 * One page of the job, rendered the way the job prints — serde's
 * internally tagged `Preview` enum (tag `kind`, snake_case).
 */
export type LabelPreview =
  | {
      /** A scene page as 1-bit dots: packed eight dots per byte, row by
       * row, at the printer's dpi. */
      kind: "bitmap";
      width: number;
      height: number;
      packed: number[];
      width_mm: number;
      height_mm: number;
    }
  | {
      /** A document job as the PDF it will be sent as. */
      kind: "pdf";
      pdf: number[];
    };

/** What a prepared job looks like before it goes to the wire. */
export interface PrepareReport {
  /** "native", "raster", "pdf", "browser" or "document-raster". */
  path: string;
  /** The recorded fallback reason, when the track's preferred path was
   * refused; null when the preferred path held. */
  fallback: string | null;
  /** How many data records the job carries. */
  records: number;
  /** The pages the data expands to. */
  pages: number;
  /** The units delivered to the printer — one label or cut each, copies
   * included. */
  units: number;
  /** The job's size on the wire, in bytes. */
  bytes: number;
  /** The job's pages, in order — one copy's worth, the copies repeat it;
   * null when the prepare skipped rendering. */
  preview: LabelPreview[] | null;
}

/** What happened to a printed job, in words the UI can show. */
export interface JobReport {
  /** "confirmed", "sent_unconfirmed", "partially_printed", "failed" or
   * "wrong_mode_suspected". */
  result: string;
  /** The "N of M" counts, for partial jobs. */
  counts: [number, number] | null;
  /** The plain-word reason, when there is one. */
  reason: string | null;
}

/** The pacing and close delay a profile ships with. */
export interface DeliveryInfo {
  chunk_bytes: number;
  pause_ms: number;
  close_delay_ms: number;
}

/** A profile as the UI's printer list shows it. */
export interface ProfileInfo {
  /** The bundled profile's id — the file stem of its TOML, the value a
   * saved printer row's `label_profile` holds. */
  id: string;
  model: string;
  aliases: string[];
  /** The profile's language, in words: "zpl", "escpos", "pdf", … */
  language: string;
  /** The media kinds the printer takes: "label", "continuous", "page". */
  media: string[];
  dpi: number | null;
  head_width_dots: number | null;
  /** Whether this printer can confirm a job with its own reply. */
  can_confirm: boolean;
  /** The profile's own pacing and close delay, before any override. */
  delivery: DeliveryInfo;
}

/**
 * Which bundled model a saved printer row prints scene jobs with, and
 * whether the user picked it — the UI flags `user_chosen: false` as
 * "auto".
 */
export interface ProfileChoice {
  model: string;
  user_chosen: boolean;
}

/** `label_prepare`'s answer: the report plus the model it prepared against. */
export interface LabelPrepareResponse {
  // PrepareReport, flattened onto the response.
  path: string;
  fallback: string | null;
  records: number;
  pages: number;
  units: number;
  bytes: number;
  preview: LabelPreview[] | null;
  /** The bundled model id the job prepared against. */
  profile: string;
  /** "user" when the row carries a pick, "default" otherwise. */
  profile_source: "user" | "default";
}

/** `label_print`'s answer: the job row it opened and how it ended. */
export interface LabelPrintResponse {
  job_id: number;
  report: JobReport;
  duration_ms: number;
}

/** `label_save_template`'s argument — the scene as the designer serializes it. */
export interface LabelSaveTemplateReq {
  name: string;
  /** The scene template's JSON, as serialized by the designer. */
  scene: string;
  /** The row's local id when re-saving an existing scene template;
   * omitted for a new template. */
  id?: number | null;
}

/** `label_preview`'s argument — the scene straight from the designer. */
export interface LabelPreviewReq {
  /** The scene template's JSON, as serialized by the designer. */
  scene: string;
  /** The saved printer's name. */
  printer: string;
  /** The preview's data records, as a JSON string. */
  records: string;
  /** Sets to preview; omitted means one. */
  copies?: number | null;
}

/** One encoded symbol, the way the designer's canvas draws it. */
export interface SymbolEncoding {
  /** Quiet-zone modules on every side, at the symbol's own scale. */
  quiet: number;
  /** 1 dark, 0 light; a 2-D matrix is `side × rows`, read row-major. */
  modules: number[];
  /** The matrix's column count; absent for linear barcodes. */
  side?: number;
  /** The matrix's row count; absent for linear barcodes. */
  rows?: number;
  /** Module height / width; 4 for PDF417, 1 otherwise. */
  aspect?: number;
}

/** The argument of `label_prepare` and `label_print`. */
export interface LabelJobReq {
  template_id: number;
  /** The saved printer's name. */
  printer: string;
  /** The job's data records, as a JSON string. */
  records: string;
  /** Sets to print; omitted means one. */
  copies?: number | null;
  /** Test print: use the supplied records, never the data URL. */
  test?: boolean | null;
  /** Fetch records server-side, with the same limits as `print_html`. */
  data_url?: string | null;
  http_method?: string | null;
  /** Inline records (a deep link's `data`), already parsed into JSON. */
  data?: unknown;
  /** Rotation for the sheet: portrait | landscape | reverse-portrait | reverse-landscape. */
  orientation?: string | null;
  /** Accepted for parity with document jobs (no effect on a label). */
  fit_mode?: string | null;
  grayscale?: boolean | null;
  /** Extra space inside the sheet, in millimetres. Forces raster output. */
  margin_top?: number | null;
  margin_right?: number | null;
  margin_bottom?: number | null;
  margin_left?: number | null;
}
