use chrono::{DateTime, Utc};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub fn house_base(estate_id: uuid::Uuid, house_id: uuid::Uuid) -> String {
    format!("estate/{estate_id}/house/{house_id}")
}

pub fn cmd_topic(
    estate_id: uuid::Uuid,
    house_id: uuid::Uuid,
    dev_type: &str,
    dev_id: uuid::Uuid,
) -> String {
    format!(
        "{}/{dev_type}/{dev_id}/cmd",
        house_base(estate_id, house_id)
    )
}

pub fn gateway_ota_topic(estate_id: uuid::Uuid, house_id: uuid::Uuid, gw_id: uuid::Uuid) -> String {
    format!("{}/gateway/{gw_id}/ota", house_base(estate_id, house_id))
}

pub fn device_ota_topic(
    estate_id: uuid::Uuid,
    house_id: uuid::Uuid,
    dev_type: &str,
    dev_id: uuid::Uuid,
) -> String {
    format!(
        "{}/{dev_type}/{dev_id}/ota",
        house_base(estate_id, house_id)
    )
}

/// PRD §4: gate commands live 5s, everything else 30s unless caller asks otherwise (clamped 1..=300).
pub fn ttl_for(dev_type: &str, requested: Option<i32>) -> i32 {
    let default = if dev_type == "gate" { 5 } else { 30 };
    requested.unwrap_or(default).clamp(1, 300)
}

pub fn hash_token(raw: &str) -> String {
    let mut h = Sha256::new();
    h.update(raw.as_bytes());
    hex::encode(h.finalize())
}

pub fn gen_hex_token(bytes: usize) -> String {
    let v: Vec<u8> = rand::thread_rng()
        .sample_iter::<u8, _>(rand::distributions::Standard)
        .take(bytes)
        .collect();
    hex::encode(v)
}

pub fn gen_claim_code() -> String {
    // 8 chars, unambiguous alphabet (no 0/O/1/I).
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    (0..8)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub exp: usize,
    pub iat: usize,
}

pub fn encode_jwt(
    user_id: uuid::Uuid,
    secret: &str,
    ttl_secs: i64,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = Utc::now();
    let claims = Claims {
        sub: user_id.to_string(),
        iat: now.timestamp() as usize,
        exp: (now + chrono::Duration::seconds(ttl_secs)).timestamp() as usize,
    };
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
    )
}

pub fn decode_jwt(token: &str, secret: &str) -> Result<Claims, jsonwebtoken::errors::Error> {
    let data = jsonwebtoken::decode::<Claims>(
        token,
        &jsonwebtoken::DecodingKey::from_secret(secret.as_bytes()),
        &jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256),
    )?;
    Ok(data.claims)
}

pub fn is_expired_command(issued_at: DateTime<Utc>, ttl_s: i32, now: DateTime<Utc>) -> bool {
    now > issued_at + chrono::Duration::seconds(ttl_s as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_defaults_per_prd() {
        assert_eq!(ttl_for("gate", None), 5);
        assert_eq!(ttl_for("ac", None), 30);
        assert_eq!(ttl_for("gate", Some(9999)), 300);
        assert_eq!(ttl_for("ac", Some(0)), 1);
    }

    #[test]
    fn topics_match_prd_layout() {
        let e = uuid::Uuid::nil();
        let h = uuid::Uuid::nil();
        let d = uuid::Uuid::nil();
        assert_eq!(
            cmd_topic(e, h, "gate", d),
            format!("estate/{e}/house/{h}/gate/{d}/cmd")
        );
        assert_eq!(
            gateway_ota_topic(e, h, d),
            format!("estate/{e}/house/{h}/gateway/{d}/ota")
        );
        assert_eq!(
            device_ota_topic(e, h, "ac", d),
            format!("estate/{e}/house/{h}/ac/{d}/ota")
        );
    }

    #[test]
    fn expired_gate_command_detected() {
        let t0 = Utc::now();
        assert!(is_expired_command(t0, 5, t0 + chrono::Duration::seconds(6)));
        assert!(!is_expired_command(
            t0,
            30,
            t0 + chrono::Duration::seconds(29)
        ));
    }

    #[test]
    fn jwt_roundtrip_and_tamper_rejected() {
        let id = uuid::Uuid::new_v4();
        let tok = encode_jwt(id, "test-secret-at-least", 900).unwrap();
        let claims = decode_jwt(&tok, "test-secret-at-least").unwrap();
        assert_eq!(claims.sub, id.to_string());
        assert!(decode_jwt(&tok, "wrong-secret").is_err());
    }

    #[test]
    fn token_hash_stable_and_opaque() {
        assert_eq!(hash_token("abc"), hash_token("abc"));
        assert_ne!(hash_token("abc"), hash_token("abd"));
        assert_eq!(gen_claim_code().len(), 8);
    }
}
