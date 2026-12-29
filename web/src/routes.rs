mod dashboard;
use crate::auth::{hash_password, verify_password, AuthedUser};
use crate::domain;
use crate::error::{ApiError, ApiResult};
use crate::state::{bypass_tx, scoped_tx, AppState};
use axum::{
    extract::{ConnectInfo, Multipart, Path, Query, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{Column, Row};
use std::net::SocketAddr;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

pub async fn build_router(state: AppState) -> anyhow::Result<Router> {
    let api = api_router(state);
    let web_api = api.clone();
    let app = laravel::Application::configure()
        .with_routing(move |routing, _| {
            let api = web_api.clone();
            routing.web(move |route| {
                route.get("/", async |session: laravel::prelude::Session| {
                    let logged_in = session.get::<String>("access").is_some();
                    laravel::view::view("dashboard", laravel::view::data! { logged_in })
                });
                route.get("/dashboard.js", async || {
                    (
                        [("content-type", "text/javascript")],
                        include_str!("../public/dashboard.js"),
                    )
                });
                let read = api.clone();
                route.get(
                    "/dashboard/{*path}",
                    move |req: laravel::prelude::Request| dashboard::dispatch(read.clone(), req),
                );
                route.post(
                    "/dashboard/{*path}",
                    move |req: laravel::prelude::Request| dashboard::dispatch(api.clone(), req),
                );
            });
        })
        .create();
    app.boot()
        .await
        .map_err(|error| anyhow::anyhow!("Laravel boot: {error}"))?;
    Ok(app.into_router().merge(api))
}

fn api_router(state: AppState) -> Router {
    let auth_routes = Router::new()
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/refresh", post(refresh))
        .route("/api/v1/auth/logout", post(logout))
        .layer(middleware::from_fn_with_state(
            state.rate_limiter.clone(),
            rate_limit_auth,
        ));

    Router::new()
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .merge(auth_routes)
        .route("/api/v1/me", get(me))
        .route(
            "/api/v1/push-tokens",
            post(register_push_token).delete(delete_push_token),
        )
        .route("/api/v1/estates", post(create_estate))
        .route(
            "/api/v1/estates/{estate_id}/houses",
            get(list_houses).post(create_house),
        )
        .route("/api/v1/houses/{house_id}/gateways", post(create_gateway))
        .route("/api/v1/gateways/claim", post(claim_gateway))
        .route("/api/v1/gateways/{gateway_id}/devices", post(create_device))
        .route("/api/v1/houses/{house_id}/devices", get(list_devices))
        .route("/api/v1/devices/{device_id}/commands", post(create_command))
        .route(
            "/api/v1/devices/{device_id}/schedules",
            get(list_schedules).post(create_schedule),
        )
        .route("/api/v1/commands/{request_id}", get(get_command))
        .route("/api/v1/firmware", get(list_firmware).post(upload_firmware))
        .route("/api/v1/ota/jobs", post(create_ota_job))
        .route("/api/v1/ota/jobs/{job_id}", get(get_ota_job))
        .route("/api/v1/ota/files/{filename}", get(download_firmware_file))
        .route("/api/v1/ws", get(ws_handler))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

// ---------- rate limit ----------

async fn rate_limit_auth(
    State(limiter): State<std::sync::Arc<crate::auth::RateLimiter>>,
    req: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    if !limiter.check(&ip) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({"code":"rate_limited","message":"too many auth attempts"})),
        )
            .into_response();
    }
    next.run(req).await
}

// ---------- helpers ----------

async fn is_super_admin(state: &AppState, user_id: Uuid) -> ApiResult<bool> {
    let row = sqlx::query("SELECT is_super_admin FROM users WHERE id=$1 AND disabled_at IS NULL")
        .bind(user_id)
        .fetch_optional(&state.pool)
        .await?;
    Ok(row.map(|r| r.get("is_super_admin")).unwrap_or(false))
}

/// Role of user in estate, if any active membership exists.
/// Directory lookups run in a bypass tx: memberships itself is RLS-scoped and
/// the estate context is exactly what is being resolved.
async fn estate_membership(
    state: &AppState,
    user_id: Uuid,
    estate_id: Uuid,
) -> ApiResult<Option<String>> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query(
        "SELECT role FROM memberships WHERE user_id=$1 AND estate_id=$2 AND revoked_at IS NULL \
         ORDER BY (house_id IS NULL) DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(estate_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row.map(|r| r.get::<String, _>("role")))
}

/// Role granting access to a house: estate_admin, or house-scoped membership.
async fn house_role(
    state: &AppState,
    user_id: Uuid,
    estate_id: Uuid,
    house_id: Uuid,
) -> ApiResult<Option<String>> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query(
        "SELECT role FROM memberships WHERE user_id=$1 AND estate_id=$2 AND revoked_at IS NULL \
         AND (house_id=$3 OR (house_id IS NULL AND role='estate_admin')) \
         ORDER BY (house_id IS NULL) DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(estate_id)
    .bind(house_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row.map(|r| r.get::<String, _>("role")))
}

/// Resolve estate owning a house (bypass tx: estate context not yet known).
async fn lookup_house_estate(state: &AppState, house_id: Uuid) -> ApiResult<Option<Uuid>> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query("SELECT estate_id FROM houses WHERE id=$1")
        .bind(house_id)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row.map(|r| r.get("estate_id")))
}

/// Resolve (type, house_id, gateway_id) for a device (bypass tx, same reason).
async fn lookup_device(
    state: &AppState,
    device_id: Uuid,
) -> ApiResult<Option<(String, Uuid, Uuid)>> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query("SELECT type, house_id, gateway_id FROM devices WHERE id=$1")
        .bind(device_id)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(row.map(|r| (r.get("type"), r.get("house_id"), r.get("gateway_id"))))
}

async fn require_admin(state: &AppState, user_id: Uuid) -> ApiResult<()> {
    if is_super_admin(state, user_id).await? {
        return Ok(());
    }
    let mut tx = bypass_tx(&state.pool).await?;
    let n = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM memberships WHERE user_id=$1 AND role='estate_admin' AND revoked_at IS NULL",
    )
    .bind(user_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if n == 0 {
        return Err(ApiError::forbidden("admin required"));
    }
    Ok(())
}

async fn require_house_access(
    state: &AppState,
    user_id: Uuid,
    estate_id: Uuid,
    house_id: Uuid,
) -> ApiResult<String> {
    if is_super_admin(state, user_id).await? {
        return Ok("estate_admin".to_string());
    }
    house_role(state, user_id, estate_id, house_id)
        .await?
        .ok_or_else(|| ApiError::forbidden("no access to this house"))
}

async fn audit(
    state: &AppState,
    estate_id: Uuid,
    house_id: Option<Uuid>,
    user_id: Option<Uuid>,
    device_id: Option<Uuid>,
    action: &str,
    detail: serde_json::Value,
) -> ApiResult<()> {
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    sqlx::query(
        "INSERT INTO audit_logs(estate_id, house_id, user_id, device_id, action, detail) \
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(estate_id)
    .bind(house_id)
    .bind(user_id)
    .bind(device_id)
    .bind(action)
    .bind(detail)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn publish(
    state: &AppState,
    topic: &str,
    payload: serde_json::Value,
    retain: bool,
) -> ApiResult<()> {
    if let Some(client) = &state.mqtt {
        client
            .publish(
                topic,
                rumqttc::QoS::AtLeastOnce,
                retain,
                serde_json::to_vec(&payload).unwrap(),
            )
            .await
            .map_err(|e| {
                ApiError::new(StatusCode::BAD_GATEWAY, "mqtt_unavailable", e.to_string())
            })?;
    }
    Ok(())
}

fn rows_to_json(rows: Vec<sqlx::postgres::PgRow>) -> Vec<serde_json::Value> {
    rows.iter().map(row_to_json).collect()
}

fn row_to_json(row: &sqlx::postgres::PgRow) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    for col in row.columns() {
        let name = col.name();
        if let Ok(v) = row.try_get::<Uuid, _>(name) {
            obj.insert(name.into(), v.to_string().into());
        } else if let Ok(v) = row.try_get::<String, _>(name) {
            obj.insert(name.into(), v.into());
        } else if let Ok(v) = row.try_get::<bool, _>(name) {
            obj.insert(name.into(), v.into());
        } else if let Ok(v) = row.try_get::<i32, _>(name) {
            obj.insert(name.into(), v.into());
        } else if let Ok(v) = row.try_get::<i64, _>(name) {
            obj.insert(name.into(), v.into());
        } else if let Ok(v) = row.try_get::<serde_json::Value, _>(name) {
            obj.insert(name.into(), v);
        } else if let Ok(v) = row.try_get::<Option<String>, _>(name) {
            obj.insert(
                name.into(),
                v.map(serde_json::Value::String)
                    .unwrap_or(serde_json::Value::Null),
            );
        } else if let Ok(v) = row.try_get::<chrono::DateTime<Utc>, _>(name) {
            obj.insert(name.into(), v.to_rfc3339().into());
        }
    }
    serde_json::Value::Object(obj)
}

// ---------- auth ----------

#[derive(Deserialize)]
pub struct RegisterReq {
    pub email: String,
    pub name: String,
    pub password: String,
}

async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> ApiResult<impl IntoResponse> {
    if !req.email.contains('@') || req.password.len() < 8 || req.name.trim().is_empty() {
        return Err(ApiError::bad_request(
            "valid email, name and password >= 8 chars required",
        ));
    }
    let hash = tokio::task::spawn_blocking(move || hash_password(&req.password))
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "hash task failed",
            )
        })??;
    let row = sqlx::query(
        "INSERT INTO users(email, name, password_hash) VALUES ($1,$2,$3) RETURNING id, email, name",
    )
    .bind(&req.email)
    .bind(&req.name)
    .bind(hash)
    .fetch_one(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(row_to_json(&row))))
}

#[derive(Deserialize)]
pub struct LoginReq {
    pub email: String,
    pub password: String,
}

async fn issue_tokens(state: &AppState, user_id: Uuid) -> ApiResult<serde_json::Value> {
    let access = domain::encode_jwt(user_id, &state.jwt_secret, 15 * 60).map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "token encode failed",
        )
    })?;
    let refresh_raw = domain::gen_hex_token(32);
    sqlx::query(
        "INSERT INTO auth_tokens(user_id, type, token_hash, expires_at) VALUES ($1,'refresh',$2, now() + interval '30 days')",
    )
    .bind(user_id)
    .bind(domain::hash_token(&refresh_raw))
    .execute(&state.pool)
    .await?;
    Ok(
        serde_json::json!({"access_token": access, "refresh_token": refresh_raw, "token_type":"Bearer"}),
    )
}

async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginReq>,
) -> ApiResult<impl IntoResponse> {
    let row = sqlx::query("SELECT id, password_hash, disabled_at FROM users WHERE email=$1")
        .bind(&req.email)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid credentials"))?;
    if row
        .try_get::<Option<chrono::DateTime<Utc>>, _>("disabled_at")
        .ok()
        .flatten()
        .is_some()
    {
        return Err(ApiError::forbidden("account disabled"));
    }
    let phc: String = row.get("password_hash");
    let pw = req.password.clone();
    let ok = tokio::task::spawn_blocking(move || verify_password(&pw, &phc))
        .await
        .unwrap_or(false);
    if !ok {
        return Err(ApiError::unauthorized("invalid credentials"));
    }
    let user_id: Uuid = row.get("id");
    let tokens = issue_tokens(&state, user_id).await?;
    Ok(Json(
        serde_json::json!({"user_id": user_id, "access_token": tokens["access_token"], "refresh_token": tokens["refresh_token"], "token_type":"Bearer"}),
    ))
}

#[derive(Deserialize)]
pub struct RefreshReq {
    pub refresh_token: String,
}

async fn refresh(
    State(state): State<AppState>,
    Json(req): Json<RefreshReq>,
) -> ApiResult<impl IntoResponse> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query(
        "SELECT user_id, expires_at FROM auth_tokens WHERE token_hash=$1 AND type='refresh' AND revoked_at IS NULL",
    )
    .bind(domain::hash_token(&req.refresh_token))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::unauthorized("invalid refresh token"))?;
    let expires: chrono::DateTime<Utc> = row.get("expires_at");
    if expires < Utc::now() {
        return Err(ApiError::unauthorized("refresh token expired"));
    }
    let user_id: Uuid = row.get("user_id");
    sqlx::query("UPDATE auth_tokens SET revoked_at=now() WHERE token_hash=$1")
        .bind(domain::hash_token(&req.refresh_token))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(issue_tokens(&state, user_id).await?))
}

#[derive(Deserialize)]
pub struct LogoutReq {
    pub refresh_token: String,
}

async fn logout(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<LogoutReq>,
) -> ApiResult<impl IntoResponse> {
    sqlx::query("UPDATE auth_tokens SET revoked_at=now() WHERE token_hash=$1 AND user_id=$2")
        .bind(domain::hash_token(&req.refresh_token))
        .bind(user.user_id)
        .execute(&state.pool)
        .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------- me / estates / houses ----------

async fn me(State(state): State<AppState>, user: AuthedUser) -> ApiResult<impl IntoResponse> {
    let mut tx = bypass_tx(&state.pool).await?;
    let u = sqlx::query("SELECT id, email, name, is_super_admin FROM users WHERE id=$1")
        .bind(user.user_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))?;
    let ms = sqlx::query("SELECT id, estate_id, house_id, role FROM memberships WHERE user_id=$1 AND revoked_at IS NULL")
        .bind(user.user_id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({"user": row_to_json(&u), "memberships": rows_to_json(ms)}),
    ))
}

#[derive(Deserialize)]
pub struct PushTokenReq {
    pub fcm_token: String,
}

async fn register_push_token(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<PushTokenReq>,
) -> ApiResult<impl IntoResponse> {
    if req.fcm_token.trim().is_empty() {
        return Err(ApiError::bad_request("fcm_token required"));
    }
    sqlx::query(
        "INSERT INTO push_tokens(user_id, fcm_token) VALUES ($1,$2) \
         ON CONFLICT (fcm_token) DO UPDATE SET user_id=EXCLUDED.user_id",
    )
    .bind(user.user_id)
    .bind(&req.fcm_token)
    .execute(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({"ok": true}))))
}

async fn delete_push_token(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<PushTokenReq>,
) -> ApiResult<impl IntoResponse> {
    sqlx::query("DELETE FROM push_tokens WHERE user_id=$1 AND fcm_token=$2")
        .bind(user.user_id)
        .bind(&req.fcm_token)
        .execute(&state.pool)
        .await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct CreateEstateReq {
    pub name: String,
    pub plan_id: Option<Uuid>,
}

async fn create_estate(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<CreateEstateReq>,
) -> ApiResult<impl IntoResponse> {
    if req.name.trim().is_empty() {
        return Err(ApiError::bad_request("name required"));
    }
    let plan_id = match req.plan_id {
        Some(p) => p,
        None => {
            let row = sqlx::query("SELECT id FROM plans ORDER BY created_at LIMIT 1")
                .fetch_optional(&state.pool)
                .await?
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal",
                        "no plan seeded",
                    )
                })?;
            row.get("id")
        }
    };
    let mut tx = bypass_tx(&state.pool).await?;
    let estate =
        sqlx::query("INSERT INTO estates(name, plan_id) VALUES ($1,$2) RETURNING id, name, status")
            .bind(&req.name)
            .bind(plan_id)
            .fetch_one(&mut *tx)
            .await?;
    let estate_id: Uuid = estate.get("id");
    sqlx::query("INSERT INTO memberships(user_id, estate_id, role) VALUES ($1,$2,'estate_admin')")
        .bind(user.user_id)
        .bind(estate_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit(
        &state,
        estate_id,
        None,
        Some(user.user_id),
        None,
        "estate.create",
        serde_json::json!({"name": req.name}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(row_to_json(&estate))))
}

#[derive(Deserialize)]
pub struct CreateHouseReq {
    pub label: String,
}

async fn create_house(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(estate_id): Path<Uuid>,
    Json(req): Json<CreateHouseReq>,
) -> ApiResult<impl IntoResponse> {
    if !is_super_admin(&state, user.user_id).await? {
        let role = estate_membership(&state, user.user_id, estate_id).await?;
        if role.as_deref() != Some("estate_admin") {
            return Err(ApiError::forbidden("estate_admin required"));
        }
    }
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query(
        "INSERT INTO houses(estate_id, label) VALUES ($1,$2) RETURNING id, estate_id, label",
    )
    .bind(estate_id)
    .bind(&req.label)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row_to_json(&row))))
}

async fn list_houses(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(estate_id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    if !is_super_admin(&state, user.user_id).await?
        && estate_membership(&state, user.user_id, estate_id)
            .await?
            .is_none()
    {
        return Err(ApiError::forbidden("no access to this estate"));
    }
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let rows = sqlx::query("SELECT id, estate_id, label, created_at FROM houses WHERE estate_id=$1 ORDER BY created_at")
        .bind(estate_id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(rows_to_json(rows)))
}

// ---------- gateways / devices ----------

#[derive(Deserialize)]
pub struct CreateGatewayReq {
    pub hw_id: String,
}

async fn create_gateway(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(house_id): Path<Uuid>,
    Json(req): Json<CreateGatewayReq>,
) -> ApiResult<impl IntoResponse> {
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    let role = require_house_access(&state, user.user_id, estate_id, house_id).await?;
    if role != "estate_admin" {
        return Err(ApiError::forbidden("estate_admin required"));
    }
    let claim_code = domain::gen_claim_code();
    let mqtt_username = format!("gw-{}", Uuid::new_v4());
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query(
        "INSERT INTO gateways(house_id, hw_id, claim_code_hash, mqtt_username) VALUES ($1,$2,$3,$4) \
         RETURNING id, house_id, hw_id, mqtt_username, online",
    )
    .bind(house_id)
    .bind(&req.hw_id)
    .bind(domain::hash_token(&claim_code))
    .bind(&mqtt_username)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut out = row_to_json(&row);
    out["claim_code"] = claim_code.into(); // shown once, never stored in plaintext
    out["mqtt_password"] = domain::gen_hex_token(16).into(); // shown once; broker sync deferred (see ledger)
    Ok((StatusCode::CREATED, Json(out)))
}

#[derive(Deserialize)]
pub struct ClaimReq {
    pub claim_code: String,
}

async fn claim_gateway(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<ClaimReq>,
) -> ApiResult<impl IntoResponse> {
    let mut tx = bypass_tx(&state.pool).await?;
    let gw = sqlx::query(
        "SELECT id, house_id FROM gateways WHERE claim_code_hash=$1 AND claimed_at IS NULL",
    )
    .bind(domain::hash_token(&req.claim_code))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("invalid claim code"))?;
    let gw_id: Uuid = gw.get("id");
    let house_id: Option<Uuid> = gw.get("house_id");
    let house_id = house_id.ok_or_else(|| ApiError::bad_request("gateway not bound to a house"))?;
    let house = sqlx::query("SELECT estate_id FROM houses WHERE id=$1")
        .bind(house_id)
        .fetch_one(&mut *tx)
        .await?;
    let estate_id: Uuid = house.get("estate_id");
    tx.commit().await?;

    require_house_access(&state, user.user_id, estate_id, house_id).await?;
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query("UPDATE gateways SET claimed_at=now() WHERE id=$1 RETURNING id, house_id, hw_id, claimed_at")
        .bind(gw_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(row_to_json(&row)))
}

#[derive(Deserialize)]
pub struct CreateDeviceReq {
    pub device_type: String,
    pub name: String,
    pub ble_mac: String,
    pub channel: Option<i32>,
}

async fn create_device(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(gateway_id): Path<Uuid>,
    Json(req): Json<CreateDeviceReq>,
) -> ApiResult<impl IntoResponse> {
    if !["ac", "tv", "light", "gate"].contains(&req.device_type.as_str()) {
        return Err(ApiError::bad_request("type must be ac|tv|light|gate"));
    }
    let house_id: Uuid = {
        let mut tx = bypass_tx(&state.pool).await?;
        let gw = sqlx::query("SELECT house_id FROM gateways WHERE id=$1")
            .bind(gateway_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| ApiError::not_found("gateway not found"))?;
        tx.commit().await?;
        gw.get::<Option<Uuid>, _>("house_id")
            .ok_or_else(|| ApiError::bad_request("gateway not bound to a house"))?
    };
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    if require_house_access(&state, user.user_id, estate_id, house_id).await? != "estate_admin"
        && !is_super_admin(&state, user.user_id).await?
    {
        return Err(ApiError::forbidden("estate_admin required"));
    }

    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM devices WHERE gateway_id=$1")
        .bind(gateway_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= 8 {
        return Err(ApiError::conflict("max 8 nodes per gateway"));
    }
    let node_key: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
    let assumed = matches!(req.device_type.as_str(), "ac" | "tv");
    let row = sqlx::query(
        "INSERT INTO devices(gateway_id, house_id, type, name, ble_mac, channel, node_key_enc, state_assumed) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING id, gateway_id, house_id, type, name, state, state_assumed",
    )
    .bind(gateway_id)
    .bind(house_id)
    .bind(&req.device_type)
    .bind(&req.name)
    .bind(&req.ble_mac)
    .bind(req.channel.unwrap_or(0))
    .bind(&node_key[..])
    .bind(assumed)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row_to_json(&row))))
}

async fn list_devices(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(house_id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    require_house_access(&state, user.user_id, estate_id, house_id).await?;
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let rows = sqlx::query(
        "SELECT id, gateway_id, house_id, type, name, ble_mac, channel, fw_version, state, state_assumed, has_power_sensor \
         FROM devices WHERE house_id=$1 ORDER BY created_at",
    )
    .bind(house_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows_to_json(rows)))
}

// ---------- schedules (stored on gateway, run offline per PRD FR-DEV.7) ----------

#[derive(Deserialize)]
pub struct CreateScheduleReq {
    pub cron: String,
    pub timezone: String,
    pub action: serde_json::Value,
    pub enabled: Option<bool>,
}

async fn create_schedule(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(device_id): Path<Uuid>,
    Json(req): Json<CreateScheduleReq>,
) -> ApiResult<impl IntoResponse> {
    if req.cron.split_whitespace().count() != 5
        || req.timezone.is_empty()
        || !req.action.is_object()
    {
        return Err(ApiError::bad_request(
            "cron (5 fields), timezone and object action required",
        ));
    }
    let (dev_type, house_id, gateway_id) = lookup_device(&state, device_id)
        .await?
        .ok_or_else(|| ApiError::not_found("device not found"))?;
    let _ = dev_type;
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    require_house_access(&state, user.user_id, estate_id, house_id).await?;
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query(
        "INSERT INTO schedules(device_id, cron, timezone, action, enabled) VALUES ($1,$2,$3,$4,$5) \
         RETURNING id, device_id, cron, timezone, action, enabled, synced_at",
    )
    .bind(device_id)
    .bind(&req.cron)
    .bind(&req.timezone)
    .bind(&req.action)
    .bind(req.enabled.unwrap_or(true))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    // Sync to gateway (retained) so schedules survive internet loss.
    let topic = format!(
        "{}/gateway/{gateway_id}/schedule",
        domain::house_base(estate_id, house_id)
    );
    let row_json = row_to_json(&row);
    let mut sync = row_json.clone();
    sync["device_type"] = dev_type.clone().into();
    publish(&state, &topic, sync, true).await?;
    Ok((StatusCode::CREATED, Json(row_json)))
}

async fn list_schedules(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(device_id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let (_, house_id, _) = lookup_device(&state, device_id)
        .await?
        .ok_or_else(|| ApiError::not_found("device not found"))?;
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    require_house_access(&state, user.user_id, estate_id, house_id).await?;
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let rows = sqlx::query(
        "SELECT id, device_id, cron, timezone, action, enabled, synced_at FROM schedules WHERE device_id=$1 ORDER BY created_at",
    )
    .bind(device_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(rows_to_json(rows)))
}

// ---------- commands ----------

#[derive(Deserialize)]
pub struct CreateCommandReq {
    pub payload: serde_json::Value,
    pub ttl_s: Option<i32>,
    pub source: Option<String>,
}

async fn create_command(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(device_id): Path<Uuid>,
    Json(req): Json<CreateCommandReq>,
) -> ApiResult<impl IntoResponse> {
    let Some(payload_obj) = req.payload.as_object() else {
        return Err(ApiError::bad_request("payload must be a JSON object"));
    };
    let _ = payload_obj;
    let (dev_type, house_id, _gateway_id) = lookup_device(&state, device_id)
        .await?
        .ok_or_else(|| ApiError::not_found("device not found"))?;
    let estate_id = lookup_house_estate(&state, house_id)
        .await?
        .ok_or_else(|| ApiError::not_found("house not found"))?;
    let role = require_house_access(&state, user.user_id, estate_id, house_id).await?;

    // Gate control by estate admin needs homeowner consent (PRD FR-ACC.5).
    if dev_type == "gate" && role == "estate_admin" && !is_super_admin(&state, user.user_id).await?
    {
        let mut tx = bypass_tx(&state.pool).await?;
        let consent = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM consents WHERE house_id=$1 AND scope='admin_gate_control' AND revoked_at IS NULL",
        )
        .bind(house_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        if consent == 0 {
            return Err(ApiError::forbidden(
                "homeowner consent required for admin gate control",
            ));
        }
    }

    let ttl_s = domain::ttl_for(&dev_type, req.ttl_s);
    let source = req.source.clone().unwrap_or_else(|| "app".to_string());
    if !["app", "web", "schedule", "local_ble"].contains(&source.as_str()) {
        return Err(ApiError::bad_request("invalid source"));
    }
    let request_id = format!("req-{}", Uuid::new_v4());
    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query(
        "INSERT INTO commands(request_id, device_id, issued_by, source, payload, ttl_s) VALUES ($1,$2,$3,$4,$5,$6) \
         RETURNING id, request_id, device_id, status, ttl_s, created_at",
    )
    .bind(&request_id)
    .bind(device_id)
    .bind(user.user_id)
    .bind(&source)
    .bind(&req.payload)
    .bind(ttl_s)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(
        &state,
        estate_id,
        Some(house_id),
        Some(user.user_id),
        Some(device_id),
        "command.create",
        serde_json::json!({"request_id": request_id, "source": source}),
    )
    .await?;

    let mut msg = req.payload.clone();
    msg["request_id"] = request_id.clone().into();
    msg["issued_by"] = user.user_id.to_string().into();
    msg["timestamp"] = Utc::now().timestamp().into();
    msg["ttl_s"] = ttl_s.into();
    let topic = domain::cmd_topic(estate_id, house_id, &dev_type, device_id);
    publish(&state, &topic, msg, false).await?; // cmd is NEVER retained

    Ok((StatusCode::ACCEPTED, Json(row_to_json(&row))))
}

async fn get_command(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(request_id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let mut tx = bypass_tx(&state.pool).await?;
    let row = sqlx::query(
        "SELECT c.*, d.house_id FROM commands c JOIN devices d ON d.id=c.device_id WHERE c.request_id=$1",
    )
    .bind(&request_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("command not found"))?;
    let house_id: Uuid = row.get("house_id");
    let house = sqlx::query("SELECT estate_id FROM houses WHERE id=$1")
        .bind(house_id)
        .fetch_one(&mut *tx)
        .await?;
    let estate_id: Uuid = house.get("estate_id");
    tx.commit().await?;
    require_house_access(&state, user.user_id, estate_id, house_id).await?;

    let mut tx = scoped_tx(&state.pool, estate_id).await?;
    let row = sqlx::query("SELECT * FROM commands WHERE request_id=$1")
        .bind(&request_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(row_to_json(&row)))
}

// ---------- firmware / OTA ----------

async fn list_firmware(
    State(state): State<AppState>,
    user: AuthedUser,
) -> ApiResult<impl IntoResponse> {
    let _ = user;
    let rows = sqlx::query("SELECT id, target, version, file_path, sha256, signature, mandatory, created_at FROM firmware ORDER BY created_at DESC")
        .fetch_all(&state.pool)
        .await?;
    Ok(Json(rows_to_json(rows)))
}

async fn upload_firmware(
    State(state): State<AppState>,
    user: AuthedUser,
    mut multipart: Multipart,
) -> ApiResult<impl IntoResponse> {
    require_admin(&state, user.user_id).await?;
    let (mut file_bytes, mut target, mut version, mut signature) =
        (Vec::new(), String::new(), String::new(), String::new());
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        match field.name() {
            Some("file") => {
                file_bytes = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(e.to_string()))?
                    .to_vec();
            }
            Some("target") => target = field.text().await.unwrap_or_default(),
            Some("version") => version = field.text().await.unwrap_or_default(),
            Some("signature") => signature = field.text().await.unwrap_or_default(),
            _ => {}
        }
    }
    if file_bytes.is_empty() || target.is_empty() || version.is_empty() {
        return Err(ApiError::bad_request("file, target, version required"));
    }
    if !["gateway", "node_ac", "node_tv", "node_light", "node_gate"].contains(&target.as_str()) {
        return Err(ApiError::bad_request("invalid target"));
    }
    let mut hasher = Sha256::new();
    hasher.update(&file_bytes);
    let sha256 = hex::encode(hasher.finalize());
    let filename = format!("{target}-{version}.bin");
    tokio::fs::create_dir_all(&state.ota_dir)
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    tokio::fs::write(state.ota_dir.join(&filename), &file_bytes)
        .await
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string()))?;
    let row = sqlx::query(
        "INSERT INTO firmware(target, version, file_path, sha256, signature, uploaded_by) VALUES ($1,$2,$3,$4,$5,$6) \
         RETURNING id, target, version, file_path, sha256, signature, mandatory",
    )
    .bind(&target)
    .bind(&version)
    .bind(&filename)
    .bind(&sha256)
    .bind(&signature)
    .bind(user.user_id)
    .fetch_one(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(row_to_json(&row))))
}

#[derive(Deserialize)]
pub struct CreateOtaJobReq {
    pub firmware_id: Uuid,
    pub scope: String,
    pub estate_id: Option<Uuid>,
    pub house_id: Option<Uuid>,
}

async fn create_ota_job(
    State(state): State<AppState>,
    user: AuthedUser,
    Json(req): Json<CreateOtaJobReq>,
) -> ApiResult<impl IntoResponse> {
    if !["house", "cluster", "all"].contains(&req.scope.as_str()) {
        return Err(ApiError::bad_request("scope must be house|cluster|all"));
    }
    let fw = sqlx::query(
        "SELECT target, version, file_path, sha256, signature, mandatory FROM firmware WHERE id=$1",
    )
    .bind(req.firmware_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| ApiError::not_found("firmware not found"))?;
    let target: String = fw.get("target");
    let version: String = fw.get("version");
    let file_path: String = fw.get("file_path");
    let sha256: String = fw.get("sha256");
    let signature: String = fw.get("signature");
    let mandatory: bool = fw.get("mandatory");

    let (estate_id, gateways) = match req.scope.as_str() {
        "house" => {
            let house_id = req
                .house_id
                .ok_or_else(|| ApiError::bad_request("house_id required"))?;
            let estate_id = lookup_house_estate(&state, house_id)
                .await?
                .ok_or_else(|| ApiError::not_found("house not found"))?;
            require_house_access(&state, user.user_id, estate_id, house_id).await?;
            let mut tx = bypass_tx(&state.pool).await?;
            let gws = sqlx::query("SELECT id, house_id FROM gateways WHERE house_id=$1")
                .bind(house_id)
                .fetch_all(&mut *tx)
                .await?;
            tx.commit().await?;
            (Some(estate_id), gws)
        }
        "cluster" => {
            let estate_id = req
                .estate_id
                .ok_or_else(|| ApiError::bad_request("estate_id required"))?;
            if !is_super_admin(&state, user.user_id).await?
                && estate_membership(&state, user.user_id, estate_id)
                    .await?
                    .as_deref()
                    != Some("estate_admin")
            {
                return Err(ApiError::forbidden("estate_admin required"));
            }
            let mut tx = bypass_tx(&state.pool).await?;
            let gws = sqlx::query(
                "SELECT g.id, g.house_id FROM gateways g JOIN houses h ON h.id=g.house_id WHERE h.estate_id=$1",
            )
            .bind(estate_id)
            .fetch_all(&mut *tx)
            .await?;
            tx.commit().await?;
            (Some(estate_id), gws)
        }
        _ => {
            if !is_super_admin(&state, user.user_id).await? {
                return Err(ApiError::forbidden("super_admin required for scope=all"));
            }
            let mut tx = bypass_tx(&state.pool).await?;
            let gws = sqlx::query("SELECT id, house_id FROM gateways WHERE house_id IS NOT NULL")
                .fetch_all(&mut *tx)
                .await?;
            tx.commit().await?;
            (None, gws)
        }
    };

    let mut tx = bypass_tx(&state.pool).await?;
    let job = sqlx::query(
        "INSERT INTO ota_jobs(firmware_id, scope, estate_id, house_id, created_by) VALUES ($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(req.firmware_id)
    .bind(&req.scope)
    .bind(estate_id)
    .bind(req.house_id)
    .bind(user.user_id)
    .fetch_one(&mut *tx)
    .await?;
    let job_id: Uuid = job.get("id");
    let mut target_rows = Vec::new();
    for gw in &gateways {
        let gw_id: Uuid = gw.get("id");
        sqlx::query("INSERT INTO ota_targets(job_id, gateway_id) VALUES ($1,$2)")
            .bind(job_id)
            .bind(gw_id)
            .execute(&mut *tx)
            .await?;
        target_rows.push(gw_id);
    }
    tx.commit().await?;

    let base_url =
        std::env::var("OTA_BASE_URL").unwrap_or_else(|_| "https://localhost".to_string());
    for gw in &gateways {
        let gw_id: Uuid = gw.get("id");
        let Some(house_id) = gw.try_get::<Option<Uuid>, _>("house_id").ok().flatten() else {
            continue;
        };
        let Some(estate_id) = estate_id.or(req.estate_id) else {
            // scope=all: resolve per gateway
            let Some(eid) = lookup_house_estate(&state, house_id).await? else {
                continue;
            };
            let topic = domain::gateway_ota_topic(eid, house_id, gw_id);
            let _ = publish(
                &state,
                &topic,
                ota_payload(
                    &base_url, &version, &target, &file_path, &sha256, &signature, mandatory,
                ),
                false,
            )
            .await;
            continue;
        };
        let topic = domain::gateway_ota_topic(estate_id, house_id, gw_id);
        publish(
            &state,
            &topic,
            ota_payload(
                &base_url, &version, &target, &file_path, &sha256, &signature, mandatory,
            ),
            false,
        )
        .await?;
    }

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"job_id": job_id, "scope": req.scope, "targets": target_rows})),
    ))
}

fn ota_payload(
    base_url: &str,
    version: &str,
    target: &str,
    file_path: &str,
    sha256: &str,
    signature: &str,
    mandatory: bool,
) -> serde_json::Value {
    serde_json::json!({
        "version": version,
        "target": target,
        "url": format!("{}/api/v1/ota/files/{}", base_url.trim_end_matches('/'), file_path),
        "sha256": sha256,
        "signature": signature,
        "mandatory": mandatory
    })
}

async fn get_ota_job(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(job_id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let mut tx = bypass_tx(&state.pool).await?;
    let job = sqlx::query("SELECT * FROM ota_jobs WHERE id=$1")
        .bind(job_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("ota job not found"))?;
    let job_estate: Option<Uuid> = job.try_get("estate_id").ok().flatten();
    tx.commit().await?;
    if !is_super_admin(&state, user.user_id).await? {
        match job_estate {
            Some(eid)
                if estate_membership(&state, user.user_id, eid)
                    .await?
                    .is_some() => {}
            _ => return Err(ApiError::forbidden("no access to this ota job")),
        }
    }
    let mut tx = bypass_tx(&state.pool).await?;
    let targets = sqlx::query("SELECT * FROM ota_targets WHERE job_id=$1 ORDER BY created_at")
        .bind(job_id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({"job": row_to_json(&job), "targets": rows_to_json(targets)}),
    ))
}

async fn download_firmware_file(
    State(state): State<AppState>,
    user: AuthedUser,
    Path(filename): Path<String>,
) -> ApiResult<Response> {
    // F1: admin JWT required. Production gateways will use short-lived signed URLs (ledger gap).
    require_admin(&state, user.user_id).await?;
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err(ApiError::bad_request("invalid filename"));
    }
    let path = state.ota_dir.join(&filename);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response())
}

// ---------- websocket ----------

#[derive(Deserialize)]
pub struct WsQuery {
    pub token: String,
}

async fn ws_handler(
    State(state): State<AppState>,
    Query(q): Query<WsQuery>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> ApiResult<Response> {
    let claims = domain::decode_jwt(&q.token, &state.jwt_secret)
        .map_err(|_| ApiError::unauthorized("invalid token"))?;
    let user_id: Uuid = claims
        .sub
        .parse()
        .map_err(|_| ApiError::unauthorized("invalid token subject"))?;
    // Tenant filter: only events from estates the user belongs to (all for super_admin).
    let super_admin = is_super_admin(&state, user_id).await.unwrap_or(false);
    let allowed: std::collections::HashSet<Uuid> = if super_admin {
        std::collections::HashSet::new()
    } else {
        let mut tx = bypass_tx(&state.pool).await?;
        let rows = sqlx::query(
            "SELECT DISTINCT estate_id FROM memberships WHERE user_id=$1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.iter().map(|r| r.get::<Uuid, _>("estate_id")).collect()
    };
    let mut rx = state.events.subscribe();
    Ok(ws.on_upgrade(move |mut socket| async move {
        use axum::extract::ws::Message;
        while let Ok(event) = rx.recv().await {
            if !super_admin {
                let eid = event["estate_id"]
                    .as_str()
                    .and_then(|s| s.parse::<Uuid>().ok());
                if !eid.map(|e| allowed.contains(&e)).unwrap_or(false) {
                    continue;
                }
            }
            if socket
                .send(Message::Text(event.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    }))
}
