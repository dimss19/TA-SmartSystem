# AGENTS.md — TA Smart System

SaaS multi-tenant smart home untuk pengelola perumahan. Detail produk, stack, alur data, dan fase: `memory.json`.

## Start every session

1. Read `memory.json` first. Its facts replace re-reading the PRD, schema, and techstack.
2. Open `schema.json` only for DB/API work. Open the PRD section named by the active phase only.
3. Code wins over `memory.json` on conflict: fix `memory.json` before finishing the task.

## Memory rule (data flow)

- Every change to data flow updates `memory.json` in the same change: MQTT topic/payload, BLE payload, REST/WSS route, table/field/enum, env var, cross-component contract. No `memory.json` update = task not done.
- `memory.json` keeps only useful facts: architecture, data flow, schema summary, security decisions, phase progress, open gaps. Prune stale entries. Never store secrets or paste full PRD text.
- `schema.json` stays the source of truth for DB shape; `memory.json` summarizes it, never replaces it.

## GitHub ban

- Never commit or push: `memory.json`, `PRD_*.md`, `PROGRESS.md`, `.scratch/`, `.env*` (except `.env.example`), keys, certificates, tokens.
- Before any commit run `git status --short`; banned files must not appear. They are listed in `.gitignore`; never force-add them.

## Working tree

```text
mobile/             Android app (Kotlin/Compose)
simulator/          Python MQTT tests (python simulator.py)
web/                Laravel Rust dashboard, API, MQTT worker, OTA
firmware/gateway/   ESP32-S3 gateway (ESP-IDF, NimBLE)
firmware/node/      ESP32-C3 nodes (ESP-IDF, NimBLE, RMT IR)
infra/              Docker Compose: Mosquitto, PostgreSQL+TimescaleDB, Caddy
docs/adr/           Architecture decision records
docs/agents/        Agent-skill configuration (below)
```

- One component per folder. No cross-folder imports; components talk only through REST/WSS/MQTT/BLE contracts.
- Root holds only: `AGENTS.md`, `memory.json`, `schema.json`, `techstack.md`, `.gitignore`, and `GLOSSARY.md` once domain modeling creates it.

## Hard rules

- No emoticons anywhere: code, UI, docs, commits, logs.
- No duplication: one source of truth per fact. Reuse existing helpers and types before writing new ones; never copy a feature or dataset into a second place.
- Names in code, tables, fields: English. IDs: UUID. Times: UTC. REST under `/api/v1`, errors as `{"code","message"}`.
- One phase per task (phases in `memory.json`). Done = build passes and acceptance tests pass. Report at most 5 lines, diff only.
- No stack or feature change without owner approval. If ambiguous, ask once.

## Security baseline (non-negotiable)

- Passwords: Argon2id via the Rust `argon2` crate. Store the PHC string in `users.password_hash`; tune parameters to roughly 250-500 ms on the target VPS; rehash on login when parameters increase. Plaintext passwords are never stored or logged.
- Tokens and one-time codes (refresh, password reset, invite, gateway claim): store only the hash (`token_hash`, `claim_code_hash`), compare in constant time, enforce expiry and revocation. JWT: short-lived access token, rotating revocable refresh token.
- Tenancy: scope every query by `estate_id`/`house_id`, enforce Postgres RLS, and mirror the same scope in MQTT ACLs. Cross-tenant access is a security bug; cover it with an automated test.
- MQTT: TLS on 8883, unique credential per gateway, retained only on state/status topics, `cmd` never retained, `ttl_s` enforced, dedupe by `request_id`.
- Validate input at every REST/MQTT/BLE boundary. Rate-limit auth endpoints. Secrets only via environment variables; commit `.env.example`, never `.env`.
- OTA: verify SHA-256 and signature before flashing; dual-partition rollback must stay intact. Gate safety rules (photocell, limit switch, relay dead at boot, ignore pulse while moving) override convenience.

## Docs and checks

- Use Context7 for library APIs (axum, sqlx, rumqttc, Leptos, ESP-IDF, argon2) before writing code against them. Pin versions in lockfiles and image tags; never use `latest`.
- Rust: `cargo fmt --check && cargo clippy -- -D warnings && cargo test`
- Android: `./gradlew lint test assembleDebug`
- Firmware: `idf.py build`
- Infra: `docker compose config && docker compose up -d`

## Agent skills

Use relevant skills for the task (brainstorming before new features, systematic-debugging for bugs, TDD for features). Matt Pocock skill configuration:

### Issue tracker

Local markdown in `.scratch/<feature>/` (git-ignored). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at root + `docs/adr/`. See `docs/agents/domain.md`.
