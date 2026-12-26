-- Seed tenant with fixed UUIDs matching infra/mosquitto/acl and tools/simulator.
-- Idempotent. Run after migrations: psql -f infra/scripts/seed.sql
INSERT INTO estates(id, name, plan_id, status)
SELECT '11111111-1111-1111-1111-111111111111', 'Perumahan Simulasi',
       (SELECT id FROM plans WHERE name = 'starter'), 'active'
WHERE NOT EXISTS (SELECT 1 FROM estates WHERE id = '11111111-1111-1111-1111-111111111111');

INSERT INTO houses(id, estate_id, label)
VALUES ('22222222-2222-2222-2222-222222222222', '11111111-1111-1111-1111-111111111111', 'SIM-A1')
ON CONFLICT (id) DO NOTHING;

INSERT INTO gateways(id, house_id, hw_id, claim_code_hash, claimed_at, mqtt_username, fw_version, online)
VALUES ('33333333-3333-3333-3333-333333333333', '22222222-2222-2222-2222-222222222222',
        'SIM-HW-1', 'seeded-no-claim', now(), 'gw-sim-1', '0.0.0-sim', true)
ON CONFLICT (id) DO NOTHING;

INSERT INTO devices(id, gateway_id, house_id, type, name, ble_mac, channel, node_key_enc, state, state_assumed)
VALUES
  ('44444444-4444-4444-4444-444444444444', '33333333-3333-3333-3333-333333333333', '22222222-2222-2222-2222-222222222222', 'light', 'Lampu Ruang', 'AA:BB:CC:00:00:01', 0, '\x', '{"power":false}'::jsonb, false),
  ('55555555-5555-5555-5555-555555555555', '33333333-3333-3333-3333-333333333333', '22222222-2222-2222-2222-222222222222', 'gate', 'Gerbang', 'AA:BB:CC:00:00:02', 1, '\x', '{"position":"closed","moving":false}'::jsonb, false),
  ('66666666-6666-6666-6666-666666666666', '33333333-3333-3333-3333-333333333333', '22222222-2222-2222-2222-222222222222', 'ac', 'AC', 'AA:BB:CC:00:00:03', 2, '\x', '{"power":false}'::jsonb, true),
  ('77777777-7777-7777-7777-777777777777', '33333333-3333-3333-3333-333333333333', '22222222-2222-2222-2222-222222222222', 'tv', 'TV', 'AA:BB:CC:00:00:04', 3, '\x', '{"power":false}'::jsonb, true)
ON CONFLICT (id) DO NOTHING;
