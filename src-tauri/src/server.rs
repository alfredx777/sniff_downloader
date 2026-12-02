use crate::engine;
use axum::{
    extract::{Path, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rand::{distributions::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{SystemTime, UNIX_EPOCH}};
use tauri::{AppHandle, Emitter, Manager};

pub const PORT: u16 = 17890;

#[derive(Clone, Serialize)]
pub struct PairingRequestInfo { pub id: String, pub origin: String, pub name: String, pub expires_at: u64 }

#[derive(Clone)]
struct PendingPairing { info: PairingRequestInfo, decision: PairDecision }
#[derive(Clone, PartialEq)]
enum PairDecision { Pending, Approved, Denied }

#[derive(Clone)]
pub struct PairingState { token: Arc<String>, requests: Arc<Mutex<HashMap<String, PendingPairing>>> }

impl PairingState {
    fn active(&self) -> Vec<PairingRequestInfo> {
        let now = now_ms();
        let mut requests = self.requests.lock().unwrap();
        requests.retain(|_, r| r.info.expires_at > now);
        requests.values().filter(|r| r.decision == PairDecision::Pending).map(|r| r.info.clone()).collect()
    }
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

#[derive(Clone)]
struct AppState {
    app: AppHandle,
    pairing: PairingState,
}

#[derive(Deserialize)]
struct AddReq {
    url: String,
    filename: Option<String>,
    directory: Option<String>,
    start: Option<bool>,
    max_height: Option<u32>,
    #[serde(default)]
    headers: HashMap<String, String>,
    kind: Option<String>,
}

#[tauri::command]
pub fn list_pairing_requests(p: tauri::State<'_, PairingState>) -> Vec<PairingRequestInfo> { p.active() }

#[tauri::command]
pub fn decide_pairing_request(p: tauri::State<'_, PairingState>, id: String, approve: bool) -> Result<(), String> {
    let mut requests = p.requests.lock().map_err(|_| "pairing state unavailable")?;
    let request = requests.get_mut(&id).ok_or("pairing request expired")?;
    if request.info.expires_at <= now_ms() { requests.remove(&id); return Err("pairing request expired".into()); }
    if request.decision != PairDecision::Pending { return Err("pairing request already handled".into()); }
    request.decision = if approve { PairDecision::Approved } else { PairDecision::Denied };
    Ok(())
}

fn load_token(path: &std::path::Path) -> String {
    if let Ok(t) = std::fs::read_to_string(path) {
        let t = t.trim().to_string();
        if t.len() >= 32 {
            return t;
        }
    }
    let token: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(40)
        .map(char::from)
        .collect();
    std::fs::write(path, &token).ok();
    token
}

/// Compares tokens without leaking where they differ.
fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn name_from_url(url: &reqwest::Url) -> String {
    let seg = url.path_segments().and_then(|s| s.last()).unwrap_or("");
    let name = percent_encoding::percent_decode_str(seg)
        .decode_utf8_lossy()
        .into_owned();
    if name.trim().is_empty() {
        "download.bin".to_string()
    } else {
        name
    }
}

fn reply(r: Result<(), String>) -> Response {
    match r {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

/// Every request passes through here before reaching a handler.
async fn guard(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let headers = req.headers();

    // DNS-rebinding protection: only accept our own address as the Host
    let host_ok = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map_or(false, |h| {
            h == format!("127.0.0.1:{PORT}") || h == format!("localhost:{PORT}")
        });

    let pairing_route = req.uri().path() == "/api/pair" || req.uri().path().starts_with("/api/pair/");
    let pairing_status_route = req.uri().path().starts_with("/api/pair/");

    // Web pages always send an Origin. Extension status polls can omit it or
    // send `null`; those polls are authorized by their random, short-lived ID.
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map_or(true, |o| {
            o.starts_with("chrome-extension://")
                || o.starts_with("moz-extension://")
                || (pairing_status_route && o == "null")
        });

    let token_ok = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map_or(false, |t| ct_eq(t, &st.pairing.token));

    if !host_ok || !origin_ok {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.uri().path() != "/api/ping" && !pairing_route && !token_ok {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
struct PairRequest { name: Option<String> }

async fn request_pair(State(st): State<AppState>, headers: HeaderMap, Json(body): Json<PairRequest>) -> Response {
    let origin = match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(o) if o.starts_with("chrome-extension://") || o.starts_with("moz-extension://") => o.to_string(),
        _ => return StatusCode::FORBIDDEN.into_response(),
    };
    let now = now_ms();
    let mut requests = st.pairing.requests.lock().unwrap();
    requests.retain(|_, r| r.info.expires_at > now);
    let info = if let Some(existing) = requests.values().find(|r| r.info.origin == origin && r.decision == PairDecision::Pending) {
        existing.info.clone()
    } else {
        let id: String = rand::thread_rng().sample_iter(&Alphanumeric).take(48).map(char::from).collect();
        let info = PairingRequestInfo { id: id.clone(), origin, name: body.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Browser extension".into()), expires_at: now + 180_000 };
        requests.insert(id, PendingPairing { info: info.clone(), decision: PairDecision::Pending });
        info
    };
    drop(requests);
    let _ = st.app.emit("extension-pairing-request", info.clone());
    if let Some(window) = st.app.get_webview_window("main") { let _ = window.show(); let _ = window.set_focus(); }
    Json(json!({"id": info.id, "expires_at": info.expires_at})).into_response()
}

async fn pair_status(State(st): State<AppState>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let mut requests = st.pairing.requests.lock().unwrap();
    let Some(request) = requests.get(&id) else { return Json(json!({"status":"expired"})).into_response() };
    if request.info.expires_at <= now_ms() { requests.remove(&id); return Json(json!({"status":"expired"})).into_response(); }
    // The unguessable pairing ID is the poll capability. When Chrome includes
    // an Origin, also bind it to the origin that asked for approval.
    if let Some(origin) = origin.filter(|origin| *origin != "null") {
        if request.info.origin != origin { return StatusCode::FORBIDDEN.into_response(); }
    }
    match &request.decision {
        PairDecision::Pending => Json(json!({"status":"pending"})).into_response(),
        PairDecision::Denied => Json(json!({"status":"denied"})).into_response(),
        PairDecision::Approved => Json(json!({"status":"approved", "token": st.pairing.token.as_str()})).into_response(),
    }
}

async fn ping() -> Json<serde_json::Value> {
    Json(json!({ "app": "veloce", "version": env!("CARGO_PKG_VERSION") }))
}

async fn add(State(st): State<AppState>, Json(req): Json<AddReq>) -> Response {
    let url = match reqwest::Url::parse(req.url.trim()) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid url" })),
            )
                .into_response()
        }
    };
    let filename = req
        .filename
        .filter(|f| !f.trim().is_empty())
        .unwrap_or_else(|| name_from_url(&url));
    let max_height = req
        .max_height
        .filter(|height| [360, 480, 720, 1080, 1440, 2160].contains(height));

    match engine::add_download_with_options(
        &st.app,
        url.to_string(),
        filename,
        req.headers,
        req.kind,
        req.directory,
        req.start.unwrap_or(true),
        max_height,
    )
    .await
    {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

async fn list(State(st): State<AppState>) -> Json<Vec<engine::Progress>> {
    Json(engine::list_downloads(st.app.state::<engine::Downloads>()))
}

async fn download_folder(State(st): State<AppState>) -> Response {
    match crate::settings::download_dir(&st.app) {
        Ok(path) => Json(json!({ "directory": path.to_string_lossy() })).into_response(),
        Err(error) => (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response(),
    }
}

async fn choose_folder(State(st): State<AppState>) -> Json<serde_json::Value> {
    let directory = crate::settings::pick_folder_for_app(&st.app).await;
    Json(json!({ "directory": directory }))
}

async fn pause(State(st): State<AppState>, Path(id): Path<u32>) -> Response {
    reply(engine::pause_download(st.app.clone(), st.app.state(), id))
}

async fn resume(State(st): State<AppState>, Path(id): Path<u32>) -> Response {
    reply(engine::resume_download(st.app.clone(), st.app.state(), id))
}

pub fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let dir = app.path().app_data_dir()?;
    let token = load_token(&dir.join("token.txt"));
    let pairing = PairingState { token: Arc::new(token), requests: Arc::new(Mutex::new(HashMap::new())) };
    app.manage(pairing.clone());

    let st = AppState {
        app: app.clone(),
        pairing,
    };
    let router = Router::new()
        .route("/api/ping", get(ping))
        .route("/api/pair", post(request_pair))
        .route("/api/pair/:id", get(pair_status))
        .route("/api/add", post(add))
        .route("/api/downloads", get(list))
        .route("/api/download-folder", get(download_folder))
        .route("/api/choose-folder", post(choose_folder))
        .route("/api/downloads/:id/pause", post(pause))
        .route("/api/downloads/:id/resume", post(resume))
        .layer(middleware::from_fn_with_state(st.clone(), guard))
        .with_state(st);

    tauri::async_runtime::spawn(async move {
        match tokio::net::TcpListener::bind(("127.0.0.1", PORT)).await {
            Ok(listener) => {
                if let Err(e) = axum::serve(listener, router).await {
                    eprintln!("local server stopped: {e}");
                }
            }
            Err(e) => eprintln!("could not start local server on port {PORT}: {e}"),
        }
    });
    Ok(())
}
