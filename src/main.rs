mod api;
mod auth;
mod cli;
mod mcp;
mod protocol;
mod secret;
mod store;
mod transfer;
use anyhow::{Context, Result, bail, ensure};
use auth::Actor;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use store::*;
use tokio::sync::Mutex;
use url::Url;

fn uid() -> String {
    format!("{:032x}", rand::random::<u128>())
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn timestamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn yes(v: &Value, k: &str) -> bool {
    v[k] == true
}
fn slug(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !name.starts_with('.')
}
fn safe(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|c| !matches!(c, "" | "." | ".."))
}
fn local(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}
fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .tls_certs_only(
            webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|d| reqwest::Certificate::from_der(d).ok()),
        )
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}
#[derive(Clone)]
struct App {
    cfg: Arc<Config>,
    db: Arc<Mutex<Store>>,
    flows: Arc<Mutex<HashMap<String, Value>>>,
}
fn error(e: anyhow::Error) -> Response {
    let msg = e.to_string();
    let (status, detail) = match msg.as_str() {
        "Unauthorized" => (StatusCode::UNAUTHORIZED, msg),
        "Forbidden" => (StatusCode::FORBIDDEN, msg),
        "Not found" => (StatusCode::NOT_FOUND, msg),
        _ if e.chain().count() > 1 => {
            eprintln!("Request failed: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "Operation failed".into())
        }
        _ => (StatusCode::BAD_REQUEST, msg),
    };
    (status, Json(json!({"error":detail}))).into_response()
}
fn response(r: Result<Value>) -> Response {
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => error(e),
    }
}
#[derive(rust_embed::RustEmbed)]
#[folder = "web/dist/"]
struct Assets;
async fn asset(uri: http::Uri) -> Response {
    let name = uri.path().trim_start_matches('/');
    let name = if name.is_empty() || !name.contains('.') { "index.html" } else { name };
    match Assets::get(name) {
        Some(file) => (
            [(header::CONTENT_TYPE, mime_guess::from_path(name).first_or_octet_stream().to_string())],
            file.data.into_owned(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn headers(mut r: Response) -> Response {
    const CSP: &str = concat!(
        "default-src 'self'; style-src 'self' 'unsafe-inline'; ",
        "img-src 'self' blob: data:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'"
    );
    for (key, value) in [
        ("cache-control", "private, no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", CSP),
    ] {
        r.headers_mut().insert(key, value.parse().unwrap());
    }
    r
}
async fn serve(cfg: Config) -> Result<()> {
    let url = Url::parse(&cfg.public_url)?;
    ensure!(
        (url.scheme() == "https" || local(&url)) && url.origin().ascii_serialization() == cfg.public_url,
        "Set public_url to an HTTPS origin"
    );
    ensure!(!cfg.oidc_issuer.is_empty(), "Set oidc_issuer");
    let db = Store::load(&cfg).await?;
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    let app = App { cfg: Arc::new(cfg), db: Arc::new(Mutex::new(db)), flows: Default::default() };
    let routes = Router::new()
        .merge(auth::routes())
        .merge(mcp::routes())
        .merge(transfer::routes())
        .route("/health", get(|| async { "ok" }))
        .route("/api/{action}", post(api::handle))
        .fallback(get(asset))
        .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024))
        .layer(axum::middleware::map_response(headers))
        .with_state(app);
    eprintln!("Listening on {}", listener.local_addr()?);
    axum::serve(listener, routes).await?;
    Ok(())
}
#[tokio::main]
async fn main() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    if let Err(e) = cli::run().await {
        eprintln!("Error: {e:#}");
        std::process::exit(1)
    }
}
