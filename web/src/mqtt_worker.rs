use crate::state::{bypass_tx, scoped_tx};
use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, QoS};
use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::broadcast;

pub fn build_client(
    host: &str,
    port: u16,
    user: &str,
    pass: &str,
) -> (AsyncClient, rumqttc::EventLoop) {
    let mut opts = MqttOptions::new("smart-home-backend", host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    opts.set_credentials(user, pass);
    AsyncClient::new(opts, 64)
}

/// Subscribes to status/state/ack topics and persists them. Spawns internally.
pub async fn spawn_worker(
    pool: PgPool,
    client: AsyncClient,
    mut eventloop: rumqttc::EventLoop,
    events: broadcast::Sender<serde_json::Value>,
) {
    let topics = [
        "estate/+/house/+/gateway/+/status",
        "estate/+/house/+/gateway/+/ota",
        "estate/+/house/+/+/+/state",
        "estate/+/house/+/+/+/ack",
    ];
    for t in topics {
        if let Err(e) = client.subscribe(t, QoS::AtLeastOnce).await {
            eprintln!("mqtt subscribe {t} failed: {e}");
        }
    }
    tokio::spawn(async move {
        // rumqttc reconnects internally; keep polling across transient errors instead of dying.
        loop {
            let notification = match eventloop.poll().await {
                Ok(n) => n,
                Err(_) => continue,
            };
            let Event::Incoming(Incoming::Publish(p)) = notification else {
                continue;
            };
            let topic = p.topic.clone();
            let payload = String::from_utf8_lossy(&p.payload).to_string();
            let segs: Vec<&str> = topic.split('/').collect();
            if segs.len() < 7 {
                continue;
            }
            let (Ok(estate_id), Ok(house_id)) =
                (segs[1].parse::<uuid::Uuid>(), segs[3].parse::<uuid::Uuid>())
            else {
                continue;
            };
            let _ = events.send(serde_json::json!({"kind":"mqtt","topic":topic,"estate_id":estate_id.to_string(),"payload":payload}));
            match segs[4] {
                "gateway" if segs.len() == 7 && segs[6] == "status" => {
                    if let Ok(gw) = segs[5].parse::<uuid::Uuid>() {
                        let online = !payload.to_lowercase().contains("offline")
                            && payload.to_lowercase().contains("online");
                        if let Ok(mut tx) = scoped_tx(&pool, estate_id).await {
                            let _ = sqlx::query(
                                "UPDATE gateways SET online=$1, last_seen_at=now() WHERE id=$2",
                            )
                            .bind(online)
                            .bind(gw)
                            .execute(&mut *tx)
                            .await;
                            let _ = tx.commit().await;
                        }
                    }
                }
                "gateway" if segs.len() == 7 && segs[6] == "ota" => {
                    if let (Ok(gw), Ok(v)) = (
                        segs[5].parse::<uuid::Uuid>(),
                        serde_json::from_str::<serde_json::Value>(&payload),
                    ) {
                        if let Some(status) = v["status"].as_str() {
                            if let Ok(mut tx) = bypass_tx(&pool).await {
                                let _ = sqlx::query(
                                    "UPDATE ota_targets SET status=$1, error=$2, updated_at=now() \
                                     WHERE gateway_id=$3 AND status IN ('pending','downloading','flashing') \
                                     AND job_id=(SELECT id FROM ota_jobs ORDER BY created_at DESC LIMIT 1)",
                                )
                                .bind(status)
                                .bind(v["error"].as_str())
                                .bind(gw)
                                .execute(&mut *tx)
                                .await;
                                let _ = tx.commit().await;
                            }
                        }
                    }
                }
                _ if segs.len() == 7 && segs[6] == "state" => {
                    if let (Ok(dev), Ok(state)) = (
                        segs[5].parse::<uuid::Uuid>(),
                        serde_json::from_str::<serde_json::Value>(&payload),
                    ) {
                        if let Ok(mut tx) = scoped_tx(&pool, estate_id).await {
                            let _ = sqlx::query(
                                "UPDATE devices SET state=$1, state_assumed = type IN ('ac','tv') WHERE id=$2",
                            )
                            .bind(&state)
                            .bind(dev)
                            .execute(&mut *tx)
                            .await;
                            if let Some(obj) = state.as_object() {
                                for (metric, val) in obj {
                                    if let Some(num) = val.as_f64() {
                                        let _ = sqlx::query(
                                            "INSERT INTO telemetry(time, estate_id, house_id, device_id, metric, value, data) \
                                             VALUES (now(), $1, $2, $3, $4, $5, NULL)",
                                        )
                                        .bind(estate_id)
                                        .bind(house_id)
                                        .bind(dev)
                                        .bind(metric)
                                        .bind(num)
                                        .execute(&mut *tx)
                                        .await;
                                    }
                                }
                            }
                            let _ = tx.commit().await;
                        }
                    }
                }
                _ if segs.len() == 7 && segs[6] == "ack" => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                        let (Some(req), Some(result)) =
                            (v["request_id"].as_str(), v["result"].as_str())
                        else {
                            continue;
                        };
                        let status = match result {
                            "ok" => "ok",
                            "error" => "error",
                            "expired" => "expired",
                            _ => continue,
                        };
                        if let Ok(mut tx) = scoped_tx(&pool, estate_id).await {
                            let _ = sqlx::query(
                                "UPDATE commands SET status=$1, reason=$2, acked_at=now() WHERE request_id=$3 AND status='pending'",
                            )
                            .bind(status)
                            .bind(v["reason"].as_str())
                            .bind(req)
                            .execute(&mut *tx)
                            .await;
                            let _ = tx.commit().await;
                        }
                    }
                }
                _ => {}
            }
        }
    });
}
