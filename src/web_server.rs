use crate::bili_proto::IncomingDanmaku;
use crate::config::{BannerConfigPatch, BiliConfigPatch, BiliMode, QueueRules};
use crate::queue::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

static DASHBOARD_HTML: &str = include_str!("../web/dashboard.html");
static DASHBOARD_CSS: &str = include_str!("../web/dashboard.css");
static DASHBOARD_JS: &str = include_str!("../web/dashboard.js");
static OBS_HTML: &str = include_str!("../web/obs.html");
static OBS_CSS: &str = include_str!("../web/obs.css");

fn set_no_store_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate, max-age=0"),
    );
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
}

fn with_nosniff(ctype: &'static str, body: String) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    set_no_store_headers(&mut headers);
    (StatusCode::OK, headers, body).into_response()
}

async fn get_dashboard() -> Response {
    let mut resp = Html(DASHBOARD_HTML).into_response();
    set_no_store_headers(resp.headers_mut());
    resp
}

async fn get_dashboard_css() -> Response {
    with_nosniff("text/css; charset=utf-8", DASHBOARD_CSS.to_owned())
}

async fn get_dashboard_js() -> Response {
    with_nosniff(
        "application/javascript; charset=utf-8",
        DASHBOARD_JS.to_owned(),
    )
}

async fn get_obs() -> Response {
    let mut resp = Html(OBS_HTML).into_response();
    set_no_store_headers(resp.headers_mut());
    resp
}

async fn get_obs_css() -> Response {
    with_nosniff("text/css; charset=utf-8", OBS_CSS.to_owned())
}

async fn api_snapshot(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(state.snapshot())
}

async fn api_events(
    State(state): State<Arc<AppState>>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let initial_json = serde_json::to_string(&state.snapshot()).unwrap_or_else(|_| "{}".to_owned());
    let rx = state.subscribe_sse();
    let initial = tokio_stream::once(Ok(Event::default().data(initial_json)));
    let updates = BroadcastStream::new(rx).filter_map(|res| match res {
        Ok(json) => Some(Ok(Event::default().data(json))),
        Err(_) => None,
    });
    Sse::new(initial.chain(updates)).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn api_search(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SearchQuery>,
) -> impl IntoResponse {
    let q = params.q.unwrap_or_default();
    let limit = params.limit.unwrap_or(20).clamp(1, 50);
    Json(state.search_songs(&q, limit))
}

async fn api_queue_next(State(state): State<Arc<AppState>>) -> Response {
    match state.jump_next().await {
        Ok(res) => Json(res).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_queue_prev(State(state): State<Arc<AppState>>) -> Response {
    match state.jump_prev().await {
        Ok(res) => Json(res).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

fn binary_cached_response(ctype: &str, bytes: Vec<u8>) -> Response {
    let mut headers = HeaderMap::new();
    let hv = HeaderValue::from_str(ctype)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_TYPE, hv);
    headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    (StatusCode::OK, headers, bytes).into_response()
}

async fn api_jacket(State(state): State<Arc<AppState>>, Path(id): Path<i32>) -> Response {
    if let Ok((ctype, bytes)) = state.chuni.fetch_raw(&format!("/api/jacket/{id}")).await {
        if !bytes.is_empty() {
            return binary_cached_response(&ctype, bytes);
        }
    }
    let configured_dir = state.game_data_dir_config();
    let png_opt = tokio::task::spawn_blocking(move || {
        crate::game_assets::load_jacket_png_with_fallback(&configured_dir, id)
    })
    .await
    .ok()
    .flatten();
    match png_opt {
        Some(png) => binary_cached_response("image/png", png),
        None => (StatusCode::NOT_FOUND, "jacket not found").into_response(),
    }
}

async fn api_asset(State(state): State<Arc<AppState>>, Path(name): Path<String>) -> Response {
    if name.is_empty()
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
    {
        return (StatusCode::BAD_REQUEST, "invalid asset name").into_response();
    }
    let stem = name.strip_suffix(".png").unwrap_or(&name);
    let allowed = matches!(
        stem,
        "card-basic" | "card-adv" | "card-exp" | "card-mas" | "card-ult" | "card-we" | "bg-stripe"
    );
    if !allowed {
        return (StatusCode::NOT_FOUND, "asset not allowed").into_response();
    }

    if let Ok((ctype, bytes)) = state.chuni.fetch_raw(&format!("/api/asset/{name}")).await {
        if !bytes.is_empty() {
            return binary_cached_response(&ctype, bytes);
        }
    }
    let configured_dir = state.game_data_dir_config();
    let key = stem.to_owned();
    let png_opt = tokio::task::spawn_blocking(move || {
        let dir = crate::game_assets::find_game_data_dir(&configured_dir)?;
        crate::game_assets::load_ui_asset_png(&dir, &key)
    })
    .await
    .ok()
    .flatten();
    match png_opt {
        Some(png) => binary_cached_response("image/png", png),
        None => (StatusCode::NOT_FOUND, "asset not found").into_response(),
    }
}

async fn api_queue_retry(State(state): State<Arc<AppState>>) -> Response {
    match state.retry_current().await {
        Ok(res) => Json(res).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ManualAddBody {
    music_id: Option<i32>,
    query: Option<String>,
    difficulty: Option<String>,
}

async fn api_queue_add(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ManualAddBody>,
) -> Response {
    match state.add_manual_song(body.music_id, body.query.as_deref(), body.difficulty.as_deref()) {
        Ok(item) => Json(serde_json::json!({ "ok": true, "item": item })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SetDifficultyBody {
    difficulty: String,
}

async fn api_queue_difficulty_uid(
    State(state): State<Arc<AppState>>,
    Path(uid): Path<u64>,
    Json(body): Json<SetDifficultyBody>,
) -> Response {
    match state.set_item_difficulty(uid, &body.difficulty) {
        Ok(item) => Json(serde_json::json!({ "ok": true, "item": item })).into_response(),
        Err(msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_queue_jump_uid(
    State(state): State<Arc<AppState>>,
    Path(uid): Path<u64>,
) -> Response {
    match state.jump_item(uid).await {
        Ok(res) => Json(res).into_response(),
        Err(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_queue_top_uid(
    State(state): State<Arc<AppState>>,
    Path(uid): Path<u64>,
) -> impl IntoResponse {
    let ok = state.move_top(uid);
    Json(serde_json::json!({ "ok": ok }))
}

async fn api_queue_remove_uid(
    State(state): State<Arc<AppState>>,
    Path(uid): Path<u64>,
) -> impl IntoResponse {
    let ok = state.remove_item(uid);
    Json(serde_json::json!({ "ok": ok }))
}

async fn api_queue_clear(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    state.clear_queue();
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct CardStyleBody {
    style: String,
}

async fn api_card_style(
    State(state): State<Arc<AppState>>,
    Json(body): Json<CardStyleBody>,
) -> Response {
    match state.set_card_style(&body.style) {
        Ok(style) => Json(serde_json::json!({ "ok": true, "card_style": style })).into_response(),
        Err(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AcceptingBody {
    accepting: bool,
}

async fn api_queue_accepting(
    State(state): State<Arc<AppState>>,
    Json(body): Json<AcceptingBody>,
) -> impl IntoResponse {
    state.set_accepting(body.accepting);
    Json(serde_json::json!({ "ok": true, "accepting": body.accepting }))
}

async fn api_catalog_reload(State(state): State<Arc<AppState>>) -> Response {
    match state.reload_catalog().await {
        Ok(count) => Json(serde_json::json!({ "ok": true, "count": count })).into_response(),
        Err(msg) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_rules(
    State(state): State<Arc<AppState>>,
    Json(rules): Json<QueueRules>,
) -> Response {
    match state.update_rules(rules) {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_banner(
    State(state): State<Arc<AppState>>,
    Json(body): Json<BannerConfigPatch>,
) -> Response {
    match state.update_banner_config(body) {
        Ok(rules) => Json(serde_json::json!({ "ok": true, "rules": rules })).into_response(),
        Err(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

async fn api_bili_config(
    State(state): State<Arc<AppState>>,
    Json(body): Json<BiliConfigPatch>,
) -> Response {
    match state.update_bili_config(body) {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "ok": false, "message": msg })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct SimDanmakuBody {
    user_id: String,
    uname: String,
    msg: String,
    guard_level: u8,
    medal_name: String,
    medal_level: u8,
    is_super_chat: bool,
    sc_price: f64,
}

impl Default for SimDanmakuBody {
    fn default() -> Self {
        Self {
            user_id: "sim_user_1".to_owned(),
            uname: "本地测试观众".to_owned(),
            msg: String::new(),
            guard_level: 0,
            medal_name: "中二".to_owned(),
            medal_level: 1,
            is_super_chat: false,
            sc_price: 0.0,
        }
    }
}

async fn api_sim_danmaku(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SimDanmakuBody>,
) -> Response {
    if state.bili_config().mode != BiliMode::Manual {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "accepted": false,
                "ignored": true,
                "reason": "仅本地/手动模式下可用模拟弹幕（若刚切换模式，请先点击「保存并重连 B 站」）"
            })),
        )
            .into_response();
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let uid = if body.user_id.trim().is_empty() {
        body.uname.clone()
    } else {
        body.user_id
    };
    let outcome = state.handle_danmaku(IncomingDanmaku {
        user_id: uid,
        uname: if body.uname.trim().is_empty() {
            "本地测试观众".to_owned()
        } else {
            body.uname
        },
        msg: body.msg,
        guard_level: body.guard_level,
        medal_name: body.medal_name,
        medal_level: body.medal_level,
        is_super_chat: body.is_super_chat,
        sc_price: body.sc_price,
        timestamp: ts,
    });
    (StatusCode::OK, Json(outcome)).into_response()
}

fn is_same_origin_post(headers: &HeaderMap) -> bool {
    if let Some(sfs) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
    {
        if !sfs.eq_ignore_ascii_case("same-origin") && !sfs.eq_ignore_ascii_case("none") {
            return false;
        }
    }
    if let Some(orig) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if orig.eq_ignore_ascii_case("null") {
            return false;
        }
        let rest = if orig.len() >= 7 && orig[..7].eq_ignore_ascii_case("http://") {
            &orig[7..]
        } else if orig.len() >= 8 && orig[..8].eq_ignore_ascii_case("https://") {
            &orig[8..]
        } else {
            return false;
        };
        let authority = rest.split('/').next().unwrap_or("");
        return headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|h| authority.eq_ignore_ascii_case(h));
    }
    true
}

async fn guard_mutating_origin(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let m = req.method();
    if m != axum::http::Method::GET
        && m != axum::http::Method::HEAD
        && m != axum::http::Method::OPTIONS
        && !is_same_origin_post(req.headers())
    {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "ok": false,
                "message": "forbidden cross-origin request"
            })),
        )
            .into_response();
    }
    next.run(req).await
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(get_dashboard))
        .route("/dashboard.css", get(get_dashboard_css))
        .route("/dashboard.js", get(get_dashboard_js))
        .route("/obs", get(get_obs))
        .route("/obs.css", get(get_obs_css))
        .route("/api/snapshot", get(api_snapshot))
        .route("/api/events", get(api_events))
        .route("/api/search", get(api_search))
        .route("/api/queue/next", post(api_queue_next))
        .route("/api/queue/prev", post(api_queue_prev))
        .route("/api/queue/retry", post(api_queue_retry))
        .route("/api/jacket/{id}", get(api_jacket))
        .route("/api/asset/{name}", get(api_asset))
        .route("/api/queue/add", post(api_queue_add))
        .route("/api/queue/difficulty/{uid}", post(api_queue_difficulty_uid))
        .route("/api/queue/jump/{uid}", post(api_queue_jump_uid))
        .route("/api/queue/top/{uid}", post(api_queue_top_uid))
        .route("/api/queue/remove/{uid}", post(api_queue_remove_uid))
        .route("/api/queue/clear", post(api_queue_clear))
        .route("/api/queue/accepting", post(api_queue_accepting))
        .route("/api/catalog/reload", post(api_catalog_reload))
        .route("/api/rules", post(api_rules))
        .route("/api/banner", post(api_banner))
        .route("/api/card-style", post(api_card_style))
        .route("/api/bili/config", post(api_bili_config))
        .route("/api/sim/danmaku", post(api_sim_danmaku))
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024))
        .layer(axum::middleware::from_fn(guard_mutating_origin))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use tokio::net::TcpListener;
    use tokio::sync::watch;

    async fn spawn_test_server(mode: BiliMode) -> (std::net::SocketAddr, Arc<AppState>) {
        let mut cfg = AppConfig::default();
        cfg.bili.mode = mode;
        let (reload_tx, _reload_rx) = watch::channel(0u64);
        let state = AppState::new(cfg, None, reload_tx);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = build_router(Arc::clone(&state));
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (addr, state)
    }

    #[tokio::test]
    async fn sim_danmaku_only_allowed_in_manual_mode() {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();

        let (manual_addr, _st_manual) = spawn_test_server(BiliMode::Manual).await;
        let html = http
            .get(format!("http://{manual_addr}/"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(html.contains(r#"id="bili-openlive-details" class="disclosure" hidden"#));
        assert!(html.contains(r#"id="bili-manual-group" class="mode-fieldset" hidden"#));
        assert!(!html.contains(r#"id="sim-panel""#));

        let resp_manual = http
            .post(format!("http://{manual_addr}/api/sim/danmaku"))
            .json(&serde_json::json!({
                "uname": "测试",
                "msg": "点歌 千本樱"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp_manual.status(), StatusCode::OK);

        for mode in [BiliMode::Direct, BiliMode::Blc, BiliMode::OpenLive] {
            let (addr, _st) = spawn_test_server(mode).await;
            let resp = http
                .post(format!("http://{addr}/api/sim/danmaku"))
                .json(&serde_json::json!({
                    "uname": "测试",
                    "msg": "点歌 千本樱"
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
    }

    #[tokio::test]
    async fn cross_origin_mutating_requests_are_rejected() {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let (addr, _st) = spawn_test_server(BiliMode::Manual).await;

        let bad_origin = http
            .post(format!("http://{addr}/api/queue/clear"))
            .header("Origin", "http://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

        let bad_sfs = http
            .post(format!("http://{addr}/api/queue/clear"))
            .header("Sec-Fetch-Site", "cross-site")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_sfs.status(), StatusCode::FORBIDDEN);

        let good = http
            .post(format!("http://{addr}/api/queue/clear"))
            .header("Origin", format!("http://{addr}"))
            .header("Sec-Fetch-Site", "same-origin")
            .send()
            .await
            .unwrap();
        assert_eq!(good.status(), StatusCode::OK);
    }
}
