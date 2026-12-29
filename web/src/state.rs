use rumqttc::AsyncClient;
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Transaction with RLS estate context set (app.estate_id).
pub async fn scoped_tx(
    pool: &PgPool,
    estate_id: uuid::Uuid,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('app.estate_id', $1, true)")
        .bind(estate_id.to_string())
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Transaction bypassing RLS tenant policies (auth/directory lookups only).
pub async fn bypass_tx(
    pool: &PgPool,
) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('app.bypass', 'true', true)")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub jwt_secret: String,
    pub mqtt: Option<AsyncClient>,
    pub events: broadcast::Sender<serde_json::Value>,
    pub ota_dir: std::path::PathBuf,
    pub rate_limiter: Arc<crate::auth::RateLimiter>,
}
