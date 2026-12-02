use axum::{
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::db::DbState;
use crate::error::AppError;

/// Everything a route handler needs.
///
/// The queue and the app handle are here, not just the DB, because
/// `POST /v1/print` used to insert a row with `status = 'queued'`, return
/// `202 Accepted`, and never print anything at all. Now it runs the same
/// pipeline as the desktop UI — including the per-printer queue permit — so
/// an API caller and a UI user cannot interleave bytes on one thermal head.
#[derive(Clone)]
pub struct ApiState {
    pub db: DbState,
    pub queue: std::sync::Arc<crate::queue::PrintQueue>,
    /// Where the PDF renderer writes intermediate files. A plain path, not an
    /// `AppHandle`, so the router can be built in tests without standing up a
    /// Tauri app.
    pub cache_dir: std::path::PathBuf,
    /// The open pairing-code window, if any. In memory only — never in the
    /// DB or logs (docs/architecture/PHONE_AND_PC_SHARING.md#pairing).
    pub window: std::sync::Arc<std::sync::Mutex<Option<crate::api::pair_code::PairingWindow>>>,
    /// The PC's self-signed cert (PEM) served by `GET /v1/cert` for the
    /// phone's TLS bootstrap, when a LAN-facing TLS listener is up.
    /// `None` means Wi-Fi access is off (no TLS listener, no cert).
    pub cert_pem: Option<String>,
}

impl ApiState {
    /// Fresh state with no open pairing window (tests, ephemeral servers).
    pub fn without_window(
        db: DbState,
        queue: std::sync::Arc<crate::queue::PrintQueue>,
        cache_dir: std::path::PathBuf,
    ) -> Self {
        ApiState {
            db,
            queue,
            cache_dir,
            window: std::sync::Arc::new(std::sync::Mutex::new(None)),
            cert_pem: None,
        }
    }
}

/// Build a router bound to the app's database state.
///
/// NOTE: `/v1/jobs/{id}` is registered ONCE with `get(..).delete(..)`.
/// Registering the same path twice makes axum shadow the first method,
/// silently dropping GET or DELETE.
///
/// The origins allowed to read responses from a browser are the share
/// service's demo page and nothing else: `browser_origin` (the service URL
/// the launcher read at start), the *current* `share_service_url` setting
/// and the `api_demo_origin` setting (the address the app's "Open demo
/// page" button last opened, which also covers a build-time default
/// address that was never saved as `share_service_url`). The two settings
/// are read on every request, so a changed address works without
/// restarting the server. Every other origin stays CORS-free — the app's
/// own UI reaches this server through the Rust `api_request` proxy
/// (loopback allow-list) and paired phones call from native code, so no
/// other legitimate caller needs CORS, and a wildcard would let any web
/// page on the LAN probe the API (ARCHITECTURE §9). `lan_access` still
/// decides the bind address in the launcher; it does not change CORS
/// here.
/// The shared response for a replayed idempotency key: report the
/// winner's job instead of printing a second copy.
fn duplicate_job_response(id: i64) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::OK,
        Json(json!({
            "status": "duplicate",
            "message": "idempotency key already used; job not created",
            "job_id": id.to_string()
        })),
    )
}

pub fn router_with_state(
    state: ApiState,
    lan_access: bool,
    browser_origin: Option<String>,
) -> Router {
    let _ = lan_access;
    let fixed_origin = browser_origin.as_deref().and_then(normalize_browser_origin);
    let origin_db = state.db.clone();
    // The predicate filters on the request's Origin (unlike `exact`, which
    // answers every origin with the fixed value), so an origin that is not
    // on the list gets no `Access-Control-Allow-Origin` and the browser
    // blocks it. `allow_private_network` answers Chrome's public-to-loopback
    // preflight for the demo page — without it the browser refuses the
    // connection before CORS.
    let cors = tower_http::cors::CorsLayer::new()
        .allow_methods(tower_http::cors::Any)
        .allow_headers(tower_http::cors::Any)
        .allow_origin(tower_http::cors::AllowOrigin::predicate(
            move |origin, _parts| {
                fixed_origin.as_ref() == Some(origin)
                    || saved_browser_origins(&origin_db)
                        .iter()
                        .any(|saved| saved == origin)
            },
        ))
        .allow_private_network(true);

    // The peer endpoints live on their own sub-router: they need the
    // pairing-secret gate, and the render body can be megabytes, so the
    // default 2MB JSON cap is raised here to `MAX_BODY_BYTES` (validation
    // still answers a JSON 413 above `MAX_HTML_BYTES`). Merged below; the
    // main routes are untouched.
    let peer = Router::new()
        .route("/v1/render", post(crate::api::render_share::peer_render))
        .route(
            "/v1/capabilities",
            get(crate::api::render_share::peer_capabilities),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::api::render_share::require_peer_auth,
        ))
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::api::render_share::MAX_BODY_BYTES,
        ))
        .with_state(state.clone());

    // Pairing introduction: one-time code in, per-device token out. Same
    // outside-CORS placement as `peer` (the phone calls from Rust, not a
    // browser), with a small body cap — a claim is a few hundred bytes.
    let pair = Router::new()
        .route("/v1/pair/hello", get(crate::api::pair_routes::hello))
        .route("/v1/pair/claim", post(crate::api::pair_routes::claim))
        // The phone's TLS bootstrap: fetch the cert before it can trust
        // the connection. Unauthenticated — a certificate is public by
        // definition; the per-device token still gates real requests.
        .route("/v1/cert", get(cert))
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::api::pair_routes::MAX_PAIR_BODY_BYTES,
        ))
        .with_state(state.clone());

    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/printers", get(list_printers))
        .route("/v1/templates", get(list_templates))
        .route("/v1/pc-templates", get(list_pc_templates))
        .route("/v1/print", post(print_job))
        .route("/v1/jobs", get(list_jobs))
        .route("/v1/jobs/{id}", get(get_job).delete(cancel_job))
        .route("/v1/jobs/{id}/retry", post(retry_job))
        .route("/v1/batches", post(create_batch))
        .route("/v1/metrics", get(metrics))
        .route("/v1/metrics/prometheus", get(metrics_prometheus))
        .route("/v1/openapi.json", get(openapi))
        // Paired-only LAN (ARCHITECTURE §9): every route above needs a
        // loopback source or a paired-device token. `route_layer` covers
        // only these routes — the peer/pair routers merged below keep
        // their own gates.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::api::render_share::require_paired_or_local,
        ))
        // Axum's 2 MiB default would chop a legitimate `POST /v1/print`
        // whose `pdf` field carries a ~5 MiB document (~6.7 MiB of
        // base64 plus the JSON envelope). `MAX_PDF_BYTES` still bounds
        // the decoded document in the handler.
        .layer(axum::extract::DefaultBodyLimit::max(
            crate::commands::print::MAX_PRINT_BODY_BYTES,
        ))
        .with_state(state)
        // Per-request spans (method, path, status, latency): the only way
        // to join a slow print across middleware and handler in the logs.
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(cors)
        .merge(peer)
        .merge(pair)
}

/// Settings that name an origin allowed to call this API from a browser:
/// the saved share service address and the demo page address the app
/// last opened. Unset, empty or unparseable values are skipped, so a bad
/// setting never widens the allow-list.
fn saved_browser_origins(db: &crate::db::DbState) -> Vec<axum::http::HeaderValue> {
    let Ok(guard) = db.lock() else {
        return Vec::new();
    };
    let conn = guard.connection();
    ["share_service_url", "api_demo_origin"]
        .into_iter()
        .filter_map(|key| {
            conn.query_row(
                "SELECT value FROM settings WHERE key = ?1",
                rusqlite::params![key],
                |r| r.get::<_, String>(0),
            )
            .ok()
        })
        .filter_map(|raw| normalize_browser_origin(&raw))
        .collect()
}

/// The `Origin` a browser on the share service sends: the configured
/// service URL reduced to scheme+host+port, exactly as the `Origin`
/// header carries it. Unparseable or non-http(s) settings stay out of the
/// allow-list rather than widening it.
fn normalize_browser_origin(raw: &str) -> Option<axum::http::HeaderValue> {
    let url = url::Url::parse(raw.trim()).ok()?;
    if !url.scheme().starts_with("http") {
        return None;
    }
    // scheme://host[:port] exactly as the `Origin` header carries it;
    // `Url::port` is None for the scheme's default, and IPv6 literals
    // need their brackets back.
    let host = url.host_str()?;
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let mut origin = format!("{}://{host}", url.scheme());
    if let Some(port) = url.port() {
        origin.push_str(&format!(":{port}"));
    }
    axum::http::HeaderValue::from_str(&origin).ok()
}

use axum::response::IntoResponse;
use rusqlite::OptionalExtension;

// ── Handlers ────────────────────────────────────────────────────────────────

/// Liveness plus the dependencies a print needs: the database answers
/// and the queue lock is acquirable. A wedged DB (or a poisoned lock)
/// reports degraded instead of a lying "ok".
/// The PC's self-signed certificate, PEM-encoded. Phones fetch it over a
/// permissive connection once per (host, port) and then trust it for the
/// rest of their traffic (see `crate::api::peer_consume` and
/// `api/cert.rs`). 503 when no TLS listener is up (Wi-Fi access off) so
/// the phone knows to look elsewhere rather than trusting nothing.
async fn cert(State(state): State<ApiState>) -> Response {
    match state.cert_pem.clone() {
        Some(pem) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/x-pem-file")],
            pem,
        )
            .into_response(),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "TLS is not in use: Wi-Fi access is off" })),
        )
            .into_response(),
    }
}

async fn health(State(state): State<ApiState>) -> Json<Value> {
    let db_ok = state
        .db
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .connection()
                .query_row("SELECT 1", [], |_| Ok(()))
                .ok()
        })
        .is_some();
    Json(json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "app": "PrintNinja",
        "db": if db_ok { "up" } else { "down" },
    }))
}

async fn list_printers(State(state): State<ApiState>) -> Result<Json<Value>, ApiRejection> {
    let db = state.db;
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let mut stmt = conn
        .prepare("SELECT id, name, type, address, language FROM printers ORDER BY name")
        .map_err(ApiRejection::from)?;

    let printers: Vec<Value> = stmt
        .query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "name": row.get::<_, String>(1)?,
                "type": row.get::<_, String>(2)?,
                "address": row.get::<_, String>(3)?,
                "language": row.get::<_, String>(4)?,
            }))
        })
        .map_err(ApiRejection::from)?
        .filter_map(Result::ok)
        .collect();

    let count = printers.len();
    Ok(Json(json!({ "printers": printers, "count": count })))
}

async fn list_templates(State(state): State<ApiState>) -> Result<Json<Value>, ApiRejection> {
    let db = state.db;
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let mut stmt = conn
        .prepare(
            "SELECT t.id, t.name, t.page_w_mm, t.page_h_mm, t.orientation, t.track
             FROM templates t WHERE t.sync_state <> 'deleted_pending' ORDER BY t.name",
        )
        .map_err(ApiRejection::from)?;

    let templates: Vec<Value> = stmt
        .query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "name": row.get::<_, String>(1)?,
                "page_w_mm": row.get::<_, i64>(2)?,
                "page_h_mm": row.get::<_, i64>(3)?,
                "orientation": row.get::<_, String>(4)?,
                "track": row.get::<_, String>(5)?,
            }))
        })
        .map_err(ApiRejection::from)?
        .filter_map(Result::ok)
        .collect();

    let count = templates.len();
    Ok(Json(json!({ "templates": templates, "count": count })))
}

/// The templates a paired phone may print: synced rows only, names plus
/// the sync identity — never bodies (ARCHITECTURE §9). A phone printing
/// via this PC lists these instead of its own rows, so the version
/// check matches by construction: dirty or local-only rows are refused
/// by the check, so listing them would only produce 409s.
async fn list_pc_templates(State(state): State<ApiState>) -> Result<Json<Value>, ApiRejection> {
    let db = state.db;
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let mut stmt = conn
        .prepare(
            "SELECT t.name, t.server_id, t.server_revision
             FROM templates t
             WHERE t.sync_state = 'synced'
               AND t.server_id IS NOT NULL
               AND t.server_revision IS NOT NULL
             ORDER BY t.name",
        )
        .map_err(ApiRejection::from)?;

    let templates: Vec<Value> = stmt
        .query_map([], |row| {
            Ok(json!({
                "name": row.get::<_, String>(0)?,
                "server_id": row.get::<_, String>(1)?,
                "server_revision": row.get::<_, Option<i64>>(2)?,
            }))
        })
        .map_err(ApiRejection::from)?
        .filter_map(Result::ok)
        .collect();

    let count = templates.len();
    Ok(Json(json!({ "templates": templates, "count": count })))
}

#[derive(Deserialize)]
struct PrintJobRequest {
    template: Option<String>,
    /// The template's synced identity (ARCHITECTURE §9): the phone sends
    /// the `server_id` plus the `server_revision` it rendered against, as
    /// well as the name. The PC resolves by `server_id` — never by name
    /// fallback — and refuses a missing or mismatched revision with 409
    /// instead of printing the wrong thing. Absent for legacy callers,
    /// which keep the name lookup.
    template_server_id: Option<String>,
    template_server_revision: Option<i64>,
    /// The track the job must run on (LABEL_PRINTING_PLAN.md, WP5):
    /// `"html"` or `"scene"`. Absent: the template's own track decides.
    /// Present: it must name a known track and match the job's effective
    /// track — unknown versions are refused, never guessed.
    format: Option<String>,
    printer: String,
    /// Existing PDF to print, base64-encoded (the REST API takes no binary
    /// body). Mutually exclusive with `template`/`template_server_id`,
    /// `data` and `data_url`; capped at `MAX_PDF_BYTES` after decoding.
    pdf: Option<String>,
    data: Option<Value>,
    data_url: Option<String>,
    settings: Option<Value>,
    test: Option<bool>,
    /// Refused with 400 in `print_job` — never silently accepted (P12).
    callback_url: Option<String>,
    /// Body-level key, currently unread: the API takes the key from the
    /// `Idempotency-Key` header. Kept for wire compatibility.
    #[allow(dead_code)]
    idempotency_key: Option<String>,
}

/// `settings.copies` as the caller sent it: missing (or a non-number)
/// means 1, matching the pipeline default. Kept beside the handler so the
/// pre-DB limit check and the pipeline agree on where the number comes from.
fn settings_copies(settings: &Value) -> u64 {
    settings.get("copies").and_then(|c| c.as_u64()).unwrap_or(1)
}

/// One margin out of `settings.margins`: absent `margins` or an absent
/// (or `null`) member stays absent, so the layout keeps the template
/// default for that side — the same reading the job-replay path
/// (`load_job_request`) applies to the stored `settings_json`. A
/// non-number member is refused rather than guessed at: the pipeline
/// would have to decide which of "5 mm" and "5.0" the caller meant.
fn margin_setting(settings: &Value, name: &str) -> Result<Option<f64>, ApiRejection> {
    let Some(margins) = settings.get("margins") else {
        return Ok(None);
    };
    if !margins.is_object() {
        return Err(ApiRejection::BadRequestWithCode(
            "`settings.margins` must be an object with `top`, `right`, `bottom` and `left` in millimetres".into(),
            "invalid_margins",
        ));
    }
    let Some(v) = margins.get(name) else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    v.as_f64().map(Some).ok_or_else(|| {
        ApiRejection::BadRequestWithCode(
            format!("`settings.margins.{name}` must be a number of millimetres"),
            "invalid_margins",
        )
    })
}

/// Print-time options for the scene (label) track. Margins come from the
/// same validated `settings.margins` the document track uses, so an API
/// label job lays out like the one the local Print page submits. Fit and
/// grayscale are accepted for parity but do not change 1-bit scene art.
fn scene_print_options(
    settings: &Value,
    margin_top: Option<f64>,
    margin_right: Option<f64>,
    margin_bottom: Option<f64>,
    margin_left: Option<f64>,
) -> crate::label_pipeline::LabelPrintOptions {
    crate::label_pipeline::LabelPrintOptions {
        orientation: settings
            .get("orientation")
            .and_then(|o| o.as_str())
            .map(str::to_string),
        fit_mode: settings
            .get("fit")
            .and_then(|f| f.as_str())
            .map(str::to_string),
        grayscale: settings.get("grayscale").and_then(|v| v.as_bool()),
        margin_top: margin_top.map(|v| v as f32),
        margin_right: margin_right.map(|v| v as f32),
        margin_bottom: margin_bottom.map(|v| v as f32),
        margin_left: margin_left.map(|v| v as f32),
        binarization: None,
    }
}

/// Name lookup for legacy callers: there is no HTML body in an API
/// request, so without a template there would be nothing to render.
fn resolve_template_by_name(
    conn: &rusqlite::Connection,
    name: Option<&str>,
) -> Result<i64, ApiRejection> {
    match name.filter(|n| !n.is_empty()) {
        Some(n) => conn
            .query_row(
                "SELECT id FROM templates WHERE name = ?1 COLLATE NOCASE AND sync_state <> 'deleted_pending'
                 ORDER BY CASE WHEN kind = 'own' THEN 0 ELSE 1 END, id",
                [n],
                |r| r.get(0),
            )
            .map_err(|_| ApiRejection::NotFound(format!("Template '{n}' not found"))),
        None => Err(ApiRejection::BadRequest(
            "`template` or `template_server_id` is required (the API has no inline HTML body)"
                .into(),
        )),
    }
}

/// Version-checked lookup for synced callers (ARCHITECTURE §9): the phone
/// sends the `server_id` plus the `server_revision` it holds, as well as
/// the name. The PC finds its copy by `server_id` — never by name, so a
/// renamed template still resolves and a same-named different template
/// can never be picked — and compares revisions.
///
/// Answered 409 with a machine-readable `code`, never a silent wrong
/// print: `template_missing` when the PC has no such template (or the
/// phone sent no revision to compare — a never-synced template), and
/// `template_stale` when the revisions differ or the PC's own copy has
/// unsynced local edits the server and the phone do not have.
fn resolve_template_by_version(
    conn: &rusqlite::Connection,
    server_id: &str,
    client_revision: Option<i64>,
    pc_name: &str,
) -> Result<i64, ApiRejection> {
    let row: Option<(i64, Option<i64>, String)> = conn
        .query_row(
            "SELECT id, server_revision, sync_state FROM templates
             WHERE server_id = ?1 AND sync_state <> 'deleted_pending'",
            [server_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(ApiRejection::from)?;
    let Some((id, pc_revision, sync_state)) = row else {
        return Err(ApiRejection::Conflict(
            format!(
                "template '{server_id}' is not on {pc_name}; sync templates on the PC, then retry"
            ),
            "template_missing",
            json!({ "template_server_id": server_id, "side": "pc" }),
        ));
    };
    let Some(client_revision) = client_revision else {
        return Err(ApiRejection::Conflict(
            "this template never synced, so there is no revision to compare; sync or publish it first, then retry".into(),
            "template_missing",
            json!({ "template_server_id": server_id, "side": "phone" }),
        ));
    };
    if sync_state != "synced" {
        return Err(ApiRejection::Conflict(
            "this PC's copy has unsynced local edits; sync templates first, then retry".into(),
            "template_stale",
            json!({
                "template_server_id": server_id,
                "client_revision": client_revision,
                "pc_revision": pc_revision,
            }),
        ));
    }
    if pc_revision != Some(client_revision) {
        return Err(ApiRejection::Conflict(
            format!(
                "template '{server_id}' is out of date on this PC; sync templates first, then retry"
            ),
            "template_stale",
            json!({
                "template_server_id": server_id,
                "client_revision": client_revision,
                "pc_revision": pc_revision,
            }),
        ));
    }
    Ok(id)
}

async fn print_job(
    State(state): State<ApiState>,
    Extension(authed): Extension<crate::api::render_share::AuthedDevice>,
    headers: HeaderMap,
    Json(req): Json<PrintJobRequest>,
) -> Result<(StatusCode, Json<Value>), ApiRejection> {
    let db = state.db.clone();
    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // `callback_url` is validated before any DB work (SSRF hardening).
    // Invalid URLs are refused with 400 + code `callback_url_invalid`;
    // valid URLs are accepted and trigger a best-effort POST after the job
    // reaches a terminal state (success or failed). Duplicates do not fire
    // a second callback.
    let callback_url: Option<String> = match &req.callback_url {
        Some(url) => {
            if let Err(reason) = crate::api::callback::validate_callback_url(url) {
                return Err(ApiRejection::BadRequestWithCode(
                    reason,
                    "callback_url_invalid",
                ));
            }
            Some(url.clone())
        }
        None => None,
    };

    // Remote-job limits (ARCHITECTURE §9), refused before any DB work: a
    // request the server will not honour creates no job.
    let settings = req.settings.unwrap_or_else(|| json!({}));
    let copies_raw = settings_copies(&settings);
    if copies_raw > crate::commands::print::MAX_COPIES as u64 {
        return Err(ApiRejection::BadRequest(format!(
            "Too many copies requested: {copies_raw} (max {})",
            crate::commands::print::MAX_COPIES
        )));
    }
    // No `.max(1) as u32` truncation here: over-max is rejected above, so
    // the cast cannot wrap.
    let copies = copies_raw.max(1) as u32;
    if let Some(data) = &req.data {
        let bytes = serde_json::to_string(data).map(|s| s.len()).unwrap_or(0);
        if bytes > crate::commands::print::MAX_API_DATA_BYTES {
            return Err(ApiRejection::BadRequest(format!(
                "`data` is too large ({bytes} bytes, max {}); use `data_url` for big payloads",
                crate::commands::print::MAX_API_DATA_BYTES
            )));
        }
    }
    // A job takes one content source (TODO item 3): a PDF in, or a template
    // to render, never both. The either/or is decided here — pre-DB — so a
    // conflicting request creates no job row, and the decoded bytes are
    // checked against `MAX_PDF_BYTES` before anything else runs.
    let has_template = req.template.as_deref().is_some_and(|t| !t.is_empty())
        || req
            .template_server_id
            .as_deref()
            .is_some_and(|s| !s.is_empty());
    let has_pdf = req.pdf.as_deref().is_some_and(|p| !p.is_empty());
    if has_pdf && has_template {
        return Err(ApiRejection::BadRequestWithCode(
            "a job takes one content source: `pdf` conflicts with `template`/`template_server_id`"
                .into(),
            "conflicting_content",
        ));
    }
    if has_pdf && req.data.is_some() {
        return Err(ApiRejection::BadRequestWithCode(
            "a job takes one content source: `pdf` conflicts with `data`".into(),
            "conflicting_content",
        ));
    }
    if has_pdf
        && req
            .data_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
    {
        return Err(ApiRejection::BadRequestWithCode(
            "a job takes one content source: `pdf` conflicts with `data_url`".into(),
            "conflicting_content",
        ));
    }
    let pdf_bytes: Option<Vec<u8>> = if has_pdf {
        use base64::Engine;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(req.pdf.as_deref().unwrap().trim())
            .map_err(|e| {
                ApiRejection::BadRequestWithCode(
                    format!("`pdf` is not valid base64: {e}"),
                    "invalid_pdf",
                )
            })?;
        if decoded.is_empty() {
            return Err(ApiRejection::BadRequestWithCode(
                "`pdf` decodes to an empty document".into(),
                "invalid_pdf",
            ));
        }
        if decoded.len() > crate::commands::print::MAX_PDF_BYTES {
            return Err(ApiRejection::BadRequestWithCode(
                format!(
                    "`pdf` is {} bytes after decoding; the limit is {}",
                    decoded.len(),
                    crate::commands::print::MAX_PDF_BYTES
                ),
                "pdf_too_large",
            ));
        }
        Some(decoded)
    } else {
        None
    };
    if !has_template && !has_pdf {
        return Err(ApiRejection::BadRequest(
            "`template` (or `template_server_id`) or `pdf` is required (the API has no inline HTML body)"
                .into(),
        ));
    }
    // Margins (MISSING_FEATURES #21): the same shape the job-replay path
    // reads back from `settings_json`, so an API job and a local job with
    // the same margins lay out identically. The range check is the shared
    // rulebook; the 400 code keeps the body machine-readable.
    let (margin_top, margin_right, margin_bottom, margin_left) =
        crate::commands::print::validate_margins(
            margin_setting(&settings, "top")?,
            margin_setting(&settings, "right")?,
            margin_setting(&settings, "bottom")?,
            margin_setting(&settings, "left")?,
        )
        .map_err(|e| ApiRejection::BadRequestWithCode(e.to_string(), "invalid_margins"))?;
    // Per-record runs (MISSING_FEATURES #21): the pipeline rejects
    // over-max records in the template stage — after the job row exists —
    // so the API refuses them pre-DB with a code, like copies.
    let records = match settings.get("records") {
        None => None,
        Some(r) => {
            let Some(r) = r.as_u64() else {
                return Err(ApiRejection::BadRequestWithCode(
                    "`settings.records` must be a whole number of pages".into(),
                    "invalid_records",
                ));
            };
            if r > crate::commands::print::MAX_RECORDS as u64 {
                return Err(ApiRejection::BadRequestWithCode(
                    format!(
                        "Too many pages requested: {r} (max {})",
                        crate::commands::print::MAX_RECORDS
                    ),
                    "too_many_records",
                ));
            }
            Some(r as u32)
        }
    };

    // Everything that touches the DB happens in its own scope so the
    // `MutexGuard` is definitely released before the print. Holding it across
    // a network round-trip to a thermal printer would stall every other
    // command, and the pipeline takes the lock again for its history write.
    let (template_id, template_track) = {
        let guard = db.lock().map_err(ApiRejection::from)?;
        let conn = guard.connection();

        // A PDF job carries its own content: nothing to resolve.
        // Otherwise — a synced caller names the exact revision
        // (ARCHITECTURE §9); a legacy caller sends only the name and keeps
        // the old lookup.
        let template_id = if has_pdf {
            None
        } else if let Some(server_id) = req.template_server_id.as_deref().filter(|s| !s.is_empty())
        {
            Some(resolve_template_by_version(
                conn,
                server_id,
                req.template_server_revision,
                &crate::commands::api::device_name(),
            )?)
        } else {
            Some(resolve_template_by_name(conn, req.template.as_deref())?)
        };

        // Which track the resolved template prints on (WP5): a PDF job is
        // always the document track, a template job follows its row.
        let template_track = template_id.and_then(|id| {
            conn.query_row("SELECT track FROM templates WHERE id = ?1", [id], |r| {
                r.get::<_, String>(0)
            })
            .ok()
        });

        // Fail early with 404 rather than after a pointless render.
        let known: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM printers WHERE name = ?1 COLLATE NOCASE",
                [&req.printer],
                |r| r.get(0),
            )
            .map_err(ApiRejection::from)?;
        if known == 0 {
            return Err(ApiRejection::NotFound(format!(
                "Printer '{}' not found",
                req.printer
            )));
        }

        (template_id, template_track)
    };

    // The job's effective track (LABEL_PRINTING_PLAN.md, WP5): a PDF is a
    // document no matter what; otherwise the template's row decides.
    let effective_track = if has_pdf {
        "html"
    } else {
        template_track.as_deref().unwrap_or("html")
    };

    // `format` (WP5): refused, never guessed — an unknown value is not a
    // track we can route, and a known value must match the effective
    // track or the caller asked for the wrong pipeline.
    if let Some(format) = req.format.as_deref() {
        if format != "html" && format != "scene" {
            return Err(ApiRejection::BadRequestWithCode(
                format!("`format` must be 'html' or 'scene' (got '{format}')"),
                "unsupported_format",
            ));
        }
        if format != effective_track {
            return Err(ApiRejection::BadRequestWithCode(
                format!("`format: '{format}'` does not match the job's '{effective_track}' track"),
                "track_mismatch",
            ));
        }
    }

    // Scene jobs (WP5): the records come from `data` and the scene
    // pipeline renders them itself — no document request to build.
    if effective_track == "scene" {
        if req.data.is_none() {
            return Err(ApiRejection::BadRequestWithCode(
                "a scene job takes its records from `data`".into(),
                "missing_records",
            ));
        }
        if req
            .data_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
        {
            return Err(ApiRejection::BadRequestWithCode(
                "a scene job takes its records from `data`; `data_url` conflicts".into(),
                "conflicting_content",
            ));
        }
    }

    // Run the real pipeline. This used to insert a row with
    // `status = 'queued'` and return 202 without printing anything, so every
    // API caller got a cheerful "queued" and no paper.
    let printer_name_for_cb = req.printer.clone();
    let template_name_for_cb = req
        .template
        .clone()
        .or(req.template_server_id.clone())
        .unwrap_or_default();
    let idempotency_key_for_cb = idempotency_key.clone();
    let callback_url_for_dispatch = callback_url.clone();

    // Scene jobs run the label pipeline directly: records in, honest
    // report out. The response keeps the document job's shape and adds
    // the `report` (WP5).
    if effective_track == "scene" {
        let template_id = template_id.expect("a scene job always resolved a template row");
        let run = crate::commands::label::LabelJobRun {
            template_id,
            printer: req.printer.clone(),
            records_json: req.data.as_ref().unwrap().to_string(),
            copies,
            source: "api",
            is_test: req.test.unwrap_or(false),
            requested_by_device_id: authed.device_id,
            idempotency_key: idempotency_key.clone(),
            options: scene_print_options(
                &settings,
                margin_top,
                margin_right,
                margin_bottom,
                margin_left,
            ),
        };
        let outcome =
            crate::commands::label::run_label_job(&state.db, &state.queue, None, &run).await;
        return match outcome {
            Ok(o) => {
                if let Some(url) = callback_url_for_dispatch {
                    crate::api::callback::dispatch_callback(
                        crate::api::callback::CallbackDispatch {
                            job_id: o.job_id.to_string(),
                            status: o.status.clone(),
                            event: if o.status == "success" {
                                "print.succeeded".into()
                            } else {
                                "print.failed".into()
                            },
                            printer: printer_name_for_cb,
                            template: template_name_for_cb,
                            error: o.error.clone(),
                            duration_ms: o.duration_ms as u64,
                            idempotency_key: idempotency_key_for_cb,
                            callback_url: url,
                        },
                    );
                }
                Ok((
                    StatusCode::OK,
                    Json(json!({
                        "job_id": o.job_id.to_string(),
                        "status": o.status,
                        "duration_ms": o.duration_ms,
                        "report": o.report,
                    })),
                ))
            }
            // A replayed key never reaches the pipeline: the atomic
            // reservation already found the winner's row.
            Err(crate::error::AppError::DuplicateJob(id)) => Ok(duplicate_job_response(id)),
            // Pre-report failures (resolve, prepare, the delivery task
            // dying) keep the document path's rejection flow; the job row
            // is already closed `failed` by the runner.
            Err(e) => Err(ApiRejection::from(e)),
        };
    }

    let print_req = crate::commands::print::PrintRequest {
        printer_name: req.printer.clone(),
        html: String::new(),
        // Decoded (and either/or-checked) above; None for template jobs.
        pdf: pdf_bytes,
        // Explicit paper from a paired phone's `settings.paper` (absent
        // otherwise: the PC resolves the template design size).
        page_width_mm: settings
            .get("paper")
            .and_then(|p| p.get("width_mm"))
            .and_then(|v| v.as_f64()),
        page_height_mm: settings
            .get("paper")
            .and_then(|p| p.get("height_mm"))
            .and_then(|v| v.as_f64()),
        orientation: settings
            .get("orientation")
            .and_then(|o| o.as_str())
            .map(str::to_string),
        copies: Some(copies),
        records,
        margin_top,
        margin_right,
        margin_bottom,
        margin_left,
        fit_mode: settings
            .get("fit")
            .and_then(|f| f.as_str())
            .map(str::to_string),
        page_range: settings
            .get("page_range")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        grayscale: settings.get("grayscale").and_then(|v| v.as_bool()),
        http_method: settings
            .get("http_method")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        // None for a PDF job (its content is `pdf`, not a template).
        template_id,
        data: req.data.clone(),
        data_url: req.data_url.clone(),
        test: req.test,
        source: Some("api".into()),
        // Recorded by the begin_job INSERT under a unique index.
        idempotency_key,
        // Who asked: the paired phone's id over LAN, None on loopback.
        // Stamped on the job row so history shows "printed for <phone>".
        requested_by_device_id: authed.device_id,
    };

    let outcome =
        crate::commands::print::run_print(&state.cache_dir, &state.db, &state.queue, print_req)
            .await;

    match outcome {
        Ok(res) if res.success => {
            if let Some(url) = callback_url_for_dispatch {
                crate::api::callback::dispatch_callback(crate::api::callback::CallbackDispatch {
                    job_id: res.job_id.clone(),
                    status: "success".into(),
                    event: "print.succeeded".into(),
                    printer: printer_name_for_cb,
                    template: template_name_for_cb,
                    error: None,
                    duration_ms: res.duration_ms as u64,
                    idempotency_key: idempotency_key_for_cb,
                    callback_url: url,
                });
            }
            Ok((
                StatusCode::OK,
                Json(json!({
                    "job_id": res.job_id,
                    "status": "success",
                    "duration_ms": res.duration_ms,
                    // A job can succeed and still deserve a warning the
                    // phone's dialog should show (PDF on a raw wire, a
                    // GDI-only queue).
                    "warnings": res.warnings,
                })),
            ))
        }
        Ok(res) => {
            let err = res.error.clone().unwrap_or_else(|| "print failed".into());
            if let Some(url) = callback_url_for_dispatch {
                crate::api::callback::dispatch_callback(crate::api::callback::CallbackDispatch {
                    job_id: res.job_id.clone(),
                    status: "failed".into(),
                    event: "print.failed".into(),
                    printer: printer_name_for_cb,
                    template: template_name_for_cb,
                    error: Some(err.clone()),
                    duration_ms: res.duration_ms as u64,
                    idempotency_key: idempotency_key_for_cb,
                    callback_url: url,
                });
            }
            Err(ApiRejection::from(crate::error::AppError::Internal(err)))
        }
        // Lost the insert race for this key: the unique index recorded the
        // winner's row before either request printed, so report that job
        // instead of printing again (P12). Duplicate must NOT fire a second callback.
        Err(crate::error::AppError::DuplicateJob(id)) => Ok(duplicate_job_response(id)),
        Err(e) => Err(ApiRejection::from(e)),
    }
}

/// Query parameters for `GET /v1/jobs` (P19). Every field is optional:
/// a bare `GET /v1/jobs` means "the 200 newest, no filters" — the exact
/// answer the endpoint used to give, so old clients are unaffected.
#[derive(Debug, Default, Deserialize)]
struct JobsQuery {
    /// Page size. Default 200 (the old hard cap), at most 1000.
    limit: Option<u32>,
    /// Rows to skip. Default 0.
    offset: Option<u64>,
    /// One of the `status` CHECK set: queued, printing, success, failed, cancelled.
    status: Option<String>,
    /// One of the `source` CHECK set: ui, api, deeplink, batch, test.
    source: Option<String>,
    printer_id: Option<i64>,
    template_id: Option<i64>,
    /// Inclusive lower bound on `created_at` (UTC): RFC 3339, or a bare
    /// `YYYY-MM-DD` date meaning the start of that day.
    from: Option<String>,
    /// Inclusive upper bound on `created_at` (UTC): RFC 3339, or a bare
    /// `YYYY-MM-DD` date meaning the end of that day.
    to: Option<String>,
}

/// The default page size: the old hard cap, so an unfiltered
/// `GET /v1/jobs` answers exactly what it used to.
const DEFAULT_JOB_PAGE: u32 = 200;
/// A job row is small, so a page this large already covers a whole
/// desktop history view — and a hard cap keeps one request from pulling
/// the entire table.
const MAX_JOB_PAGE: u32 = 1000;

const JOB_STATUSES: [&str; 5] = ["queued", "printing", "success", "failed", "cancelled"];
const JOB_SOURCES: [&str; 5] = ["ui", "api", "deeplink", "batch", "test"];

/// The validated, normalized form of [`JobsQuery`]: `from`/`to` rewritten
/// into the `created_at` storage format so they compare correctly.
struct JobsFilter {
    limit: u32,
    offset: i64,
    status: Option<String>,
    source: Option<String>,
    printer_id: Option<i64>,
    template_id: Option<i64>,
    from: Option<String>,
    to: Option<String>,
}

fn validate_jobs_query(q: &JobsQuery) -> Result<JobsFilter, ApiRejection> {
    let limit = q.limit.unwrap_or(DEFAULT_JOB_PAGE);
    if !(1..=MAX_JOB_PAGE).contains(&limit) {
        return Err(ApiRejection::BadRequest(format!(
            "limit must be between 1 and {MAX_JOB_PAGE}"
        )));
    }
    // Clamp, don't refuse: an offset past the end of the table is a
    // legal (if pointless) answer — an empty page.
    let offset = q.offset.unwrap_or(0).min(i64::MAX as u64) as i64;
    let status = match q.status.as_deref() {
        None => None,
        Some(s) => {
            if !JOB_STATUSES.contains(&s) {
                return Err(ApiRejection::BadRequest(format!(
                    "status must be one of: {}",
                    JOB_STATUSES.join(", ")
                )));
            }
            Some(s.to_string())
        }
    };
    let source = match q.source.as_deref() {
        None => None,
        Some(s) => {
            if !JOB_SOURCES.contains(&s) {
                return Err(ApiRejection::BadRequest(format!(
                    "source must be one of: {}",
                    JOB_SOURCES.join(", ")
                )));
            }
            Some(s.to_string())
        }
    };
    Ok(JobsFilter {
        limit,
        offset,
        status,
        source,
        printer_id: q.printer_id,
        template_id: q.template_id,
        from: q
            .from
            .as_deref()
            .map(job_time_bound)
            .transpose()?
            .map(|b| b.0),
        to: q
            .to
            .as_deref()
            .map(job_time_bound)
            .transpose()?
            .map(|b| b.1),
    })
}

/// Normalize a `from`/`to` bound to the `created_at` storage format —
/// UTC `YYYY-MM-DD HH:MM:SS`, the shape of `datetime('now')` — so a
/// plain string comparison orders it the way SQLite stores it.
///
/// RFC 3339 wins (any offset, normalized to UTC); a bare `YYYY-MM-DD`
/// date means the start of that day for `from` and the end of it for
/// `to`, so `from=2026-01-02&to=2026-01-02` selects the whole day.
fn job_time_bound(raw: &str) -> Result<(String, String), ApiRejection> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        let instant = dt
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        return Ok((instant.clone(), instant));
    }
    if let Ok(day) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let day0 = day
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| ApiRejection::BadRequest(format!("invalid date: {raw}")))?;
        let day1 = day
            .and_hms_opt(23, 59, 59)
            .ok_or_else(|| ApiRejection::BadRequest(format!("invalid date: {raw}")))?;
        return Ok((
            day0.format("%Y-%m-%d %H:%M:%S").to_string(),
            day1.format("%Y-%m-%d %H:%M:%S").to_string(),
        ));
    }
    Err(ApiRejection::BadRequest(format!(
        "expected RFC 3339 (2026-01-02T10:00:00Z) or YYYY-MM-DD, got: {raw}"
    )))
}

/// The five `details` columns read from a job row, in SELECT order: the
/// job's own `printer_id`, the joined printer name, the job's own
/// `template_id`, the joined template name, and `settings_json`. The ids
/// are read from the job's own FK columns, not the joined `p.id`/`t.id`;
/// with the FKs ON DELETE SET NULL, a deleted reference reads null for
/// both the id and the name.
type JobDetailCols = (
    Option<i64>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

/// The `details` object both job endpoints append (P20): the names the
/// job points at, not only the ids. `printer`/`template` are the same
/// name strings the `print.succeeded` callback carries (see
/// [`crate::api::callback::CallbackPayload`]) and come from the same
/// `printers`/`templates` rows, so the webhook and the API cannot drift
/// apart. `settings` is the job's stored `settings_json` — margins,
/// page range, … — or null when the row carries none.
fn job_details(
    printer_id: Option<i64>,
    printer_name: Option<String>,
    template_id: Option<i64>,
    template_name: Option<String>,
    settings_json: Option<&str>,
) -> Value {
    // The pipeline normalizes settings before storing (print.rs), so a
    // parse failure means a hand-edited row; echo an empty object the
    // way the reprint path does instead of dropping the whole details.
    let settings = settings_json
        .map(|s| serde_json::from_str::<Value>(s).unwrap_or(Value::Object(serde_json::Map::new())))
        .unwrap_or(Value::Null);
    json!({
        "printer_id": printer_id,
        "printer": printer_name,
        "template_id": template_id,
        "template": template_name,
        "settings": settings,
    })
}

async fn get_job(
    State(state): State<ApiState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiRejection> {
    let db = state.db.clone();
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let mut stmt = conn
        .prepare(
            "SELECT j.id, j.status, j.error, j.duration_ms, j.copies, j.source, j.created_at,
                    j.requested_by_device_id, j.template_revision,
                    j.printer_id, p.name, j.template_id, t.name, j.settings_json, j.result
             FROM print_jobs j
             LEFT JOIN printers p ON p.id = j.printer_id
             LEFT JOIN templates t ON t.id = j.template_id
             WHERE j.id = ?1",
        )
        .map_err(ApiRejection::from)?;

    let mut rows = stmt.query([id]).map_err(ApiRejection::from)?;
    let row = rows
        .next()
        .map_err(ApiRejection::from)?
        .ok_or_else(|| ApiRejection::NotFound(format!("Job {} not found", id)))?;

    let (printer_id, printer_name, template_id, template_name, settings_json): JobDetailCols = (
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
    );

    Ok(Json(json!({
        "id": row.get::<_, i64>(0)?,
        "status": row.get::<_, String>(1)?,
        "error": row.get::<_, Option<String>>(2)?,
        "duration_ms": row.get::<_, Option<i64>>(3)?,
        "copies": row.get::<_, i64>(4)?,
        "source": row.get::<_, String>(5)?,
        "created_at": row.get::<_, String>(6)?,
        "requested_by_device_id": row.get::<_, Option<String>>(7)?,
        "template_revision": row.get::<_, Option<i64>>(8)?,
        // The label track's honest delivery word; null for document jobs.
        "result": row.get::<_, Option<String>>(14)?,
        "details": job_details(printer_id, printer_name, template_id, template_name, settings_json.as_deref()),
    })))
}

async fn list_jobs(
    State(state): State<ApiState>,
    Query(query): Query<JobsQuery>,
) -> Result<Json<Value>, ApiRejection> {
    let f = validate_jobs_query(&query)?;
    let db = state.db;
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    // The LEFT JOINs (not INNER) keep jobs whose printer or template was
    // deleted; with the FKs ON DELETE SET NULL both the id and the
    // joined name read null for such a job.
    let mut sql = String::from(
        "SELECT j.id, j.status, j.source, j.copies, j.created_at,
                j.requested_by_device_id, j.template_revision,
                j.printer_id, p.name, j.template_id, t.name, j.settings_json, j.result
         FROM print_jobs j
         LEFT JOIN printers p ON p.id = j.printer_id
         LEFT JOIN templates t ON t.id = j.template_id",
    );
    let mut where_parts: Vec<String> = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(status) = &f.status {
        where_parts.push("j.status = ?".to_string());
        params.push(Box::new(status.clone()));
    }
    if let Some(source) = &f.source {
        where_parts.push("j.source = ?".to_string());
        params.push(Box::new(source.clone()));
    }
    if let Some(printer_id) = f.printer_id {
        where_parts.push("j.printer_id = ?".to_string());
        params.push(Box::new(printer_id));
    }
    if let Some(template_id) = f.template_id {
        where_parts.push("j.template_id = ?".to_string());
        params.push(Box::new(template_id));
    }
    if let Some(from) = &f.from {
        where_parts.push("j.created_at >= ?".to_string());
        params.push(Box::new(from.clone()));
    }
    if let Some(to) = &f.to {
        where_parts.push("j.created_at <= ?".to_string());
        params.push(Box::new(to.clone()));
    }
    if !where_parts.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&where_parts.join(" AND "));
    }
    sql.push_str(" ORDER BY j.id DESC LIMIT ? OFFSET ?");
    params.push(Box::new(f.limit as i64));
    params.push(Box::new(f.offset));

    let refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|b| b.as_ref()).collect();
    let mut stmt = conn.prepare(&sql).map_err(ApiRejection::from)?;

    let jobs: Vec<Value> = stmt
        .query_map(refs.as_slice(), |row| {
            let (printer_id, printer_name, template_id, template_name, settings_json): JobDetailCols =
                (row.get(7)?, row.get(8)?, row.get(9)?, row.get(10)?, row.get(11)?);
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "status": row.get::<_, String>(1)?,
                "source": row.get::<_, String>(2)?,
                "copies": row.get::<_, i64>(3)?,
                "created_at": row.get::<_, String>(4)?,
                "requested_by_device_id": row.get::<_, Option<String>>(5)?,
                "template_revision": row.get::<_, Option<i64>>(6)?,
                // The label track's honest delivery word; null for document jobs.
                "result": row.get::<_, Option<String>>(12)?,
                "details": job_details(printer_id, printer_name, template_id, template_name, settings_json.as_deref()),
            }))
        })
        .map_err(ApiRejection::from)?
        .filter_map(Result::ok)
        .collect();

    // `count` stays the size of the page answered (old clients read it
    // that way); `limit`/`offset` echo the parameters so a client can
    // page without remembering what it asked for.
    let count = jobs.len();
    Ok(Json(json!({
        "jobs": jobs,
        "count": count,
        "limit": f.limit,
        "offset": f.offset,
    })))
}

async fn retry_job(
    State(state): State<ApiState>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiRejection> {
    let db = state.db.clone();
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    // Only a terminal row may be re-queued: re-queuing a `printing` row
    // would let the worker claim it while the direct pipeline still runs
    // it, and re-queuing a `queued` row would print it twice (P3).
    let affected = conn
        .execute(
            "UPDATE print_jobs SET status='queued', error=NULL, started_at=NULL,
                    finished_at=NULL, duration_ms=NULL, timings_json=NULL
             WHERE id = ?1 AND status IN ('failed', 'cancelled')",
            [id],
        )
        .map_err(ApiRejection::from)?;

    if affected == 0 {
        let exists: i64 = conn
            .query_row("SELECT COUNT(*) FROM print_jobs WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        if exists == 0 {
            return Err(ApiRejection::NotFound(format!("Job {} not found", id)));
        }
        return Err(ApiRejection::BadRequest(
            "Only a failed or cancelled job can be retried; a finished job reprints instead".into(),
        ));
    }
    drop(guard);

    // The row is `queued` again; wake the worker that prints it (P3).
    state.queue.kick();

    Ok(Json(
        json!({ "job_id": id.to_string(), "status": "queued" }),
    ))
}

#[derive(Deserialize)]
struct BatchRequest {
    job_ids: Vec<i64>,
}

/// Group existing jobs into one batch: one `batches` row, each job
/// cloned into it as a `queued` row, then the worker prints them one by
/// one (item 18). `201` with the batch row; `404` when any job id is
/// missing, `400` for an empty list.
async fn create_batch(
    State(state): State<ApiState>,
    Json(req): Json<BatchRequest>,
) -> Result<(StatusCode, Json<Value>), ApiRejection> {
    let summary = {
        let guard = state.db.lock().map_err(ApiRejection::from)?;
        crate::commands::batch::create_batch_conn(guard.connection(), &req.job_ids)?
    };

    // Every clone is a `queued` row; wake the worker that prints them.
    state.queue.kick();

    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(&summary).unwrap()),
    ))
}

async fn cancel_job(
    State(state): State<ApiState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiRejection> {
    let db = state.db.clone();
    let guard = db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let affected = conn
        .execute(
            "UPDATE print_jobs SET status='cancelled'
             WHERE id = ?1 AND status = 'queued'",
            [id],
        )
        .map_err(ApiRejection::from)?;

    if affected == 0 {
        return Err(ApiRejection::BadRequest(
            "Job is not cancellable (already started or finished)".into(),
        ));
    }
    crate::metrics::count_finished("cancelled");

    Ok(StatusCode::NO_CONTENT)
}

/// Operational counters for dashboards and smoke checks: jobs by
/// status, active batches, and printers the queue currently serialises.
/// One GROUP BY plus two cheap counts — no per-row work.
/// Shared by the JSON and Prometheus renderings: job counts per
/// status plus the number of batches still printing.
fn read_metric_counts(
    state: &ApiState,
) -> Result<(std::collections::HashMap<String, i64>, i64), ApiRejection> {
    let guard = state.db.lock().map_err(ApiRejection::from)?;
    let conn = guard.connection();

    let mut by_status: std::collections::HashMap<String, i64> = [
        ("queued", 0),
        ("printing", 0),
        ("success", 0),
        ("failed", 0),
        ("cancelled", 0),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), *v))
    .collect();
    let mut stmt = conn
        .prepare("SELECT status, COUNT(*) FROM print_jobs GROUP BY status")
        .map_err(ApiRejection::from)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(ApiRejection::from)?;
    for row in rows {
        let (status, count) = row.map_err(ApiRejection::from)?;
        by_status.insert(status, count);
    }
    let batches_active: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM batches WHERE status IN ('queued', 'printing')",
            [],
            |r| r.get(0),
        )
        .map_err(ApiRejection::from)?;
    Ok((by_status, batches_active))
}

/// Operational counters for dashboards and smoke checks: jobs by
/// status, active batches, and printers the queue currently serialises.
/// One GROUP BY plus two cheap counts — no per-row work.
async fn metrics(State(state): State<ApiState>) -> Result<Json<Value>, ApiRejection> {
    let (by_status, batches_active) = read_metric_counts(&state)?;

    let finished = crate::metrics::finished_counts();
    let peer_renders = crate::metrics::peer_render_counts();
    let browser_renders = crate::metrics::browser_render_counts();
    Ok(Json(json!({
        "jobs": by_status,
        "batches": { "active": batches_active },
        "printers": { "tracked": state.queue.tracked_printers().await },
        "completed": {
            "success": finished.0,
            "failed": finished.1,
            "cancelled": finished.2,
        },
        "peer_renders": {
            "rendered": peer_renders.0,
            "fallback": peer_renders.1,
        },
        "browser_renders": {
            "persistent": browser_renders.0,
            "oneshot": browser_renders.1,
        },
    })))
}

/// Prometheus text exposition (no client library: the shape is three
/// gauges and the label set is a fixed enum, so rendering is trivial).
/// Same numbers as `/v1/metrics`, scrapable by any collector.
async fn metrics_prometheus(State(state): State<ApiState>) -> impl IntoResponse {
    let (by_status, batches_active) = read_metric_counts(&state)?;
    let tracked = state.queue.tracked_printers().await;
    let finished = crate::metrics::finished_counts();
    let peer_renders = crate::metrics::peer_render_counts();
    let browser_renders = crate::metrics::browser_render_counts();
    let out = crate::metrics::render_prometheus(
        &by_status,
        batches_active,
        tracked,
        finished,
        peer_renders,
        browser_renders,
    );
    Ok::<_, ApiRejection>((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        out,
    ))
}

async fn openapi() -> Json<Value> {
    Json(serde_json::to_value(crate::api::openapi::OpenApiSpec::default()).unwrap())
}

/// Map internal errors onto HTTP responses instead of panicking.
pub struct ApiRejection(AppError);

impl From<AppError> for ApiRejection {
    fn from(e: AppError) -> Self {
        ApiRejection(e)
    }
}

impl From<rusqlite::Error> for ApiRejection {
    fn from(e: rusqlite::Error) -> Self {
        ApiRejection(AppError::from(e))
    }
}

impl From<std::sync::PoisonError<std::sync::MutexGuard<'_, crate::db::Database>>> for ApiRejection {
    fn from(_: std::sync::PoisonError<std::sync::MutexGuard<'_, crate::db::Database>>) -> Self {
        ApiRejection(AppError::Internal("DB lock poisoned".into()))
    }
}

impl IntoResponse for ApiRejection {
    fn into_response(self) -> Response {
        // A version conflict carries a machine-readable `code` plus the
        // revisions, so the phone can offer Sync instead of a dead end.
        if let AppError::Conflict {
            message,
            code,
            details,
        } = &self.0
        {
            let mut body = serde_json::Map::with_capacity(4);
            body.insert("error".to_string(), json!(message));
            body.insert("code".to_string(), json!(code));
            if let Some(extra) = details.as_object() {
                body.extend(extra.clone());
            }
            return (StatusCode::CONFLICT, Json(Value::Object(body))).into_response();
        }
        if let AppError::ValidationWithCode { message, code } = &self.0 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": message, "code": code })),
            )
                .into_response();
        }
        let (status, msg) = match &self.0 {
            AppError::NotFound(m) => (StatusCode::NOT_FOUND, m.clone()),
            AppError::Validation(m) => (StatusCode::BAD_REQUEST, m.clone()),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, self.0.to_string()),
        };
        (status, Json(json!({ "error": msg }))).into_response()
    }
}

impl ApiRejection {
    #[allow(non_snake_case)]
    fn NotFound(m: String) -> Self {
        ApiRejection(AppError::NotFound(m))
    }
    #[allow(non_snake_case)]
    fn BadRequest(m: String) -> Self {
        ApiRejection(AppError::Validation(m))
    }
    #[allow(non_snake_case)]
    fn BadRequestWithCode(m: String, code: &str) -> Self {
        ApiRejection(AppError::ValidationWithCode {
            message: m,
            code: code.to_string(),
        })
    }
    #[allow(non_snake_case)]
    fn Conflict(m: String, code: &str, details: Value) -> Self {
        ApiRejection(AppError::Conflict {
            message: m,
            code: code.to_string(),
            details,
        })
    }
}

#[cfg(test)]
mod scene_options_tests {
    use super::*;

    #[test]
    fn scene_jobs_forward_margins_and_sheet_options() {
        let settings = serde_json::json!({
            "orientation": "landscape",
            "fit": "fill",
            "grayscale": true
        });
        let options = scene_print_options(&settings, Some(1.0), Some(2.5), Some(3.0), Some(4.0));
        assert_eq!(options.orientation.as_deref(), Some("landscape"));
        assert_eq!(options.fit_mode.as_deref(), Some("fill"));
        assert_eq!(options.grayscale, Some(true));
        assert_eq!(options.margin_top, Some(1.0));
        assert_eq!(options.margin_right, Some(2.5));
        assert_eq!(options.margin_bottom, Some(3.0));
        assert_eq!(options.margin_left, Some(4.0));
        assert!(!options.is_default(), "margins must force the raster path");
    }
}
