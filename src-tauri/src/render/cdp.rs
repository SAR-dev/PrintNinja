//! One long-lived headless browser, driven over the DevTools protocol (CDP).
//!
//! `edge.rs` starts a new `msedge.exe` for every render and the Linux path
//! starts a new Chromium for every render. Even on a reused profile that
//! costs process start-up, a fresh renderer and a fresh print pipeline per
//! label. Here the browser is started **once**, kept running, and each
//! job only opens a tab, loads its HTML, prints or screenshots it and closes
//! the tab. Jobs run in tabs side by side, so concurrent prints no longer
//! need throwaway profiles either.
//!
//! How it works:
//!
//! * The browser is launched with `--remote-debugging-port=0` on its own profile
//!   (`browser-cdp-profile`, never shared with a one-shot launcher). It writes
//!   the port it picked and the browser's WebSocket path to
//!   `DevToolsActivePort` in the profile; that file is how we find it.
//! * One WebSocket carries every request. A reader task routes replies to the
//!   waiting call by `id` and broadcasts events (`Page.loadEventFired`, …).
//! * If anything about the persistent browser goes wrong, callers get an
//!   `Err` and fall back to the one-shot path, so printing
//!   still works exactly as it did before this module existed. A failed
//!   start is not retried for [`RETRY_AFTER`], so a machine where this cannot
//!   work pays for one failed attempt, not one per print.
//!
//! The debugging port listens on 127.0.0.1 only. Any process on this machine
//! that finds the port can drive the browser, so it is only as private as the
//! local machine. Set `PRINTNINJA_PERSISTENT_BROWSER=0` to use one-shot
//! rendering only (the legacy `PRINTNINJA_EDGE_PERSISTENT=0` still works).
//!
//! The protocol logic is platform independent so tests can drive it with a
//! fake DevTools server. Only the browser lookup (in `mod.rs`) and the no-console
//! flag below are Windows-specific.
// Only Windows and Linux call into this module; the unit tests build it everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

/// Profile directory, inside the cache dir, of the persistent browser.
///
/// Not named `edge-profile-*` (the startup sweep removes those) and not the
/// one-shot launcher's `edge-warm-profile`: two browser processes must never
/// share a profile directory. (Windows profiles created before the rename
/// used `edge-cdp-profile`; the startup sweep removes that stale name.)
pub const PERSISTENT_PROFILE_DIR: &str = "browser-cdp-profile";

/// Environment switch: `0` turns the persistent browser off. The `EDGE`
/// name predates Linux support; it still works, but the neutral name wins
/// when both are set.
pub const ENV_SWITCH: &str = "PRINTNINJA_PERSISTENT_BROWSER";
const ENV_SWITCH_LEGACY: &str = "PRINTNINJA_EDGE_PERSISTENT";

/// Longest wait for the browser to come up and publish its debugging port.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(15);
/// After a failed start, how long callers go straight to the one-shot path.
const RETRY_AFTER: Duration = Duration::from_secs(60);
/// One protocol call.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Navigation to the `load` event.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// A whole render, tab open to tab close.
const JOB_TIMEOUT: Duration = Duration::from_secs(60);
/// A printed PDF or screenshot arrives as one base64 WebSocket message.
const MAX_MESSAGE: usize = 256 << 20;

/// Whether the persistent browser may be used at all.
pub fn enabled() -> bool {
    // The neutral name wins when both are set; the legacy one keeps
    // working for setups that already export it.
    for name in [ENV_SWITCH, ENV_SWITCH_LEGACY] {
        if let Ok(v) = std::env::var(name) {
            return v.trim() != "0";
        }
    }
    true
}

/// How to start the persistent browser.
#[derive(Clone, Debug)]
pub struct Config {
    pub browser: PathBuf,
    /// The browser's own profile directory.
    pub profile: PathBuf,
    /// Placed before every other argument. Empty for a real browser; the
    /// unit tests run `sh script.sh <args>`, where a leading switch would
    /// be read by `sh`.
    pub leading_args: Vec<String>,
    /// Placed after the standard arguments (the tests pass `--no-sandbox`
    /// for a root-run Chromium here).
    pub extra_args: Vec<String>,
}

impl Config {
    pub fn new(browser: &Path, cache_dir: &Path) -> Self {
        Self {
            browser: browser.to_path_buf(),
            profile: cache_dir.join(PERSISTENT_PROFILE_DIR),
            leading_args: Vec::new(),
            extra_args: Vec::new(),
        }
    }
}

// ── DevTools connection ─────────────────────────────────────────────────

/// A protocol event, as broadcast to everyone waiting for one.
#[derive(Clone, Debug)]
struct Event {
    method: String,
    session_id: Option<String>,
}

type Pending = Arc<StdMutex<HashMap<u64, oneshot::Sender<std::result::Result<Value, String>>>>>;

/// One WebSocket to the browser, shared by every job.
pub struct Connection {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    events: broadcast::Sender<Event>,
    next_id: AtomicU64,
    closed: Arc<AtomicBool>,
}

impl Connection {
    /// Connect to `ws://host:port/path`.
    async fn connect(url: &str) -> Result<Arc<Self>> {
        let host = url
            .strip_prefix("ws://")
            .and_then(|r| r.split('/').next())
            .ok_or_else(|| anyhow!("not a ws:// URL: {url}"))?;
        let tcp =
            tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(host))
                .await
                .context("connecting to the DevTools port timed out")?
                .context("connecting to the DevTools port")?;
        let _ = tcp.set_nodelay(true);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (ws, _) = tokio_tungstenite::client_async_with_config(url, tcp, Some(config))
            .await
            .context("DevTools WebSocket handshake")?;
        let (mut sink, mut stream) = ws.split();

        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(1024);
        let closed = Arc::new(AtomicBool::new(false));

        // Writer: ends when the last `Connection` handle is dropped.
        tokio::spawn(async move {
            while let Some(text) = out_rx.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        // Reader: routes replies by id, broadcasts events, and on the way
        // out fails everything still waiting. It holds no `Connection`, so
        // it cannot keep one alive.
        {
            let pending = pending.clone();
            let events = events.clone();
            let closed = closed.clone();
            tokio::spawn(async move {
                while let Some(Ok(msg)) = stream.next().await {
                    let Message::Text(text) = msg else {
                        if matches!(msg, Message::Close(_)) {
                            break;
                        }
                        continue;
                    };
                    let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else {
                        continue;
                    };
                    if let Some(id) = v.get("id").and_then(Value::as_u64) {
                        let waiter = pending.lock().unwrap().remove(&id);
                        if let Some(tx) = waiter {
                            let _ = tx.send(match v.get("error") {
                                Some(e) => Err(e
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("DevTools error")
                                    .to_string()),
                                None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                            });
                        }
                    } else if let Some(method) = v.get("method").and_then(Value::as_str) {
                        let _ = events.send(Event {
                            method: method.to_string(),
                            session_id: v
                                .get("sessionId")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        });
                    }
                }
                // Flag first, then drain: a call that inserts after the drain
                // sees the flag (see `call`).
                closed.store(true, Ordering::SeqCst);
                let waiting: Vec<_> = pending.lock().unwrap().drain().collect();
                for (_, tx) in waiting {
                    let _ = tx.send(Err("the browser closed the connection".into()));
                }
            });
        }

        Ok(Arc::new(Self {
            out,
            pending,
            events,
            next_id: AtomicU64::new(1),
            closed,
        }))
    }

    fn is_open(&self) -> bool {
        !self.closed.load(Ordering::SeqCst)
    }

    /// One request, optionally on a page's session. Resolves to the reply's
    /// `result`.
    async fn call(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        if !self.is_open() {
            bail!("the browser connection is closed ({method})");
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        // Closed between the check above and the insert: the reader may
        // already have drained `pending`, so nobody would answer.
        if !self.is_open() {
            self.pending.lock().unwrap().remove(&id);
            bail!("the browser connection is closed ({method})");
        }
        if self.out.send(msg.to_string()).is_err() {
            self.pending.lock().unwrap().remove(&id);
            bail!("the browser connection is closed ({method})");
        }
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(anyhow!("{method}: {e}")),
            Ok(Err(_)) => Err(anyhow!("{method}: no reply (connection dropped)")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(anyhow!(
                    "{method}: no reply within {}s",
                    CALL_TIMEOUT.as_secs()
                ))
            }
        }
    }
}

// ── One tab ─────────────────────────────────────────────────────────────

/// A tab (CDP target plus session) that has loaded a document.
struct Page<'a> {
    conn: &'a Connection,
    target_id: String,
    session: String,
    /// The `.pn-sheet`s on the loaded page: the browser's own count for a
    /// screenshot render, 0 for a print render (the PDF has its own pages).
    sheets: u32,
}

/// Set the screenshot viewport. Called before navigation and again when the
/// loaded page reported more than one sheet, so one capture can hold every
/// stacked `.pn-sheet`.
async fn set_viewport(
    conn: &Connection,
    session: Option<&str>,
    w_px: u32,
    h_px: u32,
) -> Result<()> {
    conn.call(
        session,
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": w_px, "height": h_px, "deviceScaleFactor": 1, "mobile": false }),
    )
    .await?;
    conn.call(
        session,
        "Emulation.setScrollbarsHidden",
        json!({ "hidden": true }),
    )
    .await?;
    Ok(())
}

impl<'a> Page<'a> {
    /// Open a tab on `url` and wait until it has loaded, fonts included.
    /// `viewport` is the window size in CSS px for a screenshot (1 px = 1
    /// printer dot, no scaling). `fallback_sheets` is the count the caller
    /// knows statically — used when the in-page count cannot be read.
    async fn open(
        conn: &'a Connection,
        url: &str,
        viewport: Option<(u32, u32)>,
        fallback_sheets: u32,
    ) -> Result<Page<'a>> {
        let created = conn
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }))
            .await?;
        let target_id = created["targetId"]
            .as_str()
            .ok_or_else(|| anyhow!("Target.createTarget returned no targetId"))?
            .to_string();
        match Self::attach_and_load(conn, &target_id, url, viewport, fallback_sheets).await {
            Ok((session, sheets)) => Ok(Page {
                conn,
                target_id,
                session,
                sheets,
            }),
            Err(e) => {
                // Do not leak the tab of a job that failed to load.
                let _ = conn
                    .call(None, "Target.closeTarget", json!({ "targetId": target_id }))
                    .await;
                Err(e)
            }
        }
    }

    /// Returns the session and the number of `.pn-sheet`s on the loaded
    /// page. The count is read from the page itself (after pagination and
    /// font settling), falling back to `fallback_sheets` when the value
    /// cannot be read.
    async fn attach_and_load(
        conn: &Connection,
        target_id: &str,
        url: &str,
        viewport: Option<(u32, u32)>,
        fallback_sheets: u32,
    ) -> Result<(String, u32)> {
        let attached = conn
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or_else(|| anyhow!("Target.attachToTarget returned no sessionId"))?
            .to_string();
        let s = Some(session.as_str());

        conn.call(s, "Page.enable", json!({})).await?;
        if let Some((w, h)) = viewport {
            set_viewport(conn, s, w, h).await?;
        }

        // Subscribe before navigating: `load` must not be missed.
        let mut events = conn.events.subscribe();
        let nav = conn.call(s, "Page.navigate", json!({ "url": url })).await?;
        if let Some(err) = nav.get("errorText").and_then(Value::as_str) {
            bail!("the page did not load: {err}");
        }
        let deadline = Instant::now() + LOAD_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, events.recv()).await {
                Ok(Ok(ev))
                    if ev.method == "Page.loadEventFired"
                        && ev.session_id.as_deref() == Some(session.as_str()) =>
                {
                    break
                }
                Ok(Ok(_)) => {}
                // Fell behind the event stream: the `load` we wait for may
                // have gone by. The document state says whether it did.
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    let ready = conn
                        .call(
                            s,
                            "Runtime.evaluate",
                            json!({
                                "expression": "document.readyState === 'complete'",
                                "returnByValue": true
                            }),
                        )
                        .await?;
                    if ready["result"]["value"].as_bool() == Some(true) {
                        break;
                    }
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => {
                    bail!("the browser connection closed while the page loaded")
                }
                Err(_) => bail!(
                    "the page did not finish loading in {}s",
                    LOAD_TIMEOUT.as_secs()
                ),
            }
        }

        // Web fonts decide the layout, and the layout decides how many pages a
        // record takes. The print document (render/layout.rs) adds a record's
        // later pages from its measured height, so: add them, let the fonts of
        // every frame settle (each design page lives in its own iframe, and its
        // web fonts load in that frame, not in this document), then measure
        // again, because a font can change the height, and wait for any pages
        // that added or dropped. A document without the script has no
        // `__pnPaginate` and only waits for fonts, as it always did. The tail
        // reports the final sheet count so the caller knows how many sheets
        // the raster actually holds (the pipeline refuses a command-language
        // job when it is over 1).
        let counted = conn
            .call(
                s,
                "Runtime.evaluate",
                json!({
                    "expression": "(async () => { const fonts = () => Promise.all([document.fonts ? document.fonts.ready : 0].concat(Array.from(document.querySelectorAll('iframe')).map(f => { try { const d = f.contentDocument; return d && d.fonts ? d.fonts.ready : 0; } catch (e) { return 0; } }))); const pn = window.__pnPaginate; if (pn) await pn(); await fonts(); if (pn) { await pn(); await fonts(); } return document.querySelectorAll('.pn-sheet').length; })()",
                    "awaitPromise": true,
                    "returnByValue": true
                }),
            )
            .await?;
        let sheets = counted["result"]["value"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(fallback_sheets);
        Ok((session, sheets))
    }

    /// `Page.printToPDF` at the document's own `@page` size and margins.
    async fn print_pdf(&self) -> Result<Vec<u8>> {
        let r = self
            .conn
            .call(
                Some(&self.session),
                "Page.printToPDF",
                json!({
                    "printBackground": true,
                    "preferCSSPageSize": true,
                    "displayHeaderFooter": false,
                }),
            )
            .await?;
        decode(&r, "Page.printToPDF")
    }

    /// `Page.captureScreenshot` of the viewport as a PNG, with the sheet
    /// count the loaded page reported (see [`Page::open`]). When the page
    /// paginated into more than one sheet, the viewport is resized to hold
    /// all of them before the capture, so the PNG can be sliced per sheet.
    async fn screenshot(&self, w_px: u32, h_px: u32) -> Result<(Vec<u8>, u32)> {
        if self.sheets > 1 {
            // A viewport taller than the browser's surface limit produces a
            // blank or partial PNG. Fail loudly instead of sending a job with
            // sheets missing.
            let capture_h = h_px.saturating_mul(self.sheets);
            if capture_h as usize > crate::render::raster::MAX_CAPTURE_HEIGHT_PX {
                bail!(
                    "{}",
                    crate::render::raster::capture_limit_message(
                        self.sheets as usize,
                        h_px as usize
                    )
                );
            }
            set_viewport(self.conn, Some(&self.session), w_px, capture_h).await?;
        }
        let r = self
            .conn
            .call(
                Some(&self.session),
                "Page.captureScreenshot",
                json!({ "format": "png", "fromSurface": true }),
            )
            .await?;
        Ok((decode(&r, "Page.captureScreenshot")?, self.sheets))
    }

    async fn close(self) {
        let _ = self
            .conn
            .call(
                None,
                "Target.closeTarget",
                json!({ "targetId": self.target_id }),
            )
            .await;
    }
}

fn decode(result: &Value, method: &str) -> Result<Vec<u8>> {
    let data = result["data"]
        .as_str()
        .ok_or_else(|| anyhow!("{method} returned no data"))?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .with_context(|| format!("{method}: data is not base64"))
}

// ── The browser process ─────────────────────────────────────────────────

struct Browser {
    conn: Arc<Connection>,
    child: tokio::sync::Mutex<tokio::process::Child>,
}

/// Parse the browser's `DevToolsActivePort`: the port on line one, the browser's
/// WebSocket path on line two. A half-written file yields `None`.
fn parse_active_port(text: &str) -> Option<(u16, String)> {
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    (port != 0 && path.starts_with('/')).then(|| (port, path.to_string()))
}

/// The browser process ended before it published a DevTools port. On
/// Windows the expected cause is an elevated parent (Edge exits 0 without
/// printing when its parent is elevated —
/// docs/architecture/RENDERING_AND_LAYOUT.md);
/// next, a resident Edge session taking the launch (already named in the
/// detail when `msedge.exe` is still running); only then the profile.
/// `super::elevation::ELEVATED_ERROR` names the first cause.
#[derive(Debug)]
struct ExitedWhileStarting(String);

impl std::fmt::Display for ExitedWhileStarting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the browser exited while starting ({})", self.0)?;
        // An elevated parent is the expected cause on Windows: name it
        // before blaming a running session or the profile.
        #[cfg(windows)]
        if super::elevation::is_elevated() {
            return write!(f, "; {}", super::elevation::ELEVATED_ERROR);
        }
        Ok(())
    }
}

impl std::error::Error for ExitedWhileStarting {}

impl Browser {
    async fn launch(cfg: &Config) -> Result<Browser> {
        tokio::fs::create_dir_all(&cfg.profile)
            .await
            .context("creating the browser profile directory")?;
        reap_orphan(&cfg.profile).await;

        let mut cmd = tokio::process::Command::new(&cfg.browser);
        cmd.args(&cfg.leading_args)
            .args([
                "--headless=new",
                // A resident Edge (startup boost) would take our command line
                // and exit 0, which looks like "profile in use".
                "--disable-features=msEdgeStartupBoost",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-extensions",
                "--disable-sync",
                "--remote-debugging-port=0",
                // The browser's own log, kept for the operator: without
                // this flag a failing launch is silent.
                "--enable-logging=stderr",
            ])
            .arg(format!("--user-data-dir={}", cfg.profile.to_string_lossy()))
            .args(&cfg.extra_args)
            .arg("about:blank")
            // Piped output nobody reads would eventually block Edge, so
            // stdout goes to null.
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            // …but stderr is a file in the profile dir: `--enable-logging
            // =stderr` is what makes the failure above say anything, and
            // a null pipe would swallow it.
            .stderr(
                std::fs::File::create(cfg.profile.join("browser-stderr.log"))
                    .map(std::process::Stdio::from)
                    .unwrap_or(std::process::Stdio::null()),
            )
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
        let mut child = cmd.spawn().context("starting the browser")?;

        let active = cfg.profile.join("DevToolsActivePort");
        let deadline = Instant::now() + LAUNCH_TIMEOUT;
        let (port, path) = loop {
            if let Some(status) = child.try_wait()? {
                // On Windows, an early exit with msedge.exe still running
                // is the handoff signature — name it in the detail.
                // (Display adds the elevation wording when the app
                // itself is elevated, which is the expected cause.)
                #[cfg(windows)]
                if super::fix::processes_running("msedge.exe") {
                    return Err(ExitedWhileStarting(format!(
                        "{status} — a running Edge session likely took the launch"
                    ))
                    .into());
                }
                return Err(ExitedWhileStarting(status.to_string()).into());
            }
            if let Some(found) = tokio::fs::read_to_string(&active)
                .await
                .ok()
                .and_then(|t| parse_active_port(&t))
            {
                break found;
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                bail!(
                    "the browser did not publish a DevTools port within {}s",
                    LAUNCH_TIMEOUT.as_secs()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        let conn = match Connection::connect(&format!("ws://127.0.0.1:{port}{path}")).await {
            Ok(c) => c,
            Err(e) => {
                let _ = child.kill().await;
                return Err(e);
            }
        };
        match conn.call(None, "Browser.getVersion", json!({})).await {
            Ok(v) => tracing::info!(
                product = v["product"].as_str().unwrap_or("?"),
                port,
                "persistent browser started"
            ),
            Err(e) => {
                let _ = child.kill().await;
                return Err(e);
            }
        }
        Ok(Browser {
            conn,
            child: tokio::sync::Mutex::new(child),
        })
    }

    /// The process's exit status if it has already exited, `None` while it
    /// is still running. A mid-run death (crash, OS kill, …) used to be
    /// silent — the only trace was the slow restart on the next print.
    async fn exit_status_if_dead(&self) -> Option<std::process::ExitStatus> {
        self.child.lock().await.try_wait().ok().flatten()
    }

    async fn stop(&self) {
        if !self.conn.is_open() {
            // The connection is gone (browser crashed, or the PC slept and
            // the socket died): there is nobody to ask politely, and waiting
            // for it to exit on its own only delays the restart — the next
            // print used to pay up to 4 s for it.
            // Record how the process went before it is killed: the exit
            // code (or lack of one) says whether the OS took it, it
            // crashed, or the socket simply died under a live process.
            // (Re-locks `child` — do not call this while holding it.)
            match self.exit_status_if_dead().await {
                Some(status) => {
                    tracing::warn!(status = %status, "persistent browser process already exited")
                }
                None => tracing::warn!(
                    "persistent browser socket closed but the process is still alive; killing it"
                ),
            }
            let _ = self.child.lock().await.kill().await;
            return;
        }
        let mut child = self.child.lock().await;
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.conn.call(None, "Browser.close", json!({})),
        )
        .await;
        // `close` normally ends the process on its own; make sure — and
        // notice a non-zero exit, a `Browser.close` that still ends badly
        // is a crash we would otherwise never see.
        match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
            Ok(Ok(status)) if !status.success() => tracing::warn!(
                status = %status,
                "persistent browser exited non-zero after Browser.close"
            ),
            Ok(Err(e)) => {
                tracing::warn!(
                    error = %e,
                    "could not reap the persistent browser after Browser.close"
                );
                let _ = child.kill().await;
            }
            Err(_) => {
                tracing::warn!("persistent browser ignored Browser.close; killing it");
                let _ = child.kill().await;
            }
            Ok(Ok(_)) => {}
        }
    }
}

/// A previous run of the app that crashed leaves its browser running on this
/// profile, and the new browser would then hand off to it and exit. The old
/// one published its port in `DevToolsActivePort`: ask it to close, then clear
/// the file so a stale port is never mistaken for the new one's.
async fn reap_orphan(profile: &Path) {
    let file = profile.join("DevToolsActivePort");
    if let Ok(text) = tokio::fs::read_to_string(&file).await {
        if let Some((port, path)) = parse_active_port(&text) {
            let url = format!("ws://127.0.0.1:{port}{path}");
            if let Ok(Ok(conn)) =
                tokio::time::timeout(Duration::from_secs(2), Connection::connect(&url)).await
            {
                tracing::info!(port, "closing a browser left over from a previous run");
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    conn.call(None, "Browser.close", json!({})),
                )
                .await;
                wait_for_profile_release(profile).await;
            }
        }
    }
    let _ = tokio::fs::remove_file(&file).await;
}

/// After `Browser.close`, the old browser's helper processes keep the profile
/// for a moment; a fixed 300 ms was often too short, so the new browser
/// handed off to the dying one and exited ("exited while starting").
/// Chromium holds `lockfile` open (and deletes it on close) on Windows, so
/// removing it succeeds — or finds nothing — exactly when the profile is
/// free. Bounded: a stuck one must not delay start-up for more than ~4 s.
async fn wait_for_profile_release(profile: &Path) {
    let lock = profile.join("lockfile");
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..40 {
        match tokio::fs::remove_file(&lock).await {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

// ── The shared handle ───────────────────────────────────────────────────

#[derive(Default)]
struct State {
    browser: Option<Arc<Browser>>,
    /// When the last start failed; see [`RETRY_AFTER`].
    failed_at: Option<Instant>,
}

#[derive(Default)]
pub struct PersistentBrowser {
    state: tokio::sync::Mutex<State>,
}

/// The browser every render in this process goes through.
pub fn shared() -> &'static PersistentBrowser {
    static BROWSER: OnceLock<PersistentBrowser> = OnceLock::new();
    BROWSER.get_or_init(PersistentBrowser::default)
}

impl PersistentBrowser {
    /// The running browser, started (or restarted after a crash) if needed.
    /// Jobs that arrive during a start wait for it on the state lock rather
    /// than each starting their own.
    async fn browser(&self, cfg: &Config) -> Result<Arc<Browser>> {
        let mut st = self.state.lock().await;
        if let Some(b) = &st.browser {
            if b.conn.is_open() {
                return Ok(b.clone());
            }
            tracing::warn!("persistent browser is gone; starting a new one");
            if let Some(dead) = st.browser.take() {
                dead.stop().await;
            }
        }
        if let Some(at) = st.failed_at {
            if at.elapsed() < RETRY_AFTER {
                bail!("persistent browser failed to start recently; using one-shot rendering");
            }
        }
        let mut launched = Browser::launch(cfg).await;
        // A browser that exits at once means something still owns this
        // profile (an Edge left over from a crashed run, or one still
        // shutting down). Start on a fresh profile right now instead of
        // failing for RETRY_AFTER — every print in that minute would
        // otherwise go through the slow one-shot path. The cost is one cold
        // profile; stale ones are swept at the next start-up.
        if matches!(&launched, Err(e) if e.downcast_ref::<ExitedWhileStarting>().is_some()) {
            let mut alt = cfg.clone();
            let suffix = uuid::Uuid::new_v4().simple().to_string();
            alt.profile = cfg
                .profile
                .with_file_name(format!("{PERSISTENT_PROFILE_DIR}-{}", &suffix[..8]));
            tracing::warn!(
                profile = %alt.profile.display(),
                "the persistent profile is in use; starting on a fresh one"
            );
            launched = Browser::launch(&alt).await;
            if launched.is_err() {
                let _ = tokio::fs::remove_dir_all(&alt.profile).await;
            }
        }
        match launched {
            Ok(b) => {
                let b = Arc::new(b);
                st.failed_at = None;
                st.browser = Some(b.clone());
                Ok(b)
            }
            Err(e) => {
                st.failed_at = Some(Instant::now());
                Err(e)
            }
        }
    }

    /// Start the browser now (app start-up), so the first print finds it
    /// running.
    pub async fn start(&self, cfg: &Config) -> Result<()> {
        self.browser(cfg).await.map(|_| ())
    }

    /// Close the app's browser (if any) and clear the failure cooldown.
    ///
    /// The one-click repair (`fix.rs`) calls this after it closed Edge and
    /// removed the render profiles: the next render then starts a fresh
    /// browser immediately instead of inheriting a dead connection or the
    /// [`RETRY_AFTER`] cooldown.
    pub async fn reset(&self) {
        let mut st = self.state.lock().await;
        if let Some(b) = st.browser.take() {
            b.stop().await;
        }
        st.failed_at = None;
    }

    /// Print the document at `url` (a `file:///` URL) to a PDF.
    pub async fn print_pdf(&self, cfg: &Config, url: &str) -> Result<Vec<u8>> {
        let browser = self.browser(cfg).await?;
        let conn = browser.conn.clone();
        let job = async {
            let page = Page::open(&conn, url, None, 0).await?;
            let result = page.print_pdf().await;
            page.close().await;
            result
        };
        tokio::time::timeout(JOB_TIMEOUT, job)
            .await
            .map_err(|_| anyhow!("PDF render timed out after {}s", JOB_TIMEOUT.as_secs()))?
    }

    /// Screenshot the document at `url` in a `w_px`×`h_px` window, as PNG,
    /// with the number of `.pn-sheet`s the page ended up holding.
    /// `fallback_sheets` is the static count the caller knows; it is used
    /// only when the in-page count cannot be read.
    pub async fn screenshot(
        &self,
        cfg: &Config,
        url: &str,
        w_px: u32,
        h_px: u32,
        fallback_sheets: u32,
    ) -> Result<(Vec<u8>, u32)> {
        let browser = self.browser(cfg).await?;
        let conn = browser.conn.clone();
        let job = async {
            let page = Page::open(&conn, url, Some((w_px, h_px)), fallback_sheets).await?;
            let result = page.screenshot(w_px, h_px).await;
            page.close().await;
            result
        };
        tokio::time::timeout(JOB_TIMEOUT, job)
            .await
            .map_err(|_| anyhow!("screenshot timed out after {}s", JOB_TIMEOUT.as_secs()))?
    }

    /// Close the browser. Called when the app exits: the handle is a
    /// `static`, so nothing drops it and `kill_on_drop` never runs.
    pub async fn shutdown(&self) {
        let browser = self.state.lock().await.browser.take();
        if let Some(b) = browser {
            b.stop().await;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn active_port_file_is_parsed() {
        assert_eq!(
            parse_active_port("9222\n/devtools/browser/abc-123\n"),
            Some((9222, "/devtools/browser/abc-123".into()))
        );
        assert_eq!(
            parse_active_port("9222\r\n/devtools/browser/x"),
            Some((9222, "/devtools/browser/x".into()))
        );
        // Half-written, empty or nonsense: not ready yet.
        assert_eq!(parse_active_port("9222\n"), None);
        assert_eq!(parse_active_port("9222"), None);
        assert_eq!(parse_active_port(""), None);
        assert_eq!(parse_active_port("0\n/devtools/browser/x"), None);
        assert_eq!(parse_active_port("abc\n/devtools/browser/x"), None);
        assert_eq!(parse_active_port("9222\nnot-a-path"), None);
    }

    /// The neutral switch wins when both are set; the legacy one keeps
    /// working alone. Serial: mutates process env, so one body.
    #[test]
    fn persistent_browser_env_switch() {
        for v in [ENV_SWITCH, ENV_SWITCH_LEGACY] {
            std::env::remove_var(v);
        }
        assert!(enabled(), "on by default");
        std::env::set_var(ENV_SWITCH_LEGACY, "0");
        assert!(!enabled(), "legacy switch still works alone");
        std::env::set_var(ENV_SWITCH, "1");
        assert!(enabled(), "neutral name wins when both are set");
        std::env::set_var(ENV_SWITCH, "0");
        std::env::remove_var(ENV_SWITCH_LEGACY);
        assert!(!enabled(), "neutral switch turns it off");
        for v in [ENV_SWITCH, ENV_SWITCH_LEGACY] {
            std::env::remove_var(v);
        }
        assert!(enabled(), "cleaned up");
    }

    /// A DevTools server that answers just enough of the protocol for a
    /// render, and records what it was asked.
    #[derive(Clone)]
    struct Fake {
        log: Arc<StdMutex<Vec<String>>>,
        sessions: Arc<AtomicU64>,
        /// The sheet count `Runtime.evaluate` reports for the loaded page.
        sheets: u32,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                log: Arc::new(StdMutex::new(Vec::new())),
                sessions: Arc::new(AtomicU64::new(0)),
                sheets: 1,
            }
        }
    }

    impl Fake {
        fn with_sheets(sheets: u32) -> Self {
            Self {
                sheets,
                ..Self::default()
            }
        }

        fn methods(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }

        async fn serve(&self) -> u16 {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let this = self.clone();
            tokio::spawn(async move {
                while let Ok((tcp, _)) = listener.accept().await {
                    let this = this.clone();
                    tokio::spawn(async move {
                        let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else {
                            return;
                        };
                        let (sink, mut stream) = ws.split();
                        let sink = Arc::new(tokio::sync::Mutex::new(sink));
                        while let Some(Ok(Message::Text(t))) = stream.next().await {
                            let v: Value = serde_json::from_str(t.as_str()).unwrap();
                            let id = v["id"].clone();
                            let method = v["method"].as_str().unwrap().to_string();
                            let session = v["sessionId"].as_str().map(str::to_string);
                            this.log.lock().unwrap().push(method.clone());
                            let result = match method.as_str() {
                                "Target.createTarget" => json!({ "targetId": "T" }),
                                "Target.attachToTarget" => json!({
                                    "sessionId": format!("S{}", this.sessions.fetch_add(1, Ordering::SeqCst))
                                }),
                                "Page.navigate" => {
                                    let url = v["params"]["url"].as_str().unwrap_or("");
                                    if url.contains("missing") {
                                        json!({ "errorText": "net::ERR_FILE_NOT_FOUND" })
                                    } else {
                                        json!({ "frameId": "F" })
                                    }
                                }
                                // The final sheet count: 1, like a page that
                                // did not paginate.
                                "Runtime.evaluate" => {
                                    json!({ "result": { "value": this.sheets } })
                                }
                                "Page.printToPDF" => json!({ "data": "JVBERi1mYWtl" }), // %PDF-fake
                                "Page.captureScreenshot" => json!({ "data": "UE5HRkFLRQ==" }), // PNGFAKE
                                _ => json!({}),
                            };
                            let reply = json!({ "id": id, "result": result });
                            let mut s = sink.lock().await;
                            s.send(Message::text(reply.to_string())).await.unwrap();
                            // `load` follows a successful navigation, on the
                            // session that asked for it.
                            if method == "Page.navigate" && result.get("errorText").is_none() {
                                let ev = json!({
                                    "method": "Page.loadEventFired",
                                    "sessionId": session,
                                    "params": {}
                                });
                                s.send(Message::text(ev.to_string())).await.unwrap();
                            }
                            if method == "Browser.close" {
                                let _ = s.close().await;
                                return;
                            }
                        }
                    });
                }
            });
            port
        }
    }

    /// A stand-in for Edge, run as `sh <script> <args…>`: publishes the fake
    /// server's port the way a real browser does, counts its starts, then idles.
    fn fake_edge(cache: &Path, port: u16) -> Config {
        let script = cache.join("fake-edge.sh");
        std::fs::write(
            &script,
            format!(
                r#"
for a in "$@"; do
  case "$a" in --user-data-dir=*) profile="${{a#--user-data-dir=}}";; esac
done
mkdir -p "$profile"
echo start >> "$profile/starts"
printf '%s\n%s\n' {port} /devtools/browser/fake > "$profile/DevToolsActivePort"
exec sleep 60
"#
            ),
        )
        .unwrap();
        let mut cfg = Config::new(Path::new("/bin/sh"), cache);
        cfg.leading_args = vec![script.to_string_lossy().into_owned()];
        cfg
    }

    struct Rig {
        cache: PathBuf,
    }
    impl Rig {
        fn new() -> Self {
            let cache = std::env::temp_dir().join(format!("pn-cdp-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&cache).unwrap();
            Rig { cache }
        }
        fn starts(&self) -> usize {
            std::fs::read_to_string(self.cache.join(PERSISTENT_PROFILE_DIR).join("starts"))
                .map_or(0, |t| t.lines().count())
        }
    }
    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.cache);
        }
    }

    #[tokio::test]
    async fn a_pdf_render_opens_prints_and_closes_one_tab() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();

        let pdf = edge.print_pdf(&cfg, "file:///x.html").await.unwrap();

        assert_eq!(pdf, b"%PDF-fake");
        let m = fake.methods();
        let pos = |name: &str| m.iter().position(|x| x == name).unwrap();
        assert!(pos("Target.createTarget") < pos("Target.attachToTarget"));
        assert!(pos("Page.navigate") < pos("Page.printToPDF"));
        assert_eq!(
            m.last().unwrap(),
            "Target.closeTarget",
            "the tab is closed last"
        );
        assert!(
            !m.iter().any(|x| x.starts_with("Emulation")),
            "no viewport for a PDF"
        );
        edge.shutdown().await;
    }

    #[tokio::test]
    async fn a_screenshot_sets_the_window_size_first() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();

        let (png, sheets) = edge
            .screenshot(&cfg, "file:///x.html", 812, 406, 3)
            .await
            .unwrap();

        assert_eq!(png, b"PNGFAKE");
        // The browser's own count wins over the static fallback.
        assert_eq!(sheets, 1);
        let m = fake.methods();
        let pos = |name: &str| m.iter().position(|x| x == name).unwrap();
        assert!(pos("Emulation.setDeviceMetricsOverride") < pos("Page.navigate"));
        assert!(pos("Page.navigate") < pos("Page.captureScreenshot"));
        edge.shutdown().await;
    }

    #[tokio::test]
    async fn a_multi_sheet_screenshot_expands_the_viewport_before_capture() {
        let rig = Rig::new();
        let fake = Fake::with_sheets(3);
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();

        let (png, sheets) = edge
            .screenshot(&cfg, "file:///x.html", 200, 100, 1)
            .await
            .unwrap();

        assert_eq!(png, b"PNGFAKE");
        assert_eq!(sheets, 3);
        let m = fake.methods();
        assert_eq!(
            m.iter()
                .filter(|x| *x == "Emulation.setDeviceMetricsOverride")
                .count(),
            2,
            "the tall viewport is applied after the page reports its sheets"
        );
        let pos = |name: &str| m.iter().position(|x| x == name).unwrap();
        assert!(pos("Emulation.setDeviceMetricsOverride") < pos("Page.navigate"));
        assert!(pos("Page.navigate") < pos("Page.captureScreenshot"));
        edge.shutdown().await;
    }

    /// The point of the change: many prints, one browser process.
    #[tokio::test]
    async fn jobs_share_one_browser_process_even_when_concurrent() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = Arc::new(PersistentBrowser::default());

        let mut jobs = Vec::new();
        for i in 0..8 {
            let (edge, cfg) = (edge.clone(), cfg.clone());
            jobs.push(tokio::spawn(async move {
                edge.print_pdf(&cfg, &format!("file:///{i}.html")).await
            }));
        }
        for j in jobs {
            assert_eq!(j.await.unwrap().unwrap(), b"%PDF-fake");
        }

        assert_eq!(rig.starts(), 1, "eight jobs, one browser start");
        assert_eq!(
            fake.sessions.load(Ordering::SeqCst),
            8,
            "each job had its own tab"
        );
        edge.shutdown().await;
    }

    #[tokio::test]
    async fn a_page_that_fails_to_load_is_an_error_and_its_tab_is_closed() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();

        let err = edge
            .print_pdf(&cfg, "file:///missing.html")
            .await
            .unwrap_err();

        assert!(err.to_string().contains("ERR_FILE_NOT_FOUND"), "{err}");
        assert_eq!(fake.methods().last().unwrap(), "Target.closeTarget");
        // The browser itself is fine: the next job works.
        assert!(edge.print_pdf(&cfg, "file:///ok.html").await.is_ok());
        assert_eq!(rig.starts(), 1);
        edge.shutdown().await;
    }

    /// A crashed or closed browser is replaced on the next job.
    #[tokio::test]
    async fn a_closed_browser_is_restarted() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();
        edge.print_pdf(&cfg, "file:///a.html").await.unwrap();

        // The browser goes away under us.
        let browser = edge.browser(&cfg).await.unwrap();
        let _ = browser.conn.call(None, "Browser.close", json!({})).await;
        for _ in 0..100 {
            if !browser.conn.is_open() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!browser.conn.is_open(), "the reader noticed the close");

        edge.print_pdf(&cfg, "file:///b.html").await.unwrap();
        assert_eq!(rig.starts(), 2, "a second browser was started");
        edge.shutdown().await;
    }

    /// A mid-run death leaves its exit status behind for the restart path
    /// to log; a live browser has none to report.
    #[tokio::test]
    async fn a_dead_browser_leaves_its_exit_status() {
        let rig = Rig::new();
        let fake = Fake::default();
        let cfg = fake_edge(&rig.cache, fake.serve().await);
        let edge = PersistentBrowser::default();
        let browser = edge.browser(&cfg).await.unwrap();

        // Still running: no status yet.
        assert!(browser.exit_status_if_dead().await.is_none());

        // Die the way an OS kill does.
        browser.child.lock().await.kill().await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while browser.exit_status_if_dead().await.is_none() {
            assert!(Instant::now() < deadline, "the kill was never reaped");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let status = browser.exit_status_if_dead().await.unwrap();
        assert!(!status.success(), "a killed browser is not a clean exit");
        edge.shutdown().await;
    }

    /// Where the browser cannot be started at all, the caller gets an error
    /// at once (to fall back on one-shot rendering) and later jobs do not retry for a while.
    #[tokio::test]
    async fn a_failed_start_is_an_error_and_not_retried_at_once() {
        let rig = Rig::new();
        let cfg = Config::new(&rig.cache.join("no-such-edge"), &rig.cache);
        let edge = PersistentBrowser::default();

        assert!(edge.print_pdf(&cfg, "file:///a.html").await.is_err());
        let t = Instant::now();
        let again = edge.print_pdf(&cfg, "file:///a.html").await.unwrap_err();
        assert!(
            again.to_string().contains("failed to start recently"),
            "{again}"
        );
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    /// A browser that exits straight away (profile in use elsewhere) is
    /// reported, not waited on for the whole launch timeout.
    #[tokio::test]
    async fn an_edge_that_exits_while_starting_is_reported_quickly() {
        let rig = Rig::new();
        let cfg = Config::new(Path::new("/bin/true"), &rig.cache);
        let edge = PersistentBrowser::default();

        let t = Instant::now();
        let err = edge.start(&cfg).await.unwrap_err();

        assert!(err.to_string().contains("exited while starting"), "{err}");
        assert!(t.elapsed() < Duration::from_secs(5));
    }

    /// A browser left over from a crashed run is asked to close, and its stale
    /// port file is cleared.
    #[tokio::test]
    async fn a_leftover_edge_is_closed_and_its_port_file_cleared() {
        let rig = Rig::new();
        let fake = Fake::default();
        let port = fake.serve().await;
        let profile = rig.cache.join(PERSISTENT_PROFILE_DIR);
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(
            profile.join("DevToolsActivePort"),
            format!("{port}\n/devtools/browser/old\n"),
        )
        .unwrap();

        reap_orphan(&profile).await;

        assert!(fake.methods().contains(&"Browser.close".to_string()));
        assert!(!profile.join("DevToolsActivePort").exists());
    }

    /// Against a real Chromium-family browser, for checking the protocol
    /// itself. Skipped unless `PRINTNINJA_TEST_EDGE` names the executable;
    /// `PRINTNINJA_TEST_EDGE_ARGS` adds switches (`--no-sandbox` as root).
    #[tokio::test]
    async fn a_real_browser_prints_and_screenshots() {
        let Ok(exe) = std::env::var("PRINTNINJA_TEST_EDGE") else {
            eprintln!("skipped: PRINTNINJA_TEST_EDGE is not set");
            return;
        };
        let rig = Rig::new();
        let mut cfg = Config::new(Path::new(&exe), &rig.cache);
        cfg.extra_args = std::env::var("PRINTNINJA_TEST_EDGE_ARGS")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let html = rig.cache.join("label.html");
        std::fs::write(
            &html,
            "<!doctype html><meta charset=utf-8><style>@page{size:50mm 30mm;margin:5mm}\
             body{margin:0;font:12px Arial}</style><body>HELLO</body>",
        )
        .unwrap();
        let url = format!("file://{}", html.display());
        let edge = PersistentBrowser::default();

        let pdf = edge.print_pdf(&cfg, &url).await.unwrap();
        assert!(pdf.starts_with(b"%PDF"));

        let (png, sheets) = edge.screenshot(&cfg, &url, 400, 240, 1).await.unwrap();
        // The fixture has no `.pn-sheet` divs: the browser says 0.
        assert_eq!(sheets, 0);
        assert!(png.starts_with(b"\x89PNG"));
        let (w, h) = (
            u32::from_be_bytes(png[16..20].try_into().unwrap()),
            u32::from_be_bytes(png[20..24].try_into().unwrap()),
        );
        assert_eq!((w, h), (400, 240), "1 CSS px is 1 dot");

        // Several at once, in tabs of the same browser.
        let edge = Arc::new(edge);
        let jobs: Vec<_> = (0..4)
            .map(|_| {
                let (edge, cfg, url) = (edge.clone(), cfg.clone(), url.clone());
                tokio::spawn(async move { edge.print_pdf(&cfg, &url).await })
            })
            .collect();
        for j in jobs {
            assert!(j.await.unwrap().unwrap().starts_with(b"%PDF"));
        }
        edge.shutdown().await;
    }
}
