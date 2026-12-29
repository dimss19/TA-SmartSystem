use crate::domain;
use crate::error::{ApiError, ApiResult};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    extract::FromRequestParts,
    http::{request::Parts, StatusCode},
};
use rand::rngs::OsRng;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub fn hash_password(password: &str) -> ApiResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "hash failed"))
}

pub fn verify_password(password: &str, phc: &str) -> bool {
    let parsed = match PasswordHash::new(phc) {
        Ok(p) => p,
        Err(_) => return false,
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// Authenticated user from `Authorization: Bearer <jwt>`.
#[derive(Debug, Clone)]
pub struct AuthedUser {
    pub user_id: uuid::Uuid,
}

impl<S> FromRequestParts<S> for AuthedUser
where
    S: Clone + Send + Sync,
    crate::state::AppState: From<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app_state = crate::state::AppState::from(state.clone());
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| ApiError::unauthorized("missing Authorization header"))?;
        let token = header
            .strip_prefix("Bearer ")
            .ok_or_else(|| ApiError::unauthorized("expected Bearer token"))?;
        let claims = domain::decode_jwt(token, &app_state.jwt_secret)
            .map_err(|_| ApiError::unauthorized("invalid or expired token"))?;
        let user_id = claims
            .sub
            .parse()
            .map_err(|_| ApiError::unauthorized("invalid token subject"))?;
        Ok(Self { user_id })
    }
}

/// Fixed-window per-IP limiter for auth endpoints (10 req/min per IP).
pub struct RateLimiter {
    hits: Mutex<HashMap<String, (Instant, u32)>>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self {
            hits: Mutex::new(HashMap::new()),
        }
    }
}

impl RateLimiter {
    pub fn check(&self, ip: &str) -> bool {
        let now = Instant::now();
        let mut map = self.hits.lock().unwrap();
        let entry = map.entry(ip.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) > Duration::from_secs(60) {
            *entry = (now, 0);
        }
        entry.1 += 1;
        entry.1 <= 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2_roundtrip() {
        let h = hash_password("correct horse battery staple").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery staple", &h));
        assert!(!verify_password("wrong password", &h));
    }

    #[test]
    fn rate_limiter_blocks_after_limit() {
        let rl = RateLimiter::default();
        for _ in 0..10 {
            assert!(rl.check("1.2.3.4"));
        }
        assert!(!rl.check("1.2.3.4"));
        assert!(rl.check("5.6.7.8"));
    }
}
