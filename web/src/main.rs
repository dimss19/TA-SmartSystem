use smart_home_backend::{mqtt_worker, routes, state::AppState};
use std::sync::Arc;
use tokio::sync::broadcast;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL required");
    let jwt_secret = std::env::var("JWT_SECRET").expect("JWT_SECRET required");
    if jwt_secret.len() < 16 {
        eprintln!("warning: JWT_SECRET shorter than 16 chars");
    }
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    eprintln!("migrations applied");

    let (events, _) = broadcast::channel(256);
    let mqtt_client = match (
        std::env::var("MQTT_HOST"),
        std::env::var("MQTT_USER"),
        std::env::var("MQTT_PASS"),
    ) {
        (Ok(host), Ok(user), Ok(pass)) => {
            let port: u16 = std::env::var("MQTT_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(1883);
            let (client, eventloop) = mqtt_worker::build_client(&host, port, &user, &pass);
            mqtt_worker::spawn_worker(pool.clone(), client.clone(), eventloop, events.clone())
                .await;
            eprintln!("mqtt worker started ({host}:{port})");
            Some(client)
        }
        _ => {
            eprintln!("MQTT_HOST/MQTT_USER/MQTT_PASS not set; mqtt disabled");
            None
        }
    };

    let state = AppState {
        pool,
        jwt_secret,
        mqtt: mqtt_client,
        events,
        ota_dir: std::env::var("OTA_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| "/data/ota".into()),
        rate_limiter: Arc::new(smart_home_backend::auth::RateLimiter::default()),
    };

    let bind = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    eprintln!("listening on {bind}");
    axum::serve(
        listener,
        routes::build_router(state)
            .await?
            .into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}
