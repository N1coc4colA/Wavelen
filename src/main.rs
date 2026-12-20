mod download;

use axum::{
    extract::Json,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::signal;
use tower_http::{
    cors::{Any, CorsLayer},
    services::ServeDir,
};
use anyhow::Context;

#[derive(Clone)]
struct AppState {
    robots_txt: Arc<String>,
    security_txt: Arc<String>,
}

#[derive(Deserialize)]
struct ImportRequest {
    url: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

async fn load_text_file(path: &str) -> anyhow::Result<Arc<String>> {
    let content = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read {path}"))?;
    Ok(Arc::new(content))
}

async fn import_youtube(Json(req): Json<ImportRequest>) -> Response {
    if req.url.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "YouTube URL required").into_response();
    }

    let url = req.url.clone();
    let username = req.username.clone();
    let password = req.password.clone();

    // yt-dlp is a blocking subprocess; run it on the blocking pool.
    let result = tokio::task::spawn_blocking(move || {
        download::download_youtube_audio(&url, username.as_deref(), password.as_deref())
    })
    .await;

    let outcome = match result {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            eprintln!("download error: {e:#}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to download or convert video")
                .into_response();
        }
        Err(e) => {
            eprintln!("join error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response();
        }
    };

    // Read file bytes (file is small enough; if you expect huge files,
    // swap to a streaming body reading from the file).
    let bytes = match tokio::fs::read(&outcome.file_path).await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to read output").into_response();
        }
    };

    // Schedule cleanup (fire and forget).
    let path = outcome.file_path.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        let _ = tokio::fs::remove_file(&path).await;
    });

    let safe_title = percent_encoding::utf8_percent_encode(
        &outcome.title,
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "attachment; filename=\"{safe_title}.mp3\""
        ))
        .unwrap(),
    );
    if let Ok(v) = HeaderValue::from_str(&outcome.title) {
        headers.insert("x-track-title", v);
    }
    if let Ok(v) = HeaderValue::from_str(&outcome.artist) {
        headers.insert("x-track-artist", v);
    }

    (headers, bytes).into_response()
}

async fn robots(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        state.robots_txt.as_ref().clone(),
    )
        .into_response()
}

async fn security(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        state.security_txt.as_ref().clone(),
    )
        .into_response()
}

async fn health() -> &'static str {
    "ok"
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c().await.expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "static".to_string());
    let robots_path = std::env::var("ROBOTS_PATH").unwrap_or_else(|_| "robots.txt".to_string());
    let security_path =
        std::env::var("SECURITY_PATH").unwrap_or_else(|_| "security.txt".to_string());

    let state = AppState {
        robots_txt: load_text_file(&robots_path).await?,
        security_txt: load_text_file(&security_path).await?,
    };
    println!("Loaded {robots_path} and {security_path}");

    let app = Router::new()
        .route("/api/import-youtube", post(import_youtube))
        .route("/api/health", get(health))
        .route("/robots.txt", get(robots))
        .route("/security.txt", get(security))
        .route("/.well-known/security.txt", get(security))
        .route("/.well-known/robots.txt", get(robots))
        .fallback_service(ServeDir::new(static_dir))
        .layer(cors)
        .with_state(state);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5000);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!("Listening on {addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

