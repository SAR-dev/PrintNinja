//! Pairing-code flow (docs/architecture/PHONE_AND_PC_SHARING.md#pairing): hello + claim,
//! the window state machine, the per-device token gate, and the device
//! registry. Driven through the real router with `oneshot`, so
//! routing/middleware bugs surface here. Time is injected by opening
//! windows with an explicit `opened` — no sleeping.

use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use printninja_lib::api::pair_code::PairingWindow;
use printninja_lib::db::Database;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

type Db = Arc<Mutex<Database>>;
type Window = Arc<Mutex<Option<PairingWindow>>>;

/// In-process requests carry no socket address; insert one like the live
/// server's `into_make_service_with_connect_info` does.
fn with_loopback(mut req: Request<axum::body::Body>) -> Request<axum::body::Body> {
    req.extensions_mut().insert(ConnectInfo(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        50000,
    )));
    req
}

fn with_remote(mut req: Request<axum::body::Body>, ip: Ipv4Addr) -> Request<axum::body::Body> {
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(IpAddr::V4(ip), 50000)));
    req
}

fn setup() -> (Db, Window) {
    let path = std::env::temp_dir().join(format!("printninja_pair_{}.db", uuid::Uuid::new_v4()));
    let db: Db = Arc::new(Mutex::new(
        Database::open(&format!("sqlite:{}", path.display())).expect("open db"),
    ));
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('render_share_enabled', 'true')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .unwrap();
        // This PC is signed in (ARCHITECTURE §9): claims without a matching phone
        // account are refused. Tests that need a signed-out PC delete
        // these rows after setup.
        guard
            .connection()
            .execute(
                "INSERT INTO settings (key, value) VALUES
                     ('share_user_id', 'user-1'),
                     ('share_service_url', 'https://share.test')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .unwrap();
    }
    (db.clone(), Arc::new(Mutex::new(None)))
}

fn router(db: &Db, window: &Window) -> axum::Router {
    let cache =
        std::env::temp_dir().join(format!("printninja_pair_cache_{}", uuid::Uuid::new_v4()));
    printninja_lib::api::routes::router_with_state(
        printninja_lib::api::routes::ApiState {
            db: db.clone(),
            queue: Arc::new(printninja_lib::queue::PrintQueue::new()),
            cache_dir: cache,
            window: window.clone(),
            // No TLS listener in this test: pairing runs on the plain
            // loopback route, cert fetch must 503.
            cert_pem: None,
        },
        false,
        None,
    )
}

fn open_window(window: &Window, code: &str, opened: Instant) {
    *window.lock().unwrap() = Some(PairingWindow::new(code.into(), opened));
}

fn claim_body(code: &str, device_id: &str) -> serde_json::Value {
    serde_json::json!({
        "protocol": 1,
        "code": code,
        "device_id": device_id,
        "device_name": "Test Phone",
        "platform": "android",
        "account_id": "user-1",
        "service_url": "https://share.test",
    })
}

/// `claim_body` plus the re-pair proof: the token the claimant already
/// holds for `device_id` (anti-squatting gate).
fn claim_body_with_token(
    code: &str,
    device_id: &str,
    previous_token: Option<&str>,
) -> serde_json::Value {
    let mut body = claim_body(code, device_id);
    if let Some(t) = previous_token {
        body["previous_token"] = serde_json::json!(t);
    }
    body
}

async fn post_claim(app: axum::Router, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    // The whole file shares the loopback address's failure budget; the
    // per-address budget test uses `post_claim_from` with its own address.
    post_claim_from(&app, Ipv4Addr::LOCALHOST, body).await
}

async fn post_claim_from(
    app: &axum::Router,
    ip: Ipv4Addr,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(with_remote(
            Request::builder()
                .method("POST")
                .uri("/v1/pair/claim")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
            ip,
        ))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn get_hello(app: axum::Router) -> (StatusCode, serde_json::Value) {
    let res = app
        .oneshot(with_loopback(
            Request::builder()
                .uri("/v1/pair/hello")
                .body(axum::body::Body::empty())
                .unwrap(),
        ))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn get_caps(app: axum::Router, token: Option<&str>) -> StatusCode {
    let mut builder = Request::builder().uri("/v1/capabilities");
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let res = app
        .oneshot(with_loopback(
            builder.body(axum::body::Body::empty()).unwrap(),
        ))
        .await
        .unwrap();
    res.status()
}

fn paired_count(db: &Db) -> i64 {
    db.lock()
        .unwrap()
        .connection()
        .query_row("SELECT COUNT(*) FROM paired_devices", [], |r| r.get(0))
        .unwrap()
}

// ── happy path ──────────────────────────────────────────────────────

#[tokio::test]
async fn claim_succeeds_token_works_and_device_is_listed() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());

    // Hello answers while the window is open.
    let (status, hello) = get_hello(router(&db, &window)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["window_open"], true);
    assert!(hello["provider_id"].is_string());
    assert!(hello["port"].is_number());

    // Claim with lowercase: normalization accepts it. A dash is no
    // longer cosmetic — it fails the format check (400), spending no
    // attempt and leaving the window open.
    let (status, reply) = post_claim(router(&db, &window), claim_body("k7qm4xpd", "phone-1")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let token = reply["token"].as_str().expect("token").to_string();
    assert_eq!(token.len(), 32);
    assert_eq!(reply["provider_id"], hello["provider_id"]);

    // The token works on the gated endpoints…
    assert_eq!(
        get_caps(router(&db, &window), Some(&token)).await,
        StatusCode::OK
    );
    // …and the device is in the registry.
    assert_eq!(paired_count(&db), 1);
    let name: String = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT name FROM paired_devices WHERE id = 'phone-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(name, "Test Phone");

    // Single use: the window is closed, so the code is refused — but
    // hello still answers (discovery is not gated on a window, or guest
    // invites would be undiscoverable).
    let (status, hello) = get_hello(router(&db, &window)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hello["window_open"], false);
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-2")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── window state machine ────────────────────────────────────────────

#[tokio::test]
async fn no_window_expired_wrong_locked_and_disabled() {
    // No window: the owner code is refused, but hello still answers —
    // a guest invite is claimed with no window open.
    let (db, window) = setup();
    let (status, hello) = get_hello(router(&db, &window)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hello["window_open"], false);
    let (status, claim) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(claim["error"], "pairing is not available on this device");

    // Expired window: 410. (Opened further back than the default
    // 90 s TTL; the env override is unset in tests.)
    open_window(
        &window,
        "K7QM4XPD",
        Instant::now() - Duration::from_secs(91),
    );
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::GONE);

    // Wrong code: 401 with attempts left.
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, body) = post_claim(router(&db, &window), claim_body("AAAAAAAA", "phone-1")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(body["attempts_left"], 4);

    // Malformed code: 400, and it does not consume an attempt.
    let (status, _) = post_claim(router(&db, &window), claim_body("short", "phone-1")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    {
        let guard = window.lock().unwrap();
        assert_eq!(guard.as_ref().map(|w| w.wrong()), Some(1));
    }

    // Unsupported protocol: 400.
    let mut bad = claim_body("K7QM4XPD", "phone-1");
    bad["protocol"] = serde_json::json!(999);
    let (status, _) = post_claim(router(&db, &window), bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Four more wrong guesses lock the window: 429, and the right code
    // afterwards is refused.
    for _ in 0..3 {
        let (status, _) = post_claim(router(&db, &window), claim_body("AAAAAAAA", "phone-1")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, _) = post_claim(router(&db, &window), claim_body("AAAAAAAA", "phone-1")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    // Locked windows close: the next claim sees no window.
    assert!(
        status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::FORBIDDEN,
        "locked window stays closed: {status}"
    );

    // Sharing disabled: 403 even with an open window.
    let (db2, window2) = setup();
    {
        let guard = db2.lock().unwrap();
        guard
            .connection()
            .execute(
                "UPDATE settings SET value = 'false' WHERE key = 'render_share_enabled'",
                [],
            )
            .unwrap();
    }
    open_window(&window2, "K7QM4XPD", Instant::now());
    let (status, _) = post_claim(router(&db2, &window2), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get_hello(router(&db2, &window2)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn per_address_claim_budget_throttles_a_guesser() {
    // The per-source-address tracker (`CLAIM_FAILURES`), separate from the
    // window's own 5-wrong-code lock: 10 failures inside a minute, then
    // 429. Malformed codes note a failure without consuming a window
    // attempt, so the window lock cannot mask the address budget. A
    // non-loopback private address keeps this test off the budget that
    // the rest of the file shares.
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let app = router(&db, &window);
    let guesser = Ipv4Addr::new(192, 168, 1, 50);
    for _ in 0..10 {
        let (status, _) =
            post_claim_from(&app, guesser, claim_body("short", "phone-guesser")).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "malformed, noted, window untouched"
        );
    }
    // The 11th attempt is throttled before any code is checked — the
    // right code would fail too.
    let (status, body) =
        post_claim_from(&app, guesser, claim_body("K7QM4XPD", "phone-guesser")).await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "the 11th failure from one address is throttled: {body}"
    );
    // A different address keeps its own budget.
    let (status, body) = post_claim_from(
        &app,
        Ipv4Addr::new(192, 168, 1, 51),
        claim_body("K7QM4XPD", "phone-1"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a fresh address can still claim: {body}"
    );
}

#[tokio::test]
async fn guest_miss_names_the_invite_instead_of_sign_in() {
    // No account and no matching invite: mistyped, revoked, or the
    // owner's window code, which guests can never use. The answer names
    // the invite instead of sending a guest to sign in.
    let (db, window) = setup();
    let mut body = claim_body("K7QM4XPD", "phone-9");
    body["account_id"] = serde_json::json!("");
    body["service_url"] = serde_json::json!("");
    let (status, reply) = post_claim(router(&db, &window), body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(reply["code"], "guest_invite_required");

    // A signed-in caller with the same unknown code keeps the old
    // answer: the window is shut, so pairing is unavailable.
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ── registry ────────────────────────────────────────────────────────

#[tokio::test]
async fn removing_a_device_makes_its_token_fail_immediately() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (_, reply) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    let token = reply["token"].as_str().unwrap().to_string();
    assert_eq!(
        get_caps(router(&db, &window), Some(&token)).await,
        StatusCode::OK
    );
    db.lock()
        .unwrap()
        .connection()
        .execute("DELETE FROM paired_devices WHERE id = 'phone-1'", [])
        .unwrap();
    assert_eq!(
        get_caps(router(&db, &window), Some(&token)).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn reclaiming_same_device_replaces_row_invalidates_old_token_keeps_rename() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (_, first) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    let first_token = first["token"].as_str().unwrap().to_string();

    // The PC user renames the phone.
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE paired_devices SET display_name = 'Shop Phone' WHERE id = 'phone-1'",
            [],
        )
        .unwrap();

    // Re-pair with a new code: same device_id plus proof of the row's
    // current token replaces the row.
    open_window(&window, "BBBBBBBB", Instant::now());
    let (status, second) = post_claim(
        router(&db, &window),
        claim_body_with_token("BBBBBBBB", "phone-1", Some(&first_token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let second_token = second["token"].as_str().unwrap().to_string();
    assert_ne!(first_token, second_token);
    assert_eq!(second["device_id"], "phone-1");

    assert_eq!(paired_count(&db), 1, "re-pair replaces, not duplicates");
    assert_eq!(
        get_caps(router(&db, &window), Some(&first_token)).await,
        StatusCode::UNAUTHORIZED,
        "the old token dies with the row"
    );
    assert_eq!(
        get_caps(router(&db, &window), Some(&second_token)).await,
        StatusCode::OK
    );
    let display: Option<String> = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT display_name FROM paired_devices WHERE id = 'phone-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(display.as_deref(), Some("Shop Phone"));
}

/// A holder of a valid code cannot take over another device's id
/// without that row's token: the squat is refused with 409, the victim
/// row is untouched, and the code is not burned.
#[tokio::test]
async fn claiming_another_devices_id_without_its_token_is_refused() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, first) =
        post_claim(router(&db, &window), claim_body("K7QM4XPD", "victim-1")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let victim_token = first["token"].as_str().unwrap().to_string();

    // A different address claims the open code while presenting the
    // victim's id without its token. (The 409 below notes a failure on
    // the process-global `CLAIM_FAILURES`, so this address stays clear
    // of the 192.168.1.50 budget the throttle test consumes.)
    open_window(&window, "BBBBBBBB", Instant::now());
    let (status, body) = post_claim_from(
        &router(&db, &window),
        Ipv4Addr::new(192, 168, 1, 60),
        claim_body("BBBBBBBB", "victim-1"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "device_id_conflict");

    // The victim row is untouched and still authenticates…
    assert_eq!(paired_count(&db), 1, "the squat created no row");
    assert_eq!(
        get_caps(router(&db, &window), Some(&victim_token)).await,
        StatusCode::OK,
        "the victim's token still works"
    );
    // …and the code was not burned: a clean device can claim it.
    let (status, body) = post_claim(router(&db, &window), claim_body("BBBBBBBB", "phone-2")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the code survived the squat: {body}"
    );
}

/// The same squat through a guest invite is refused just as early:
/// the gate runs before the invite is spent.
#[tokio::test]
async fn a_squat_with_a_guest_invite_burns_neither_the_row_nor_the_invite() {
    let (db, window) = setup();
    seed_invite(&db, "VV1CT1ME", "2030-01-01T00:00:00Z", Some(1), true);
    seed_invite(&db, "VV1CT1M2", "2030-01-01T00:00:00Z", Some(1), true);

    // The squat 409s below note a failure on `CLAIM_FAILURES`, which is
    // process-global: these addresses must stay clear of the 192.168.1.50
    // budget that `per_address_claim_budget_throttles_a_guesser` consumes.
    //
    // First holder of an invite claiming "victim-1" for the first time
    // is legitimate — no row exists yet, so no proof is needed.
    let (status, body) = post_claim_from(
        &router(&db, &window),
        Ipv4Addr::new(192, 168, 1, 60),
        claim_body("VV1CT1ME", "victim-1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row_token = body["token"].as_str().unwrap().to_string();

    // A second claimant presenting the id without the row's token is
    // refused before the invite is spent.
    let (status, body) = post_claim_from(
        &router(&db, &window),
        Ipv4Addr::new(192, 168, 1, 61),
        claim_body("VV1CT1M2", "victim-1"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "device_id_conflict");

    // The row is still the first claimant's…
    assert_eq!(
        get_caps(router(&db, &window), Some(&row_token)).await,
        StatusCode::OK
    );
    assert_eq!(paired_count(&db), 1);
    // …and the second invite kept its use: a clean id redeems it.
    let (status, body) =
        post_claim(router(&db, &window), claim_body("VV1CT1M2", "phone-clean")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the invite survived the squat: {body}"
    );
}

/// A fresh claim that sends no device id gets a PC-minted one: the
/// response echoes it, the row is written under it, and re-pairing with
/// it plus its token succeeds.
#[tokio::test]
async fn a_fresh_claim_without_a_device_id_gets_a_minted_one() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let mut body = claim_body("K7QM4XPD", "");
    body.as_object_mut().unwrap().remove("device_id");
    let (status, reply) = post_claim(router(&db, &window), body).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let minted = reply["device_id"].as_str().unwrap().to_string();
    assert!(!minted.is_empty());
    assert_ne!(minted.len(), 8, "not a pairing code");
    let token = reply["token"].as_str().unwrap().to_string();
    assert_eq!(paired_count(&db), 1);
    let row_id: String = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT id FROM paired_devices", [], |r| r.get(0))
        .unwrap();
    assert_eq!(row_id, minted, "the row is written under the minted id");

    // Re-pairing with the minted id + its token works and replaces.
    open_window(&window, "BBBBBBBB", Instant::now());
    let (status, second) = post_claim(
        router(&db, &window),
        claim_body_with_token("BBBBBBBB", &minted, Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["device_id"], minted);
    assert_eq!(paired_count(&db), 1);
}

/// An over-long device id is refused before anything is spent.
#[tokio::test]
async fn an_overlong_device_id_is_refused_without_spending_the_code() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, body) = post_claim(
        router(&db, &window),
        claim_body("K7QM4XPD", &"x".repeat(129)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("128"));
    assert_eq!(paired_count(&db), 0);
    // The code is still claimable.
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn old_shared_secret_is_refused() {
    let (db, window) = setup();
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('render_secret', 'old-shared')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .unwrap();
    }
    assert_eq!(
        get_caps(router(&db, &window), Some("old-shared")).await,
        StatusCode::UNAUTHORIZED,
        "the QR-era secret buys nothing"
    );
}

#[tokio::test]
async fn non_private_callers_are_rejected() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    // Documentation address (TEST-NET-3): public, so both routes refuse.
    let public = Ipv4Addr::new(203, 0, 113, 7);
    let res = router(&db, &window)
        .oneshot(with_remote(
            Request::builder()
                .uri("/v1/pair/hello")
                .body(axum::body::Body::empty())
                .unwrap(),
            public,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = router(&db, &window)
        .oneshot(with_remote(
            Request::builder()
                .method("POST")
                .uri("/v1/pair/claim")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    claim_body("K7QM4XPD", "phone-1").to_string(),
                ))
                .unwrap(),
            public,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    // The refused claim consumed no attempt.
    assert_eq!(window.lock().unwrap().as_ref().map(|w| w.wrong()), Some(0));
}

// ── live server (ConnectInfo present) ───────────────────────────────

#[tokio::test]
async fn hello_and_claim_work_over_a_live_loopback_server() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let app = router(&db, &window);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ephemeral port");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("serve");
    });
    let client = reqwest::Client::new();
    let hello: serde_json::Value = client
        .get(format!("http://127.0.0.1:{port}/v1/pair/hello"))
        .send()
        .await
        .expect("hello reachable")
        .error_for_status()
        .expect("hello 200")
        .json()
        .await
        .expect("hello json");
    assert_eq!(hello["protocol"], 1);
    let reply: serde_json::Value = client
        .post(format!("http://127.0.0.1:{port}/v1/pair/claim"))
        .json(&claim_body("K7QM4XPD", "phone-live"))
        .send()
        .await
        .expect("claim reachable")
        .error_for_status()
        .expect("claim 200")
        .json()
        .await
        .expect("claim json");
    let token = reply["token"].as_str().expect("token").to_string();
    let caps = client
        .get(format!("http://127.0.0.1:{port}/v1/capabilities"))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("caps reachable");
    assert_eq!(caps.status(), reqwest::StatusCode::OK);
}

/// A fresh claim can always print: `can_print` defaults true, and only
/// an explicit toggle changes it (re-pairing keeps the stored choice).
#[tokio::test]
async fn claim_defaults_can_print_to_true() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-9")).await;
    assert_eq!(status, StatusCode::OK);
    let can_print: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT can_print FROM paired_devices WHERE id = 'phone-9'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(can_print, 1, "fresh pairs print");
}

// ── same-account pairing (ARCHITECTURE §9) ──────────────────────────

/// A phone that sends no account is told to sign in first — and the code
/// is not burned: signing in and retrying on the same window succeeds.
#[tokio::test]
async fn claim_without_phone_account_is_400_and_keeps_the_window() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let mut bare = claim_body("K7QM4XPD", "phone-1");
    bare.as_object_mut().unwrap().remove("account_id");
    bare.as_object_mut().unwrap().remove("service_url");
    let (status, body) = post_claim(router(&db, &window), bare).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "guest_invite_required");
    assert_eq!(paired_count(&db), 0, "no row on refusal");

    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::OK, "same code works after sign-in");
}

/// A PC that is signed out refuses every claim until it signs in.
#[tokio::test]
async fn claim_refuses_when_pc_signed_out() {
    let (db, window) = setup();
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "DELETE FROM settings WHERE key IN ('share_user_id', 'share_service_url')",
            [],
        )
        .unwrap();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, body) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "pc_sign_in_required");
    assert_eq!(paired_count(&db), 0, "no row on refusal");
}

/// A phone on another account (or another server) is refused.
#[tokio::test]
async fn claim_refuses_different_account() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let mut other = claim_body("K7QM4XPD", "phone-1");
    other["account_id"] = serde_json::json!("user-2");
    let (status, body) = post_claim(router(&db, &window), other).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "different_account");

    open_window(&window, "BBBBBBBB", Instant::now());
    let mut elsewhere = claim_body("BBBBBBBB", "phone-1");
    elsewhere["service_url"] = serde_json::json!("https://other.example");
    let (status, body) = post_claim(router(&db, &window), elsewhere).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "different_account");
    assert_eq!(paired_count(&db), 0, "no row on refusal");
}

/// The claim stores the verified account on the row for the gate's
/// later re-checks.
#[tokio::test]
async fn claim_stores_account_on_row() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::OK);
    let (account, url): (Option<String>, Option<String>) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT account_id, service_url FROM paired_devices WHERE id = 'phone-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(account.as_deref(), Some("user-1"));
    assert_eq!(url.as_deref(), Some("https://share.test"));
}

/// A dashed code is malformed, not wrong: 400 without spending an
/// attempt, and the window stays open for the real code.
#[tokio::test]
async fn dashed_code_is_malformed_not_wrong() {
    let (db, window) = setup();
    open_window(&window, "K7QM4XPD", Instant::now());
    let (status, _) = post_claim(router(&db, &window), claim_body("k7qm-4xpd", "phone-1")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(paired_count(&db), 0);
    {
        let guard = window.lock().unwrap();
        assert_eq!(guard.as_ref().map(|w| w.wrong()), Some(0));
    }
    let (status, _) = post_claim(router(&db, &window), claim_body("K7QM4XPD", "phone-1")).await;
    assert_eq!(status, StatusCode::OK);
}

// ── guest invites (ARCHITECTURE §9) ───────────────────────────────

/// Mint an invite straight into the DB (the command layer is thin).
fn seed_invite(db: &Db, code: &str, expires_at: &str, uses_left: Option<i64>, can_print: bool) {
    use sha2::Digest as _;
    let hash = format!("{:x}", sha2::Sha256::digest(code.as_bytes()));
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "INSERT INTO pairing_invites
                 (id, code_hash, created_at, expires_at, uses_left, can_print, created_by)
             VALUES (?1, ?2, datetime('now'), ?3, ?4, ?5, 'user-1')",
            rusqlite::params![
                format!("inv-{code}"),
                hash,
                expires_at,
                uses_left,
                i64::from(can_print)
            ],
        )
        .unwrap();
}

fn guest_body(code: &str, device_id: &str) -> serde_json::Value {
    // No account fields: guests have no account.
    serde_json::json!({
        "protocol": 1,
        "code": code,
        "device_id": device_id,
        "device_name": "Guest Phone",
        "platform": "android",
    })
}

/// An invite redeems with no window open, no account anywhere: the row
/// is a guest with the invite's expiry and print preset.
#[tokio::test]
async fn invite_claim_needs_no_window_no_account() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2030-01-01T00:00:00Z", None, true);
    let (status, reply) = post_claim(router(&db, &window), guest_body("12345678", "guest-1")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(reply["token"].as_str().is_some_and(|t| t.len() == 32));
    let (role, account, can_print, expires): (String, Option<String>, i64, Option<String>) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT role, account_id, can_print, expires_at FROM paired_devices WHERE id = 'guest-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(role, "guest");
    assert_eq!(account, None, "guests store no account");
    assert_eq!(can_print, 1);
    assert_eq!(expires.as_deref(), Some("2030-01-01T00:00:00Z"));
}

/// Discovery for invites: hello answers with no window open, so the
/// phone's subnet probe finds the PC. Regression: hello used to 403
/// without a window, and invites were undiscoverable ("could not find
/// your PC") unless the address was typed by hand.
#[tokio::test]
async fn hello_discovers_a_windowless_pc_for_invites() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2030-01-01T00:00:00Z", None, true);
    let (status, hello) = get_hello(router(&db, &window)).await;
    assert_eq!(status, StatusCode::OK, "{hello}");
    assert_eq!(hello["window_open"], false);
    assert!(hello["provider_id"].is_string());
    // …and the invite found that way still redeems.
    let (status, reply) = post_claim(router(&db, &window), guest_body("12345678", "guest-9")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
}

/// A render-only invite stamps can_print false.
#[tokio::test]
async fn invite_claim_honors_print_preset() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2030-01-01T00:00:00Z", None, false);
    let (status, _) = post_claim(router(&db, &window), guest_body("12345678", "guest-2")).await;
    assert_eq!(status, StatusCode::OK);
    let can_print: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT can_print FROM paired_devices WHERE id = 'guest-2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(can_print, 0);
}

/// Past invites answer 410, spending nothing and storing nothing.
#[tokio::test]
async fn expired_invite_is_410() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2020-01-01T00:00:00Z", None, true);
    let (status, body) = post_claim(router(&db, &window), guest_body("12345678", "guest-3")).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["code"], "invite_expired");
    assert_eq!(paired_count(&db), 0);
}

/// A single-use invite redeems once; the second claim is told it is used up.
#[tokio::test]
async fn two_simultaneous_claims_cannot_spend_one_invite() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2030-01-01T00:00:00Z", Some(1), true);
    let app = router(&db, &window);
    let (a, b) = tokio::join!(
        post_claim(app.clone(), guest_body("12345678", "guest-a")),
        post_claim(app, guest_body("12345678", "guest-b")),
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|status| **status == StatusCode::OK)
            .count(),
        1,
        "exactly one concurrent claim wins the single use"
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|status| **status == StatusCode::GONE)
            .count(),
        1
    );
    assert_eq!(paired_count(&db), 1);
}

#[tokio::test]
async fn single_use_invite_exhausts() {
    let (db, window) = setup();
    seed_invite(&db, "12345678", "2030-01-01T00:00:00Z", Some(1), true);
    let (status, _) = post_claim(router(&db, &window), guest_body("12345678", "guest-4")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = post_claim(router(&db, &window), guest_body("12345678", "guest-5")).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(body["code"], "invite_exhausted");
    assert_eq!(paired_count(&db), 1, "only the first claim stored a row");
}
