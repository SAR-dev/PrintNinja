//! Integration tests for the REST API: auth, idempotency, and route wiring.
//!
//! A real axum server is bound to an ephemeral port and driven with
//! `reqwest`, so routing/middleware bugs surface here instead of at runtime.

use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use printninja_lib::db::Database;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

type Db = Arc<Mutex<Database>>;

static CALLBACK_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn setup() -> Db {
    // A UUID, not a timestamp: Windows' clock is coarse enough that parallel
    // tests could get the same file name and share (and lock) one SQLite DB.
    let path = std::env::temp_dir().join(format!("printninja_api_{}.db", uuid::Uuid::new_v4()));

    // `Database::open` is the one schema path: DDL, migrations, WAL, busy
    // timeout — so the test exercises exactly what the app runs.
    Arc::new(Mutex::new(
        Database::open(&format!("sqlite:{}", path.display())).expect("open db"),
    ))
}

fn seed_printers_and_templates(db: &Db) -> (String, String) {
    let guard = db.lock().unwrap();
    let c = guard.connection();

    c.execute(
        "INSERT INTO printers (name, type, address, language) VALUES ('Desk','ipp','1.2.3.4','pdf')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO templates (name, page_w_mm, page_h_mm, orientation, html, css)
         VALUES ('Receipt',120,200,'portrait','<p>hi</p>','')",
        [],
    )
    .unwrap();
    drop(guard);
    ("Desk".to_string(), "Receipt".to_string())
}

// ───────────────────────────────────────────────────────────────
// auth
// ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn health_is_open_without_a_key() {
    let db = setup();
    let app = router(&db);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/health")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn health_reports_the_database() {
    let db = setup();
    let app = router(&db);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/health")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    assert_eq!(body["status"], "ok");
    assert_eq!(body["db"], "up");
}

#[tokio::test]
async fn metrics_reports_counters() {
    let db = setup();
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO print_jobs (status, source, copies, is_test) VALUES ('success', 'api', 1, 0)",
                [],
            )
            .unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO batches (total, done, failed, mode, status) VALUES (2, 1, 0, 'per_record', 'printing')",
                [],
            )
            .unwrap();
    }
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/metrics")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    assert_eq!(body["jobs"]["success"], 1);
    assert_eq!(body["jobs"]["queued"], 0);
    assert_eq!(body["batches"]["active"], 1);
    assert!(body["printers"]["tracked"].is_number());
}

#[tokio::test]
async fn metrics_prometheus_renders_gauges() {
    let db = setup();
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO print_jobs (status, source, copies, is_test) VALUES ('failed', 'api', 1, 0)",
                [],
            )
            .unwrap();
    }
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/metrics/prometheus")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/plain"));
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(
        text.contains("printninja_jobs{status=\"failed\"} 1\n"),
        "failed gauge must render: {text}"
    );
    assert!(text.contains("printninja_batches_active 0\n"), "{text}");
    assert!(text.contains("# TYPE printninja_jobs gauge"), "{text}");
    assert!(
        text.contains("# TYPE printninja_jobs_completed_total counter"),
        "completed totals are counters: {text}"
    );
    for outcome in ["success", "failed", "cancelled"] {
        assert!(
            text.contains(&format!(
                "printninja_jobs_completed_total{{outcome=\"{outcome}\"}} "
            )),
            "outcome {outcome} rendered: {text}"
        );
    }
}

#[tokio::test]
async fn printers_lists_without_auth() {
    let db = setup();
    seed_printers_and_templates(&db);
    let app = router(&db);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/printers")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::OK);
}

// ───────────────────────────────────────────────────────────────
// route wiring (regression for the shadowed DELETE route)
// ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn jobs_id_supports_both_get_and_delete() {
    let db = setup();

    {
        let guard = db.lock().unwrap();
        let c = guard.connection();
        c.execute(
            "INSERT INTO print_jobs (source, status, copies, is_test)
             VALUES ('api','queued',1,0)",
            [],
        )
        .unwrap();
    }

    // GET /v1/jobs/1 must work (previously shadowed by the DELETE route).
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/jobs/1")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "GET /v1/jobs/{{id}} must not 404/405"
    );

    // DELETE /v1/jobs/1 must cancel the queued job.
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/v1/jobs/1")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::NO_CONTENT,
        "DELETE must reach its handler"
    );

    let guard = db.lock().unwrap();
    let c = guard.connection();
    let status: String = c
        .query_row("SELECT status FROM print_jobs WHERE id = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(status, "cancelled");
}

// ───────────────────────────────────────────────────────────────
// idempotency
// ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn duplicate_idempotency_key_does_not_create_a_second_job() {
    let db = setup();
    seed_printers_and_templates(&db);

    let body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "data": {"order": 1}
    })
    .to_string();

    // First request creates the job.
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "order-1042")
                .body(axum::body::Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    // The first request runs the real pipeline. On a non-Windows CI host the
    // print itself fails (no spooler), so assert only that it was *not*
    // silently accepted as "queued" — and, crucially, that it still wrote a
    // history row carrying the idempotency key, which is what makes the
    // replay detectable at all.
    assert_ne!(res.status(), StatusCode::ACCEPTED);

    // Replay must be rejected.
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "order-1042")
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK, "replay returns 200 duplicate");

    let guard = db.lock().unwrap();
    let c = guard.connection();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM print_jobs WHERE idempotency_key = 'order-1042'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1, "idempotent replay must not print twice");
}

/// P12: two simultaneous requests with one idempotency key print once.
/// Both can pass the `check_auth` fast path before either inserts; the
/// unique index on `idempotency_key` is what still records one job — the
/// loser answers `200 duplicate` instead of running the pipeline again.
#[tokio::test]
async fn two_simultaneous_requests_with_one_key_print_once() {
    let db = setup();
    seed_printers_and_templates(&db);

    let body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "data": {"order": 2}
    })
    .to_string();

    let send = |app: axum::Router, body: String| async move {
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "race-1")
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
    };

    // Interleaved on one runtime, so each request gets past the replay
    // fast-path check before the other's insert lands, worst case.
    let (res_a, res_b) = tokio::join!(send(router(&db), body.clone()), send(router(&db), body),);

    // One of the two ran the pipeline (its status is the pipeline's own —
    // success or failure), and the other is the 200 duplicate.
    let duplicates = [res_a.status(), res_b.status()]
        .iter()
        .filter(|s| **s == StatusCode::OK)
        .count();
    assert!(
        duplicates >= 1,
        "the loser must answer 200 duplicate, got {:?} and {:?}",
        res_a.status(),
        res_b.status()
    );

    let guard = db.lock().unwrap();
    let c = guard.connection();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM print_jobs WHERE idempotency_key = 'race-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        n,
        1,
        "one key must record exactly one job (statuses {:?}, {:?})",
        res_a.status(),
        res_b.status()
    );
}

/// Idempotency keys are scoped to the caller, not global: the same key from
/// two different paired devices creates **two** jobs — both run the pipeline
/// — instead of the second silently becoming a `duplicate` of the first's.
/// (Security finding #4: a globally-unique key let one caller suppress
/// another's job and learn its `job_id`.)
#[tokio::test]
async fn the_same_idempotency_key_from_two_devices_creates_two_jobs() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "scope-token-1");

    // A second paired phone with its own token, so the two requests carry
    // distinct `requested_by_device_id` stamps.
    {
        use sha2::Digest as _;
        let hash = format!("{:x}", sha2::Sha256::digest(b"scope-token-2"));
        db.lock()
            .unwrap()
            .connection()
            .execute(
                "INSERT INTO paired_devices
                     (id, name, display_name, platform, token_hash, paired_at, last_seen_at,
                      account_id, service_url)
                 VALUES ('phone-2', 'Second Phone', NULL, 'android', ?1,
                         datetime('now'), datetime('now'), 'user-1', 'https://share.test')",
                [&hash],
            )
            .unwrap();
    }

    // A LAN print carrying an explicit `Idempotency-Key` header.
    async fn post_with_key(
        db: &Db,
        ip: std::net::Ipv4Addr,
        token: &str,
        key: &str,
    ) -> (StatusCode, serde_json::Value) {
        let mut req = Request::builder()
            .method("POST")
            .uri("/v1/print")
            .header("content-type", "application/json")
            .header("idempotency-key", key)
            .header("authorization", format!("Bearer {token}"))
            .body(axum::body::Body::from(
                serde_json::json!({
                    "template": "Receipt",
                    "printer": "Desk",
                    "data": {"order": 42}
                })
                .to_string(),
            ))
            .unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(IpAddr::V4(ip), 50000)));
        let res = router(db).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    let (st1, body1) = post_with_key(&db, lan_ip(40), "scope-token-1", "shared-key-1").await;
    let (st2, body2) = post_with_key(&db, lan_ip(41), "scope-token-2", "shared-key-1").await;

    // Both clear auth (the physical print to 1.2.3.4 fails on CI — that is
    // expected); the point is that neither is folded into the other.
    assert_ne!(st1, StatusCode::UNAUTHORIZED, "phone-1 must be accepted");
    assert_ne!(st2, StatusCode::UNAUTHORIZED, "phone-2 must be accepted");
    assert_ne!(
        body1.get("status").and_then(|v| v.as_str()),
        Some("duplicate"),
        "first request is never a duplicate: {body1}"
    );
    assert_ne!(
        body2.get("status").and_then(|v| v.as_str()),
        Some("duplicate"),
        "the second device's key must not resolve to the first's job: {body2}"
    );

    // One key, two callers -> two rows, each stamped with its own device.
    let (n, d1, d2): (i64, i64, i64) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT COUNT(*),
                    SUM(requested_by_device_id = 'phone-1'),
                    SUM(requested_by_device_id = 'phone-2')
             FROM print_jobs WHERE idempotency_key = 'shared-key-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(n, 2, "one key, two callers -> two jobs (both printed)");
    assert_eq!(d1, 1, "phone-1's job is recorded");
    assert_eq!(d2, 1, "phone-2's job is recorded");
}

/// `callback_url` validation: invalid URLs are refused with 400+code before
/// any DB work; valid https URLs are accepted (best-effort callback after
/// terminal state, not a silent drop).
///
/// `await_holding_lock` is allowed on purpose: env is process-global, so
/// this test holds the test-serialization lock for its whole duration; the
/// guard is task-local and never crosses a spawn boundary.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn callback_url_is_refused_with_400_before_anything_runs() {
    let _env_guard = CALLBACK_ENV_LOCK.lock().unwrap();
    // Ensure clean env for this validation test
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_HTTP");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_PRIVATE");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOWLIST");
    std::env::remove_var("PRINTNINJA_CALLBACK_SECRET");
    let db = setup();
    seed_printers_and_templates(&db);

    // Invalid: http (https only by default) must be refused with code callback_url_invalid and create no job.
    let bad_body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "callback_url": "http://example.com/done"
    })
    .to_string();

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(bad_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "invalid callback_url must be refused"
    );
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let msg = String::from_utf8_lossy(&bytes);
    assert!(
        msg.contains("callback_url"),
        "the refusal names the field: {msg}"
    );
    assert!(
        msg.contains("callback_url_invalid"),
        "the refusal carries code callback_url_invalid: {msg}"
    );
    let guard = db.lock().unwrap();
    let n: i64 = guard
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "nothing runs for a refused invalid callback_url");

    // Valid https URL must be accepted (not 400) and must create a job row.
    // The print itself will fail on CI (no spooler) but that is a 500 with a row, not a 400.
    drop(guard);
    let good_body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "callback_url": "https://example.com/done"
    })
    .to_string();
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(good_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "valid https callback_url must not be 400"
    );
    let guard = db.lock().unwrap();
    let n: i64 = guard
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "valid callback_url must create a job");
}

/// Same env-serialization rationale as
/// `callback_url_is_refused_with_400_before_anything_runs`.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn callback_url_private_and_credentials_are_rejected() {
    let _env_guard = CALLBACK_ENV_LOCK.lock().unwrap();
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_HTTP");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_PRIVATE");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOWLIST");
    std::env::remove_var("PRINTNINJA_CALLBACK_SECRET");
    let db = setup();
    seed_printers_and_templates(&db);

    for (name, url) in [
        ("private", "https://192.168.1.10/done"),
        ("credentials", "https://user:pass@example.com/done"),
        (
            "too_long",
            &format!("https://example.com/{}", "a".repeat(2048)),
        ),
    ] {
        let body = serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "callback_url": url
        })
        .to_string();
        let app = router(&db);
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/print")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "case {name} with url {url} must be 400"
        );
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let msg = String::from_utf8_lossy(&bytes);
        assert!(msg.contains("callback_url_invalid"), "case {name}: {msg}");
    }
}

/// Same env-serialization rationale as
/// `callback_url_is_refused_with_400_before_anything_runs`.
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn callback_is_dispatched_on_success_or_failed_but_not_on_duplicate() {
    use std::sync::{Arc, Mutex as StdMutex};
    type Captured = (axum::http::HeaderMap, Vec<u8>);
    let _env_guard = CALLBACK_ENV_LOCK.lock().unwrap();
    // Allow http + private for the local mock server
    std::env::set_var("PRINTNINJA_CALLBACK_ALLOW_HTTP", "1");
    std::env::set_var("PRINTNINJA_CALLBACK_ALLOW_PRIVATE", "1");
    std::env::set_var("PRINTNINJA_CALLBACK_SECRET", "test-secret-123");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOWLIST");

    let received: Arc<StdMutex<Vec<Captured>>> = Arc::new(StdMutex::new(Vec::new()));
    let received_clone = received.clone();

    // Mock POS server - captures raw bytes as Vec<u8> via String extractor to avoid extra crate
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mock_app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
            let received_clone = received_clone.clone();
            async move {
                received_clone
                    .lock()
                    .unwrap()
                    .push((headers, body.into_bytes()));
                axum::http::StatusCode::OK
            }
        }),
    );
    tokio::spawn(async move {
        axum::serve(listener, mock_app).await.unwrap();
    });

    let db = setup();
    seed_printers_and_templates(&db);
    let callback_url = format!("http://127.0.0.1:{port}/hook");

    // First print with callback - should dispatch (even though print fails on CI, it still reaches terminal failed state)
    let body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "callback_url": callback_url
    })
    .to_string();

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "cb-test-1")
                .body(axum::body::Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    // Could be 500 (print failed) or 200 (if somehow succeeded) - either is not 400
    assert_ne!(res.status(), StatusCode::BAD_REQUEST);

    // Wait for the spawned callback (first attempt is immediate, plus a bit for the print pipeline)
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let count = received.lock().unwrap().len();
    assert_eq!(count, 1, "callback must be dispatched once (got {count})");

    // Validate headers and body of the dispatched callback
    {
        let guard = received.lock().unwrap();
        let (headers, body) = &guard[0];
        let event = headers
            .get("x-printninja-event")
            .expect("X-PrintNinja-Event")
            .to_str()
            .unwrap();
        assert!(
            event == "print.succeeded" || event == "print.failed",
            "event must be print.succeeded or print.failed, got {event}"
        );
        let job_id = headers
            .get("x-printninja-job-id")
            .expect("X-PrintNinja-Job-Id")
            .to_str()
            .unwrap();
        assert!(!job_id.is_empty(), "job_id header present");
        let ua = headers.get("user-agent").unwrap().to_str().unwrap();
        assert_eq!(ua, "PrintNinja/2.5");
        // HMAC signature when secret set
        let sig = headers
            .get("x-printninja-signature")
            .expect("X-PrintNinja-Signature")
            .to_str()
            .unwrap();
        assert!(sig.starts_with("sha256="), "signature format {sig}");
        let sig_hex = &sig["sha256=".len()..];
        assert_eq!(sig_hex.len(), 64, "sha256 hex length");
        // Verify HMAC matches body
        let expected = printninja_lib::api::callback::hmac_sha256_hex("test-secret-123", body);
        assert_eq!(sig_hex, expected, "hmac must match body");

        let json: serde_json::Value = serde_json::from_slice(body).unwrap();
        assert_eq!(json["job_id"].as_str().unwrap(), job_id);
        assert!(json["printer"].as_str().is_some());
        assert!(json["timestamp"].is_string());
        assert_eq!(json["idempotency_key"].as_str().unwrap(), "cb-test-1");
        // event/status coherence
        if event == "print.succeeded" {
            assert_eq!(json["status"], "success");
        } else {
            assert_eq!(json["status"], "failed");
        }
    }

    // Duplicate with same idempotency key must NOT fire a second callback
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "cb-test-1")
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let dup_bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let dup_json: serde_json::Value = serde_json::from_slice(&dup_bytes).unwrap();
    assert_eq!(dup_json["status"], "duplicate");

    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let count_after = received.lock().unwrap().len();
    assert_eq!(
        count_after, 1,
        "duplicate must not dispatch a second callback (still {count_after})"
    );

    // Cleanup env vars for other tests
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_HTTP");
    std::env::remove_var("PRINTNINJA_CALLBACK_ALLOW_PRIVATE");
    std::env::remove_var("PRINTNINJA_CALLBACK_SECRET");
}

/// P12's `data` half: the handler treats `data` as optional, so a print
/// without it must reach the pipeline — which records its row (P15) —
/// instead of dying as a validation error.
#[tokio::test]
async fn a_print_without_data_is_not_a_validation_error() {
    let db = setup();
    seed_printers_and_templates(&db);

    let body = serde_json::json!({
        "template": "Receipt",
        "printer": "Desk"
    })
    .to_string();

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "missing `data` is not a validation error"
    );

    // Past validation means the pipeline ran and recorded its row.
    let guard = db.lock().unwrap();
    let n: i64 = guard
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "the job was attempted, not rejected");
}

/// Build the router the way the real app does.
///
/// The state carries a print queue and a cache dir so `POST /v1/print` runs
/// the real pipeline instead of only inserting a "queued" row.
fn router(db: &Db) -> axum::Router {
    let cache = std::env::temp_dir().join(format!("printninja_api_cache_{}", uuid::Uuid::new_v4()));
    let inner = printninja_lib::api::routes::router_with_state(
        printninja_lib::api::routes::ApiState::without_window(
            db.clone(),
            std::sync::Arc::new(printninja_lib::queue::PrintQueue::new()),
            cache,
        ),
        false,
        None,
    );
    // In-process requests carry no socket address; give them the loopback
    // one the live server's `into_make_service_with_connect_info`
    // provides. Tests that need a remote source insert their own
    // `ConnectInfo`, which this keeps.
    axum::Router::new()
        .merge(inner)
        .layer(axum::middleware::from_fn(
            |mut req: Request<axum::body::Body>, next: axum::middleware::Next| async move {
                if req.extensions().get::<ConnectInfo<SocketAddr>>().is_none() {
                    req.extensions_mut().insert(ConnectInfo(SocketAddr::new(
                        IpAddr::V4(Ipv4Addr::LOCALHOST),
                        50000,
                    )));
                }
                next.run(req).await
            },
        ))
}

// ───────────────────────────────────────────────────────────────
// endpoint behaviour
// ───────────────────────────────────────────────────────────────

/// Regression for #18: `POST /v1/print` used to insert a row with
/// `status = 'queued'` and return `202 Accepted` **without printing
/// anything at all** — no render, no transport, no queue. It now runs the
/// same pipeline as the desktop UI.
///
/// On a non-Windows CI host there is no spooler, so the print itself fails —
/// which is exactly the point: the caller gets the real outcome, not a
/// cheerful "queued" and no paper.
#[tokio::test]
async fn print_runs_the_real_pipeline_instead_of_lying_queued() {
    let db = setup();
    seed_printers_and_templates(&db);

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    serde_json::json!({
                        "template": "Receipt",
                        "printer": "Desk",
                        "data": {"order": {"id": 7}}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    // Not 202/"queued" any more.
    assert_ne!(res.status(), StatusCode::ACCEPTED);

    // A history row is written either way, tagged as coming from the API.
    let guard = db.lock().unwrap();
    let c = guard.connection();
    let source: String = c
        .query_row("SELECT source FROM print_jobs LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(source, "api");
}

/// The endpoint must reject a request it cannot actually render rather than
/// accepting it and doing nothing.
#[tokio::test]
async fn print_requires_a_template() {
    let db = setup();
    seed_printers_and_templates(&db);

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    serde_json::json!({ "printer": "Desk", "data": {} }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

/// A template with empty html has nothing to render.
/// That used to be reported as a cheerful "queued"; it must be a 404.

#[tokio::test]
async fn print_rejects_unknown_printer() {
    let db = setup();
    seed_printers_and_templates(&db);

    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    serde_json::json!({
                        "template": "Receipt",
                        "printer": "Does Not Exist",
                        "data": {}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// Retry re-queues only terminal rows: a `queued` or running job must not
/// be re-queued (it would print twice), and an unknown id stays a 404 (P3).
#[tokio::test]
async fn retry_rejects_non_terminal_jobs_and_still_404s_unknown_ones() {
    let db = setup();
    seed_printers_and_templates(&db);

    let queued_id: i64 = {
        let guard = db.lock().unwrap();
        let conn = guard.connection();
        conn.execute(
            "INSERT INTO print_jobs (source, status, copies, is_test)
             VALUES ('api', 'queued', 1, 0)",
            [],
        )
        .unwrap();
        conn.last_insert_rowid()
    };

    let retry = |id: i64, db: Db| async move {
        let app = router(&db);
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/jobs/{id}/retry"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
    };

    let res = retry(queued_id, db.clone()).await;
    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "a queued job is not retryable"
    );

    let res = retry(424242, db.clone()).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND, "unknown id stays 404");

    // Once it is failed, retry re-queues it — and the worker owns it then.
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "UPDATE print_jobs SET status='failed', error='offline' WHERE id=?1",
                [queued_id],
            )
            .unwrap();
    }
    let res = retry(queued_id, db.clone()).await;
    assert_eq!(res.status(), StatusCode::OK, "failed job re-queues");
}

/// Grouping jobs into a batch is 201 with the batch row, 404 when any
/// named job is missing, and 400 for an empty list (item 18).
#[tokio::test]
async fn create_batch_groups_existing_jobs_and_refuses_bad_ones() {
    let db = setup();
    seed_printers_and_templates(&db);

    let (a, b): (i64, i64) = {
        let guard = db.lock().unwrap();
        let conn = guard.connection();
        for _ in 0..2 {
            conn.execute(
                "INSERT INTO print_jobs (source, status, copies, is_test)
                 VALUES ('api', 'success', 1, 0)",
                [],
            )
            .unwrap();
        }
        let a = conn
            .query_row("SELECT id FROM print_jobs ORDER BY id LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        let b = conn
            .query_row(
                "SELECT id FROM print_jobs ORDER BY id LIMIT 1 OFFSET 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (a, b)
    };

    let post = |body: serde_json::Value, db: Db| async move {
        let app = router(&db);
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/batches")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
    };

    // 201 with the batch row; both jobs cloned under it as queued rows.
    let res = post(serde_json::json!({ "job_ids": [a, b] }), db.clone()).await;
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(summary["total"], 2);
    assert_eq!(summary["done"], 0);
    assert_eq!(summary["status"], "queued");
    assert!(summary["id"].is_i64(), "the batch has an id");
    let clones: i64 = {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM print_jobs WHERE batch_id = ?1 AND status = 'queued'",
                [summary["id"].as_i64().unwrap()],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(
        clones, 2,
        "each job is cloned into the batch as a queued row"
    );

    // Any missing id refuses the whole call…
    let res = post(serde_json::json!({ "job_ids": [a, 424242] }), db.clone()).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    // …and an empty list is a validation error.
    let res = post(serde_json::json!({ "job_ids": [] }), db.clone()).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_idempotency_key_is_persisted_with_the_job() {
    let db = setup();
    seed_printers_and_templates(&db);

    let app = router(&db);
    let _ = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .header("idempotency-key", "order-7777")
                .body(axum::body::Body::from(
                    serde_json::json!({
                        "template": "Receipt",
                        "printer": "Desk",
                        "data": {}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    let guard = db.lock().unwrap();
    let c = guard.connection();
    let stored: Option<String> = c
        .query_row(
            "SELECT idempotency_key FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        stored.as_deref(),
        Some("order-7777"),
        "the replay guard depends on this column being written"
    );
}

/// A job with no `Idempotency-Key` header must not invent one — otherwise
/// every keyless request would collide with every other keyless request.
#[tokio::test]
async fn requests_without_a_key_do_not_collide() {
    let db = setup();
    seed_printers_and_templates(&db);

    for _ in 0..2 {
        let app = router(&db);
        let _ = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/print")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        serde_json::json!({
                            "template": "Receipt",
                            "printer": "Desk",
                            "data": {}
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
    }

    let guard = db.lock().unwrap();
    let c = guard.connection();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM print_jobs WHERE idempotency_key IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 2, "keyless requests must all be recorded");
}

/// The OpenAPI document is the API's contract, and `POST /v1/print` was
/// documented as creating a queued job. It now renders and prints, so the
/// documented status codes must match what the handler really returns.
#[tokio::test]
async fn openapi_documents_the_print_response_codes() {
    let db = setup();
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let spec: serde_json::Value = serde_json::from_slice(&body).unwrap();

    let responses = spec["paths"]["/v1/print"]["post"]["responses"]
        .as_object()
        .expect("documented responses");
    for code in ["200", "400", "404", "409", "500"] {
        assert!(responses.contains_key(code), "missing documented {code}");
    }

    // 202 is deliberately absent: the endpoint no longer lies about queueing.
    assert!(
        !responses.contains_key("202"),
        "must not document the old fake 'queued' 202"
    );

    // The body is required; only `printer` is. The job's content is
    // `template` (or `template_server_id`) or `pdf` — a choice the JSON
    // schema cannot express in `required`, so the handler enforces "one
    // of the two" with a 400 instead. The handler treats `data` as
    // optional too, so the contract must not claim otherwise (P12:
    // "openapi.rs says data is required; the code treats it as optional").
    let required = spec["paths"]["/v1/print"]["post"]["requestBody"]["required"]
        .as_bool()
        .unwrap_or(false);
    assert!(required, "requestBody must be required");
    let fields: Vec<&str> = spec["paths"]["/v1/print"]["post"]["requestBody"]["content"]
        ["application/json"]["schema"]["required"]
        .as_array()
        .expect("`required` must be an array")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(
        fields.contains(&"printer"),
        "printer is required: {fields:?}"
    );
    assert!(
        !fields.contains(&"template"),
        "`template` has a `pdf` alternative, so it must not be documented as required: {fields:?}"
    );
    assert!(
        !fields.contains(&"data"),
        "`data` is optional in the handler, so it must not be documented as required: {fields:?}"
    );
}

/// P12: the hand-written document must describe what the router really
/// returns — cancel answers `204` with no body, and the jobs endpoints
/// answer `404`/`400` for missing or non-terminal jobs.
#[tokio::test]
async fn the_openapi_document_matches_the_router() {
    let db = setup();
    let app = router(&db);
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/openapi.json")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let spec: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let paths = &spec["paths"];
    let codes = |path: &str, method: &str| -> Vec<String> {
        paths[path][method]["responses"]
            .as_object()
            .unwrap_or_else(|| panic!("documented responses for {method} {path}"))
            .keys()
            .cloned()
            .collect()
    };

    // Cancel answers 204 with no body.
    let delete = codes("/v1/jobs/{id}", "delete");
    for want in ["204", "400"] {
        assert!(
            delete.contains(&want.to_string()),
            "cancel must document {want}: {delete:?}"
        );
    }
    assert!(
        !delete.iter().any(|c| c == "200"),
        "cancel answers 204, not 200: {delete:?}"
    );

    // Get reports a missing job with 404; retry with 404 and a refused
    // re-queue with 400.
    let get = codes("/v1/jobs/{id}", "get");
    for want in ["200", "404"] {
        assert!(
            get.contains(&want.to_string()),
            "get must document {want}: {get:?}"
        );
    }

    // The list answers 200 for a page and 400 for a filter the table
    // cannot hold (P19).
    let list = codes("/v1/jobs", "get");
    for want in ["200", "400"] {
        assert!(
            list.contains(&want.to_string()),
            "list must document {want}: {list:?}"
        );
    }
    let retry = codes("/v1/jobs/{id}/retry", "post");
    for want in ["200", "400", "404"] {
        assert!(
            retry.contains(&want.to_string()),
            "retry must document {want}: {retry:?}"
        );
    }

    // Batch creation answers 201, refuses a bad list with 400 and a
    // missing job with 404.
    let batch = codes("/v1/batches", "post");
    for want in ["201", "400", "404"] {
        assert!(
            batch.contains(&want.to_string()),
            "create batch must document {want}: {batch:?}"
        );
    }

    // The document describes its own endpoint.
    let spec_ep = codes("/v1/openapi.json", "get");
    assert!(
        spec_ep.iter().any(|c| c == "200"),
        "the spec endpoint must document itself: {spec_ep:?}"
    );

    // No endpoint documents auth refusals: loopback-only serving has no
    // keys, scopes, or allowlists, so 401/403 must not appear anywhere —
    // except the shared-rendering peer pair (per-device token gate) and
    // the pairing introduction (sharing + LAN gate; the code does the
    // auth), which are explicitly gated (see docs/architecture/PHONE_AND_PC_SHARING.md#who-may-use-the-api).
    for (path, operations) in paths.as_object().expect("paths object") {
        if path == "/v1/render"
            || path == "/v1/capabilities"
            || path == "/v1/pair/hello"
            || path == "/v1/pair/claim"
        {
            continue;
        }
        for (method, operation) in operations.as_object().expect("operations") {
            let documented: Vec<&String> = operation["responses"]
                .as_object()
                .unwrap_or_else(|| panic!("responses of {method} {path}"))
                .keys()
                .collect();
            assert!(
                documented.iter().all(|c| *c != "401" && *c != "403"),
                "{method} {path} must not document auth refusals: {documented:?}"
            );
        }
    }
}

// ───────────────────────────────────────────────────────────────
// the Explorer's client
// ───────────────────────────────────────────────────────────────

/// The Explorer reaches this server through the `api_request` command,
/// never through the page's own `fetch()`. Two blocks make the page-level
/// path impossible: on a loopback bind the router sends no
/// `Access-Control-Allow-Origin` (asserted below), and Android's WebView
/// refuses cleartext subresources from its `https://tauri.localhost`
/// origin — together they produced the "Failed to fetch" on every call
/// while the server was demonstrably up.
#[tokio::test]
async fn api_request_reaches_the_live_server_and_stays_loopback_only() {
    let db = setup();
    let app = router(&db);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("server");
    });

    // The browser's view of the same endpoint: reachable, but with no
    // ACAO header, so a WebView fetch would be blocked even on a 200.
    let cross = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/v1/health"))
        .header("Origin", "https://tauri.localhost")
        .send()
        .await
        .expect("loopback is reachable");
    assert_eq!(cross.status().as_u16(), 200);
    assert!(
        !cross.headers().contains_key("access-control-allow-origin"),
        "loopback mode is deliberately not CORS-open; the app must not fetch from the page"
    );

    // The command takes the same route and hands the UI the status + body.
    let res = printninja_lib::commands::api::api_request(
        "GET".to_string(),
        format!("http://127.0.0.1:{port}/v1/health"),
        None,
        None,
    )
    .await
    .expect("loopback call");
    assert_eq!(res.status, 200);
    assert!(res.text.contains("\"status\":\"ok\""), "body: {}", res.text);

    // Its allow-list is loopback: a remote URL is refused before any
    // socket is opened, so the command can never act as an open proxy.
    let refused = printninja_lib::commands::api::api_request(
        "GET".to_string(),
        "http://example.com/v1/health".to_string(),
        None,
        None,
    )
    .await
    .expect_err("remote URLs are refused");
    assert!(
        refused.to_string().contains("loopback"),
        "names the restriction: {refused}"
    );
}

/// The share service's demo page is the one exception to the no-CORS rule:
/// with the service URL configured at start, exactly that origin may read
/// responses — every other origin, including other local or Vercel ones,
/// still gets nothing (ARCHITECTURE §9).
#[tokio::test]
async fn share_service_origin_is_the_only_cors_exception() {
    let db = setup();
    let cache =
        std::env::temp_dir().join(format!("printninja_cors_cache_{}", uuid::Uuid::new_v4()));
    let inner = printninja_lib::api::routes::router_with_state(
        printninja_lib::api::routes::ApiState::without_window(
            db.clone(),
            std::sync::Arc::new(printninja_lib::queue::PrintQueue::new()),
            cache,
        ),
        false,
        // Trailing slash in the setting, as users paste it: it must be
        // reduced to the bare origin the `Origin` header carries.
        Some("https://print-ninja.vercel.app/".into()),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    // `into_make_service_with_connect_info` like the live server: the
    // pairing gate reads the source address from it.
    tokio::spawn(async move {
        axum::serve(
            listener,
            inner.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("server");
    });

    let client = reqwest::Client::new();

    // The demo page's origin: allowed.
    let allowed = client
        .get(format!("http://127.0.0.1:{port}/v1/health"))
        .header("Origin", "https://print-ninja.vercel.app")
        .send()
        .await
        .expect("loopback is reachable");
    assert_eq!(allowed.status().as_u16(), 200);
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("https://print-ninja.vercel.app"),
    );

    // Chrome's public-to-loopback preflight also needs the private-network
    // answer, or the browser refuses the exchange before CORS even applies.
    let preflight = client
        .get(format!("http://127.0.0.1:{port}/v1/health"))
        .header("Origin", "https://print-ninja.vercel.app")
        .header("Access-Control-Request-Private-Network", "true")
        .send()
        .await
        .expect("loopback is reachable");
    assert_eq!(
        preflight
            .headers()
            .get("access-control-allow-private-network")
            .and_then(|v| v.to_str().ok()),
        Some("true"),
    );

    // Every other origin stays blocked.
    for origin in [
        "https://tauri.localhost",
        "https://evil.example",
        "http://localhost:4873",
    ] {
        let blocked = client
            .get(format!("http://127.0.0.1:{port}/v1/health"))
            .header("Origin", origin)
            .send()
            .await
            .expect("loopback is reachable");
        assert!(
            !blocked
                .headers()
                .contains_key("access-control-allow-origin"),
            "{origin} must not read responses"
        );
    }
}

/// The demo page is opened from the origin the app resolves at click time:
/// the saved service URL, or a build-time default that was never saved.
/// Both must be readable by the page while the server keeps running — the
/// router reads the settings per request, so nothing needs a restart —
/// and an unset or junk value must never widen the allow-list.
#[tokio::test]
async fn demo_origin_settings_are_honoured_without_a_restart() {
    let db = setup();
    let cache =
        std::env::temp_dir().join(format!("printninja_cors_cache_{}", uuid::Uuid::new_v4()));
    // No origin at start, like a server launched before any address was saved.
    let inner = printninja_lib::api::routes::router_with_state(
        printninja_lib::api::routes::ApiState::without_window(
            db.clone(),
            std::sync::Arc::new(printninja_lib::queue::PrintQueue::new()),
            cache,
        ),
        false,
        None,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    tokio::spawn(async move {
        axum::serve(
            listener,
            inner.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("server");
    });

    let client = reqwest::Client::new();
    let allow_origin = |origin: &'static str| {
        let client = client.clone();
        async move {
            client
                .get(format!("http://127.0.0.1:{port}/v1/health"))
                .header("Origin", origin)
                .send()
                .await
                .expect("loopback is reachable")
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok().map(str::to_string))
        }
    };
    let set = |key: &str, value: &str| {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![key, value],
            )
            .unwrap();
    };

    // Nothing saved yet: no origin may read responses.
    assert_eq!(allow_origin("https://demo.example").await, None);

    // The app opened the demo page from this address (trailing slash and
    // path as pasted): it is allowed on the very next request.
    set("api_demo_origin", "https://demo.example/some/path/");
    assert_eq!(
        allow_origin("https://demo.example").await.as_deref(),
        Some("https://demo.example"),
    );

    // A saved share service address counts too, also without a restart.
    set("share_service_url", "http://localhost:3000");
    assert_eq!(
        allow_origin("http://localhost:3000").await.as_deref(),
        Some("http://localhost:3000"),
    );

    // Junk never widens it, and other origins stay blocked.
    set("api_demo_origin", "not a url");
    assert_eq!(allow_origin("https://demo.example").await, None);
    assert_eq!(allow_origin("https://evil.example").await, None);
}

// ───────────────────────────────────────────────────────────────
// shared rendering (provider)
// ───────────────────────────────────────────────────────────────

/// Seed the pairing gate: sharing on, one phone paired with a known
/// token. Mirrors what `POST /v1/pair/claim` writes, without an HTTP
/// round-trip. Returns the token the tests present as `Bearer`.
fn seed_sharing(db: &Db, token: &str) -> String {
    use sha2::Digest as _;
    let hash = format!("{:x}", sha2::Sha256::digest(token.as_bytes()));
    let guard = db.lock().unwrap();
    let c = guard.connection();
    c.execute(
        "INSERT INTO settings (key, value) VALUES ('render_share_enabled', 'true')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )
    .unwrap();
    // This PC is signed in (ARCHITECTURE §9): the gate re-checks every LAN token
    // against this account.
    c.execute(
        "INSERT INTO settings (key, value) VALUES
             ('share_user_id', 'user-1'),
             ('share_service_url', 'https://share.test')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO paired_devices
             (id, name, display_name, platform, token_hash, paired_at, last_seen_at,
              account_id, service_url)
         VALUES ('phone-1', 'Test Phone', NULL, 'android', ?1, datetime('now'), datetime('now'),
                 'user-1', 'https://share.test')
         ON CONFLICT(id) DO UPDATE SET token_hash = excluded.token_hash,
                                        account_id = excluded.account_id,
                                        service_url = excluded.service_url",
        [&hash],
    )
    .unwrap();
    token.to_string()
}

/// The old shared `render_secret` buys nothing: per-device tokens
/// replaced it (plan §10). Kept as a named constant so the refusal test
/// reads clearly.
const OLD_SHARED_SECRET: &str = "correct-horse-shared-secret";

fn valid_render_body() -> serde_json::Value {
    serde_json::json!({
        "protocol": 1,
        "html": "<html><body>peer</body></html>",
        "paper_w_mm": 100.0,
        "paper_h_mm": 150.0,
        "orientation": "portrait",
        "language": "pdf",
        "dpi": 203
    })
}

async fn post_render(
    app: axum::Router,
    secret: Option<&str>,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder()
        .method(axum::http::Method::POST)
        .uri("/v1/render")
        .header("content-type", "application/json");
    if let Some(s) = secret {
        builder = builder.header("authorization", format!("Bearer {s}"));
    }
    let res = app
        .oneshot(
            builder
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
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

async fn get_capabilities(
    app: axum::Router,
    secret: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().uri("/v1/capabilities");
    if let Some(s) = secret {
        builder = builder.header("authorization", format!("Bearer {s}"));
    }
    let res = app
        .oneshot(builder.body(axum::body::Body::empty()).unwrap())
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

/// Disabled sharing answers 403 on both peer endpoints — a scanner
/// learns nothing about whether a secret exists.
#[tokio::test]
async fn render_endpoints_are_closed_until_sharing_is_enabled() {
    let db = setup();
    let (status, _) = post_render(router(&db), Some("whatever"), valid_render_body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = get_capabilities(router(&db), Some("whatever")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// Enabled sharing answers 401 without the pairing token, or with the
/// wrong one — including the old shared secret, which is refused since
/// pairing codes replaced it. The main routes stay open: only the peer
/// pair is gated.
#[tokio::test]
async fn render_endpoints_reject_bad_secrets() {
    let db = setup();
    seed_sharing(&db, "phone-token-abc");
    let (status, _) = post_render(router(&db), None, valid_render_body()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = post_render(router(&db), Some("wrong"), valid_render_body()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = get_capabilities(router(&db), Some("wrong")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The old shared secret no longer pairs anything.
    let (status, _) = get_capabilities(router(&db), Some(OLD_SHARED_SECRET)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The open routes are unaffected by the gate.
    let res = router(&db)
        .oneshot(
            Request::builder()
                .uri("/v1/health")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

/// Validation happens before any browser spawns: bad protocol, unknown
/// language, empty or oversize HTML, and bad geometry all fail fast.
#[tokio::test]
async fn render_validates_before_touching_a_browser() {
    let db = setup();
    seed_sharing(&db, "phone-token-abc");
    let mut cases: Vec<(&str, serde_json::Value, StatusCode)> = vec![];
    let mut protocol = valid_render_body();
    protocol["protocol"] = serde_json::json!(999);
    cases.push(("protocol", protocol, StatusCode::BAD_REQUEST));
    let mut language = valid_render_body();
    language["language"] = serde_json::json!("telepathy");
    cases.push(("language", language, StatusCode::BAD_REQUEST));
    let mut html = valid_render_body();
    html["html"] = serde_json::json!("   ");
    cases.push(("html", html, StatusCode::BAD_REQUEST));
    let mut orientation = valid_render_body();
    orientation["orientation"] = serde_json::json!("sideways");
    cases.push(("orientation", orientation, StatusCode::BAD_REQUEST));
    let mut geometry = valid_render_body();
    geometry["paper_w_mm"] = serde_json::json!(0.0);
    cases.push(("geometry", geometry, StatusCode::BAD_REQUEST));
    let mut big = valid_render_body();
    big["html"] = serde_json::json!("x".repeat(10 * 1024 * 1024 + 1));
    cases.push(("oversize", big, StatusCode::PAYLOAD_TOO_LARGE));
    for (name, body, want) in cases {
        let (status, _) = post_render(router(&db), Some("phone-token-abc"), body).await;
        assert_eq!(status, want, "case {name}");
    }
}

/// The peer routes buffer a body of up to `MAX_BODY_BYTES`. A document
/// over the HTML cap but under the body cap still reaches validation and
/// is told why (JSON 413); anything past the body cap is cut off by the
/// extractor before it can fill memory, instead of the old unlimited
/// buffer.
#[tokio::test]
async fn render_body_is_capped_but_oversize_html_still_gets_an_explanation() {
    use printninja_lib::api::render_share::{MAX_BODY_BYTES, MAX_HTML_BYTES};
    let db = setup();
    seed_sharing(&db, "phone-token-abc");

    // Over the HTML cap, inside the body cap: validation answers.
    let mut over_html = valid_render_body();
    over_html["html"] = serde_json::json!("x".repeat(MAX_HTML_BYTES + 1024));
    let (status, body) = post_render(router(&db), Some("phone-token-abc"), over_html).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(
        body["error"].is_string(),
        "validation explains itself with JSON: {body}"
    );

    // Past the body cap: refused by the extractor.
    let mut over_body = valid_render_body();
    over_body["html"] = serde_json::json!("x".repeat(MAX_BODY_BYTES + 1));
    let (status, _) = post_render(router(&db), Some("phone-token-abc"), over_body).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// Removing a paired phone cuts it off from the very next request: the
/// provider reads the token hash per request, so no restart or cache
/// expiry is involved. Other phones keep working.
#[tokio::test]
async fn removing_a_device_locks_it_out_immediately() {
    let db = setup();
    seed_sharing(&db, "phone-token-abc");
    let (status, _) = get_capabilities(router(&db), Some("phone-token-abc")).await;
    assert_eq!(status, StatusCode::OK);

    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute("DELETE FROM paired_devices WHERE id = 'phone-1'", [])
            .unwrap();
    }

    let (status, _) = get_capabilities(router(&db), Some("phone-token-abc")).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the removed phone is refused"
    );
    let (status, _) = post_render(router(&db), Some("phone-token-abc"), valid_render_body()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "renders too");
}

/// A paired consumer learns the protocol, render availability, and a
/// score to rank providers by.
#[tokio::test]
async fn capabilities_advertise_score_when_paired() {
    let db = setup();
    seed_sharing(&db, "phone-token-abc");
    let (status, body) = get_capabilities(router(&db), Some("phone-token-abc")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["protocol"], 1);
    assert!(body["score"].is_number(), "{body}");
    assert!(body["cores"].is_number(), "{body}");
    assert!(body["max_concurrent_renders"].is_number(), "{body}");
    assert_eq!(body["platform"], std::env::consts::OS);
}

/// The full provider path against a real browser (Linux only, opt-in
/// like `chromium_render`): finished HTML in, PDF bytes out. Skipped
/// everywhere else, including CI without a browser.
#[tokio::test]
async fn render_serves_pdf_from_a_real_browser() {
    if std::env::var_os("PRINTNINJA_TEST_REAL_CHROMIUM").is_none() {
        eprintln!("skipped: set PRINTNINJA_TEST_REAL_CHROMIUM=1 with a system chromium");
        return;
    }
    let db = setup();
    seed_sharing(&db, "phone-token-abc");
    let (status, body) =
        post_render(router(&db), Some("phone-token-abc"), valid_render_body()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mime"], "application/pdf");
    // "%PDF" base64s to "JVBER": the payload is a real document, and no
    // extra decode dependency is needed to prove it.
    assert!(
        body["bytes_b64"]
            .as_str()
            .unwrap_or("")
            .starts_with("JVBER"),
        "not a pdf: {}",
        body["bytes_b64"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(20)
            .collect::<String>()
    );
    assert!(body["render_ms"].is_number(), "{body}");
}

// ───────────────────────────────────────────────────────────────
// paired-only LAN (ARCHITECTURE §9): require_paired_or_local
// ───────────────────────────────────────────────────────────────

/// GET with an explicit source address and optional bearer, bypassing
/// the loopback default the `router()` helper installs.
async fn lan_get(
    app: axum::Router,
    uri: &str,
    ip: std::net::Ipv4Addr,
    token: Option<&str>,
) -> StatusCode {
    let mut builder = Request::builder().uri(uri);
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let mut req = builder.body(axum::body::Body::empty()).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(IpAddr::V4(ip), 50000)));
    app.oneshot(req).await.unwrap().status()
}

/// Distinct 10/8 sources per test: the failure memory is process-global,
/// so tests must not spend each other's budgets.
fn lan_ip(n: u8) -> std::net::Ipv4Addr {
    std::net::Ipv4Addr::new(10, 99, 0, n)
}

#[tokio::test]
async fn lan_with_valid_token_reaches_guarded_routes() {
    let db = setup();
    seed_sharing(&db, "gate-token-1");
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(11),
            Some("gate-token-1")
        )
        .await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn lan_without_token_is_401_even_on_health() {
    let db = setup();
    seed_sharing(&db, "gate-token-2");
    // Health included: only the pairing introduction stays open.
    assert_eq!(
        lan_get(router(&db), "/v1/health", lan_ip(12), None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        lan_get(router(&db), "/v1/printers", lan_ip(12), None).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn lan_with_wrong_token_is_401() {
    let db = setup();
    seed_sharing(&db, "gate-token-3");
    assert_eq!(
        lan_get(router(&db), "/v1/printers", lan_ip(13), Some("wrong")).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn removed_token_fails_on_its_next_request() {
    let db = setup();
    seed_sharing(&db, "gate-token-4");
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(14),
            Some("gate-token-4")
        )
        .await,
        StatusCode::OK
    );
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute("DELETE FROM paired_devices WHERE id = 'phone-1'", [])
            .unwrap();
    }
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(14),
            Some("gate-token-4")
        )
        .await,
        StatusCode::UNAUTHORIZED,
        "revocation takes effect on the next request"
    );
}

#[tokio::test]
async fn sharing_off_refuses_lan_but_loopback_still_passes() {
    let db = setup();
    seed_sharing(&db, "gate-token-5");
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "UPDATE settings SET value = 'false' WHERE key = 'render_share_enabled'",
                [],
            )
            .unwrap();
    }
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(15),
            Some("gate-token-5")
        )
        .await,
        StatusCode::FORBIDDEN,
        "a valid token means nothing with sharing off"
    );
    // The PC's own UI and scripts are unaffected: loopback passes with no token.
    let res = router(&db)
        .oneshot(
            Request::builder()
                .uri("/v1/printers")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn repeated_failures_are_rate_limited() {
    let db = setup();
    seed_sharing(&db, "gate-token-6");
    let ip = lan_ip(16);
    for _ in 0..10 {
        assert_eq!(
            lan_get(router(&db), "/v1/printers", ip, Some("wrong")).await,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        lan_get(router(&db), "/v1/printers", ip, Some("wrong")).await,
        StatusCode::TOO_MANY_REQUESTS,
        "the 11th failure inside a minute is throttled"
    );
    // A different source is unaffected by one address's budget.
    assert_eq!(
        lan_get(router(&db), "/v1/printers", lan_ip(17), Some("wrong")).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn render_only_phone_keeps_peer_routes_but_loses_main_routes() {
    let db = setup();
    seed_sharing(&db, "gate-token-8");
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "UPDATE paired_devices SET can_print = 0 WHERE id = 'phone-1'",
                [],
            )
            .unwrap();
    }
    // Rendering still works: the peer gate never consults can_print.
    let (status, _) = get_capabilities(router(&db), Some("gate-token-8")).await;
    assert_eq!(status, StatusCode::OK);
    // Every main route refuses instead.
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(18),
            Some("gate-token-8")
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        lan_get(router(&db), "/v1/health", lan_ip(18), Some("gate-token-8")).await,
        StatusCode::FORBIDDEN
    );
}

// ───────────────────────────────────────────────────────────────
// print-via-PC job attribution + remote limits (ARCHITECTURE §9)
// ───────────────────────────────────────────────────────────────

/// POST with an explicit source address and optional bearer, like
/// `lan_get` but with a JSON body.
async fn lan_post(
    app: axum::Router,
    uri: &str,
    ip: std::net::Ipv4Addr,
    token: Option<&str>,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {t}"));
    }
    let mut req = builder
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(IpAddr::V4(ip), 50000)));
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn print_body() -> serde_json::Value {
    serde_json::json!({
        "template": "Receipt",
        "printer": "Desk",
        "data": {"order": {"id": 7}}
    })
}

async fn get_body(app: axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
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

/// A LAN print from a paired phone stamps the job with the phone's id,
/// and both job endpoints report it. The print itself fails on CI (no
/// spooler at 1.2.3.4) — the row and its attribution are the point.
#[tokio::test]
async fn lan_print_stamps_requesting_device_on_job_and_endpoints() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "attr-token-1");

    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(19),
        Some("attr-token-1"),
        print_body(),
    )
    .await;
    assert_ne!(status, StatusCode::UNAUTHORIZED, "paired token must pass");
    assert_ne!(status, StatusCode::FORBIDDEN, "phone may print");

    let (id, by): (i64, Option<String>) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT id, requested_by_device_id FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(by.as_deref(), Some("phone-1"), "job stamped with the phone");

    let (status, body) = get_body(router(&db), &format!("/v1/jobs/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["requested_by_device_id"], "phone-1");
    assert!(body.get("source").is_some(), "existing shape kept");

    let (status, body) = get_body(router(&db), "/v1/jobs").await;
    assert_eq!(status, StatusCode::OK);
    let listed = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == id)
        .expect("job listed");
    assert_eq!(listed["requested_by_device_id"], "phone-1");
}

/// A loopback print (the PC's own UI/scripts) leaves the stamp empty.
#[tokio::test]
async fn loopback_print_leaves_requested_by_empty() {
    let db = setup();
    seed_printers_and_templates(&db);

    let res = router(&db)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(print_body().to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(res.status(), StatusCode::UNAUTHORIZED);

    let by: Option<String> = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT requested_by_device_id FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(by, None, "local prints carry no device");

    let (id,): (i64,) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT id FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?,)),
        )
        .unwrap();
    let (_, body) = get_body(router(&db), &format!("/v1/jobs/{id}")).await;
    assert!(body["requested_by_device_id"].is_null());
}

/// Over-max copies are refused with 400 before any job row exists — and
/// a huge count cannot wrap through the old `as u32` cast into 1 copy.
#[tokio::test]
async fn print_rejects_copies_over_max_without_creating_a_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "attr-token-2");

    for copies in [101u64, 1u64 << 40] {
        let (status, body) = lan_post(
            router(&db),
            "/v1/print",
            lan_ip(20),
            Some("attr-token-2"),
            serde_json::json!({
                "template": "Receipt",
                "printer": "Desk",
                "data": {},
                "settings": {"copies": copies}
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "copies={copies}");
        assert!(
            body["error"].as_str().unwrap_or("").contains("copies"),
            "message names the limit: {body}"
        );
    }
    let n: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "refused requests create no job");
}

/// An inline `data` payload over ~1 MiB is refused with 400 before any
/// job row exists; big payloads go through `data_url` instead. Past the
/// 10 MiB JSON body cap (raised so a `pdf` field can carry its 5 MiB
/// document base64-encoded) the framework answers 413 first — also no
/// job.
#[tokio::test]
async fn print_rejects_oversize_data_without_creating_a_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "attr-token-3");

    // Between the 1 MiB handler limit and the 2 MiB body cap: the
    // handler refuses with a message naming `data`.
    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(21),
        Some("attr-token-3"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {"blob": "x".repeat(1_500_000)}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"].as_str().unwrap_or("").contains("data"),
        "message names the limit: {body}"
    );
    // Past the body cap: the framework refuses before the handler runs.
    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(21),
        Some("attr-token-3"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {"blob": "x".repeat(11 * 1024 * 1024)}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let n: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0, "refused requests create no job");
}

// ───────────────────────────────────────────────────────────────
// margins + records via the API (MISSING_FEATURES #21)
// ───────────────────────────────────────────────────────────────

/// The `settings_json` of the newest job row, parsed.
fn latest_settings_json(db: &Db) -> serde_json::Value {
    let raw: String = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT settings_json FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .expect("a job row exists");
    serde_json::from_str(&raw).expect("settings_json is valid")
}

/// `settings.margins` and `settings.records` ride the same `PrintRequest`
/// the UI uses, and the margins land in the job's `settings_json` in the
/// exact shape the job-replay path reads back: an object of four sides,
/// absent sides as `null` (the template default stays in effect for them).
#[tokio::test]
async fn print_margins_and_records_flow_into_the_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "margin-token-1");

    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(32),
        Some("margin-token-1"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {"order": {"id": 7}},
            "settings": {
                "records": 2,
                "margins": {"top": 5.0, "right": 6.0, "bottom": 7.0, "left": 8.0}
            }
        }),
    )
    .await;
    // The physical print to the seeded IPP printer (1.2.3.4) fails in CI —
    // nothing answers it — so this test cannot require a 2xx (the same
    // reason the other `/v1/print` tests only assert the request was not
    // accepted as "queued"). What it owns is that *valid* margins + records
    // clear the validators (a 4xx would be a validator bug) and land in the
    // job's `settings_json` in the shape the replay path reads back.
    assert!(
        !(400..500).contains(&status.as_u16()),
        "valid margins + records pass validation, got {status}"
    );
    let settings = latest_settings_json(&db);
    assert_eq!(
        settings["margins"],
        serde_json::json!({"top": 5.0, "right": 6.0, "bottom": 7.0, "left": 8.0})
    );

    // One side set, the rest absent: only that side changes.
    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(32),
        Some("margin-token-1"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {},
            "settings": {"margins": {"top": 12.5}}
        }),
    )
    .await;
    assert!(
        !(400..500).contains(&status.as_u16()),
        "a partial margins object passes validation, got {status}"
    );
    let settings = latest_settings_json(&db);
    assert_eq!(
        settings["margins"],
        serde_json::json!({"top": 12.5, "right": null, "bottom": null, "left": null})
    );
}

/// `settings.paper` (the paper override a paired phone sets via-PC) rides
/// the same `PrintRequest` as the UI's paper: the resolved size — not the
/// template's design size — is what the job row records. An absent axis
/// keeps the template design size for that axis, per axis, like the UI.
#[tokio::test]
async fn print_paper_size_flows_into_the_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "paper-token-1");

    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(32),
        Some("paper-token-1"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {},
            "settings": {"paper": {"width_mm": 58.0, "height_mm": 90.0}}
        }),
    )
    .await;
    // The physical print to the seeded IPP printer (1.2.3.4) fails in CI —
    // nothing answers it — so, like the margins test, this owns that a
    // valid paper override clears validation and lands in the job row as
    // the resolved paper (58 × 90, not the 120 × 200 design size).
    assert!(
        !(400..500).contains(&status.as_u16()),
        "a valid paper override passes validation, got {status}"
    );
    let settings = latest_settings_json(&db);
    assert_eq!(
        settings["page"],
        serde_json::json!({"width_mm": 58.0, "height_mm": 90.0})
    );

    // One axis set, the other absent: the template's design size stays for
    // the absent axis (Receipt is 120 × 200 portrait).
    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(32),
        Some("paper-token-1"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {},
            "settings": {"paper": {"width_mm": 58.0}}
        }),
    )
    .await;
    assert!(
        !(400..500).contains(&status.as_u16()),
        "a one-axis paper override passes validation, got {status}"
    );
    let settings = latest_settings_json(&db);
    assert_eq!(
        settings["page"],
        serde_json::json!({"width_mm": 58.0, "height_mm": 200.0})
    );
}

/// Every bad margin value is refused with 400 + `invalid_margins` before
/// any job row exists: negative, past the 300 mm cap, not a number, and a
/// `margins` key that is not an object. (NaN cannot reach the handler —
/// the JSON body parser rejects it first — and the shared validator's
/// unit tests pin that side.)
#[tokio::test]
async fn print_rejects_bad_margins_without_creating_a_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "margin-token-2");

    let bad_margins: &[&str] = &[
        "-5",           // negative
        "301",          // past the 300 mm cap
        "\"10\"",       // a string, not a number
        "1e9",          // finite but absurd
        "[5, 6, 7, 8]", // not an object
        "\"top\"",      // not an object
    ];
    for raw in bad_margins {
        let (status, body) = lan_post(
            router(&db),
            "/v1/print",
            lan_ip(33),
            Some("margin-token-2"),
            serde_json::json!({
                "template": "Receipt",
                "printer": "Desk",
                "data": {},
                "settings": {"margins": serde_json::from_str::<serde_json::Value>(raw).unwrap()}
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "margins {raw}");
        assert_eq!(
            body["code"].as_str(),
            Some("invalid_margins"),
            "machine-readable code: {body}"
        );
    }
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

/// Over-max records are refused pre-DB with 400 + `too_many_records`,
/// like copies; a records value that is not a whole number gets
/// `invalid_records`.
#[tokio::test]
async fn print_rejects_bad_records_without_creating_a_job() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "margin-token-3");

    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(34),
        Some("margin-token-3"),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "data": {},
            "settings": {"records": 501}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"].as_str(), Some("too_many_records"), "{body}");
    assert!(
        body["error"].as_str().unwrap_or("").contains("501"),
        "message names the limit: {body}"
    );

    for raw in [r#""3""#, "2.5"] {
        let (status, body) = lan_post(
            router(&db),
            "/v1/print",
            lan_ip(34),
            Some("margin-token-3"),
            serde_json::json!({
                "template": "Receipt",
                "printer": "Desk",
                "data": {},
                "settings": {"records": serde_json::from_str::<serde_json::Value>(raw).unwrap()}
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "records {raw}");
        assert_eq!(
            body["code"].as_str(),
            Some("invalid_records"),
            "machine-readable code: {body}"
        );
    }
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

/// A setting value the pipeline itself rejects — unknown `orientation` /
/// `fit`, an unparseable `page_range` — surfaces over the API as a 400
/// with the pipeline's message, and creates no job.
#[tokio::test]
async fn print_rejects_pipeline_invalid_setting_values_as_400() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "margin-token-4");

    let cases: &[(&str, &str)] = &[
        (r#""diagonal""#, "orientation"),
        (r#""stretch""#, "fit"),
        (r#""9-1""#, "page_range"),
    ];
    for &(raw, what) in cases {
        let (status, body) = lan_post(
            router(&db),
            "/v1/print",
            lan_ip(35),
            Some("margin-token-4"),
            serde_json::json!({
                "template": "Receipt",
                "printer": "Desk",
                "data": {},
                "settings": {what: serde_json::from_str::<serde_json::Value>(raw).unwrap()}
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}={raw}");
        assert!(
            body["error"].as_str().is_some_and(|m| !m.is_empty()),
            "the pipeline's message rides the body: {body}"
        );
    }
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

// ───────────────────────────────────────────────────────────────
// scene track via the API (LABEL_PRINTING_PLAN.md, WP5)
// ───────────────────────────────────────────────────────────────

/// A scene template's `scene_json`: a 40×50 badge with one text field,
/// written out by hand so the fixture is not derived from the code
/// under test.
const SCENE_BADGE_JSON: &str = r#"{"format":"scene","media":{"kind":"label","width_mm":40.0,"height_mm":50.0},"fields":[{"name":"name","kind":"string"}],"elements":[{"type":"text","at":{"x_mm":2.0,"y_mm":2.0},"size":{"w_mm":30.0,"h_mm":6.0},"content":"{{name}}","style":{"size_mm":3.0}}]}"#;

/// The loopback printer side of a raw-tcp scene job: a Zebra that
/// answers its status dialect healthily on the first connection (the
/// pre-send probe — unanswered, the job would not go out) and then
/// receives the job on its own connection. Returns the port and a
/// handle for the job's bytes.
async fn zebra_loopback() -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let answer = b"\x02030,0,0,0\x03\r\n\x02000,0\x03\r\n\x020000,0\x03\r\n";
        let mut last = Vec::new();
        let mut first = true;
        loop {
            let accepted =
                tokio::time::timeout(std::time::Duration::from_millis(250), listener.accept())
                    .await;
            let Ok(Ok((mut sock, _))) = accepted else {
                break;
            };
            if first {
                tokio::io::AsyncWriteExt::write_all(&mut sock, answer)
                    .await
                    .expect("answer the status query");
            }
            first = false;
            let mut buf = Vec::new();
            tokio::io::AsyncReadExt::read_to_end(&mut sock, &mut buf)
                .await
                .expect("read");
            if !buf.is_empty() {
                last = buf;
            }
        }
        last
    });
    (port, handle)
}

/// A raw-tcp Zebra on the loopback port plus the scene template the
/// WP5 scene tests route at it.
fn seed_zebra_and_badge(db: &Db, port: u16) {
    let guard = db.lock().unwrap();
    let c = guard.connection();
    c.execute(
        "INSERT INTO printers (name, type, address, language, paper_width_mm, dpi)
         VALUES ('Zebra', 'raw_tcp', ?1, 'zpl', 40, 203)",
        [format!("127.0.0.1:{port}")],
    )
    .unwrap();
    c.execute(
        "INSERT INTO templates (name, page_w_mm, page_h_mm, orientation, html, css, track, scene_json)
         VALUES ('Badge', 40, 50, 'portrait', '', '', 'scene', ?1)",
        [SCENE_BADGE_JSON],
    )
    .unwrap();
}

/// A local `POST /v1/print` (loopback, no sharing key — the same
/// access the desktop UI has), body parsed back.
async fn local_print(
    app: axum::Router,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/print")
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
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

/// A scene template job runs the label pipeline end to end: the
/// records come from `data`, the Zebra receives a ZPL job carrying the
/// record's field, and the caller gets the pipeline's honest report.
/// The raw wire never confirms, so delivery ends
/// `sent_unconfirmed` — and that word is the one the job row keeps.
#[tokio::test]
async fn scene_job_prints_the_label_track_and_reports_it() {
    let db = setup();
    let (port, job) = zebra_loopback().await;
    seed_zebra_and_badge(&db, port);

    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Badge",
            "printer": "Zebra",
            "data": [{"name": "M8"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "success", "{body}");
    assert!(
        body["job_id"].is_string(),
        "the job id travels as a string, like every other endpoint: {body}"
    );
    assert_eq!(body["report"]["result"], "sent_unconfirmed", "{body}");
    assert!(body["duration_ms"].is_number(), "{body}");

    let bytes = job.await.expect("capture");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.starts_with("^XA"), "the Zebra receives ZPL: {text}");
    assert!(
        text.contains("M8"),
        "the record's field lands on the label: {text}"
    );

    let (result, status_col, source): (Option<String>, String, String) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT result, status, source FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(result.as_deref(), Some("sent_unconfirmed"));
    assert_eq!(status_col, "success");
    assert_eq!(source, "api");
}

/// Scene jobs reserve the idempotency key atomically with their row,
/// exactly like document jobs: a replay reports the winner instead of
/// printing the label twice.
#[tokio::test]
async fn scene_job_replays_an_idempotency_key_without_printing_twice() {
    let db = setup();
    let (port, _job) = zebra_loopback().await;
    seed_zebra_and_badge(&db, port);
    let body = serde_json::json!({
        "template": "Badge",
        "printer": "Zebra",
        "data": [{"name": "M8"}]
    })
    .to_string();

    let send = || async {
        router(&db)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/print")
                    .header("content-type", "application/json")
                    .header("idempotency-key", "badge-1042")
                    .body(axum::body::Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap()
    };

    let first = send().await;
    assert_ne!(first.status(), StatusCode::ACCEPTED);
    let replay = send().await;
    assert_eq!(replay.status(), StatusCode::OK);
    let text = axum::body::to_bytes(replay.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(body["status"], "duplicate", "{body}");
    assert!(body["job_id"].is_string(), "{body}");

    let count: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1, "one reservation, one printed label");
}

/// `format` is refused, never guessed: an unknown value and a known
/// value on the wrong track each get their own code, on both tracks.
#[tokio::test]
async fn scene_format_gate_refuses_unknown_and_mismatched() {
    let db = setup();
    let (port, _) = zebra_loopback().await;
    seed_printers_and_templates(&db);
    seed_zebra_and_badge(&db, port);

    // A value the router does not know.
    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Badge",
            "printer": "Zebra",
            "format": "eps",
            "data": [{"name": "M8"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "unsupported_format", "{body}");

    // A known value on the wrong track (the Badge is a scene row).
    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Badge",
            "printer": "Zebra",
            "format": "html",
            "data": [{"name": "M8"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "track_mismatch", "{body}");

    // The document side of the same gate (the Receipt is an html row).
    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Receipt",
            "printer": "Desk",
            "format": "scene",
            "data": {}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "track_mismatch", "{body}");

    // The matching value passes the gate and prints.
    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Badge",
            "printer": "Zebra",
            "format": "scene",
            "data": [{"name": "M8"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["report"]["result"], "sent_unconfirmed", "{body}");

    assert_eq!(job_count(&db), 1, "only the matching job prints");
}

/// A scene job's records travel only in `data`: absent is
/// `missing_records`, and a `data_url` alongside is
/// `conflicting_content` — both before any job row exists.
#[tokio::test]
async fn scene_jobs_take_records_only_from_data() {
    let db = setup();
    let (port, _) = zebra_loopback().await;
    seed_zebra_and_badge(&db, port);

    let (status, body) = local_print(
        router(&db),
        serde_json::json!({ "template": "Badge", "printer": "Zebra" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "missing_records", "{body}");

    let (status, body) = local_print(
        router(&db),
        serde_json::json!({
            "template": "Badge",
            "printer": "Zebra",
            "data": [{"name": "M8"}],
            "data_url": "http://127.0.0.1/none"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "conflicting_content", "{body}");

    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

// ───────────────────────────────────────────────────────────────
// template version check (ARCHITECTURE §9)
// ───────────────────────────────────────────────────────────────

/// A synced template the version check can resolve: `server_id` is the
/// cross-device identity, `server_revision` the compared version.
fn seed_versioned_template(db: &Db) {
    let guard = db.lock().unwrap();
    guard
        .connection()
        .execute(
            "INSERT INTO templates (name, page_w_mm, page_h_mm, orientation, html, css,
                                    server_id, server_revision, sync_state)
             VALUES ('Versioned', 120, 200, 'portrait', '<p>v</p>', '',
                     'srv-1', 7, 'synced')",
            [],
        )
        .unwrap();
}

fn versioned_body(revision: Option<i64>) -> serde_json::Value {
    let mut data = serde_json::json!({
        "template": "Versioned",
        "template_server_id": "srv-1",
        "printer": "Desk",
        "data": {}
    });
    if let Some(rev) = revision {
        data["template_server_revision"] = rev.into();
    }
    data
}

fn job_count(db: &Db) -> i64 {
    db.lock()
        .unwrap()
        .connection()
        .query_row("SELECT COUNT(*) FROM print_jobs", [], |r| r.get(0))
        .unwrap()
}

/// A matching revision prints (row created, revision recorded) and the
/// job endpoint reports which revision ran.
#[tokio::test]
async fn version_match_prints_and_records_revision() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    seed_sharing(&db, "ver-token-1");

    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(22),
        Some("ver-token-1"),
        versioned_body(Some(7)),
    )
    .await;
    assert_ne!(status, StatusCode::UNAUTHORIZED);
    assert_ne!(status, StatusCode::CONFLICT, "matching revision must pass");

    let (id, rev): (i64, Option<i64>) = db
        .lock()
        .unwrap()
        .connection()
        .query_row(
            "SELECT id, template_revision FROM print_jobs ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(rev, Some(7), "job records the revision that ran");
    let (_, body) = get_body(router(&db), &format!("/v1/jobs/{id}")).await;
    assert_eq!(body["template_revision"], 7);
}

/// A `server_id` the PC never saw is 409 `template_missing`, with no job.
#[tokio::test]
async fn unknown_server_id_is_409_missing() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_sharing(&db, "ver-token-2");

    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(23),
        Some("ver-token-2"),
        serde_json::json!({
            "template": "Versioned",
            "template_server_id": "srv-nope",
            "template_server_revision": 1,
            "printer": "Desk",
            "data": {}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "template_missing");
    assert_eq!(body["side"], "pc", "the gap is on the PC, not the phone");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|m| m.contains("sync templates on the PC")),
        "names where to sync: {body}",
    );
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

/// A differing revision is 409 `template_stale` carrying both revisions.
#[tokio::test]
async fn stale_revision_is_409_with_both_revisions() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    seed_sharing(&db, "ver-token-3");

    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(24),
        Some("ver-token-3"),
        versioned_body(Some(6)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "template_stale");
    assert_eq!(body["client_revision"], 6);
    assert_eq!(body["pc_revision"], 7);
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

/// `GET /v1/pc-templates` lists synced rows with their sync identity
/// (never bodies); local-only and dirty rows stay out, since the check
/// would refuse them.
#[tokio::test]
async fn pc_templates_lists_only_printable_rows() {
    async fn get(router: axum::Router, token: Option<&str>) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().uri("/v1/pc-templates");
        if let Some(t) = token {
            builder = builder.header("authorization", format!("Bearer {t}"));
        }
        let mut req = builder.body(axum::body::Body::empty()).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(IpAddr::V4(lan_ip(25)), 50000)));
        let res = router.oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    // Local-only and dirty rows: names the phone must never offer.
    // A saved mirror (same title allowed) IS offered: synced, with an
    // id the check can match — this is how a phone prints PC mirrors.
    db.lock()
        .unwrap()
        .connection()
        .execute_batch(
            "INSERT INTO templates (name, html, server_id, server_revision, sync_state)
             VALUES ('Private', '<p>p</p>', 'srv-private', NULL, 'dirty');
             INSERT INTO templates (name, html, server_id, server_revision, sync_state)
             VALUES ('Stale', '<p>s</p>', 'srv-stale', 2, 'dirty');
             INSERT INTO templates (name, html, server_id, server_revision, base_revision, sync_state, kind, origin, origin_owner)
             VALUES ('Mirror', '<p>m</p>', 'srv-mirror', 3, 3, 'synced', 'saved', 'saved', 'ana');",
        )
        .unwrap();
    seed_sharing(&db, "ver-token-7");

    let (status, _) = get(router(&db), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "LAN needs the token");
    let (status, body) = get(router(&db), Some("ver-token-7")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let names: Vec<&str> = body["templates"]
        .as_array()
        .expect("templates array")
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        vec!["Mirror", "Versioned"],
        "synced rows incl. mirrors: {body}"
    );
    assert_eq!(body["templates"][0]["server_id"], "srv-mirror");
    assert_eq!(body["templates"][0]["server_revision"], 3);
    assert!(body["templates"][0].get("html").is_none(), "never bodies");
}

/// The PC's own copy with unsynced local edits is refused: it would print
/// content the server and the phone do not have.
#[tokio::test]
async fn dirty_pc_copy_is_refused() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    seed_sharing(&db, "ver-token-4");
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE templates SET sync_state = 'dirty' WHERE server_id = 'srv-1'",
            [],
        )
        .unwrap();

    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(25),
        Some("ver-token-4"),
        versioned_body(Some(7)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "template_stale");
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

/// A renamed template is still found by `server_id`: the name is not a
/// fallback, so the stale name in the request does not matter.
#[tokio::test]
async fn renamed_template_found_by_server_id() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    seed_sharing(&db, "ver-token-5");
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE templates SET name = 'Renamed' WHERE server_id = 'srv-1'",
            [],
        )
        .unwrap();

    let (status, _) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(26),
        Some("ver-token-5"),
        versioned_body(Some(7)),
    )
    .await;
    assert_ne!(status, StatusCode::CONFLICT, "server_id wins over the name");
    assert_ne!(status, StatusCode::NOT_FOUND, "no name fallback attempted");
    assert_eq!(job_count(&db), 1);
}

/// A `server_id` with no revision to compare (never-synced phone copy) is
/// 409 `template_missing`: sync first, then retry.
#[tokio::test]
async fn missing_client_revision_is_409_missing() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_versioned_template(&db);
    seed_sharing(&db, "ver-token-6");

    let (status, body) = lan_post(
        router(&db),
        "/v1/print",
        lan_ip(27),
        Some("ver-token-6"),
        versioned_body(None),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "template_missing");
    assert_eq!(job_count(&db), 0, "refused requests create no job");
}

// ───────────────────────────────────────────────────────────────
// same-account re-check (ARCHITECTURE §9)
// ───────────────────────────────────────────────────────────────

/// A PC account switch disables existing pairs on every route: the phone
/// must pair again under the new account.
#[tokio::test]
async fn lan_token_dies_when_pc_switches_account() {
    let db = setup();
    seed_sharing(&db, "acct-token-1");
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(28),
            Some("acct-token-1")
        )
        .await,
        StatusCode::OK
    );
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "UPDATE settings SET value = 'user-2' WHERE key = 'share_user_id'",
            [],
        )
        .unwrap();
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(28),
            Some("acct-token-1")
        )
        .await,
        StatusCode::UNAUTHORIZED,
        "pairs claimed under another account must be redone"
    );
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/capabilities",
            lan_ip(28),
            Some("acct-token-1")
        )
        .await,
        StatusCode::UNAUTHORIZED,
        "renders stop too, not just prints"
    );
}

/// A signed-out PC honours no pair.
#[tokio::test]
async fn lan_token_dies_when_pc_signs_out() {
    let db = setup();
    seed_sharing(&db, "acct-token-2");
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "DELETE FROM settings WHERE key IN ('share_user_id', 'share_service_url')",
            [],
        )
        .unwrap();
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(29),
            Some("acct-token-2")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
}

// ───────────────────────────────────────────────────────────────
// guest pairs (ARCHITECTURE §9)
// ───────────────────────────────────────────────────────────────

/// Insert a guest row directly (the claim path is covered in pairing_api).
fn seed_guest(db: &Db, token: &str, expires_at: &str) {
    use sha2::Digest as _;
    let hash = format!("{:x}", sha2::Sha256::digest(token.as_bytes()));
    let guard = db.lock().unwrap();
    guard
        .connection()
        .execute(
            "INSERT INTO paired_devices
                 (id, name, platform, token_hash, paired_at, last_seen_at,
                  can_print, account_id, service_url, role, expires_at)
             VALUES ('guest-1', 'Guest Phone', 'android', ?1,
                     datetime('now'), datetime('now'),
                     1, NULL, NULL, 'guest', ?2)
             ON CONFLICT(id) DO UPDATE SET token_hash = excluded.token_hash,
                                            expires_at = excluded.expires_at",
            [&hash, &expires_at.to_string()],
        )
        .unwrap();
}

/// A signed-out PC refuses its owner pairs but keeps honouring guests:
///
/// guests were never claimed under an account, so there is nothing to
/// re-check — only expiry governs them.
#[tokio::test]
async fn guest_survives_pc_signout_owner_does_not() {
    let db = setup();
    seed_sharing(&db, "owner-token-1");
    seed_guest(&db, "guest-token-1", "2030-01-01T00:00:00Z");
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "DELETE FROM settings WHERE key IN ('share_user_id', 'share_service_url')",
            [],
        )
        .unwrap();
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(30),
            Some("owner-token-1")
        )
        .await,
        StatusCode::UNAUTHORIZED,
        "owner pairs die with the session"
    );
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(30),
            Some("guest-token-1")
        )
        .await,
        StatusCode::OK,
        "guest pairs only care about expiry"
    );
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/capabilities",
            lan_ip(30),
            Some("guest-token-1")
        )
        .await,
        StatusCode::OK,
        "renders too, not just prints"
    );
}

/// A past-expiry guest fails both gates like a revocation.
#[tokio::test]
async fn expired_guest_is_401() {
    let db = setup();
    seed_sharing(&db, "owner-token-2");
    seed_guest(&db, "guest-token-2", "2020-01-01T00:00:00Z");
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/printers",
            lan_ip(31),
            Some("guest-token-2")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/capabilities",
            lan_ip(31),
            Some("guest-token-2")
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
}

// ───────────────────────────────────────────────────────────────
// Job listing: paging, filters, details (P19, P20)
// ───────────────────────────────────────────────────────────────

/// Inserts a job row with explicit attributes so paging, filters and
/// details are deterministic. `created_at` is given explicitly — the
/// default `datetime('now')` would make date bounds flaky.
fn seed_job(
    db: &Db,
    status: &str,
    source: &str,
    printer: Option<&str>,
    template: Option<&str>,
    settings: Option<&str>,
    created_at: &str,
) {
    db.lock()
        .unwrap()
        .connection()
        .execute(
            "INSERT INTO print_jobs (status, source, printer_id, template_id, settings_json,
                                     copies, is_test, created_at)
             VALUES (?1, ?2,
                     (SELECT id FROM printers WHERE name = ?3),
                     (SELECT id FROM templates WHERE name = ?4),
                     ?5, 1, 0, ?6)",
            rusqlite::params![status, source, printer, template, settings, created_at],
        )
        .unwrap();
}

/// All job ids, newest first — the order the list must keep.
fn job_ids_newest_first(db: &Db) -> Vec<i64> {
    db.lock()
        .unwrap()
        .connection()
        .prepare("SELECT id FROM print_jobs ORDER BY id DESC")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// `limit`/`offset` page through the list newest-first (P19) and the
/// response echoes the parameters it answered. The old 200-row cap stays
/// the default, and an offset past the end is an empty page, not an
/// error.
#[tokio::test]
async fn list_jobs_pages_newest_first_and_echoes_its_parameters() {
    let db = setup();
    seed_printers_and_templates(&db);
    for day in 1..=5u32 {
        seed_job(
            &db,
            "success",
            "api",
            Some("Desk"),
            Some("Receipt"),
            None,
            &format!("2026-01-{day:02} 10:00:00"),
        );
    }
    let all = job_ids_newest_first(&db);

    let (status, body) = get_body(router(&db), "/v1/jobs?limit=2&offset=0").await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<i64> = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, &all[..2], "newest first");
    assert_eq!(body["count"], 2);
    assert_eq!(body["limit"], 2);
    assert_eq!(body["offset"], 0);

    let (status, body) = get_body(router(&db), "/v1/jobs?limit=2&offset=2").await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<i64> = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, &all[2..4], "the next page");

    let (status, body) = get_body(router(&db), "/v1/jobs?offset=100").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["jobs"].as_array().unwrap().len(), 0);
}

/// Each filter narrows the list, and they compose (P19).
#[tokio::test]
async fn list_jobs_filters_by_status_source_printer_template() {
    let db = setup();
    seed_printers_and_templates(&db);
    {
        let guard = db.lock().unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO printers (name, type, address, language)
                 VALUES ('Kiosk','ipp','5.6.7.8','pdf')",
                [],
            )
            .unwrap();
        guard
            .connection()
            .execute(
                "INSERT INTO templates (name, page_w_mm, page_h_mm, orientation, html, css)
                 VALUES ('Tag',60,40,'portrait','<p>t</p>','')",
                [],
            )
            .unwrap();
    }
    let desk_id: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT id FROM printers WHERE name='Desk'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let tag_id: i64 = db
        .lock()
        .unwrap()
        .connection()
        .query_row("SELECT id FROM templates WHERE name='Tag'", [], |r| {
            r.get(0)
        })
        .unwrap();

    seed_job(
        &db,
        "success",
        "ui",
        Some("Desk"),
        Some("Receipt"),
        None,
        "2026-01-01 10:00:00",
    );
    seed_job(
        &db,
        "failed",
        "api",
        Some("Desk"),
        Some("Receipt"),
        None,
        "2026-01-02 10:00:00",
    );
    seed_job(
        &db,
        "success",
        "api",
        Some("Kiosk"),
        Some("Tag"),
        None,
        "2026-01-03 10:00:00",
    );

    let (status, body) = get_body(router(&db), "/v1/jobs?status=failed").await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["status"], "failed");
    assert_eq!(jobs[0]["created_at"], "2026-01-02 10:00:00");

    let (status, body) = get_body(router(&db), "/v1/jobs?source=ui").await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["source"], "ui");

    let (status, body) = get_body(router(&db), &format!("/v1/jobs?printer_id={desk_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 2);

    let (status, body) = get_body(router(&db), &format!("/v1/jobs?template_id={tag_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["created_at"], "2026-01-03 10:00:00");

    // Filters compose.
    let (status, body) = get_body(
        router(&db),
        &format!("/v1/jobs?status=success&printer_id={desk_id}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["created_at"], "2026-01-01 10:00:00");
}

/// Date bounds are inclusive; a bare `YYYY-MM-DD` selects the whole day
/// (P19).
#[tokio::test]
async fn list_jobs_filters_by_created_at_bounds() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_job(
        &db,
        "success",
        "api",
        None,
        None,
        None,
        "2026-01-01 10:00:00",
    );
    seed_job(
        &db,
        "success",
        "api",
        None,
        None,
        None,
        "2026-01-02 10:00:00",
    );
    seed_job(
        &db,
        "success",
        "api",
        None,
        None,
        None,
        "2026-01-03 10:00:00",
    );

    let (status, body) = get_body(
        router(&db),
        "/v1/jobs?from=2026-01-02T00:00:00Z&to=2026-01-02T23:59:59Z",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["created_at"], "2026-01-02 10:00:00");

    // A bare date covers the whole day, start to end.
    let (status, body) = get_body(router(&db), "/v1/jobs?from=2026-01-02&to=2026-01-02").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1);

    let (status, body) = get_body(router(&db), "/v1/jobs?from=2026-01-02").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["jobs"].as_array().unwrap().len(),
        2,
        "from is inclusive: 2026-01-02 and 2026-01-03"
    );

    let (status, body) = get_body(router(&db), "/v1/jobs?to=2026-01-02").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["jobs"].as_array().unwrap().len(),
        2,
        "to covers its whole day: 2026-01-01 and 2026-01-02"
    );
}

/// Filter values the table cannot hold are refused with a 400 that
/// names the cause (P19) — the old endpoint answered every shape.
#[tokio::test]
async fn list_jobs_rejects_filters_the_table_cannot_hold() {
    let db = setup();
    for query in [
        "status=exploded",
        "source=teleport",
        "from=2026-13-45",
        "limit=0",
        "limit=1001",
        // Axum's own Query rejection (a non-integer page size): also 400.
        "limit=many",
    ] {
        let (status, _) = get_body(router(&db), &format!("/v1/jobs?{query}")).await;
        assert_eq!(StatusCode::BAD_REQUEST, status, "{query}");
    }

    // The handler-side refusals say why.
    let (status, body) = get_body(router(&db), "/v1/jobs?status=exploded").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"].as_str().is_some_and(|m| m.contains("status")),
        "{body}"
    );
}

/// Both job endpoints append `details`: the printer/template names and
/// the stored settings (P20) — the same names the `print.succeeded`
/// callback carries. A job whose printer was deleted reports null for
/// both the id and the name (the FK is ON DELETE SET NULL).
#[tokio::test]
async fn job_endpoints_report_details() {
    let db = setup();
    seed_printers_and_templates(&db);
    seed_job(
        &db,
        "success",
        "api",
        Some("Desk"),
        Some("Receipt"),
        Some(r#"{"margins":{"top_mm":5}}"#),
        "2026-01-01 10:00:00",
    );
    let full_id = job_ids_newest_first(&db)[0];

    let ghost_job_id: i64 = {
        let guard = db.lock().unwrap();
        let c = guard.connection();
        c.execute(
            "INSERT INTO printers (name, type, address, language)
             VALUES ('Ghost','ipp','9.9.9.9','pdf')",
            [],
        )
        .unwrap();
        let ghost_id: i64 = c
            .query_row("SELECT id FROM printers WHERE name='Ghost'", [], |r| {
                r.get(0)
            })
            .unwrap();
        c.execute(
            "INSERT INTO print_jobs (status, source, printer_id, copies, is_test, created_at)
             VALUES ('success','ui', ?1, 1, 0, '2026-01-02 10:00:00')",
            [ghost_id],
        )
        .unwrap();
        let job_id: i64 = c
            .query_row(
                "SELECT id FROM print_jobs WHERE created_at='2026-01-02 10:00:00'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        c.execute("DELETE FROM printers WHERE id = ?1", [ghost_id])
            .unwrap();
        job_id
    };

    let (status, body) = get_body(router(&db), &format!("/v1/jobs/{full_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let d = &body["details"];
    assert_eq!(d["printer"], "Desk");
    assert_eq!(d["template"], "Receipt");
    assert!(d["printer_id"].is_i64());
    assert!(d["template_id"].is_i64());
    assert_eq!(d["settings"]["margins"]["top_mm"], 5);

    let (status, body) = get_body(router(&db), &format!("/v1/jobs/{ghost_job_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let d = &body["details"];
    assert_eq!(d["printer"], serde_json::Value::Null);
    assert_eq!(
        d["printer_id"],
        serde_json::Value::Null,
        "ON DELETE SET NULL clears the id along with the name"
    );
    assert_eq!(d["template"], serde_json::Value::Null);
    assert_eq!(
        d["settings"],
        serde_json::Value::Null,
        "a row without settings reports null"
    );

    // The list endpoint carries the same details for the same job.
    let (status, body) = get_body(router(&db), "/v1/jobs").await;
    assert_eq!(status, StatusCode::OK);
    let listed = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["id"] == full_id)
        .expect("the job is listed");
    assert_eq!(listed["details"]["printer"], "Desk");
    assert_eq!(listed["details"]["template"], "Receipt");
    assert_eq!(listed["details"]["settings"]["margins"]["top_mm"], 5);
}

/// The job list sits behind the same LAN pairing gate as the rest of
/// the API (it is customer job history, after all); loopback is
/// unaffected.
#[tokio::test]
async fn job_listing_is_lan_gated_like_the_rest_of_the_api() {
    let db = setup();
    seed_sharing(&db, "list-gate");

    let (status, _) = get_body(router(&db), "/v1/jobs").await;
    assert_eq!(status, StatusCode::OK, "loopback is unaffected");

    assert_eq!(
        lan_get(router(&db), "/v1/jobs", lan_ip(40), None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        lan_get(
            router(&db),
            "/v1/jobs?limit=5",
            lan_ip(40),
            Some("list-gate")
        )
        .await,
        StatusCode::OK
    );
}
