-- Derived from schema.json. Conventions: uuid pk + created_at, UTC.
-- Tenant tables are RLS-scoped (FORCE). Backend sets app.estate_id per transaction;
-- auth/directory lookups set app.bypass='true' (backend is the trusted service role).

CREATE TABLE plans (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    name text NOT NULL UNIQUE,
    max_houses int NOT NULL,
    max_devices int NOT NULL,
    price numeric NOT NULL DEFAULT 0
);

CREATE TABLE estates (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    name text NOT NULL,
    plan_id uuid NOT NULL REFERENCES plans(id),
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','suspended'))
);

CREATE TABLE invoices (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    estate_id uuid NOT NULL REFERENCES estates(id),
    period date NOT NULL,
    amount numeric NOT NULL,
    status text NOT NULL DEFAULT 'unpaid' CHECK (status IN ('unpaid','paid')),
    paid_at timestamptz
);

CREATE TABLE houses (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    estate_id uuid NOT NULL REFERENCES estates(id),
    label text NOT NULL
);

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    email text NOT NULL UNIQUE,
    name text NOT NULL,
    password_hash text NOT NULL,
    is_super_admin bool NOT NULL DEFAULT false,
    disabled_at timestamptz
);

CREATE TABLE memberships (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    user_id uuid NOT NULL REFERENCES users(id),
    estate_id uuid NOT NULL REFERENCES estates(id),
    house_id uuid REFERENCES houses(id),
    role text NOT NULL CHECK (role IN ('estate_admin','homeowner','family')),
    revoked_at timestamptz
);
CREATE UNIQUE INDEX memberships_user_estate_house ON memberships(user_id, estate_id, house_id) WHERE revoked_at IS NULL;

CREATE TABLE invites (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    estate_id uuid NOT NULL REFERENCES estates(id),
    house_id uuid REFERENCES houses(id),
    email text NOT NULL,
    role text NOT NULL CHECK (role IN ('estate_admin','homeowner','family')),
    token_hash text NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    used_at timestamptz
);

CREATE TABLE auth_tokens (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    user_id uuid NOT NULL REFERENCES users(id),
    type text NOT NULL CHECK (type IN ('refresh','password_reset')),
    token_hash text NOT NULL UNIQUE,
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz
);

CREATE TABLE push_tokens (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    user_id uuid NOT NULL REFERENCES users(id),
    fcm_token text NOT NULL UNIQUE
);

CREATE TABLE gateways (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    house_id uuid REFERENCES houses(id),
    hw_id text NOT NULL UNIQUE,
    claim_code_hash text NOT NULL,
    claimed_at timestamptz,
    mqtt_username text NOT NULL UNIQUE,
    fw_version text,
    online bool NOT NULL DEFAULT false,
    last_seen_at timestamptz
);

CREATE TABLE ir_profiles (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    type text NOT NULL CHECK (type IN ('ac','tv')),
    brand text NOT NULL,
    codes jsonb NOT NULL DEFAULT '{}'::jsonb
);

CREATE TABLE devices (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    gateway_id uuid NOT NULL REFERENCES gateways(id),
    house_id uuid NOT NULL REFERENCES houses(id),
    type text NOT NULL CHECK (type IN ('ac','tv','light','gate')),
    name text NOT NULL,
    ble_mac text NOT NULL,
    channel int NOT NULL DEFAULT 0,
    node_key_enc bytea NOT NULL DEFAULT '\x'::bytea,
    fw_version text,
    state jsonb NOT NULL DEFAULT '{}'::jsonb,
    state_assumed bool NOT NULL DEFAULT false,
    ir_profile_id uuid REFERENCES ir_profiles(id),
    has_power_sensor bool NOT NULL DEFAULT false
);

CREATE TABLE schedules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    device_id uuid NOT NULL REFERENCES devices(id),
    cron text NOT NULL,
    timezone text NOT NULL,
    action jsonb NOT NULL,
    enabled bool NOT NULL DEFAULT true,
    synced_at timestamptz
);

CREATE TABLE commands (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    request_id text NOT NULL UNIQUE,
    device_id uuid NOT NULL REFERENCES devices(id),
    issued_by uuid REFERENCES users(id),
    source text NOT NULL CHECK (source IN ('app','web','schedule','local_ble')),
    payload jsonb NOT NULL,
    ttl_s int NOT NULL,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','ok','error','expired','timeout')),
    reason text,
    acked_at timestamptz
);

CREATE TABLE consents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    house_id uuid NOT NULL REFERENCES houses(id),
    granted_by uuid NOT NULL REFERENCES users(id),
    scope text NOT NULL CHECK (scope IN ('admin_gate_control')),
    revoked_at timestamptz
);

CREATE TABLE audit_logs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    estate_id uuid NOT NULL REFERENCES estates(id),
    house_id uuid REFERENCES houses(id),
    user_id uuid REFERENCES users(id),
    device_id uuid REFERENCES devices(id),
    action text NOT NULL,
    detail jsonb NOT NULL DEFAULT '{}'::jsonb
);

CREATE TABLE notifications (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    user_id uuid NOT NULL REFERENCES users(id),
    type text NOT NULL CHECK (type IN ('device_offline','gate_open','ota_result','device_status')),
    body jsonb NOT NULL DEFAULT '{}'::jsonb,
    read_at timestamptz
);

CREATE TABLE firmware (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    target text NOT NULL CHECK (target IN ('gateway','node_ac','node_tv','node_light','node_gate')),
    version text NOT NULL,
    file_path text NOT NULL,
    sha256 text NOT NULL,
    signature text NOT NULL DEFAULT '',
    mandatory bool NOT NULL DEFAULT false,
    uploaded_by uuid NOT NULL REFERENCES users(id),
    UNIQUE (target, version)
);

CREATE TABLE ota_jobs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    firmware_id uuid NOT NULL REFERENCES firmware(id),
    scope text NOT NULL CHECK (scope IN ('house','cluster','all')),
    estate_id uuid REFERENCES estates(id),
    house_id uuid REFERENCES houses(id),
    created_by uuid NOT NULL REFERENCES users(id)
);

CREATE TABLE ota_targets (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    created_at timestamptz NOT NULL DEFAULT now(),
    job_id uuid NOT NULL REFERENCES ota_jobs(id),
    gateway_id uuid NOT NULL REFERENCES gateways(id),
    device_id uuid REFERENCES devices(id),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','downloading','flashing','success','rollback','failed')),
    error text,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE telemetry (
    time timestamptz NOT NULL,
    estate_id uuid NOT NULL REFERENCES estates(id),
    house_id uuid NOT NULL REFERENCES houses(id),
    device_id uuid NOT NULL REFERENCES devices(id),
    metric text NOT NULL,
    value double precision,
    data jsonb
);

INSERT INTO plans (name, max_houses, max_devices, price) VALUES ('starter', 100, 1000, 0)
ON CONFLICT (name) DO NOTHING;

-- RLS helpers
CREATE OR REPLACE FUNCTION app_current_estate() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT NULLIF(current_setting('app.estate_id', true), '')::uuid $$;

CREATE OR REPLACE FUNCTION app_is_super() RETURNS bool LANGUAGE sql STABLE AS
$$ SELECT current_setting('app.super_admin', true) = 'true' OR current_setting('app.bypass', true) = 'true' $$;

CREATE OR REPLACE FUNCTION app_house_estate(hid uuid) RETURNS uuid LANGUAGE sql STABLE SECURITY DEFINER AS
$$ SELECT estate_id FROM houses WHERE id = hid $$;

ALTER TABLE estates ENABLE ROW LEVEL SECURITY; ALTER TABLE estates FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON estates USING (id = app_current_estate() OR app_is_super()) WITH CHECK (id = app_current_estate() OR app_is_super());

ALTER TABLE invoices ENABLE ROW LEVEL SECURITY; ALTER TABLE invoices FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON invoices USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE houses ENABLE ROW LEVEL SECURITY; ALTER TABLE houses FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON houses USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE memberships ENABLE ROW LEVEL SECURITY; ALTER TABLE memberships FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON memberships USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE invites ENABLE ROW LEVEL SECURITY; ALTER TABLE invites FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON invites USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE gateways ENABLE ROW LEVEL SECURITY; ALTER TABLE gateways FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON gateways USING (app_house_estate(house_id) = app_current_estate() OR (house_id IS NULL AND app_is_super()) OR app_is_super())
    WITH CHECK (app_house_estate(house_id) = app_current_estate() OR app_is_super());

ALTER TABLE devices ENABLE ROW LEVEL SECURITY; ALTER TABLE devices FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON devices USING (app_house_estate(house_id) = app_current_estate() OR app_is_super()) WITH CHECK (app_house_estate(house_id) = app_current_estate() OR app_is_super());

ALTER TABLE schedules ENABLE ROW LEVEL SECURITY; ALTER TABLE schedules FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON schedules USING (app_is_super() OR app_house_estate((SELECT house_id FROM devices WHERE id = device_id)) = app_current_estate())
    WITH CHECK (app_is_super() OR app_house_estate((SELECT house_id FROM devices WHERE id = device_id)) = app_current_estate());

ALTER TABLE commands ENABLE ROW LEVEL SECURITY; ALTER TABLE commands FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON commands USING (app_is_super() OR app_house_estate((SELECT house_id FROM devices WHERE id = device_id)) = app_current_estate())
    WITH CHECK (app_is_super() OR app_house_estate((SELECT house_id FROM devices WHERE id = device_id)) = app_current_estate());

ALTER TABLE consents ENABLE ROW LEVEL SECURITY; ALTER TABLE consents FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON consents USING (app_house_estate(house_id) = app_current_estate() OR app_is_super()) WITH CHECK (app_house_estate(house_id) = app_current_estate() OR app_is_super());

ALTER TABLE audit_logs ENABLE ROW LEVEL SECURITY; ALTER TABLE audit_logs FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON audit_logs USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE notifications ENABLE ROW LEVEL SECURITY; ALTER TABLE notifications FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON notifications USING (user_id = NULLIF(current_setting('app.user_id', true), '')::uuid OR app_is_super())
    WITH CHECK (user_id = NULLIF(current_setting('app.user_id', true), '')::uuid OR app_is_super());

ALTER TABLE ota_jobs ENABLE ROW LEVEL SECURITY; ALTER TABLE ota_jobs FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON ota_jobs USING (estate_id = app_current_estate() OR (estate_id IS NULL AND app_is_super()) OR app_is_super())
    WITH CHECK (estate_id = app_current_estate() OR app_is_super());

ALTER TABLE ota_targets ENABLE ROW LEVEL SECURITY; ALTER TABLE ota_targets FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON ota_targets USING (app_is_super() OR app_house_estate((SELECT house_id FROM gateways WHERE id = gateway_id)) = app_current_estate())
    WITH CHECK (app_is_super() OR app_house_estate((SELECT house_id FROM gateways WHERE id = gateway_id)) = app_current_estate());

ALTER TABLE telemetry ENABLE ROW LEVEL SECURITY; ALTER TABLE telemetry FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant ON telemetry USING (estate_id = app_current_estate() OR app_is_super()) WITH CHECK (estate_id = app_current_estate() OR app_is_super());

CREATE INDEX telemetry_time_idx ON telemetry (time DESC);
CREATE INDEX devices_house_idx ON devices (house_id);
CREATE INDEX commands_device_idx ON commands (device_id);
CREATE INDEX audit_estate_idx ON audit_logs (estate_id, created_at DESC);

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'timescaledb') THEN
        PERFORM create_hypertable('telemetry', 'time', if_not_exists => true);
        PERFORM add_retention_policy('telemetry', INTERVAL '90 days', if_not_exists => true);
    END IF;
END $$;
