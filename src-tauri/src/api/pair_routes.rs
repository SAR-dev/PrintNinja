//! `GET /v1/pair/hello` + `POST /v1/pair/claim` (plan §5.4).
//!
//! Mounted like the `peer` sub-router — outside the CORS layer. The phone
//! calls them from a Rust command, not browser `fetch`, so CORS is moot.
//! Both answer only while a pairing window is open; otherwise 403 with the
//! same wording as a disabled share, so a scanner learns nothing.

use axum::{
    extract::{ConnectInfo, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

use super::pair_code::{normalize_code, valid_format, ClaimError, CODE_LEN};
use super::peer_consume::is_private_host;
use super::render_share::PROTOCOL_VERSION;
use super::routes::ApiState;

/// Body cap for the claim route: a few KB, not the 16 MB peer body cap.
pub const MAX_PAIR_BODY_BYTES: usize = 8 * 1024;

fn sharing_enabled(state: &ApiState) -> bool {
    state
        .db
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .connection()
                .query_row(
                    "SELECT value FROM settings WHERE key = 'render_share_enabled'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
        })
        .is_some_and(|v| v == "true")
}

fn pairing_unavailable() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": "pairing is not available on this device" })),
    )
        .into_response()
}

/// Failed claims per source address. Separate from the token gates' budget
/// (`render_share::AUTH_FAILURES`): guessing pairing codes must not block a
/// paired phone's own requests, nor the reverse.
static CLAIM_FAILURES: super::render_share::FailureTracker =
    super::render_share::FailureTracker::new();

fn claim_throttled_response() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(serde_json::json!({ "error": "too many failed pairing attempts; wait a minute and try again" })),
    )
        .into_response()
}

/// The caller's IP must be private or loopback. The server runs with
/// `into_make_service_with_connect_info` (see `launch_server`), so this
/// is always present in production; tests insert a loopback address.
fn caller_allowed(addr: ConnectInfo<SocketAddr>) -> bool {
    let ip = addr.0.ip().to_string();
    // `is_private_host` covers private/loopback/link-local plus LAN names;
    // an IP string that fails it is a public address.
    is_private_host(&ip)
}

fn api_port(state: &ApiState) -> u16 {
    state
        .db
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .connection()
                .query_row(
                    "SELECT value FROM settings WHERE key = 'api_port'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
        })
        .and_then(|v| v.parse().ok())
        .unwrap_or(17717)
}

#[derive(Debug, Clone, Serialize)]
pub struct HelloResponse {
    pub protocol: u32,
    pub provider_id: String,
    pub name: String,
    pub platform: String,
    pub port: u16,
    /// Whether a pairing window is open right now. Discovery only: the
    /// phone tries the claim on every answering PC either way, since a
    /// guest invite needs no window.
    pub window_open: bool,
}

/// Who this PC is, while sharing is on — window open or not. Guest
/// invites are claimed with no window, so gating discovery on one would
/// make invites undiscoverable (the probe only sees answering PCs).
/// The code stays the credential: hello reveals a name and a random id,
/// nothing that pairs. Sharing off still answers 403.
pub async fn hello(State(state): State<ApiState>, addr: ConnectInfo<SocketAddr>) -> Response {
    if !sharing_enabled(&state) {
        return pairing_unavailable();
    }
    if !caller_allowed(addr) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "pairing is only available on the local network" })),
        )
            .into_response();
    }
    let now = std::time::Instant::now();
    let window_open = state
        .window
        .lock()
        .map(|guard| match guard.as_ref() {
            Some(w) => !w.is_expired(now) && !w.is_locked(),
            None => false,
        })
        .unwrap_or(false);
    let provider_id = {
        let guard = match state.db.lock() {
            Ok(g) => g,
            Err(_) => return pairing_unavailable(),
        };
        crate::db::ensure_provider_id(guard.connection()).unwrap_or_default()
    };
    let port = api_port(&state);
    (
        StatusCode::OK,
        Json(HelloResponse {
            protocol: PROTOCOL_VERSION,
            provider_id,
            name: crate::commands::api::device_name(),
            platform: std::env::consts::OS.into(),
            port,
            window_open,
        }),
    )
        .into_response()
}

#[derive(Debug, Clone, Deserialize)]
pub struct ClaimRequest {
    pub protocol: Option<u32>,
    pub code: Option<String>,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    /// Same-account pairing (ARCHITECTURE §9): the account this phone is
    /// signed in to, plus the service URL it belongs to. Both are
    /// identifiers, not secrets — the one-time code still does the auth.
    pub account_id: Option<String>,
    pub service_url: Option<String>,
    /// Re-pair proof (anti-squatting): the token the claimant already
    /// holds for `device_id`. Required when the id already has a
    /// `paired_devices` row — compared hashed, never stored. Old phones
    /// omit it; a fresh claim sends an empty `device_id` and no proof.
    #[serde(default)]
    pub previous_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClaimResponse {
    pub provider_id: String,
    pub provider_name: String,
    pub provider_platform: String,
    pub port: u16,
    /// Shown once. The PC stores only its SHA-256.
    pub token: String,
    pub paired_at: String,
    /// The id the row was written under. Fresh claims (empty
    /// `device_id`) get a PC-minted UUID here; the phone stores it and
    /// re-pairs with it, proving it via `previous_token`.
    pub device_id: String,
}

/// One guest invite, as stored: the code itself never lands in the DB.
struct Invite {
    id: String,
    expires_at: String,
    uses_left: Option<i64>,
    can_print: bool,
}

/// Look up an invite by the presented code. `None` means "not an
/// invite" — the caller falls through to the window flow untouched.
fn lookup_invite(state: &ApiState, normalized: &str) -> Option<Invite> {
    if normalized.is_empty() {
        return None;
    }
    let hash = super::pair_code::token_hash(normalized);
    state.db.lock().ok().and_then(|guard| {
        guard
            .connection()
            .query_row(
                "SELECT id, expires_at, uses_left, can_print
                 FROM pairing_invites WHERE code_hash = ?1",
                [&hash],
                |r| {
                    Ok(Invite {
                        id: r.get(0)?,
                        expires_at: r.get(1)?,
                        uses_left: r.get(2)?,
                        can_print: r.get(3)?,
                    })
                },
            )
            .ok()
    })
}

/// True while the invite still redeems: unexpired with uses left. An
/// unparseable timestamp fails closed (only hand-edited rows do that —
/// minted rows are always valid RFC-3339).
fn invite_usable(invite: &Invite) -> bool {
    if invite.uses_left.is_some_and(|n| n <= 0) {
        return false;
    }
    invite
        .expires_at
        .parse::<chrono::DateTime<chrono::Utc>>()
        .is_ok_and(|exp| exp > chrono::Utc::now())
}

/// Spend one redemption. The row stays at zero uses so exhaustion still
/// answers 410 ("ask for a new one") instead of looking like an
/// unknown code.
/// Atomically take one redemption. The `uses_left > 0` guard is part of
/// the UPDATE so two simultaneous claims cannot both spend the last use.
fn spend_invite(state: &ApiState, invite: &Invite) -> bool {
    let Ok(guard) = state.db.lock() else {
        return false;
    };
    let conn = guard.connection();
    match conn.execute(
        "UPDATE pairing_invites SET uses_left = uses_left - 1
         WHERE id = ?1 AND (uses_left IS NULL OR uses_left > 0)",
        [&invite.id],
    ) {
        Ok(_) => conn.changes() > 0,
        Err(_) => false,
    }
}

/// Claim with a guest invite (ARCHITECTURE §9): no window, no
/// account, just the invite. Mints the same per-device token; the row
/// is `role = 'guest'` with the invite's expiry and print preset.
fn claim_with_invite(
    state: &ApiState,
    invite: Invite,
    device_id: &str,
    device_name: &str,
    platform: &str,
) -> Response {
    if !invite_usable(&invite) {
        let exhausted = invite.uses_left.is_some_and(|n| n <= 0);
        return (
            StatusCode::GONE,
            Json(serde_json::json!({
                "error": if exhausted {
                    "this invite is used up; ask the PC owner for a new one"
                } else {
                    "this invite expired; ask the PC owner for a new one"
                },
                "code": if exhausted { "invite_exhausted" } else { "invite_expired" },
            })),
        )
            .into_response();
    }
    // The read in `lookup_invite` and this write are separate locks;
    // only the atomic UPDATE decides who actually got the last use.
    if !spend_invite(state, &invite) {
        return (
            StatusCode::GONE,
            Json(serde_json::json!({
                "error": "this invite is used up; ask the PC owner for a new one",
                "code": "invite_exhausted",
            })),
        )
            .into_response();
    }

    let token = super::pair_code::mint_token();
    let hash = super::pair_code::token_hash(&token);
    let paired_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let provider_id = {
        let guard = match state.db.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "database unavailable" })),
                )
                    .into_response();
            }
        };
        crate::db::ensure_provider_id(guard.connection()).unwrap_or_default()
    };
    let port = api_port(state);
    {
        let guard = match state.db.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "database unavailable" })),
                )
                    .into_response();
            }
        };
        // can_print comes from the invite on fresh rows but stays
        // operator-controlled afterwards (same rule as ARCHITECTURE §9); role,
        // account and expiry follow the credential just used.
        if let Err(e) = guard.connection().execute(
            "INSERT INTO paired_devices
                 (id, name, display_name, platform, token_hash, paired_at, last_seen_at, can_print,
                  account_id, service_url, role, expires_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?5, ?6, NULL, NULL, 'guest', ?7)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               platform = excluded.platform,
               token_hash = excluded.token_hash,
               paired_at = excluded.paired_at,
               last_seen_at = excluded.last_seen_at,
               account_id = excluded.account_id,
               service_url = excluded.service_url,
               role = excluded.role,
               expires_at = excluded.expires_at",
            rusqlite::params![
                device_id,
                device_name,
                platform,
                hash,
                paired_at,
                i64::from(invite.can_print),
                invite.expires_at,
            ],
        ) {
            tracing::warn!("pair claim insert failed: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "could not store the paired device" })),
            )
                .into_response();
        }
    }
    (
        StatusCode::OK,
        Json(ClaimResponse {
            provider_id,
            provider_name: crate::commands::api::device_name(),
            provider_platform: std::env::consts::OS.into(),
            port,
            token,
            paired_at,
            device_id: device_id.to_string(),
        }),
    )
        .into_response()
}

/// A squat attempt: the claim carries an id that already has a
/// `paired_devices` row but no (or a wrong) proof of its current token.
enum GateError {
    Conflict,
    Db(rusqlite::Error),
}

/// Re-writing an existing row requires proof of that row's current
/// token, so a holder of a valid code or invite cannot take over another
/// device's id (and the job history stamped with it). A fresh id, or one
/// with no row yet, passes. `previous_token` is compared through
/// [`super::pair_code::token_hash`] — it is never stored.
fn device_id_gate(
    conn: &rusqlite::Connection,
    device_id: &str,
    previous_token: Option<&str>,
) -> Result<(), GateError> {
    let stored = match conn.query_row(
        "SELECT token_hash FROM paired_devices WHERE id = ?1",
        [device_id],
        |r| r.get::<_, String>(0),
    ) {
        Ok(hash) => Some(hash),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(GateError::Db(e)),
    };
    let Some(stored) = stored else {
        return Ok(());
    };
    match previous_token.filter(|t| !t.is_empty()) {
        Some(previous) if super::pair_code::token_hash(previous) == stored => Ok(()),
        _ => Err(GateError::Conflict),
    }
}

/// Claim the open window with the 8-character code. Mints a per-device
/// token, stores its hash in `paired_devices`, and closes the window
/// (single use).
pub async fn claim(
    State(state): State<ApiState>,
    addr: ConnectInfo<SocketAddr>,
    Json(req): Json<ClaimRequest>,
) -> Response {
    if !sharing_enabled(&state) {
        return pairing_unavailable();
    }
    if !caller_allowed(addr) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "pairing is only available on the local network" })),
        )
            .into_response();
    }
    let caller_ip = addr.0.ip();
    if CLAIM_FAILURES.throttled(&caller_ip) {
        return claim_throttled_response();
    }
    if req.protocol != Some(PROTOCOL_VERSION) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "unsupported protocol (this device speaks 1)" })),
        )
            .into_response();
    }
    let raw_code = req.code.unwrap_or_default();
    let normalized = normalize_code(&raw_code);
    if !valid_format(&normalized) && normalized.len() != CODE_LEN {
        // Still needs an open window first: without one this is 403, not
        // 400, so a scanner cannot probe code shapes.
        let has_window = state.window.lock().map(|g| g.is_some()).unwrap_or(false);
        if !has_window {
            return pairing_unavailable();
        }
        CLAIM_FAILURES.note(&caller_ip);
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "pairing code must be 8 characters" })),
        )
            .into_response();
    }
    let mut device_id = req.device_id.unwrap_or_default().trim().to_string();
    if device_id.len() > 128 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "device_id must be at most 128 characters" })),
        )
            .into_response();
    }
    let device_name: String = req
        .device_name
        .unwrap_or_default()
        .trim()
        .chars()
        .take(64)
        .collect();
    let device_name = if device_name.is_empty() {
        "Phone".to_string()
    } else {
        device_name
    };
    let platform = req.platform.unwrap_or_default();
    let platform: String = platform.trim().chars().take(32).collect();

    // Anti-squatting gate: a claim that re-writes an existing row must
    // prove that row's current token. Runs before the invite lookup and
    // the window claim, so a squat burns neither a one-time invite nor
    // the one-time code. Old phones re-pairing a PC that already knows
    // them arrive without proof and get the 409 (update the phone, or
    // remove the paired row on the PC).
    if !device_id.is_empty() {
        let gate = match state.db.lock() {
            Ok(guard) => device_id_gate(
                guard.connection(),
                &device_id,
                req.previous_token.as_deref(),
            ),
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "database unavailable" })),
                )
                    .into_response();
            }
        };
        if let Err(GateError::Conflict) = gate {
            CLAIM_FAILURES.note(&caller_ip);
            return (
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "error": "this device id is already paired to another device; re-pair from that device, or remove it from the PC's paired devices first",
                    "code": "device_id_conflict",
                })),
            )
                .into_response();
        }
        if let Err(GateError::Db(e)) = gate {
            tracing::warn!("device_id gate failed: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "database unavailable" })),
            )
                .into_response();
        }
    }
    if device_id.is_empty() {
        // Fresh device: the PC issues the id, so no two phones can
        // collide on one, and the response returns it for the phone to
        // store and re-pair with.
        device_id = uuid::Uuid::new_v4().to_string();
    }

    // Guest invites (ARCHITECTURE §9) are tried before the window:
    // they work with no window open, and a miss falls through to the
    // owner flow below untouched (no attempts spent either way).
    if let Some(invite) = lookup_invite(&state, &normalized) {
        return claim_with_invite(&state, invite, &device_id, &device_name, &platform);
    }

    // Same-account pairing (ARCHITECTURE §9): both devices sign in, and the
    // claim carries the phone's account for comparison. Checked before the
    // window so a sign-in problem never burns the one-time code.
    let phone_account = req.account_id.unwrap_or_default().trim().to_string();
    let phone_url = req
        .service_url
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/')
        .to_string();
    if phone_account.is_empty() {
        // A miss on every invite is a failed guess at a code.
        CLAIM_FAILURES.note(&caller_ip);
        // No account, no invite match: the code is mistyped, revoked, or
        // the owner's 90-second code, which guests can never use. Say so
        // instead of sending a guest to sign in — that fixes nothing.
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "that code did not match any guest invite — ask the PC owner for an invite code (the 90-second owner code needs a signed-in account)",
                "code": "guest_invite_required",
            })),
        )
            .into_response();
    }
    if phone_account.len() > 128 || phone_url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "sign in to your account on this phone first, then pair",
                "code": "phone_sign_in_required",
            })),
        )
            .into_response();
    }
    let pc_account = state
        .db
        .lock()
        .ok()
        .and_then(|guard| super::render_share::pc_account(guard.connection()));
    let Some((pc_user, pc_url)) = pc_account else {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "sign in to your account on this PC first, then pair",
                "code": "pc_sign_in_required",
            })),
        )
            .into_response();
    };
    if phone_account != pc_user || phone_url != pc_url.trim_end_matches('/') {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "this phone is signed in to a different account than this PC",
                "code": "different_account",
            })),
        )
            .into_response();
    }
    // Check the window state machine.
    let now = std::time::Instant::now();
    let outcome = state.window.lock().map(|mut guard| {
        let w = guard.as_mut().ok_or(ClaimError::NoWindow)?;
        w.claim(&raw_code, now)
    });
    let outcome = outcome.unwrap_or(Err(ClaimError::NoWindow));
    match outcome {
        Ok(()) => {}
        Err(ClaimError::NoWindow) => return pairing_unavailable(),
        Err(ClaimError::Expired) => {
            return (
                StatusCode::GONE,
                Json(serde_json::json!({ "error": "pairing code expired; ask the PC for a new one" })),
            )
                .into_response();
        }
        Err(ClaimError::Wrong { left }) => {
            CLAIM_FAILURES.note(&caller_ip);
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "wrong pairing code", "attempts_left": left })),
            )
                .into_response();
        }
        Err(ClaimError::Locked) => {
            CLAIM_FAILURES.note(&caller_ip);
            // Close a locked window: only the PC's user can open a new one.
            if let Ok(mut guard) = state.window.lock() {
                *guard = None;
            }
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(serde_json::json!({ "error": "too many wrong codes; ask the PC for a new one" })),
            )
                .into_response();
        }
        Err(ClaimError::BadFormat) => {
            CLAIM_FAILURES.note(&caller_ip);
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "pairing code must be 8 characters from ABCDEFGHJKLMNPQRSTUVWXYZ23456789" })),
            )
                .into_response();
        }
    }

    // Window claimed: mint the per-device token and store its hash.
    // Re-pairing the same `device_id` replaces its row and keeps the
    // PC user's `display_name`.
    let token = super::pair_code::mint_token();
    let hash = super::pair_code::token_hash(&token);
    let paired_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let provider_id = {
        let guard = match state.db.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "database unavailable" })),
                )
                    .into_response();
            }
        };
        crate::db::ensure_provider_id(guard.connection()).unwrap_or_default()
    };
    let port = api_port(&state);
    {
        let guard = match state.db.lock() {
            Ok(g) => g,
            Err(_) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "database unavailable" })),
                )
                    .into_response();
            }
        };
        // can_print is deliberately untouched on re-pair: like the PC's
        // rename, the operator's printing choice survives. Fresh rows get
        // 1 from the column default above. The account is re-stored every
        // time instead: re-pairing re-verifies it (ARCHITECTURE §9). Role and expiry
        // follow the credential just used: an owner window promotes
        // (clearing any guest expiry), an invite demotes.
        if let Err(e) = guard.connection().execute(
            "INSERT INTO paired_devices
                 (id, name, display_name, platform, token_hash, paired_at, last_seen_at, can_print,
                  account_id, service_url, role, expires_at)
             VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?5, 1, ?6, ?7, 'owner', NULL)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               platform = excluded.platform,
               token_hash = excluded.token_hash,
               paired_at = excluded.paired_at,
               last_seen_at = excluded.last_seen_at,
               account_id = excluded.account_id,
               service_url = excluded.service_url,
               role = excluded.role,
               expires_at = excluded.expires_at",
            rusqlite::params![
                device_id,
                device_name,
                platform,
                hash,
                paired_at,
                phone_account,
                phone_url
            ],
        ) {
            tracing::warn!("pair claim insert failed: {e}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "could not store the paired device" })),
            )
                .into_response();
        }
    }
    // Single use: close the window.
    if let Ok(mut guard) = state.window.lock() {
        *guard = None;
    }
    (
        StatusCode::OK,
        Json(ClaimResponse {
            provider_id,
            provider_name: crate::commands::api::device_name(),
            provider_platform: std::env::consts::OS.into(),
            port,
            token,
            paired_at,
            device_id,
        }),
    )
        .into_response()
}
