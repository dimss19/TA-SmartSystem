use axum::{
    body::{to_bytes, Body},
    http::{header, Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use laravel::prelude::Request;
use serde_json::{json, Value};
use tower::ServiceExt;

pub async fn dispatch(api: Router, req: Request) -> laravel::Result<Response> {
    let session = req.session()?.clone();
    let path = req.path().trim_start_matches("/dashboard/").to_owned();
    let public = matches!(path.as_str(), "auth/login" | "auth/register");
    let mut http = req.into_http();
    // Do not pass Laravel's wildcard path parameters into the typed API routes.
    let peer = http
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .cloned();
    http.extensions_mut().clear();
    if let Some(peer) = peer {
        http.extensions_mut().insert(peer);
    }
    if path == "ws"
        || path.starts_with("ota/files/")
        || (path.starts_with("auth/") && !public && path != "auth/logout")
    {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    *http.uri_mut() = format!("/api/v1/{path}")
        .parse()
        .map_err(|_| laravel::abort(400))?;
    http.headers_mut().remove(header::AUTHORIZATION);
    if !public {
        let Some(token) = session.get::<String>("access") else {
            return Ok(StatusCode::UNAUTHORIZED.into_response());
        };
        http.headers_mut().insert(
            header::AUTHORIZATION,
            format!("Bearer {token}")
                .parse()
                .map_err(|_| laravel::abort(401))?,
        );
    }
    if path == "auth/logout" && http.method() == Method::POST {
        *http.body_mut() =
            Body::from(json!({"refresh_token":session.get::<String>("refresh")}).to_string());
        http.headers_mut().remove(header::CONTENT_LENGTH);
        session.invalidate()?;
    }
    let response = api.oneshot(http).await.unwrap();
    if path == "auth/login" && response.status().is_success() {
        let bytes = to_bytes(response.into_body(), 16384)
            .await
            .map_err(|_| laravel::abort(500))?;
        let login: Value = serde_json::from_slice(&bytes).map_err(|_| laravel::abort(500))?;
        session.regenerate()?;
        session.put("access", &login["access_token"]);
        session.put("refresh", &login["refresh_token"]);
        return Ok(Json(json!({"ok":true})).into_response());
    }
    if response.status() == StatusCode::UNAUTHORIZED && !public {
        session.invalidate()?;
    }
    Ok(response)
}
