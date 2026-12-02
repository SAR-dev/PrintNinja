use crate::db::DbState;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Shutdown handle so `stop_api_server` actually stops the listener.
/// A `watch` sender (not oneshot) because LAN mode runs **two** listeners
/// (TLS + plain loopback) and each needs its own clone of the stop
/// signal. `Mutex` (not `static mut`) to avoid mutable-static-reference UB.
static SHUTDOWN: Mutex<Option<watch::Sender<bool>>> = Mutex::new(None);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiStatus {
    pub running: bool,
    pub address: String,
    pub port: u16,
    pub lan_access: bool,
    /// The plain loopback port the PC's own UI talks to. Equals `port`
    /// unless Wi-Fi access is on, where the phone-facing port serves TLS
    /// and the UI moves to `port + 1`. `#[serde(default)]` so a status
    /// serialized by an older build still deserializes.
    #[serde(default)]
    pub local_port: u16,
}

fn port_from_conn(conn: &rusqlite::Connection, key: &str, default: u16) -> u16 {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(default)
}

fn port_from_settings(db: &DbState, key: &str, default: u16) -> u16 {
    db.lock()
        .ok()
        .map(|g| port_from_conn(g.connection(), key, default))
        .unwrap_or(default)
}

fn bool_from_conn(conn: &rusqlite::Connection, key: &str, default: bool) -> bool {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .map(|v| v == "true" || v == "1")
    .unwrap_or(default)
}

fn bool_from_settings(db: &DbState, key: &str, default: bool) -> bool {
    db.lock()
        .ok()
        .map(|g| bool_from_conn(g.connection(), key, default))
        .unwrap_or(default)
}

/// Refresh mDNS `_printninja._tcp` advertisement.
///
/// Advertises when the API server is running on the LAN (reachable from
/// other devices). Stops otherwise. Called after every state change that
/// affects reachability: `launch_server`, `stop_api_server`, and
/// `set_render_sharing`.
fn refresh_mdns_advertise(db: &DbState) {
    let running = RUNNING.load(Ordering::Relaxed);
    let (lan, port, provider_id) = match db.lock() {
        Ok(g) => {
            let conn = g.connection();
            let lan = bool_from_conn(conn, "api_lan_access", false);
            let port = port_from_conn(conn, "api_port", 17717);
            let provider_id = crate::db::ensure_provider_id(conn).unwrap_or_default();
            (lan, port, provider_id)
        }
        Err(_) => return,
    };
    if running && lan {
        let platform = std::env::consts::OS;
        let version = env!("CARGO_PKG_VERSION");
        if let Err(e) = crate::discovery::start_advertise(port, &provider_id, platform, version) {
            tracing::warn!("mDNS advertise failed: {e}");
        }
    } else {
        crate::discovery::stop_advertise();
    }
}

/// Whether the API server starts with the app (Settings → API).
/// Opt-in, off by default — an open port must never be a surprise.
pub fn api_autostart_enabled(conn: &rusqlite::Connection) -> bool {
    bool_from_conn(conn, "api_autostart", false)
}

#[tauri::command]
pub fn get_api_status(_app: AppHandle, db: State<DbState>) -> AppResult<ApiStatus> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    Ok(api_status_from_db(
        guard.connection(),
        RUNNING.load(Ordering::Relaxed),
    ))
}

/// The status the UI shows, from one connection. Split out so tests can
/// drive it against a real database without a Tauri runtime: port and
/// LAN come from settings, the bind address from the last start (or the
/// LAN default when never started).
pub fn api_status_from_db(conn: &rusqlite::Connection, running: bool) -> ApiStatus {
    let port = port_from_conn(conn, "api_port", 17717);
    let lan = bool_from_conn(conn, "api_lan_access", false);
    let address = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'api_bind'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .unwrap_or_else(|| {
            if lan {
                "0.0.0.0".into()
            } else {
                "127.0.0.1".into()
            }
        });

    ApiStatus {
        running,
        address,
        port,
        lan_access: lan,
        // When LAN is on and the server runs, the UI's plain listener sits
        // on port+1; otherwise the UI uses the (only) listener.
        local_port: if running && lan {
            port.saturating_add(1)
        } else {
            port
        },
    }
}

/// Handle stored in Tauri state so the UI can query the live bound address.
pub struct ApiServerHandle {
    pub address: String,
    pub port: u16,
}

impl ApiServerHandle {
    fn reset(&self) {
        // Values stay so the UI can still show the last bound address.
    }
}

/// Tell the Android foreground service whether the local API server is
/// up, so the pinned notification shows the live `host:port` while it
/// runs and falls back to the print-queue wording after it stops.
///
/// Best-effort by design: a missing plugin or a declined notification
/// must never fail the start/stop itself. On Android `run_mobile_plugin`
/// blocks until Kotlin answers, so the call lives on a blocking task —
/// `launch_server` runs on the Tokio reactor and must not stall it.
fn notify_android_api_state(app: &AppHandle, running: bool, address: Option<&str>) {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_print::AndroidPrintExt;

        let app = app.clone();
        let state = tauri_plugin_android_print::ApiServerState {
            running,
            address: address.map(str::to_string),
        };
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = app.android_print().set_api_server_state(state) {
                tracing::warn!("could not update the API server notification: {e}");
            }
        });
    }
    #[cfg(not(target_os = "android"))]
    {
        // Desktop shows the status in the tray/topbar instead.
        let _ = (app, running, address);
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_api_server(
    app: AppHandle,
    db: State<'_, DbState>,
    queue: State<'_, crate::queue::PrintQueue>,
    port: Option<u16>,
    lan_access: Option<bool>,
) -> AppResult<String> {
    launch_server(
        app,
        db.inner().clone(),
        queue.inner().clone(),
        port,
        lan_access,
    )
    .await
}

/// The whole start-up path, callable without an IPC context so the app
/// itself can auto-start the server at boot (Settings → API). Stays
/// `async`: `bind_addr` needs the Tokio reactor.
pub async fn launch_server(
    app: AppHandle,
    db: DbState,
    queue: crate::queue::PrintQueue,
    port: Option<u16>,
    lan_access: Option<bool>,
) -> AppResult<String> {
    if RUNNING.load(Ordering::Relaxed) {
        return Err(AppError::Validation("API server is already running".into()));
    }

    let port = port.unwrap_or_else(|| port_from_settings(&db, "api_port", 17717));
    let lan = lan_access.unwrap_or_else(|| bool_from_settings(&db, "api_lan_access", false));

    // Persist so a restart keeps the user's choice.
    {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        let conn = guard.connection();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('api_port', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [port.to_string()],
        )?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('api_lan_access', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [if lan { "true" } else { "false" }],
        )?;
    }

    let host = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let addr = format!("{}:{}", host, port);

    // Phones dial `https://{host}:{port}`: in LAN mode that port serves
    // TLS on 0.0.0.0, and the PC's own UI (which does not trust
    // self-signed certs) keeps a plain listener on 127.0.0.1:{port+1} —
    // one port cannot be bound both ways.
    let local_addr = if lan {
        format!("127.0.0.1:{}", port.saturating_add(1))
    } else {
        addr.clone()
    };

    // The TLS listener's socket is owned by axum-server and bound
    // asynchronously later, so pre-check the port for a clear error in
    // the common case; the async bind remains authoritative.
    if lan && std::net::TcpListener::bind(&addr).is_err() {
        return Err(AppError::Internal(format!(
            "Cannot bind {addr}: the port is already in use"
        )));
    }

    // Bound synchronously first so a busy port returns a clear error to
    // the UI instead of failing silently inside the spawned task.
    let local_listener = bind_addr(&local_addr)?;

    let display_addr = host.to_string();
    app.manage(ApiServerHandle {
        address: display_addr,
        port,
    });
    {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        let conn = guard.connection();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('api_bind', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [host],
        )?;
    }

    let (tx, rx) = watch::channel(false);
    // The routes need the same queue the desktop UI uses, so an API job and
    // a UI job aimed at the same printer are serialised against each other.
    let cache_dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| AppError::Internal(format!("No cache dir: {e}")))?;
    // The peer path inlines uploaded fonts: record where they live while
    // the AppHandle is here. Autostart covers booted runs; this covers
    // a server started by hand later.
    if let Ok(guard) = db.lock() {
        crate::commands::font::ensure_fonts_dir(&app, guard.connection());
    }
    // Store the sender so stop() can trigger it. After the fallible setup
    // above, so a failed start leaves no stale handle behind.
    if let Ok(mut slot) = SHUTDOWN.lock() {
        *slot = Some(tx);
    }

    // In LAN mode the phones cannot negotiate anything without a
    // certificate, and serving cleartext LAN traffic would defeat the
    // point — fail loudly if the cert cannot be prepared.
    let cert_pair: Option<crate::api::cert::CertPair> = if lan {
        let data_dir = app
            .path()
            .app_data_dir()
            .map_err(|e| AppError::Internal(format!("No app data dir: {e}")))?;
        Some(
            crate::api::cert::ensure_cert(&data_dir, &lan_ip())
                .map_err(|e| AppError::Internal(format!("Cannot prepare TLS certificate: {e}")))?,
        )
    } else {
        None
    };
    // Build the rustls config up front so a broken cert fails here with
    // a clear error instead of inside the spawned task.
    let tls_config: Option<rustls::ServerConfig> = cert_pair
        .as_ref()
        .map(crate::api::cert::server_config)
        .transpose()
        .map_err(|e| AppError::Internal(format!("Cannot build TLS configuration: {e}")))?;

    let state = crate::api::routes::ApiState {
        db: db.clone(),
        queue: std::sync::Arc::new(queue),
        cache_dir,
        window: pairing_window(&app),
        cert_pem: cert_pair.as_ref().map(|p| p.cert_pem.clone()),
    };
    // The share service's origin is the one browser origin allowed to read
    // responses: the demo page fetches this API cross-origin from there
    // (ARCHITECTURE §9). Read at start, so a changed URL applies on the
    // next start.
    let share_service_url = {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        let conn = guard.connection();
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'share_service_url'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
    };
    let router = crate::api::routes::router_with_state(state, lan, share_service_url);
    let app2 = app.clone();

    let log_addr = addr.clone();
    // Mark running synchronously: the frontend polls get_api_status right
    // after start returns, and on slow (mobile) devices the spawned task
    // may not have run yet — the UI then shows "stopped" and a second tap
    // fails with "already running". All fallible setup is done above, so
    // nothing after this point can fail before the task takes over.
    RUNNING.store(true, Ordering::Relaxed);
    // Pin the live address in the Android notification right away: the
    // spawned task below has not bound yet, but the listener already has.
    notify_android_api_state(&app, true, Some(&addr));
    // Advertise _printninja._tcp while LAN is reachable (mDNS is link-local, no internet exposure)
    refresh_mdns_advertise(&db);
    tauri::async_runtime::spawn(async move {
        let mut serves: Vec<tauri::async_runtime::JoinHandle<()>> = Vec::new();

        // Plain loopback listener: the PC's own UI (and tests) always
        // talk to this one, on both the loopback address and LAN mode's
        // port+1.
        {
            let mut stop = rx.clone();
            let server = axum::serve(
                local_listener,
                router
                    .clone()
                    .into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stop.wait_for(|v| *v).await;
            });
            serves.push(tauri::async_runtime::spawn(async move {
                if let Err(e) = server.await {
                    tracing::error!("API server (loopback) error: {e}");
                }
            }));
        }

        // The TLS listener for phones on the Wi-Fi (LAN mode only).
        // axum-server binds lazily inside `serve()`, so a busy port
        // surfaces there as the error logged below; the pre-check before
        // spawn already returns the common case to the UI.
        if let Some(config) = tls_config {
            let tls_addr: std::net::SocketAddr = format!("{host}:{port}")
                .parse()
                .expect("host and port were validated");
            let handle = axum_server::Handle::new();
            let server = axum_server::bind_rustls(
                tls_addr,
                axum_server::tls_rustls::RustlsConfig::from_config(std::sync::Arc::new(config)),
            )
            .handle(handle.clone());
            let mut stop = rx.clone();
            // Fire the graceful shutdown from a side task so the serve
            // task below can still be awaited by cleanup.
            tauri::async_runtime::spawn(async move {
                let _ = stop.wait_for(|v| *v).await;
                handle.graceful_shutdown(None);
            });
            serves.push(tauri::async_runtime::spawn(async move {
                if let Err(e) = server
                    .serve(router.into_make_service_with_connect_info::<std::net::SocketAddr>())
                    .await
                {
                    tracing::error!("API server (TLS) error: {e}");
                }
            }));
        }

        tracing::info!(
            "API server listening on {} (plain loopback {})",
            log_addr,
            local_addr
        );

        // Each listener runs until the shared stop signal or its own
        // error; when the last one is down, clean up.
        for serve in serves {
            let _ = serve.await;
        }

        RUNNING.store(false, Ordering::Relaxed);
        tracing::info!("API server stopped");
        // Stop mDNS advertise (link-local, no longer reachable)
        crate::discovery::stop_advertise();

        // Drop the address from the pinned notification: reached on an
        // explicit stop and on a listener error alike, since both end
        // with this task.
        notify_android_api_state(&app2, false, None);

        // Clean up managed state so a restart re-registers it.
        if let Some(handle) = app2.try_state::<ApiServerHandle>() {
            handle.reset();
        }
    });

    Ok(addr)
}

/// One HTTP round-trip as the Explorer shows it: status line plus the
/// raw body (pretty-printed by the UI).
#[derive(Debug, Clone, Serialize)]
pub struct ApiHttpResponse {
    pub status: u16,
    pub text: String,
}

/// Loopback guard for `api_request`: the URL must be a local http(s)
/// address on `127.0.0.0/8`, `::1` or `localhost`, so the command can
/// never be pointed at a remote host. Split out so tests can pin the
/// allow-list without an async runtime or a network.
fn loopback_url(url: &str) -> AppResult<reqwest::Url> {
    let parsed =
        reqwest::Url::parse(url).map_err(|e| AppError::Validation(format!("Bad URL: {e}")))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(AppError::Validation(format!(
            "Only http(s) URLs are reachable (got scheme '{}')",
            parsed.scheme()
        )));
    }
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    let host = host.trim_matches(|c| c == '[' || c == ']');
    let loopback = host == "localhost" || host == "::1" || host.starts_with("127.");
    if !loopback {
        return Err(AppError::Validation(format!(
            "Only loopback URLs are reachable from the Explorer (got '{host}')"
        )));
    }
    Ok(parsed)
}

/// The Explorer's HTTP client, in Rust rather than in the WebView.
///
/// The page is served from `https://tauri.localhost`, so its `fetch()` to
/// `http://127.0.0.1:<port>` is both cross-origin and mixed content. Two
/// independent blocks follow: the router sends no `Access-Control-Allow-Origin`
/// on a loopback bind (that header is for the opt-in LAN mode), and Android's
/// WebView refuses cleartext subresources from an https origin outright — so
/// every call died with "Failed to fetch" even though the server was
/// listening. From Rust there is no origin, no CORS and no mixed-content
/// check.
///
/// Loopback is the whole allow-list ([`loopback_url`]), so this command
/// cannot be turned into an open proxy.
#[tauri::command(rename_all = "snake_case")]
pub async fn api_request(
    method: String,
    url: String,
    headers: Option<std::collections::HashMap<String, String>>,
    body: Option<String>,
) -> AppResult<ApiHttpResponse> {
    let parsed = loopback_url(&url)?;
    let method = reqwest::Method::from_bytes(method.as_bytes())
        .map_err(|e| AppError::Validation(format!("Bad HTTP method: {e}")))?;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let mut req = client.request(method, parsed);
    if let Some(headers) = headers {
        for (name, value) in headers {
            req = req.header(name, value);
        }
    }
    if let Some(body) = body {
        req = req.body(body);
    }
    let res = req
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("Request failed: {e}")))?;
    let status = res.status().as_u16();
    let text = res.text().await.unwrap_or_default();
    Ok(ApiHttpResponse { status, text })
}

#[cfg(test)]
mod render_share_cmd_tests {
    use super::lan_ip;

    #[test]
    fn lan_ip_always_returns_something_routable_or_loopback() {
        assert!(!lan_ip().is_empty());
    }
}

#[cfg(test)]
mod api_request_tests {
    use super::loopback_url;

    #[test]
    fn accepts_every_loopback_spelling_the_explorer_uses() {
        for url in [
            "http://127.0.0.1:17717/v1/health",
            "http://127.0.0.1:17717/v1/jobs/12/retry",
            "http://localhost:17717/v1/openapi.json",
            "http://[::1]:17717/v1/metrics",
        ] {
            assert!(loopback_url(url).is_ok(), "{url} should be reachable");
        }
    }

    #[test]
    fn refuses_anything_that_is_not_local_http() {
        for url in [
            "http://example.com/v1/health",
            "https://example.com/v1/health",
            "http://192.168.1.4:17717/v1/health",
            "file:///etc/passwd",
            "http:///v1/health",
            "not a url",
        ] {
            assert!(loopback_url(url).is_err(), "{url} must be refused");
        }
    }
}

/// Probe a candidate provider the operator typed in: returns its
/// capabilities or a readable error. Used by the Devices UI "test"
/// button, and by the phone's PC-status banner for a saved pair (which
/// passes the pair's `name` so the error names the PC, not its address).
#[tauri::command]
pub async fn peer_capabilities(
    host: String,
    port: u16,
    secret: String,
    name: Option<String>,
) -> AppResult<crate::api::render_share::Capabilities> {
    // The stored pair's name ("Studio PC") reads better in an error than
    // its address; an unpaired candidate typed into the form has none.
    let name = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| host.clone());
    let pair = crate::api::peer_consume::RenderPair {
        id: String::new(),
        name,
        host,
        port,
        secret,
        fingerprint: String::new(),
        provider_id: String::new(),
        platform: String::new(),
        paired_at: String::new(),
        device_id: String::new(),
        replaced_stale: false,
    };
    crate::api::peer_consume::probe_fresh(&pair)
        .await
        .map(|(_, caps)| caps)
        .map_err(AppError::Validation)
}

/// Buy one render from a host/port/secret triple. The print pipeline
/// uses the stored pairs instead; this command exists so a future
/// caller (or a manual test) can prove the round-trip end to end.
#[tauri::command]
pub async fn peer_render_request(
    req: crate::api::peer_consume::PeerRenderArgs,
) -> AppResult<crate::api::render_share::PeerRenderResponse> {
    let pair = crate::api::peer_consume::RenderPair {
        id: String::new(),
        name: req.host.clone(),
        host: req.host,
        port: req.port,
        secret: req.secret,
        fingerprint: String::new(),
        provider_id: String::new(),
        platform: String::new(),
        paired_at: String::new(),
        device_id: String::new(),
        replaced_stale: false,
    };
    let job = crate::api::peer_consume::PeerRenderJob {
        // The caller supplies raw HTML deliberately, but the no-fetch
        // guarantee holds for every print: strip remote auto-load refs
        // (record data is the usual carrier, not the template).
        html: crate::render::handlebars::sanitize_html(&req.html),
        paper_w_mm: req.paper_w_mm,
        paper_h_mm: req.paper_h_mm,
        orientation: req.orientation,
        language: req.language,
        dpi: req.dpi.clamp(1, 1200),
        binarization: req.binarization.unwrap_or_default(),
    };
    crate::api::peer_consume::render_on(&pair, &job)
        .await
        .map(|o| crate::api::render_share::PeerRenderResponse {
            bytes_b64: {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD.encode(&o.bytes)
            },
            mime: o.mime,
            render_ms: o.render_ms,
        })
        .ok_or_else(|| AppError::Validation("peer render failed; see the provider's logs".into()))
}

/// Signals the listener to shut down and waits (bounded) until it has.
/// Graceful shutdown finishes asynchronously, so returning right away left
/// `RUNNING` true: the UI re-read the status, still saw "running", and a
/// stop-then-start (Settings → Devices) failed with "already running".
#[tauri::command]
pub async fn stop_api_server() -> AppResult<()> {
    if !RUNNING.load(Ordering::Relaxed) {
        return Ok(());
    }
    if let Ok(mut slot) = SHUTDOWN.lock() {
        if let Some(tx) = slot.take() {
            // Wake every listener's stop-waiter (plain + TLS in LAN mode).
            let _ = tx.send(true);
        }
    }
    for _ in 0..STOP_WAIT_STEPS {
        if !RUNNING.load(Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(STOP_WAIT_STEP_MS)).await;
    }
    // Ensure mDNS advertise is cleaned even if the server task already did
    crate::discovery::stop_advertise();
    Ok(())
}

/// Upper bound for `stop_api_server` to wait: 100 x 50 ms = 5 s.
const STOP_WAIT_STEPS: u32 = 100;
const STOP_WAIT_STEP_MS: u64 = 50;

/// What Settings → Devices shows: whether this device answers peer
/// renders, and how many phones are paired. Per-device tokens replaced
/// the shared secret, so there is no secret to report — only the count.
#[derive(Debug, Clone, Serialize)]
pub struct RenderShareStatus {
    pub enabled: bool,
    pub secret_set: bool,
    pub port: u16,
    pub lan_access: bool,
    /// Whether the local API server is up right now. Sharing only works
    /// while it is, so the UI shows "on" only when this and `lan_access`
    /// are both true.
    pub running: bool,
    /// Phones currently paired with this PC.
    pub paired_count: usize,
}

#[tauri::command]
pub fn get_render_status(db: State<DbState>) -> AppResult<RenderShareStatus> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let conn = guard.connection();
    let status = api_status_from_db(conn, RUNNING.load(Ordering::Relaxed));
    let enabled = bool_from_conn(conn, "render_share_enabled", false);
    let paired_count: usize = conn
        .query_row("SELECT COUNT(*) FROM paired_devices", [], |r| {
            r.get::<_, i64>(0)
        })
        .map(|n| n.max(0) as usize)
        .unwrap_or(0);
    Ok(RenderShareStatus {
        enabled,
        secret_set: paired_count > 0,
        port: status.port,
        lan_access: status.lan_access,
        running: status.running,
        paired_count,
    })
}

/// Flip render sharing. Pairing codes do the introduction now, so there
/// is no shared secret to mint — enabling just flips the toggle. The
/// return stays a `String` for IPC compatibility and is always empty.
#[tauri::command(rename_all = "snake_case")]
pub fn set_render_sharing(db: State<DbState>, enabled: bool) -> AppResult<String> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    crate::commands::settings::write_setting(
        guard.connection(),
        "render_share_enabled",
        if enabled { "true" } else { "false" },
    )?;
    drop(guard);
    refresh_mdns_advertise(&db);
    Ok(String::new())
}

// ── Pairing codes (PC side + phone side) ──────────────────────────────

/// Shared pairing window, managed once in Tauri state so the HTTP routes
/// (`ApiState::window`) and the commands below open and claim the same
/// window. `launch_server` reuses the managed copy when it builds the
/// router.
pub struct PairingState {
    pub window: std::sync::Arc<std::sync::Mutex<Option<crate::api::pair_code::PairingWindow>>>,
}

impl Default for PairingState {
    fn default() -> Self {
        PairingState {
            window: std::sync::Arc::new(std::sync::Mutex::new(None)),
        }
    }
}

fn pairing_window(
    app: &AppHandle,
) -> std::sync::Arc<std::sync::Mutex<Option<crate::api::pair_code::PairingWindow>>> {
    if let Some(state) = app.try_state::<PairingState>() {
        return state.window.clone();
    }
    let fresh = PairingState::default();
    let window = fresh.window.clone();
    // `manage` fails only when already managed (a concurrent start); the
    // returned clone still points at an equivalent fresh window then.
    let _ = app.manage(fresh);
    app.try_state::<PairingState>()
        .map(|s| s.window.clone())
        .unwrap_or(window)
}

/// What `start_pairing` / `get_pairing_state` report: the code to show,
/// seconds until it expires, and where the phone can reach this PC.
#[derive(Debug, Clone, Serialize)]
pub struct PairingStatePayload {
    pub open: bool,
    pub code: String,
    pub expires_in: u64,
    pub host: String,
    pub port: u16,
}

fn pairing_status_locked(
    db: &DbState,
    window: &Option<crate::api::pair_code::PairingWindow>,
) -> PairingStatePayload {
    let now = std::time::Instant::now();
    let (code, expires_in, open) = match window {
        Some(w) if !w.is_expired(now) && !w.is_locked() => {
            let left = crate::api::pair_code::pairing_ttl()
                .checked_sub(now.duration_since(w.opened()))
                .map(|d| d.as_secs())
                .unwrap_or(0);
            // Plain 8 characters, no dash: the display form is the code.
            (w.code().to_string(), left, true)
        }
        _ => (String::new(), 0, false),
    };
    let (host, port) = db
        .lock()
        .ok()
        .map(|guard| {
            let conn = guard.connection();
            (lan_ip(), port_from_conn(conn, "api_port", 17717))
        })
        .unwrap_or_else(|| ("127.0.0.1".into(), 17717));
    PairingStatePayload {
        open,
        code,
        expires_in,
        host,
        port,
    }
}

/// Open a pairing window and return the code to show. Replaces any
/// open window (one active code at a time). Valid 90 s by default
/// (`PRINTNINJA_PAIRING_TTL_SECS` overrides). Needs sharing on — the
/// claim route refuses while it is off.
#[tauri::command]
pub fn start_pairing(
    db: State<DbState>,
    pairing: State<PairingState>,
) -> AppResult<PairingStatePayload> {
    {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        if !bool_from_conn(guard.connection(), "render_share_enabled", false) {
            return Err(AppError::Validation(
                "render sharing is not enabled on this device".into(),
            ));
        }
    }
    let code = crate::api::pair_code::generate_code();
    {
        let mut guard = pairing
            .window
            .lock()
            .map_err(|_| AppError::Internal("pairing state locked".into()))?;
        *guard = Some(crate::api::pair_code::PairingWindow::new(
            code,
            std::time::Instant::now(),
        ));
    }
    let guard = pairing
        .window
        .lock()
        .map_err(|_| AppError::Internal("pairing state locked".into()))?;
    Ok(pairing_status_locked(db.inner(), &guard))
}

/// Close the pairing window without claiming it.
#[tauri::command]
pub fn cancel_pairing(pairing: State<PairingState>) -> AppResult<()> {
    pairing
        .window
        .lock()
        .map(|mut guard| *guard = None)
        .map_err(|_| AppError::Internal("pairing state locked".into()))
}

/// What the PC panel shows right now: the code, seconds left, and the
/// PC's address. The panel polls this while open and regenerates when
/// the countdown ends.
#[tauri::command]
pub fn get_pairing_state(
    db: State<DbState>,
    pairing: State<PairingState>,
) -> AppResult<PairingStatePayload> {
    let guard = pairing
        .window
        .lock()
        .map_err(|_| AppError::Internal("pairing state locked".into()))?;
    Ok(pairing_status_locked(db.inner(), &guard))
}

/// One row of the PC's "Paired phones" list. `name` is what the phone
/// reported; `display_name` is the PC user's rename and wins.
#[derive(Debug, Clone, Serialize)]
pub struct PairedDeviceRow {
    pub id: String,
    pub name: String,
    pub display_name: Option<String>,
    pub platform: String,
    pub paired_at: String,
    pub last_seen_at: String,
    /// Whether this phone may use the main routes. Render-only when false.
    pub can_print: bool,
    /// Account both devices were signed in to at claim time (ARCHITECTURE §9).
    /// `None` predates the check — and guests never have one.
    pub account_id: Option<String>,
    /// `owner` or `guest` (ARCHITECTURE §9). Guests pair by invite.
    pub role: String,
    /// Invite expiry for guests (RFC-3339); `None` never expires.
    pub expires_at: Option<String>,
}

#[tauri::command]
pub fn list_paired_devices(db: State<DbState>) -> AppResult<Vec<PairedDeviceRow>> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let mut stmt = guard.connection().prepare(
        "SELECT id, name, display_name, platform, paired_at, last_seen_at, can_print,
                account_id, role, expires_at
         FROM paired_devices ORDER BY paired_at DESC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(PairedDeviceRow {
                id: row.get(0)?,
                name: row.get(1)?,
                display_name: row.get(2)?,
                platform: row.get(3)?,
                paired_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                can_print: row.get(6)?,
                account_id: row.get(7)?,
                role: row.get(8)?,
                expires_at: row.get(9)?,
            })
        })?
        .filter_map(Result::ok)
        .collect();
    Ok(rows)
}

/// Remove one paired phone. Its token fails with 401 on its next request.
#[tauri::command(rename_all = "snake_case")]
pub fn revoke_paired_device(db: State<DbState>, id: String) -> AppResult<()> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let n = guard
        .connection()
        .execute("DELETE FROM paired_devices WHERE id = ?1", [&id])?;
    if n == 0 {
        return Err(AppError::NotFound(format!("paired phone '{id}' not found")));
    }
    Ok(())
}

/// Remove every paired phone ("Remove all phones" in the UI).
#[tauri::command]
pub fn clear_paired_devices(db: State<DbState>) -> AppResult<u64> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let n = guard
        .connection()
        .execute("DELETE FROM paired_devices", [])?;
    Ok(n as u64)
}

/// Rename a paired phone. The PC's name wins and survives re-pairing;
/// an empty name clears the override.
#[tauri::command(rename_all = "snake_case")]
pub fn rename_paired_device(
    db: State<DbState>,
    id: String,
    name: String,
) -> AppResult<PairedDeviceRow> {
    let cleaned = clean_display_name(&name)?;
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let conn = guard.connection();
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM paired_devices WHERE id = ?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if exists == 0 {
        return Err(AppError::NotFound(format!("paired phone '{id}' not found")));
    }
    match cleaned {
        None => {
            conn.execute(
                "UPDATE paired_devices SET display_name = NULL WHERE id = ?1",
                [&id],
            )?;
        }
        Some(display) => {
            conn.execute(
                "UPDATE paired_devices SET display_name = ?1 WHERE id = ?2",
                [&display, &id],
            )?;
        }
    }
    Ok(conn.query_row(
        "SELECT id, name, display_name, platform, paired_at, last_seen_at, can_print,
                account_id, role, expires_at
         FROM paired_devices WHERE id = ?1",
        [&id],
        |row| {
            Ok(PairedDeviceRow {
                id: row.get(0)?,
                name: row.get(1)?,
                display_name: row.get(2)?,
                platform: row.get(3)?,
                paired_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                can_print: row.get(6)?,
                account_id: row.get(7)?,
                role: row.get(8)?,
                expires_at: row.get(9)?,
            })
        },
    )?)
}

/// Allow or forbid printing for one paired phone. Render-only phones
/// keep rendering (the peer gate never consults this flag); the main
/// routes refuse them with 403. Unknown ids 404 like the rename below.
#[tauri::command(rename_all = "snake_case")]
pub fn set_paired_can_print(
    db: State<DbState>,
    id: String,
    can_print: bool,
) -> AppResult<PairedDeviceRow> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let conn = guard.connection();
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM paired_devices WHERE id = ?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if exists == 0 {
        return Err(AppError::NotFound(format!("paired phone '{id}' not found")));
    }
    conn.execute(
        "UPDATE paired_devices SET can_print = ?1 WHERE id = ?2",
        rusqlite::params![can_print as i64, id],
    )?;
    Ok(conn.query_row(
        "SELECT id, name, display_name, platform, paired_at, last_seen_at, can_print,
                account_id, role, expires_at
         FROM paired_devices WHERE id = ?1",
        [&id],
        |row| {
            Ok(PairedDeviceRow {
                id: row.get(0)?,
                name: row.get(1)?,
                display_name: row.get(2)?,
                platform: row.get(3)?,
                paired_at: row.get(4)?,
                last_seen_at: row.get(5)?,
                can_print: row.get(6)?,
                account_id: row.get(7)?,
                role: row.get(8)?,
                expires_at: row.get(9)?,
            })
        },
    )?)
}

/// One guest invite (ARCHITECTURE §9). The code itself is shown
/// once at mint time and never stored — only its hash.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PairingInviteRow {
    pub id: String,
    pub expires_at: String,
    pub uses_left: Option<i64>,
    pub can_print: bool,
    pub created_at: String,
    pub created_by: Option<String>,
}

/// The minted invite, including the code — returned once, never again.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NewPairingInvite {
    #[serde(flatten)]
    pub row: PairingInviteRow,
    pub code: String,
}

/// Mint a guest invite code. Anyone holding it pairs as a guest — no
/// account, no window — until it expires or runs out of uses.
#[tauri::command(rename_all = "snake_case")]
pub fn create_pairing_invite(
    db: State<DbState>,
    expires_in_hours: Option<u32>,
    max_uses: Option<i64>,
    can_print: Option<bool>,
) -> AppResult<NewPairingInvite> {
    let hours = expires_in_hours.unwrap_or(24).clamp(1, 24 * 30);
    if max_uses.is_some_and(|n| n < 1) {
        return Err(AppError::Validation("max_uses must be at least 1".into()));
    }
    let code = crate::api::pair_code::generate_code();
    let hash = crate::api::pair_code::token_hash(&code);
    let now = chrono::Utc::now();
    let expires_at = (now + chrono::Duration::hours(hours as i64))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let created_at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let id = uuid::Uuid::new_v4().to_string();
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let conn = guard.connection();
    let created_by: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'share_user_id'",
            [],
            |r| r.get(0),
        )
        .ok()
        .filter(|s: &String| !s.trim().is_empty());
    conn.execute(
        "INSERT INTO pairing_invites
           (id, code_hash, created_at, expires_at, uses_left, can_print, created_by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            id,
            hash,
            created_at,
            expires_at,
            max_uses,
            i64::from(can_print.unwrap_or(true)),
            created_by,
        ],
    )?;
    Ok(NewPairingInvite {
        row: PairingInviteRow {
            id,
            expires_at,
            uses_left: max_uses,
            can_print: can_print.unwrap_or(true),
            created_at,
            created_by,
        },
        code,
    })
}

/// Active and spent guest invites, newest first. Codes are never listed.
#[tauri::command]
pub fn list_pairing_invites(db: State<DbState>) -> AppResult<Vec<PairingInviteRow>> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let mut stmt = guard.connection().prepare(
        "SELECT id, expires_at, uses_left, can_print, created_at, created_by
         FROM pairing_invites ORDER BY created_at DESC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(PairingInviteRow {
                id: row.get(0)?,
                expires_at: row.get(1)?,
                uses_left: row.get(2)?,
                can_print: row.get(3)?,
                created_at: row.get(4)?,
                created_by: row.get(5)?,
            })
        })?
        .filter_map(Result::ok)
        .collect();
    Ok(rows)
}

/// Delete a guest invite. Pairs it already minted keep working until
/// their own expiry — revoking future redemptions, not past ones. (To
/// cut a guest off, remove the phone.)
#[tauri::command(rename_all = "snake_case")]
pub fn revoke_pairing_invite(db: State<DbState>, id: String) -> AppResult<()> {
    let guard = db
        .lock()
        .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
    let n = guard
        .connection()
        .execute("DELETE FROM pairing_invites WHERE id = ?1", [&id])?;
    if n == 0 {
        return Err(AppError::NotFound(format!("invite '{id}' not found")));
    }
    Ok(())
}

/// Trimmed rename, capped at 64 characters. `None` clears the override
/// (empty input). Pure so tests pin it without a Tauri runtime.
fn clean_display_name(name: &str) -> AppResult<Option<String>> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > 64 {
        return Err(AppError::Validation(
            "phone name must be 1–64 characters".into(),
        ));
    }
    Ok(Some(trimmed.to_string()))
}

#[cfg(test)]
mod paired_device_tests {
    use super::{claim_display_name, clean_display_name};

    #[test]
    fn rename_sets_trims_caps_and_clears_on_empty() {
        assert_eq!(
            clean_display_name("  Shop Phone ").unwrap(),
            Some("Shop Phone".into())
        );
        assert_eq!(clean_display_name("").unwrap(), None);
        assert_eq!(clean_display_name("   ").unwrap(), None);
        assert!(clean_display_name(&"n".repeat(64)).is_ok());
        assert!(clean_display_name(&"n".repeat(65)).is_err());
    }

    #[test]
    fn claim_uses_the_picked_handle_then_the_device_name() {
        assert_eq!(
            claim_display_name(Some("  sam  ".into())),
            "sam".to_string()
        );
        assert_eq!(claim_display_name(Some("x".repeat(100))).len(), 64);
        // Absent or blank: the generic name the PC has always shown.
        assert_eq!(claim_display_name(None), super::phone_name());
        assert_eq!(claim_display_name(Some("   ".into())), super::phone_name());
    }
}
/// This phone's stable id, minted once: the PC stores it as
/// `paired_devices.id`, so re-pairing replaces the row.
/// Normalize a paired host for identity comparison: cosmetic
/// differences (`PC.local` vs `pc.local`, `[::1]`, a trailing dot) must
/// not fork one machine into two pairs.
fn norm_pair_host(host: &str) -> String {
    host.trim()
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_lowercase()
}

fn pair_addr_key(host: &str, port: u16) -> String {
    format!("{}:{port}", norm_pair_host(host))
}

/// Merge a fresh pair into the stored list: the same provider (moved
/// address) or the same address (reset PC with a new provider id)
/// replaces. The returned pair carries `replaced_stale` when a
/// differently-identified entry died — the phone announces that instead
/// of leaving a dead row to fail mysteriously later.
fn merge_pair(
    mut pairs: Vec<crate::api::peer_consume::RenderPair>,
    mut pair: crate::api::peer_consume::RenderPair,
) -> (
    Vec<crate::api::peer_consume::RenderPair>,
    crate::api::peer_consume::RenderPair,
) {
    let key = pair_addr_key(&pair.host, pair.port);
    let mut replaced_stale = false;
    pairs.retain(|e| {
        let same = e.provider_id == pair.provider_id || pair_addr_key(&e.host, e.port) == key;
        if same && e.provider_id != pair.provider_id {
            replaced_stale = true;
        }
        !same
    });
    pair.replaced_stale = replaced_stale;
    pairs.push(pair.clone());
    (pairs, pair)
}

fn phone_device_id(conn: &rusqlite::Connection) -> rusqlite::Result<String> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'device_id'",
            [],
            |r| r.get(0),
        )
        .ok()
        .filter(|s: &String| !s.is_empty());
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('device_id', ?1)
         ON CONFLICT(key) DO NOTHING",
        [&id],
    )?;
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'device_id'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or(id))
}

/// This device's display name for the claim. Best effort, no native
/// lookup: a generic name on phones, the host name on PCs.
pub fn phone_name() -> String {
    #[cfg(target_os = "android")]
    {
        "Android phone".into()
    }
    #[cfg(target_os = "ios")]
    {
        "iPhone".into()
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        device_name()
    }
}

#[derive(Debug, Clone, Deserialize)]
struct HelloReply {
    protocol: u32,
    provider_id: String,
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    platform: String,
    port: u16,
    /// Discovery only; older PCs omit it. The claim is tried either way —
    /// a guest invite needs no open window.
    #[serde(default)]
    #[allow(dead_code)]
    window_open: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct ClaimReply {
    provider_id: String,
    provider_name: String,
    provider_platform: String,
    port: u16,
    token: String,
    paired_at: String,
    /// The id the PC wrote the row under — minted by the PC for fresh
    /// claims. PCs that predate server-minted ids omit it; the phone
    /// then keeps the id it sent.
    #[serde(default)]
    device_id: Option<String>,
}

/// Internal sentinel from `claim_at`: the PC predates server-minted
/// device ids and rejected the empty `device_id` a fresh claim now
/// sends. `pair_with_code` retries once with the phone's local id (the
/// old protocol) — only for fresh claims, never re-pairs.
const DEVICE_ID_REQUIRED: &str = "pairing:device_id_required";

/// The phone's pairing-time dial: permissive on purpose. Pairing happens
/// before this phone trusts anything on the link — the PC's cert is
/// fetched over this same unverified channel — so strict TLS would
/// deadlock first contact. The link is still encrypted, and what
/// authorizes the pair is the code the user types (never read from the
/// wire), so a first-contact MITM still cannot forge a pair. The
/// pinned-cert client (`peer_consume::client_for`) takes over for every
/// request after pairing.
fn pair_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .danger_accept_invalid_hostnames(true)
        .connect_timeout(std::time::Duration::from_millis(400))
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|e| format!("http client failed: {e}"))
}

async fn hello_at(client: &reqwest::Client, host: &str, port: u16) -> Option<(String, HelloReply)> {
    if !crate::api::peer_consume::is_private_host(host) {
        return None;
    }
    // The PC's phone-facing port serves TLS; `dial_host` brackets IPv6.
    let reply: HelloReply = client
        .get(format!(
            "https://{}:{port}/v1/pair/hello",
            crate::api::peer_consume::dial_host(host)
        ))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    if reply.protocol != crate::api::render_share::PROTOCOL_VERSION || reply.provider_id.is_empty()
    {
        return None;
    }
    Some((host.to_string(), reply))
}

/// Probe the phone's own /24 for sharing PCs (ARCHITECTURE §9): 254
/// hosts, ~64 at a time, 400 ms timeout — a second or two.
/// Returns each answering host with its hello reply. An answer means
/// sharing is on, not that a window is open — the claim decides that,
/// so guest invites need no window to be found.
async fn probe_subnet(port: u16) -> Vec<(String, HelloReply)> {
    let lan = lan_ip();
    let prefix = lan.rsplit_once('.').map(|(p, _)| p.to_string());
    let Some(prefix) = prefix else {
        return Vec::new();
    };
    let Ok(client) = pair_client() else {
        return Vec::new();
    };
    let client = std::sync::Arc::new(client);
    let mut found = Vec::new();
    // Borrow the client across chunks; each chunk probes up to 64 hosts
    // concurrently so a dead subnet costs ~4 × 400 ms, not 254 × 400 ms.
    let hosts: Vec<String> = (1u16..=254).map(|i| format!("{prefix}.{i}")).collect();
    for chunk in hosts.chunks(64) {
        let mut set = tokio::task::JoinSet::new();
        for host in chunk {
            let (client, host, port) = (client.clone(), host.clone(), port);
            set.spawn(async move { hello_at(&client, &host, port).await });
        }
        while let Some(done) = set.join_next().await {
            if let Ok(Some(hit)) = done {
                found.push(hit);
            }
        }
        if !found.is_empty() {
            // Keep the first batch of answers: with several PCs open, the
            // code is tried on each in turn below.
            break;
        }
    }
    found
}

/// What one claim attempt carries: endpoint, code, and this phone's
/// identity for the PC's registry.
struct ClaimTarget<'a> {
    host: &'a str,
    port: u16,
    code: &'a str,
    /// May be empty: a fresh claim lets the PC mint the id. Re-pairs
    /// carry the stored id plus their token proof below.
    device_id: &'a str,
    account_id: &'a str,
    service_url: &'a str,
    device_name: &'a str,
    /// The token this phone already holds for `device_id` — the
    /// re-pair proof the PC's anti-squatting gate checks (hashed).
    previous_token: Option<&'a str>,
}

async fn claim_at(
    client: &reqwest::Client,
    target: &ClaimTarget<'_>,
) -> Result<ClaimReply, String> {
    // TLS like every phone→PC dial; the target host is already
    // bracket-stripped, so re-bracket for IPv6.
    let res = client
        .post(format!(
            "https://{}:{port}/v1/pair/claim",
            crate::api::peer_consume::dial_host(target.host),
            port = target.port
        ))
        .json(&serde_json::json!({
            "protocol": crate::api::render_share::PROTOCOL_VERSION,
            "code": target.code,
            "device_id": target.device_id,
            "device_name": target.device_name,
            "platform": std::env::consts::OS,
            "account_id": target.account_id,
            "service_url": target.service_url,
            "previous_token": target.previous_token,
        }))
        .send()
        .await
        .map_err(|e| {
            crate::api::peer_consume::describe_no_answer_for(
                &phone_name(),
                target.host,
                target.port,
                &e,
            )
        })?;
    let status = res.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err("Update PrintNinja on your PC, then pair again.".into());
    }
    // Account refusals (ARCHITECTURE §9) share 403 with "not open": the body's `code`
    // tells them apart. Read it before the generic branch below.
    if status == reqwest::StatusCode::FORBIDDEN {
        let code = res
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_string))
            .unwrap_or_default();
        return Err(match code.as_str() {
            "different_account" => {
                "That PC is signed in to a different account. Sign in to the same account on both, then pair again.".into()
            }
            "pc_sign_in_required" => {
                "Sign in to your account on that PC first, then pair again.".into()
            }
            _ => "Pairing is not open on that PC. Tap Pair a phone on it first.".into(),
        });
    }
    if status == reqwest::StatusCode::GONE {
        return Err("That code expired. Ask the PC for a new one.".into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("Too many wrong codes. Ask the PC for a new one.".into());
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        let left = res
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v.get("attempts_left").and_then(|n| n.as_u64()))
            .map(|n| format!(" ({n} tries left)"))
            .unwrap_or_default();
        return Err(format!("Wrong code{left}. Check the PC and try again."));
    }
    if status == reqwest::StatusCode::CONFLICT {
        // The id this phone claimed is already bound to a different
        // device on that PC, and this claim did not prove that row's
        // token. Falling back to a fresh id here would be the identity
        // squat the PC's gate exists to stop — surface it instead.
        return Err(
            "That pairing is already bound to a different device on that PC. Remove the old pairing there, or re-pair from the device that holds it.".into(),
        );
    }
    if !status.is_success() {
        // Guest misses carry their own code (a mistyped, revoked, or
        // owner-window code with no account behind it): surface the
        // guidance, not the raw envelope. The body reads once — json
        // and text both consume it.
        if status == reqwest::StatusCode::BAD_REQUEST {
            let detail = res.text().await.unwrap_or_default();
            // PCs that predate server-minted ids still require a
            // client-chosen id: the caller retries once with the
            // phone's local id (the old protocol).
            if detail.contains("device_id is required") {
                return Err(DEVICE_ID_REQUIRED.to_string());
            }
            let is_guest_miss = serde_json::from_str::<serde_json::Value>(&detail)
                .ok()
                .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_string))
                .is_some_and(|code| code == "guest_invite_required");
            if is_guest_miss {
                return Err("That code did not match any guest invite. Ask the PC owner for an invite code — the 90-second code needs a signed-in account.".into());
            }
            return Err(format!("Pairing failed ({status}): {detail}"));
        }
        let detail = res.text().await.unwrap_or_default();
        return Err(format!("Pairing failed ({status}): {detail}"));
    }
    res.json::<ClaimReply>()
        .await
        .map_err(|e| format!("The PC sent an unreadable reply: {e}"))
}

/// Pair this phone with a PC using the 8-character code (plan §5.6).
///
/// Without `host`, probes the phone's own /24 for PCs with an open
/// window; with `host` (Advanced: enter the PC's address), claims that
/// PC directly. Re-pairing the same PC (same `provider_id`) replaces the
/// old entry. Stores the `RenderPair` in `render_pairs` and returns it.
#[tauri::command(rename_all = "snake_case")]
pub async fn pair_with_code(
    app: AppHandle,
    db: State<'_, DbState>,
    code: String,
    host: Option<String>,
    port: Option<u16>,
    device_name: Option<String>,
) -> AppResult<crate::api::peer_consume::RenderPair> {
    let normalized = crate::api::pair_code::normalize_code(&code);
    if !crate::api::pair_code::valid_format(&normalized) {
        return Err(AppError::Validation(
            "Enter the 8-character code shown on the PC.".into(),
        ));
    }
    // The name the PC lists this phone under: the handle the person
    // picked, falling back to the generic device name. Trimmed and
    // capped; the server truncates and defaults the rest.
    let display_name = claim_display_name(device_name);
    let client = pair_client().map_err(AppError::Internal)?;
    // Our stable id, kept for PCs that predate server-minted ids (the
    // 400 fallback below) and for replies that omit the minted id.
    let device_id = {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        phone_device_id(guard.connection()).map_err(|e| AppError::Internal(e.to_string()))?
    };
    // Same-account pairing (ARCHITECTURE §9) plus guests (ARCHITECTURE §9):
    // the phone always sends whatever account it has — possibly none —
    // and the PC decides. Requiring sign-in here would lock out guests
    // before the server ever sees the code.
    let (account_id, service_url) = {
        let guard = db
            .lock()
            .map_err(|_| AppError::Internal("DB lock poisoned".into()))?;
        let conn = guard.connection();
        let account: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'share_user_id'",
                [],
                |r| r.get(0),
            )
            .ok()
            .filter(|s: &String| !s.trim().is_empty());
        let url: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'share_service_url'",
                [],
                |r| r.get(0),
            )
            .ok()
            .filter(|s: &String| !s.trim().is_empty());
        (account.unwrap_or_default(), url.unwrap_or_default())
    };
    // Candidate PCs: the typed address, or whoever answers the probe.
    // The host is always the address that answered — never anything in
    // a payload (plan §5.3.3).
    let mut candidates: Vec<(String, u16)> = Vec::new();
    if let Some(h) = host.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()) {
        let (h, p) = h
            .rsplit_once(':')
            .and_then(|(hh, pp)| pp.parse::<u16>().ok().map(|p| (hh.to_string(), p)))
            .map(|(hh, p)| (hh.trim_matches(|c| c == '[' || c == ']').to_string(), p))
            .unwrap_or_else(|| {
                (
                    h.trim_matches(|c| c == '[' || c == ']').to_string(),
                    port.unwrap_or(17717),
                )
            });
        if p == 0 {
            return Err(AppError::Validation("Port must be 1–65535.".into()));
        }
        if !crate::api::peer_consume::is_private_host(&h) {
            return Err(AppError::Validation(
                "That address is not on your local network.".into(),
            ));
        }
        candidates.push((h, p));
    } else {
        let probe_port = port.unwrap_or_else(|| port_from_settings(db.inner(), "api_port", 17717));
        for (h, reply) in probe_subnet(probe_port).await {
            candidates.push((h.clone(), reply.port));
        }
        // Manual-address fallback when the probe finds nothing (non-/24
        // subnets, client isolation, non-default ports).
        if candidates.is_empty() {
            return Err(AppError::Validation(
                "Could not find your PC. Check it is on the same Wi-Fi with sharing on, then try Advanced: enter its address.".into(),
            ));
        }
    }
    // Stored pairs, read once: a re-pair of a PC we already know claims
    // with that row's stored device id plus its token as proof, so the
    // PC's anti-squatting gate lets it replace its own row. A PC we do
    // not know claims with an empty id — the PC mints one and returns
    // it.
    let stored_pairs: Vec<crate::api::peer_consume::RenderPair> = {
        let raw: Option<String> = db.lock().ok().and_then(|g| {
            g.connection()
                .query_row(
                    "SELECT value FROM settings WHERE key = 'render_pairs'",
                    [],
                    |r| r.get(0),
                )
                .ok()
        });
        raw.as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default()
    };
    let mut last_err = String::new();
    for (h, p) in &candidates {
        let existing = stored_pairs
            .iter()
            .find(|pair| pair_addr_key(h, *p) == pair_addr_key(&pair.host, pair.port))
            .filter(|pair| !pair.device_id.is_empty());
        let (claim_id, proof): (&str, Option<&str>) = match existing {
            Some(pair) => (pair.device_id.as_str(), Some(pair.secret.as_str())),
            None => ("", None),
        };
        let target = ClaimTarget {
            host: h,
            port: *p,
            code: &normalized,
            device_id: claim_id,
            account_id: &account_id,
            service_url: &service_url,
            device_name: &display_name,
            previous_token: proof,
        };
        let outcome = claim_at(&client, &target).await;
        let outcome = match outcome {
            // Old PCs reject the empty fresh-claim id: retry once with
            // the phone's local id (the old protocol) so pairing with an
            // un-upgraded PC still works.
            Err(e) if e == DEVICE_ID_REQUIRED && claim_id.is_empty() => {
                let target = ClaimTarget {
                    host: h,
                    port: *p,
                    code: &normalized,
                    device_id: &device_id,
                    account_id: &account_id,
                    service_url: &service_url,
                    device_name: &display_name,
                    previous_token: None,
                };
                claim_at(&client, &target).await
            }
            other => other,
        };
        match outcome {
            Ok(reply) => {
                // The PC's minted id wins; old PCs omit it, in which
                // case the id we sent (or the local one) stands.
                let claimed_id = reply
                    .device_id
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| device_id.clone());
                let pair = crate::api::peer_consume::RenderPair {
                    id: reply.provider_id.clone(),
                    name: reply.provider_name.clone(),
                    host: h.clone(),
                    port: reply.port,
                    secret: reply.token.clone(),
                    fingerprint: crate::api::pairing::fingerprint(&reply.token),
                    provider_id: reply.provider_id.clone(),
                    platform: reply.provider_platform.clone(),
                    paired_at: reply.paired_at.clone(),
                    device_id: claimed_id,
                    replaced_stale: false,
                };
                // Re-pairing the same PC replaces the old row — including
                // a reset one under a new provider id at the same
                // address — and the flag tells the phone to say so.
                let (pairs, pair) = merge_pair(stored_pairs.clone(), pair);
                if let Ok(guard) = db.lock() {
                    let _ = crate::commands::settings::write_setting(
                        guard.connection(),
                        "render_pairs",
                        &serde_json::to_string(&pairs).unwrap_or_default(),
                    );
                }
                // Prove the token works straight away (capabilities
                // probe); a failure here does not fail pairing — the
                // Devices list re-tests on demand.
                let _ = crate::api::peer_consume::probe_fresh(&pair).await;
                let _ = app;
                return Ok(pair);
            }
            Err(e) => last_err = e,
        }
    }
    Err(AppError::Validation(if last_err.is_empty() {
        "Could not find your PC. Check it shows a code, is on the same Wi-Fi, then try Advanced: enter its address.".into()
    } else {
        last_err
    }))
}

/// The name the PC lists a newly paired phone under: the handle the
/// person picked, or the generic device name when none was sent.
pub fn claim_display_name(device_name: Option<String>) -> String {
    let picked = device_name
        .unwrap_or_default()
        .trim()
        .chars()
        .take(64)
        .collect::<String>();
    if picked.is_empty() {
        phone_name()
    } else {
        picked
    }
}

/// This PC's display name for pairing.
pub fn device_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .chain(std::fs::read_to_string("/etc/hostname").ok())
        .map(|n| n.trim().to_string())
        .find(|n| !n.is_empty())
        .unwrap_or_else(|| "PrintNinja PC".into())
}

/// This device's LAN address for pairing. A UDP "connect" sends
/// no packets — it only asks the OS which interface would route out —
/// so this works offline and needs no new dependency.
pub fn lan_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

/// Bind a TCP listener synchronously so a busy port returns a clear
/// error to the caller instead of failing silently inside a spawned
/// task. Split out so tests can pin the busy-port message without a
/// Tauri runtime.
pub fn bind_addr(addr: &str) -> AppResult<tokio::net::TcpListener> {
    let listener = std::net::TcpListener::bind(addr)
        .map_err(|e| AppError::Internal(format!("Cannot bind {addr}: {e}")))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    tokio::net::TcpListener::from_std(listener)
        .map_err(|e| AppError::Internal(format!("Listener setup failed: {e}")))
}

/// Spawn helper kept public so tests can start an ephemeral server.
pub fn spawn_test_server(port: u16) -> std::io::Result<(tokio::net::TcpListener, String)> {
    let addr = format!("127.0.0.1:{}", port);
    let listener = std::net::TcpListener::bind(&addr)?;
    listener.set_nonblocking(true)?;
    let listener = tokio::net::TcpListener::from_std(listener)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok((listener, addr))
}

#[cfg(test)]
mod pair_merge_tests {
    use super::*;
    use crate::api::peer_consume::RenderPair;

    fn pair(provider: &str, host: &str, port: u16) -> RenderPair {
        RenderPair {
            id: provider.into(),
            name: provider.into(),
            host: host.into(),
            port,
            secret: "s".into(),
            fingerprint: String::new(),
            provider_id: provider.into(),
            platform: String::new(),
            paired_at: String::new(),
            device_id: String::new(),
            replaced_stale: false,
        }
    }

    #[test]
    fn host_normalization_kills_cosmetic_dupes() {
        assert_eq!(norm_pair_host("  PC.local. "), "pc.local");
        assert_eq!(norm_pair_host("[::1]"), "::1");
        assert_eq!(norm_pair_host("192.168.1.9"), "192.168.1.9");
        assert_eq!(
            pair_addr_key("PC.LOCAL.", 17717),
            pair_addr_key("pc.local", 17717)
        );
        assert_ne!(
            pair_addr_key("pc.local", 17717),
            pair_addr_key("pc.local", 17718)
        );
    }

    #[test]
    fn same_provider_replaces_silently_on_moved_address() {
        let (pairs, merged) = merge_pair(
            vec![pair("a", "192.168.1.9", 17717)],
            pair("a", "192.168.1.20", 17717),
        );
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].host, "192.168.1.20");
        assert!(!merged.replaced_stale, "same PC moving is not a reset");
    }

    #[test]
    fn same_address_new_provider_replaces_and_says_so() {
        let (pairs, merged) = merge_pair(
            vec![pair("old", "192.168.1.9", 17717)],
            pair("new", "192.168.1.9", 17717),
        );
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].provider_id, "new");
        assert!(merged.replaced_stale, "the PC was reset or reinstalled");
    }

    #[test]
    fn distinct_pcs_survive() {
        let (pairs, merged) = merge_pair(
            vec![pair("a", "192.168.1.9", 17717)],
            pair("b", "192.168.1.10", 17717),
        );
        assert_eq!(pairs.len(), 2);
        assert!(!merged.replaced_stale);
    }
}
