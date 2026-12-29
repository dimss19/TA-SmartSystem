//! Integration tests against a real PostgreSQL (TimescaleDB via docker compose).
//! Run: `RUN_INTEGRATION=1 DATABASE_URL=postgres://... cargo test --test integration`
//! Without the env vars the test prints "skipped" and passes (unit tests still run).

use smart_home_backend::{auth::RateLimiter, routes, state::AppState};
use std::sync::Arc;
use tokio::sync::broadcast;

#[tokio::test]
async fn full_flow_auth_tenancy_command_ota() {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        return;
    };
    if std::env::var("RUN_INTEGRATION").is_err() {
        eprintln!("skipped: set RUN_INTEGRATION=1");
        return;
    }
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("db connect");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrate");

    let (events, _) = broadcast::channel(64);
    let state = AppState {
        pool: pool.clone(),
        jwt_secret: "integration-test-secret".to_string(),
        mqtt: None,
        events: events.clone(),
        ota_dir: std::env::temp_dir().join("smart-home-ota-test"),
        rate_limiter: Arc::new(RateLimiter::default()),
    };
    let app = routes::build_router(state).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let base = format!("http://{addr}/api/v1");
    let client = reqwest::Client::new();
    let dashboard = client.get(format!("http://{addr}/")).send().await.unwrap();
    let status = dashboard.status();
    let html = dashboard.text().await.unwrap();
    assert_eq!(status, 200, "{}", &html[..html.len().min(250)]);
    assert!(html.contains("TA Smart System"));
    assert!(html.contains("data-testid=\"login-email\""));
    let blocked = client
        .post(format!("http://{addr}/dashboard/auth/login"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(matches!(blocked.status().as_u16(), 403 | 419));
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let email = format!("owner-{suffix}@example.test");
    let bearer = |t: &str| format!("Bearer {t}");

    let r: serde_json::Value = client
        .post(format!("{base}/auth/register"))
        .json(&serde_json::json!({"email": email, "name": "Owner", "password": "password123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(r["id"].is_string());

    let login: serde_json::Value = client
        .post(format!("{base}/auth/login"))
        .json(&serde_json::json!({"email": email, "password": "password123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["access_token"].as_str().unwrap().to_string();

    let bad = client
        .post(format!("{base}/auth/login"))
        .json(&serde_json::json!({"email": email, "password": "wrong-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 401);

    let estate: serde_json::Value = client
        .post(format!("{base}/estates"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"name": "Perumahan Uji"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let estate_id = estate["id"].as_str().unwrap().to_string();
    {
        use futures_util::StreamExt;
        let (mut socket, _) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws?token={token}"))
                .await
                .unwrap();
        events
            .send(serde_json::json!({"estate_id":uuid::Uuid::new_v4()}))
            .unwrap();
        let event = serde_json::json!({"estate_id":estate_id,"event":"test"});
        events.send(event.clone()).unwrap();
        let received = tokio::time::timeout(std::time::Duration::from_secs(3), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(received.to_text().unwrap(), event.to_string());
    }

    let house: serde_json::Value = client
        .post(format!("{base}/estates/{estate_id}/houses"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"label": "A1"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let house_id = house["id"].as_str().unwrap().to_string();

    let gw: serde_json::Value = client
        .post(format!("{base}/houses/{house_id}/gateways"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"hw_id": format!("HW-{suffix}")}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let gw_id = gw["id"].as_str().unwrap().to_string();
    let claim_code = gw["claim_code"].as_str().unwrap().to_string();

    let claimed: serde_json::Value = client
        .post(format!("{base}/gateways/claim"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"claim_code": claim_code}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(claimed["claimed_at"].is_string());

    async fn mk_device(
        client: &reqwest::Client,
        base: &str,
        token: &str,
        gw_id: &str,
        dtype: &str,
        name: &str,
    ) -> reqwest::Response {
        client.post(format!("{base}/gateways/{gw_id}/devices"))
            .header("Authorization", format!("Bearer {token}"))
            .json(&serde_json::json!({"device_type": dtype, "name": name, "ble_mac": "AA:BB:CC:DD:EE:FF"}))
            .send().await.unwrap()
    }
    let gate: serde_json::Value = mk_device(&client, &base, &token, &gw_id, "gate", "Gerbang")
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let light: serde_json::Value = mk_device(&client, &base, &token, &gw_id, "light", "Lampu")
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    for i in 0..6 {
        let r = mk_device(
            &client,
            &base,
            &token,
            &gw_id,
            "light",
            &format!("Extra{i}"),
        )
        .await;
        assert_eq!(r.status(), 201, "device {i} should be created");
    }
    let ninth = mk_device(&client, &base, &token, &gw_id, "light", "Ninth").await;
    assert_eq!(ninth.status(), 409, "9th node per gateway must be rejected");

    // Estate admin gate control without homeowner consent must be denied (PRD FR-ACC.5).
    let denied_gate = client
        .post(format!(
            "{base}/devices/{}/commands",
            gate["id"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"payload": {"action": "OPEN"}, "source": "web"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        denied_gate.status(),
        403,
        "admin gate control needs homeowner consent"
    );
    // Grant consent (as the homeowner would), then the same command succeeds.
    let owner_id: uuid::Uuid = login["user_id"].as_str().unwrap().parse().unwrap();
    let mut tx = smart_home_backend::state::scoped_tx(&pool, estate_id.parse().unwrap())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO consents(house_id, granted_by, scope) VALUES ($1,$2,'admin_gate_control')",
    )
    .bind(house_id.parse::<uuid::Uuid>().unwrap())
    .bind(owner_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let cmd: serde_json::Value = client
        .post(format!(
            "{base}/devices/{}/commands",
            gate["id"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"payload": {"action": "OPEN"}, "source": "web"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cmd["ttl_s"], 5);
    assert_eq!(cmd["status"], "pending");
    let req_id = cmd["request_id"].as_str().unwrap().to_string();

    let email2 = format!("intruder-{suffix}@example.test");
    client
        .post(format!("{base}/auth/register"))
        .json(&serde_json::json!({"email": email2, "name": "Intruder", "password": "password123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let login2: serde_json::Value = client
        .post(format!("{base}/auth/login"))
        .json(&serde_json::json!({"email": email2, "password": "password123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token2 = login2["access_token"].as_str().unwrap().to_string();
    let denied = client
        .get(format!("{base}/commands/{req_id}"))
        .header("Authorization", bearer(&token2))
        .send()
        .await
        .unwrap();
    assert_eq!(
        denied.status(),
        403,
        "cross-tenant command read must be denied"
    );
    let denied2 = client
        .get(format!("{base}/houses/{house_id}/devices"))
        .header("Authorization", bearer(&token2))
        .send()
        .await
        .unwrap();
    assert_eq!(
        denied2.status(),
        403,
        "cross-tenant device list must be denied"
    );

    let refresh1 = login["refresh_token"].as_str().unwrap().to_string();
    let rotated: serde_json::Value = client
        .post(format!("{base}/auth/refresh"))
        .json(&serde_json::json!({"refresh_token": refresh1}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(rotated["refresh_token"].as_str().unwrap(), refresh1);
    let reuse = client
        .post(format!("{base}/auth/refresh"))
        .json(&serde_json::json!({"refresh_token": refresh1}))
        .send()
        .await
        .unwrap();
    assert_eq!(reuse.status(), 401, "rotated refresh token must be revoked");

    let bytes = b"fake-firmware-image-for-test";
    let version = format!("9.9.{}", &suffix[..6]);
    let form = reqwest::multipart::Form::new()
        .part(
            "file",
            reqwest::multipart::Part::bytes(bytes.to_vec()).file_name("fw.bin"),
        )
        .text("target", "gateway")
        .text("version", version.clone())
        .text("signature", "test-sig");
    let fw: serde_json::Value = client
        .post(format!("{base}/firmware"))
        .header("Authorization", bearer(&token))
        .multipart(form)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fw["sha256"].as_str().unwrap().len(), 64);
    let job: serde_json::Value = client
        .post(format!("{base}/ota/jobs"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"firmware_id": fw["id"], "scope": "house", "house_id": house_id}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(job["targets"].as_array().unwrap().len(), 1);

    let dl = client
        .get(format!(
            "{base}/ota/files/{}",
            fw["file_path"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(&dl[..], bytes);
    assert_eq!(light["state_assumed"], false);

    // Push token registration (FCM) for the logged-in user
    let push = client
        .post(format!("{base}/push-tokens"))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"fcm_token": format!("fcm-test-{suffix}")}))
        .send()
        .await
        .unwrap();
    assert_eq!(push.status(), 201, "push token registration");

    // Schedule: created via API (gateway sync publish is a no-op without broker in test state)
    let sched: serde_json::Value = client
        .post(format!(
            "{base}/devices/{}/schedules",
            light["id"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"cron": "0 18 * * *", "timezone": "Asia/Jakarta", "action": {"action": "SET", "power": true}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sched["cron"], "0 18 * * *");
    let bad_sched = client
        .post(format!(
            "{base}/devices/{}/schedules",
            light["id"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .json(&serde_json::json!({"cron": "0 18 * *", "timezone": "Asia/Jakarta", "action": {}}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_sched.status(), 400, "4-field cron must be rejected");
    let schedules: serde_json::Value = client
        .get(format!(
            "{base}/devices/{}/schedules",
            light["id"].as_str().unwrap()
        ))
        .header("Authorization", bearer(&token))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(schedules.as_array().unwrap().len(), 1);
}
