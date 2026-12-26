# Tech Stack
Pendamping PRD_SmartHome_Agent_ID.md. Skema data: `schema.json`.
Satu pilihan per bagian; jangan diganti tanpa izin.

## Komponen
| Folder | Komponen | Stack |
|---|---|---|
| `android/` | App penghuni | Kotlin, Jetpack Compose, Coroutines, Retrofit, HiveMQ MQTT Client, Android BLE API, FCM |
| `web/` | Dashboard | Rust Leptos, TailwindCSS |
| `backend/` | API, worker MQTT, OTA | Rust: axum, tokio, rumqttc, sqlx, serde |
| `firmware/gateway/` | Jembatan BLE ↔ Wi-Fi | ESP32-S3, ESP-IDF (C), FreeRTOS, NimBLE, esp-mqtt, wifi_provisioning |
| `firmware/node/` | AC, TV, lampu, gerbang | ESP32-C3, ESP-IDF (C), NimBLE, RMT (IR); 1 basis kode, varian via Kconfig |
| `infra/` | Server | Docker Compose, Mosquitto (dynamic security), PostgreSQL + TimescaleDB, reverse proxy HTTPS (Caddy) |

## Versi
Saat F1, pakai versi stabil terbaru yang saling kompatibel (cek dokumentasi resmi), kunci di lockfile/image tag, catat di `PROGRESS.md`. Jangan pakai tag `latest`.

## Konvensi
- Kode, nama tabel, dan field: English. ID: UUID. Waktu: UTC.
- REST: `/api/v1`, JSON, error `{"code","message"}`.
- Port publik: 443 (HTTPS/WSS), 8883 (MQTT TLS). DB tidak dibuka ke publik.
- Konfigurasi lewat env; sediakan `.env.example`.
- Migrasi DB: `sqlx migrate`, diturunkan dari `schema.json`.

## Perintah cek
- Rust: `cargo fmt --check && cargo clippy -- -D warnings && cargo test`
- Android: `./gradlew lint test assembleDebug`
- Firmware: `idf.py build`
- Infra: `docker compose config && docker compose up -d`
