import { getSetting, seedJobs, seedPrinters, setSetting } from "./store.js";
import { createFakeCache, type SyncChangeIn } from "./cache.js";
import * as label from "./label.js";

// Stand-in values for {{placeholders}} when the opt-in rendered preview mode
// ("fake-agent:render-html") has no record data, so gallery shots look like
// a filled-in label instead of "[name]".
const SAMPLE_PREVIEW_VALUES: Record<string, string> = {
  name: "Aiko Tanaka",
  address: "1-2-3 Shibuya, Tokyo 150-0002",
  sku: "SKU-10482",
  price: "¥1,280",
  total: "¥3,450",
  item: "Green tea 500 ml",
};

// In-memory implementation of the IPC commands. Phase 1 implements the
// commands the sign-in and shell screens need; every other command the
// Rust backend offers is registered as an acknowledged stub (warn and
// null) so the agent contract test pins the full surface and drift is
// visible. Real behavior lands here with the screen that calls it,
// never ahead of it — the F-series specs prove each phase's behavior.
//
// The sync cache is the exception: one module holds the whole behavior
// so the shared cache_cases.json runs identically here and in Rust.

/**
 * Mirrors parse_deep_link in src-tauri/src/deeplink.rs: same actions,
 * same defaults (confirm unless 0/false, test only on 1/true, copies
 * parsed or dropped), same unknown-action error. The new print options
 * follow the same drop-on-garbage convention: grayscale only on
 * 1/true or 0/false, margins through the shared 0..=300 mm rulebook
 * (anything else, like a garbage copies, drops to null). Serde's
 * externally tagged enum shape is reproduced ({ Print: {...} } etc.)
 * so specs assert the exact wire the app would get.
 */
function parseDeepLink(url: string): unknown {
  const rest = url.startsWith("printninja://")
    ? url.slice("printninja://".length)
    : url;
  const queryIndex = rest.indexOf("?");
  const path = queryIndex === -1 ? rest : rest.slice(0, queryIndex);
  const query = queryIndex === -1 ? "" : rest.slice(queryIndex + 1);
  const params = new Map<string, string>();
  for (const pair of query.split("&")) {
    const equals = pair.indexOf("=");
    if (equals !== -1) {
      params.set(
        decodeQueryComponent(pair.slice(0, equals)),
        decodeQueryComponent(pair.slice(equals + 1)),
      );
    }
  }
  if (path === "print") {
    // Rust parses copies as u32: digits only, in range, else dropped.
    const copiesRaw = params.get("copies");
    const copiesNum =
      copiesRaw !== undefined && /^\d+$/.test(copiesRaw)
        ? Number.parseInt(copiesRaw, 10)
        : NaN;
    const testFlag = params.get("test");
    const confirmFlag = params.get("confirm");
    // Rust's f64 parse accepts NaN/inf, so like Rust this runs the
    // value through the shared margin rulebook (finite, 0..=300) after
    // a grammar check that accepts only what Rust's f64 parser would.
    const grayRaw = params.get("grayscale");
    const grayscale =
      grayRaw === "1" || grayRaw === "true"
        ? true
        : grayRaw === "0" || grayRaw === "false"
          ? false
          : null;
    return {
      Print: {
        preset: params.get("preset") ?? null,
        template: params.get("template") ?? null,
        printer: params.get("printer") ?? null,
        url: params.get("url") ?? null,
        // WP5: raw passthroughs like `url` — the print screen is the gate.
        format: params.get("format") ?? null,
        data: params.get("data") ?? null,
        copies:
          Number.isInteger(copiesNum) && copiesNum <= 4294967295
            ? copiesNum
            : null,
        orientation: params.get("orientation") ?? null,
        fit: params.get("fit") ?? null,
        page_range: params.get("page_range") ?? null,
        grayscale,
        margin_top: parseMargin(params.get("margin_top")),
        margin_right: parseMargin(params.get("margin_right")),
        margin_bottom: parseMargin(params.get("margin_bottom")),
        margin_left: parseMargin(params.get("margin_left")),
        test: testFlag === "1" || testFlag === "true",
        confirm: !(confirmFlag === "0" || confirmFlag === "false"),
        callback: params.get("callback") ?? null,
      },
    };
  }
  if (path.startsWith("open/")) {
    return { Open: path.slice("open/".length) };
  }
  if (path.startsWith("template/")) {
    return { Template: path.slice("template/".length) };
  }
  throw new Error(`Unknown deep link action: ${path}`);
}

function decodeQueryComponent(s: string): string {
  try {
    return decodeURIComponent(s.replace(/\+/g, " "));
  } catch {
    return s.replace(/\+/g, " ");
  }
}

/**
 * Mirrors parse_margin in src-tauri/src/deeplink.rs: the value must
 * match Rust's f64 grammar (so "NaN"/"inf"/" 5" never reach Number,
 * which would parse some of them) and then pass the shared margin
 * rulebook — finite, 0..=300 mm — else null, like a garbage copies.
 */
function parseMargin(raw: string | undefined): number | null {
  if (
    raw === undefined ||
    !/^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(raw)
  ) {
    return null;
  }
  const n = Number(raw);
  return Number.isFinite(n) && n >= 0 && n <= 300 ? n : null;
}

const PAIRING_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/** Mirrors normalize/valid_format in src-tauri/src/api/pair_code.rs. */
function normalizePairingCode(raw: string): string {
  return raw.toUpperCase().replace(/\s/g, "");
}

function validPairingCode(code: string): boolean {
  return (
    code.length === 8 &&
    code.split("").every((c) => PAIRING_ALPHABET.includes(c))
  );
}

type Handler = (args: Record<string, unknown>) => unknown;

// One cache per browser context (module scope = the injected page).
const cache = createFakeCache();

// Printers are snapshotted at bundle evaluation, when the one-shot
// seed is still present (index.ts consumes it after every module has
// evaluated). Unit tests that seed after importing get nothing from
// the snapshot, so enumerate also merges a live read — empty in the
// browser, since the key is already consumed there.
const seededPrinters = seedPrinters();
function allSeededPrinters(): Array<Record<string, unknown>> {
  const live = seedPrinters().filter(
    (p) => !seededPrinters.some((s) => s["name"] === p["name"]),
  );
  return [...seededPrinters, ...live];
}

// Jobs use the same snapshot + live-merge pattern: unit tests seed after
// import and expect list_jobs to pick the jobs up.
const seededJobs = seedJobs();
function allSeededJobs(): Array<Record<string, unknown>> {
  const live = seedJobs().filter(
    (j) => !seededJobs.some((s) => s["id"] === j["id"]),
  );
  return [...seededJobs, ...live];
}

const implemented: Record<string, Handler> = {
  get_setting: (args) => getSetting(String(args.key ?? "")),
  set_setting: (args) => {
    const value = args.value;
    const key = String(args.key ?? "");
    setSetting(key, typeof value === "string" ? value : null);
    // Mirror Rust: account keys go dirty (or tombstoned when reset);
    // device keys never leave the PC.
    cache.library.markSettingDirty(key, typeof value === "string" ? value : "");
    return null;
  },
  reset_database: () => {
    return cache.resetDatabase();
  },
  ping: () => null,
  // Backend log tail for the Diagnostics viewer/download. The real agent
  // reads the size-rotated file; here a canned two-liner proves the
  // plumbing without touching the disk.
  read_app_logs: () =>
    "2026-01-01T00:00:00Z  INFO printninja_lib: fake agent log line one\n2026-01-01T00:00:00Z  INFO printninja_lib: fake agent log line two\n",
  // Webview errors forwarded to the backend log. The real agent writes
  // them to the log file; the fake has no log to write, so it accepts
  // and drops them.
  log_frontend_error: () => null,
  // Phone side of pairing: the 8-character code flow. The fake agent
  // accepts the well-known e2e code and mints a canned pair; anything
  // else is a wrong code. The subnet probe is Rust-only.
  pair_with_code: (args) => {
    const code = normalizePairingCode(String(args["code"] ?? ""));
    if (!validPairingCode(code)) {
      throw new Error("Enter the 8-character code shown on the PC.");
    }
    if (code !== "K7QM4XPD") {
      throw new Error("Wrong code (4 tries left). Check the PC and try again.");
    }
    return {
      id: "e2e-provider",
      name: "Studio PC",
      host: "192.168.1.9",
      port: 17717,
      secret: "e2e-token",
      fingerprint: "",
      provider_id: "e2e-provider",
      platform: "linux",
      paired_at: new Date().toISOString(),
      device_id: "e2e-phone",
    };
  },
  start_pairing: () => ({
    open: true,
    code: "K7QM4XPD",
    expires_in: 30,
    host: "192.168.1.9",
    port: 17717,
  }),
  cancel_pairing: () => null,
  get_pairing_state: () => ({
    open: false,
    code: "",
    expires_in: 0,
    host: "192.168.1.9",
    port: 17717,
  }),
  list_paired_devices: () => [],
  revoke_paired_device: () => null,
  clear_paired_devices: () => 0,
  rename_paired_device: (args) => ({
    id: String(args["id"] ?? ""),
    name: "Phone",
    display_name: String(args["name"] ?? ""),
    platform: "android",
    paired_at: new Date().toISOString(),
    last_seen_at: new Date().toISOString(),
    can_print: true,
    account_id: "user-1",
    role: "owner",
    expires_at: null,
  }),
  set_paired_can_print: (args) => ({
    id: String(args["id"] ?? ""),
    name: "Phone",
    display_name: null,
    platform: "android",
    paired_at: new Date().toISOString(),
    last_seen_at: new Date().toISOString(),
    can_print: Boolean(args["can_print"] ?? true),
    account_id: "user-1",
    role: "owner",
    expires_at: null,
  }),
  // Print via PC: the dialog round-trips in the browser against this
  // canned PC. The real POST/poll/history path is covered in Rust
  // (remote_print round-trips against a live loopback PC).
  remote_printers: () => ({
    printers: [{ name: "PC Printer", printer_type: "ipp", language: "pdf" }],
    cached: false,
  }),
  pc_templates: () => ({
    templates: [
      { name: "PC Receipt", server_id: "srv-pc-1", server_revision: 3 },
    ],
    cached: false,
  }),
  remote_print: () => ({
    success: true,
    status: "success",
    pc_job_id: "7",
    duration_ms: 12,
    error: null,
    code: null,
    pc_name: "Studio PC",
  }),
  create_pairing_invite: () => ({
    id: "inv-1",
    expires_at: new Date(Date.now() + 86400000).toISOString(),
    uses_left: null,
    can_print: true,
    created_at: new Date().toISOString(),
    created_by: "user-1",
    code: "12345678",
  }),
  list_pairing_invites: () => [],
  revoke_pairing_invite: () => null,
  // Canned provider for the Devices UI "test" button: proves the pairing
  // form round-trips in the browser. Real capability/render behavior is
  // covered by the Rust suites (api_routes.rs, peer_consume.rs).
  peer_capabilities: () => ({
    protocol: 1,
    can_render: true,
    score: 800,
    cores: 8,
    platform: "linux",
    max_concurrent_renders: 2,
  }),
  enumerate_system_printers: () =>
    allSeededPrinters().map((p, i) => ({
      id: `printer-${i + 1}`,
      name: String(p["name"] ?? `E2E Printer ${i + 1}`),
      address: String(p["address"] ?? "usb:e2e"),
      printer_type: String(p["printer_type"] ?? "label"),
      language: String(p["language"] ?? "zpl"),
      status: "idle",
    })),
  // Bonded Bluetooth is an Android-only surface; the e2e browser has
  // none, so the honest answer is an empty list.
  list_bluetooth_devices: () => [],
  // The probe is graceful by contract: the fake has no printer to ask,
  // so it answers the "unknown" the form must render without an error.
  probe_printer_capabilities: () => ({
    detected: false,
    suggested_language: null,
    make_and_model: null,
    printer_info: null,
    document_formats: [],
  }),
  // Mirrors the non-Android branch of the Rust command, which refuses
  // rather than opening anything (Bluetooth settings are Android-only).
  open_bluetooth_settings: () => {
    throw new Error("Bluetooth settings only exist on Android");
  },
  // Android local network permission (plugin:android-print). Specs that fake
  // an Android user agent run against a loopback service, which the app
  // treats as local-network traffic. An unhandled command answers null and
  // the app reads that as "not granted", which turns the share badge
  // offline and makes pairing open the permission dialog instead of
  // pairing. The e2e browser has no system prompt, so the honest answer is
  // "already granted".
  "plugin:android-print|local_network_permission_state": () => ({
    granted: true,
    canAskAgain: false,
  }),
  "plugin:android-print|request_local_network_permission": () => ({
    granted: true,
    openedSettings: false,
  }),
  "plugin:android-print|open_local_network_settings": () => null,
  cache_apply_changes: (args) =>
    cache.applyChanges(
      (args["changes"] as SyncChangeIn[] | undefined) ?? [],
      String(args["new_cursor"] ?? ""),
    ),
  cache_get_sync_state: () => cache.getSyncState(),
  cache_list_dirty: () => cache.listDirty(),
  cache_mark_pushed: (args) => {
    cache.markPushed(
      String(args["server_id"] ?? ""),
      Number(args["revision"] ?? 0),
    );
    return null;
  },
  cache_mark_conflicted: (args) => {
    cache.markConflicted(String(args["server_id"] ?? ""));
    return null;
  },
  cache_resolve_conflict: (args) => {
    const resolution = args["resolution"];
    if (resolution !== "theirs" && resolution !== "mine") {
      throw new Error(`unknown resolution: ${String(resolution)}`);
    }
    cache.resolveConflict(
      String(args["server_id"] ?? ""),
      resolution,
      args["server_copy"] as Record<string, unknown> | undefined,
      args["rebase_to"] === undefined ? undefined : Number(args["rebase_to"]),
    );
    return null;
  },
  cache_queue_use: (args) => {
    return cache.queueUse(
      String(args["server_id"] ?? ""),
      Number(args["delta"] ?? 0),
    );
  },
  cache_list_queued_uses: () => cache.listQueuedUses(),
  cache_clear_account: () => cache.clearAccount(),
  cache_list_tombstoned: () => cache.listTombstoned(),
  cache_list_synced: () => cache.listSynced(),
  cache_forget_template: (args) => {
    return cache.forgetTemplate(String(args["server_id"] ?? ""));
  },
  cache_list_conflicted: () => cache.listConflicted(),
  // Template reads/writes over the same cache rows (dirty-write rules
  // mirror the Rust commands; tombstones stay hidden from lists).
  list_templates: () => cache.listTemplates(),
  get_template: (args) => cache.getTemplate(Number(args["id"] ?? 0)),
  set_publish_info: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    cache.setPublishInfo(
      Number(req["id"] ?? 0),
      String(req["remote_id"] ?? ""),
      (req["published_at"] as string | null) ?? null,
    );
    return cache.getTemplate(Number(req["id"] ?? 0));
  },
  create_template: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    const row = cache.createTemplate(req);
    return cache.listTemplates().find((t) => t["id"] === row.id);
  },
  update_template_meta: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    cache.updateTemplateMeta(Number(req["id"] ?? 0), req);
    return cache
      .listTemplates()
      .find((t) => t["id"] === Number(req["id"] ?? 0));
  },
  update_readme: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    cache.updateReadme(Number(req["id"] ?? 0), String(req["readme"] ?? ""));
    return cache
      .listTemplates()
      .find((t) => t["id"] === Number(req["id"] ?? 0));
  },
  list_versions: (args) => cache.listVersions(Number(args["template_id"] ?? 0)),
  list_latest_versions: (args) =>
    cache.listLatestVersions(
      Array.isArray(args["template_ids"])
        ? (args["template_ids"] as unknown[]).map(Number)
        : [],
    ),
  create_version: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    return cache.createVersion(Number(req["template_id"] ?? 0), req);
  },
  set_version_compiled: (args) =>
    cache.setVersionCompiled(
      Number(args["id"] ?? 0),
      String(args["compiled_css"] ?? ""),
      String(args["compiled_key"] ?? ""),
    ),
  delete_template: (args) => {
    cache.deleteTemplate(Number(args["id"] ?? 0));
    return null;
  },
  update_template_origin: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    cache.updateTemplateOrigin(Number(req["id"] ?? 0), req);
    return cache
      .listTemplates()
      .find((t) => t["id"] === Number(req["id"] ?? 0));
  },
  // Template preview: the e2e browser has no Rust print engine, so this
  // returns one document per record showing the template source, escaped
  // and clipped to one page. Specs assert the preview surfaces are
  // populated and can see the template's text — never the engine's exact
  // layout, which the Rust integration tests (src-tauri/tests) cover. A
  // null stub here pushes every preview onto the raw-source fallback,
  // whose multi-page iframes break the strict getByTitle("Canvas preview")
  // locators (page 2 is titled "Canvas preview 2", a substring match).
  //
  // Opt-in rendered mode: when localStorage "fake-agent:render-html" is
  // "true" (the screenshot script sets it), each record instead renders to
  // the template's real HTML with {{placeholders}} filled from the record
  // and the template CSS applied, so gallery images show a label rather
  // than source code. Handlebars helpers/blocks are NOT evaluated; this is
  // a visual stand-in, not the engine.
  render_template_preview: (args) => {
    const html = String(args["html"] ?? "");
    const records = Array.isArray(args["records"]) ? args["records"] : [];
    const list = records.length > 0 ? records : [null];
    let renderHtml = false;
    try {
      renderHtml = localStorage.getItem("fake-agent:render-html") === "true";
    } catch {
      // Storage unavailable: keep the source view.
    }
    if (renderHtml) {
      const css =
        String(args["css"] ?? "") + "\n" + String(args["compiled_css"] ?? "");
      return list.map((record) => {
        const data = (record ?? {}) as Record<string, unknown>;
        const body = html.replace(
          /\{\{\{?\s*([\w.]+)\s*\}?\}\}/g,
          (_m, key: string) => {
            const v = data[key] ?? SAMPLE_PREVIEW_VALUES[key];
            return v === undefined || v === null ? `[${key}]` : String(v);
          },
        );
        return (
          '<!DOCTYPE html><html><head><meta charset="UTF-8">' +
          `<style>html,body{margin:0;padding:0;background:#fff}${css}</style>` +
          `</head><body>${body}</body></html>`
        );
      });
    }
    const escaped = html
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
    const doc =
      '<!DOCTYPE html><html><head><meta charset="UTF-8">' +
      "<style>html,body{margin:0;padding:0}</style></head><body>" +
      '<div style="height:80px;overflow:hidden">' +
      `<pre style="white-space:pre-wrap;margin:0">${escaped}</pre>` +
      "</div></body></html>";
    return list.map(() => doc);
  },
  // Printers are device-local rows (never synced); profiles resolve
  // them by current name, so renames and deletes leave dormancy.
  list_printers: () => cache.library.listPrinters(),
  // The e2e browser has no print engine to be missing.
  get_render_engine_status: () => ({
    platform: "other",
    available: true,
    path: null,
    source: null,
    searched: [],
    distro: [],
    distro_name: null,
    appimage: false,
  }),
  add_printer: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    return cache.library.addPrinter({
      name: String(req["name"] ?? "Printer"),
      printer_type:
        req["printer_type"] === undefined
          ? undefined
          : String(req["printer_type"]),
      address:
        req["address"] === undefined ? undefined : String(req["address"]),
      language:
        req["language"] === undefined ? undefined : String(req["language"]),
      paper_width_mm:
        req["paper_width_mm"] == null
          ? undefined
          : Number(req["paper_width_mm"]),
    });
  },
  update_printer: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    return cache.library.updatePrinter(Number(args["id"] ?? NaN), {
      name: String(req["name"] ?? ""),
      printer_type: String(req["printer_type"] ?? ""),
      address: String(req["address"] ?? ""),
      language: String(req["language"] ?? ""),
      // The Rust UPDATE always writes the column (null clears it).
      paper_width_mm:
        req["paper_width_mm"] == null ? null : Number(req["paper_width_mm"]),
    });
  },
  delete_printer: (args) => {
    cache.library.deletePrinter(Number(args["id"] ?? 0));
    return null;
  },
  get_printer: (args) => {
    const row = cache.library
      .listPrinters()
      .find((p) => p.id === Number(args["id"] ?? 0));
    if (!row) throw new Error(`Printer ${String(args["id"])} not found`);
    return row;
  },
  // Sample datasets: the Designer's panel persists through these.
  list_datasets: () =>
    cache.library
      .listDatasets()
      .map((r) => ({ ...r, created_at: r.updated_at })),
  save_dataset: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    const row = cache.library.saveDataset({
      id:
        req["id"] === undefined || req["id"] === null
          ? null
          : Number(req["id"]),
      name: String(req["name"] ?? ""),
      data_json: String(req["data_json"] ?? "{}"),
    });
    return { ...row, created_at: row.updated_at };
  },
  delete_dataset: (args) => {
    cache.library.deleteDataset(Number(args["id"] ?? 0));
    return null;
  },
  cache_list_dirty_datasets: () => cache.library.listDirtyDatasets(),
  cache_mark_dataset_pushed: (args) => {
    cache.library.markDatasetPushed(
      String(args["server_id"] ?? ""),
      Number(args["revision"] ?? 0),
    );
    return null;
  },
  cache_list_tombstoned_datasets: () => cache.library.listTombstonedDatasets(),
  cache_list_synced_datasets: () => cache.library.listSyncedDatasets(),
  cache_forget_dataset: (args) =>
    cache.library.forgetDataset(String(args["server_id"] ?? "")),
  // Printer profiles, keyed by template and printer name on the wire.
  list_profiles: (args) =>
    cache.library
      .listProfiles({
        printer_id:
          args["printer_id"] === undefined || args["printer_id"] === null
            ? null
            : Number(args["printer_id"]),
        template_id:
          args["template_id"] === undefined || args["template_id"] === null
            ? null
            : Number(args["template_id"]),
      })
      .map((r) => ({ ...r, created_at: r.updated_at })),
  save_profile: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    const row = cache.library.saveProfile({
      printer_id: Number(req["printer_id"] ?? 0),
      template_id: Number(req["template_id"] ?? 0),
      settings_json: String(req["settings_json"] ?? "{}"),
    });
    return { ...row, created_at: row.updated_at };
  },
  delete_profile: (args) => {
    cache.library.deleteProfile(Number(args["id"] ?? 0));
    return null;
  },
  cache_list_dirty_profiles: () => cache.library.listDirtyProfiles(),
  cache_mark_profile_pushed: (args) => {
    cache.library.markProfilePushed(
      String(args["server_id"] ?? ""),
      Number(args["revision"] ?? 0),
    );
    return null;
  },
  cache_list_tombstoned_profiles: () => cache.library.listTombstonedProfiles(),
  cache_list_synced_profiles: () => cache.library.listSyncedProfiles(),
  cache_forget_profile: (args) =>
    cache.library.forgetProfile(String(args["server_id"] ?? "")),
  // No mDNS in e2e by default; a spec opts in with the
  // `fake_discovered_printers` setting (a JSON array of discovered rows)
  // to drive the "add from discovered" UI.
  discover_network_printers: () => {
    const override = getSetting("fake_discovered_printers");
    if (!override) return [];
    try {
      return JSON.parse(override) as Array<{
        id: string;
        name: string;
        address: string;
        printer_type?: string;
      }>;
    } catch {
      return [];
    }
  },
  discover_network_printers_mdns: () =>
    implemented.discover_network_printers({}),
  discover_peers_mdns: () => [],
  // Fonts: metadata plus in-memory bytes (test files are tiny).
  list_fonts: () =>
    cache.library.listFonts().map((r) => ({
      id: r.id,
      family: r.family,
      style: "normal",
      weight: "400",
      file_path: "",
      format: r.format,
      created_at: r.updated_at,
      server_id: r.server_id,
      sync_state: r.sync_state,
      sha256: r.sha256,
      size_bytes: r.size_bytes,
      state: r.state,
    })),
  upload_font: (args) =>
    cache.library.uploadFont({
      file_name: String(args["file_name"] ?? ""),
      file_data: (args["file_data"] as number[] | undefined) ?? [],
      family: (args["family"] as string | null | undefined) ?? null,
    }),
  delete_font: (args) => {
    cache.library.deleteFont(Number(args["id"] ?? 0));
    return null;
  },
  cache_list_dirty_fonts: () => cache.library.listDirtyFonts(),
  cache_mark_font_pushed: (args) => {
    cache.library.markFontPushed(
      String(args["server_id"] ?? ""),
      Number(args["revision"] ?? 0),
    );
    return null;
  },
  cache_list_tombstoned_fonts: () => cache.library.listTombstonedFonts(),
  cache_list_synced_fonts: () => cache.library.listSyncedFonts(),
  cache_forget_font: (args) =>
    cache.library.forgetFont(String(args["server_id"] ?? "")),
  cache_read_font_file: (args) =>
    cache.library.readFontFile(String(args["server_id"] ?? "")),
  cache_download_pending_fonts: () => cache.library.downloadPendingFonts(),
  // Account preferences: the allow-list syncs, device keys never do.
  cache_list_dirty_settings: () => cache.library.listDirtySettings(),
  cache_mark_setting_pushed: (args) => {
    cache.library.markSettingPushed(String(args["key"] ?? ""));
    return null;
  },
  cache_list_tombstoned_settings: () => cache.library.listTombstonedSettings(),
  cache_list_synced_settings: () => cache.library.listSyncedSettings(),
  cache_forget_setting: (args) =>
    cache.library.forgetSetting(String(args["key"] ?? "")),
  // Print history, seed-driven (History page, README screenshots). An
  // unknown id returns null rather than an error: History renders it as
  // "no job", and no spec relies on the Rust NotFound here.
  list_jobs: () => allSeededJobs(),
  get_job: (args) =>
    allSeededJobs().find((j) => j["id"] === Number(args["id"])) ?? null,
  // Group the selection into one batch (History, item 18). The e2e
  // browser has no worker, so the fake mirrors the Rust command's
  // validation and dedupe and returns the batch row — without queueing
  // clones.
  create_batch: (args) => {
    const ids: number[] = Array.isArray(args["job_ids"])
      ? (args["job_ids"] as unknown[]).map(Number)
      : [];
    if (ids.length === 0) {
      throw new Error("A batch needs at least one job");
    }
    const unique = [...new Set(ids)];
    for (const id of unique) {
      if (!allSeededJobs().some((j) => j["id"] === id)) {
        throw new Error(`Job ${id} not found`);
      }
    }
    const first = allSeededJobs().find((j) => j["id"] === unique[0]);
    return {
      id: 9000 + unique.length,
      template_id: first?.["template_id"] ?? null,
      printer_id: first?.["printer_id"] ?? null,
      total: unique.length,
      done: 0,
      failed: 0,
      mode: "per_record",
      status: "queued",
      created_at: new Date().toISOString(),
    };
  },
  // Raw console (developer tools): the e2e browser has no printer, so the
  // fake reports the payload's size as sent and echoes the requested
  // options back as applied — the page's result line renders, which is
  // all e2e needs of this command.
  send_raw_bytes: (args) => {
    const bin =
      typeof args["data_base64"] === "string" ? atob(args["data_base64"]) : "";
    const options =
      typeof args["options"] === "object" && args["options"] !== null
        ? (args["options"] as Record<string, unknown>)
        : {};
    const pick = (key: string) =>
      typeof options[key] === "number" ? (options[key] as number) : undefined;
    return {
      ok: true,
      bytesSent: bin.length,
      timingsMs: { open: 1, write: 1, close: 0 },
      effectiveOptions: {
        chunkBytes: pick("chunkBytes"),
        chunkPauseMs: pick("chunkPauseMs"),
        settleMs: pick("settleMs"),
      },
    };
  },
  // Label track (WP2–WP4): scene templates save, prepare and print
  // through the label pipeline in Rust; the fake mirrors the wire
  // shapes, the resolution order and the error strings (label.ts).
  label_list_profiles: () => label.listProfiles(),
  label_set_printer_profile: (args) =>
    cache.library.setPrinterLabelProfile(
      Number(args["printer_id"]),
      args["profile_id"] == null ? null : String(args["profile_id"]),
    ),
  label_save_template: (args) => {
    const req = (args["req"] ?? args) as Record<string, unknown>;
    const payload = {
      name: String(req["name"] ?? ""),
      scene: String(req["scene"] ?? ""),
    };
    if (req["id"] == null) {
      return label.saveSceneTemplate(cache, payload);
    }
    return label.updateSceneTemplate(cache, Number(req["id"]), payload);
  },
  label_preview: (args) =>
    label.prepareScene(cache, (args["req"] ?? args) as Record<string, unknown>),
  label_prepare: (args) =>
    label.prepareJob(cache, (args["req"] ?? args) as Record<string, unknown>),
  label_print: (args) =>
    label.printJob(cache, (args["req"] ?? args) as Record<string, unknown>),
  label_encode_symbol: (args) =>
    label.encodeSymbol(String(args["kind"] ?? ""), String(args["value"] ?? "")),
};

/** Every Rust command without real behavior yet (src-tauri/src/lib.rs).
 * Keep this list in sync with generate_handler! — the contract test
 * fails when a Rust command is neither implemented nor acknowledged. */
const acknowledgedStubs: string[] = [
  "test_printer",
  "clear_publish_info",
  "reprint_job",
  "retry_job",
  "delete_job",
  "get_trusted_sources",
  "set_trusted_sources",
  "print_html",
  "spike_test_print",
  "delete_version",
  "restore_version",
  "diff_versions",
  "start_api_server",
  "stop_api_server",
  "get_api_status",
  // Loopback HTTP client: no local API server stands behind the fake
  // agent, so the explorer's calls have nothing to reach in the browser.
  "api_request",
  // Render-sharing provider (the PC half of Settings → Devices): the
  // pairing window and device registry live in Rust, so the browser only
  // acknowledges the sharing toggle and the contract test pins the rest.
  // One-click PC print repair (Settings → Diagnostics): the pipeline is
  // Windows-only and lives in Rust (render::fix); the fake engine reports
  // platform "other", so the button never appears in the browser.
  "fix_pc_print",
  // Opt-in headless browser (Windows): the download and state machine
  // live in Rust (render::browser_download); the fake engine reports
  // platform "other", so the shell UI never appears in the browser.
  "browser_shell_status",
  "browser_shell_download",
  "browser_shell_remove",
  "browser_shell_cancel",
  "get_render_status",
  "set_render_sharing",
  // Render-sharing consumer: the Devices UI "test" button works in e2e
  // against this canned provider; the pipeline path is covered in Rust.
  "peer_render_request",
  "refresh_background",
  // TSPL print tuning (darkness, speed, media type) is stored on the printer
  // row by Rust and read back by the print pipeline; no browser code calls
  // it yet, so the fake agent only acknowledges it for the contract test.
  "set_printer_tspl_tuning",
  // ESC/POS raster band height is stored on the printer row by Rust and
  // read back by the print pipeline; the e2e browser never prints through
  // it, so the fake agent only acknowledges it for the contract test.
  "set_printer_escpos_tuning",
  // Driverless Bluetooth pacing (B4) is stored on the printer row by Rust
  // and read back by the Android print path; the e2e browser never sends a
  // Bluetooth job, so the fake agent only acknowledges it.
  "set_printer_bluetooth_delivery",
  // 1-bit conversion (threshold or dither) is stored under the `binarization`
  // key of the row's settings JSON by Rust. The printer form calls it after
  // every save, but the fake library keeps no per-row settings JSON, so the
  // fake agent only acknowledges it.
  "set_printer_binarization",
  // mDNS discovery is implemented above
];

const commands: Record<string, Handler> = {
  ...implemented,
  parse_deeplink: (args) => parseDeepLink(String(args["url"] ?? "")),
};
for (const name of acknowledgedStubs) {
  commands[name] = () => {
    console.warn(`[fake-agent] ${name} has no behavior yet (Phase 1 stub)`);
    return null;
  };
}

export function commandNames(): string[] {
  return Object.keys(commands);
}

export function handleCommand(cmd: string, args: unknown): unknown {
  const handler = commands[cmd];
  if (!handler) {
    console.warn("[fake-agent] unhandled command", cmd, args);
    return null;
  }
  const record =
    typeof args === "object" && args !== null
      ? (args as Record<string, unknown>)
      : {};
  return handler(record);
}
