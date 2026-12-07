use crate::bili_proto::{
    blc_heartbeat_payload, build_blc_join_payload, build_wbi_signed_query, decode_packets,
    derive_wbi_mixin_key, encode_packet, extract_wbi_key_stem, normalize_blc_endpoint,
    parse_blc_event, parse_openlive_event, parse_web_event, sign_openlive_headers, BlcEvent,
    OP_AUTH, OP_AUTH_REPLY, OP_HEARTBEAT, OP_SEND_SMS_REPLY, VER_HEARTBEAT, VER_PLAIN,
};
use crate::config::{BiliConfig, BiliMode, BlcKeyType};
use crate::queue::AppState;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const WEB_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BiliConnState {
    Disabled,
    Connecting,
    Connected {
        source: String,
        room_id: i64,
        anchor_name: String,
        game_id: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct DirectEndpoints {
    pub live_api_base: String,
    pub main_api_base: String,
}

impl Default for DirectEndpoints {
    fn default() -> Self {
        Self {
            live_api_base: "https://api.live.bilibili.com".to_owned(),
            main_api_base: "https://api.bilibili.com".to_owned(),
        }
    }
}

#[derive(Deserialize)]
struct ApiEnvelope<T> {
    code: i64,
    message: String,
    data: Option<T>,
}

#[derive(Deserialize)]
struct StartData {
    game_info: GameInfo,
    websocket_info: WebsocketInfo,
    anchor_info: AnchorInfo,
}

#[derive(Deserialize)]
struct GameInfo {
    game_id: String,
}

#[derive(Deserialize)]
struct WebsocketInfo {
    auth_body: String,
    wss_link: Vec<String>,
}

#[derive(Deserialize)]
struct AnchorInfo {
    room_id: i64,
    uname: String,
}

fn unix_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

async fn signed_post(
    http: &Client,
    cfg: &BiliConfig,
    path: &str,
    body_val: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let base = cfg.api_base.trim_end_matches('/');
    let url = format!("{base}{path}");
    let body_str = serde_json::to_string(body_val).map_err(|e| e.to_string())?;
    let nonce = Uuid::new_v4().to_string();
    let headers = sign_openlive_headers(
        &cfg.access_key_id,
        &cfg.access_key_secret,
        &body_str,
        unix_ts(),
        &nonce,
    );

    let mut req = http.post(&url).body(body_str);
    for (k, v) in headers {
        req = req.header(&k, &v);
    }
    let resp = req.send().await.map_err(|e| format!("请求 {path} 失败: {e}"))?;
    let status = resp.status();
    let txt = resp
        .text()
        .await
        .map_err(|e| format!("读取 {path} 响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("{path} HTTP {status}: {txt}"));
    }
    serde_json::from_str(&txt).map_err(|e| format!("解析 {path} JSON 失败: {e}"))
}

async fn end_session(http: &Client, cfg: &BiliConfig, game_id: &str) {
    let payload = serde_json::json!({
        "app_id": cfg.app_id,
        "game_id": game_id,
    });
    if let Err(e) = signed_post(http, cfg, "/v2/app/end", &payload).await {
        tracing::warn!("调用 /v2/app/end 失败: {e}");
    }
}

async fn run_one_openlive_session(
    state: Arc<AppState>,
    cfg: BiliConfig,
    reload_rx: &mut watch::Receiver<u64>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    if cfg.access_key_id.trim().is_empty()
        || cfg.access_key_secret.trim().is_empty()
        || cfg.app_id <= 0
        || cfg.auth_code.trim().is_empty()
    {
        return Err("请先配置 AccessKey ID / Secret / App ID 与主播身份码".to_owned());
    }

    let http = Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;

    state.set_bili_status(BiliConnState::Connecting);

    let start_body = serde_json::json!({
        "code": cfg.auth_code.trim(),
        "app_id": cfg.app_id,
    });
    let raw_start = signed_post(&http, &cfg, "/v2/app/start", &start_body).await?;
    let env: ApiEnvelope<StartData> =
        serde_json::from_value(raw_start).map_err(|e| format!("解析 start data 失败: {e}"))?;
    if env.code != 0 {
        return Err(format!("OpenLive start 失败 ({}): {}", env.code, env.message));
    }
    let start_data = env.data.ok_or_else(|| "start 响应缺少 data".to_owned())?;
    let game_id = start_data.game_info.game_id.clone();
    let ws_url = start_data
        .websocket_info
        .wss_link
        .first()
        .cloned()
        .ok_or_else(|| "start 响应未返回 wss_link".to_owned())?;

    let ws_res = tokio::time::timeout(Duration::from_secs(10), connect_async(&ws_url)).await;
    let (ws_stream, _) = match ws_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(e)) => {
            end_session(&http, &cfg, &game_id).await;
            return Err(format!("连接 WebSocket 失败: {e}"));
        }
        Err(_) => {
            end_session(&http, &cfg, &game_id).await;
            return Err("连接 WebSocket 超时".to_owned());
        }
    };

    let (mut ws_write, mut ws_read) = ws_stream.split();
    let auth_pkt = encode_packet(
        VER_PLAIN,
        OP_AUTH,
        1,
        start_data.websocket_info.auth_body.as_bytes(),
    );
    if let Err(e) = ws_write.send(Message::Binary(auth_pkt.into())).await {
        end_session(&http, &cfg, &game_id).await;
        return Err(format!("发送 WS 鉴权包失败: {e}"));
    }

    state.set_bili_status(BiliConnState::Connected {
        source: "openlive".to_owned(),
        room_id: start_data.anchor_info.room_id,
        anchor_name: start_data.anchor_info.uname.clone(),
        game_id: game_id.clone(),
    });
    state.push_log(
        "info",
        "B站OpenLive",
        &format!(
            "已连接直播间 {}（{}）",
            start_data.anchor_info.room_id, start_data.anchor_info.uname
        ),
    );

    let mut ws_hb = tokio::time::interval(Duration::from_secs(30));
    let mut http_hb = tokio::time::interval(Duration::from_secs(20));
    ws_hb.tick().await;
    http_hb.tick().await;

    let mut end_reason: Result<(), String> = Ok(());
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = reload_rx.changed() => {
                break;
            }
            _ = ws_hb.tick() => {
                let hb = encode_packet(VER_HEARTBEAT, OP_HEARTBEAT, 1, b"");
                if let Err(e) = ws_write.send(Message::Binary(hb.into())).await {
                    end_reason = Err(format!("WS 心跳发送失败: {e}"));
                    break;
                }
            }
            _ = http_hb.tick() => {
                let hb_body = serde_json::json!({ "game_id": &game_id });
                if let Err(e) = signed_post(&http, &cfg, "/v2/app/heartbeat", &hb_body).await {
                    end_reason = Err(format!("OpenLive HTTP 心跳失败: {e}"));
                    break;
                }
            }
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Binary(bytes))) => {
                        match decode_packets(&bytes) {
                            Ok(pkts) => {
                                for pkt in pkts {
                                    match pkt.op {
                                        OP_AUTH_REPLY => {
                                            tracing::debug!("WS OP_AUTH_REPLY: {}", String::from_utf8_lossy(&pkt.body));
                                        }
                                        OP_SEND_SMS_REPLY => {
                                            if let Some(dm) = parse_openlive_event(&pkt.body) {
                                                if dm.is_super_chat && !cfg.enable_super_chat {
                                                    continue;
                                                }
                                                state.handle_danmaku(dm);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            Err(e) => {
                                tracing::warn!("解包 WS 数据帧失败: {e}");
                            }
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = ws_write.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) => {
                        end_reason = Err("B站 WebSocket 连接已关闭".to_owned());
                        break;
                    }
                    Some(Err(e)) => {
                        end_reason = Err(format!("WS 读取异常: {e}"));
                        break;
                    }
                    None => {
                        end_reason = Err("WS 数据流已结束".to_owned());
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    let _ = ws_write.close().await;
    end_session(&http, &cfg, &game_id).await;
    end_reason
}

fn extract_cookie_value(cookie: &str, key: &str) -> Option<String> {
    for part in cookie.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == key {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

fn merge_cookies(user_cookie: &str, extras: &[(&str, &str)]) -> String {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for part in user_cookie.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let ks = k.trim();
            let vs = v.trim();
            if !ks.is_empty() && !vs.is_empty() {
                map.insert(ks.to_owned(), vs.to_owned());
            }
        }
    }
    for (k, v) in extras {
        let ks = k.trim();
        let vs = v.trim();
        if !ks.is_empty() && !vs.is_empty() {
            map.entry(ks.to_owned()).or_insert_with(|| vs.to_owned());
        }
    }
    map.into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

async fn web_get_json(
    http: &Client,
    url: &str,
    referer: &str,
    cookie: &str,
) -> Result<serde_json::Value, String> {
    let mut req = http
        .get(url)
        .header("User-Agent", WEB_USER_AGENT)
        .header("Referer", referer)
        .header("Accept", "application/json");
    if !cookie.is_empty() {
        req = req.header("Cookie", cookie);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("请求 {url} 失败: {e}"))?;
    let status = resp.status();
    let txt = resp
        .text()
        .await
        .map_err(|e| format!("读取 {url} 响应失败: {e}"))?;
    if !status.is_success() {
        return Err(format!("{url} HTTP {status}: {txt}"));
    }
    serde_json::from_str(&txt).map_err(|e| format!("解析 {url} JSON 失败: {e}"))
}

#[derive(Deserialize)]
struct DanmuHostEntry {
    host: String,
    #[serde(default = "default_wss_port")]
    wss_port: u16,
    ws_port: Option<u16>,
}

fn default_wss_port() -> u16 {
    443
}

pub async fn run_one_direct_session(
    state: Arc<AppState>,
    cfg: BiliConfig,
    reload_rx: &mut watch::Receiver<u64>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    run_one_direct_session_with_endpoints(
        state,
        cfg,
        DirectEndpoints::default(),
        reload_rx,
        shutdown_rx,
    )
    .await
}

pub async fn run_one_direct_session_with_endpoints(
    state: Arc<AppState>,
    cfg: BiliConfig,
    endpoints: DirectEndpoints,
    reload_rx: &mut watch::Receiver<u64>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    if cfg.room_id <= 0 {
        return Err("请先填写有效的直播间房间号".to_owned());
    }

    let http = Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;

    state.set_bili_status(BiliConnState::Connecting);

    let live_base = endpoints.live_api_base.trim_end_matches('/');
    let main_base = endpoints.main_api_base.trim_end_matches('/');
    let user_cookie = cfg.cookie.trim().to_owned();

    // 1. Resolve real room_id & anchor_uid
    let init_url = format!("{live_base}/room/v1/Room/room_init?id={}", cfg.room_id);
    let init_val = web_get_json(&http, &init_url, "https://live.bilibili.com/", &user_cookie).await?;
    let init_code = init_val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if init_code != 0 {
        let msg = init_val
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("未知错误");
        return Err(format!("获取房间信息失败 ({init_code}): {msg}"));
    }
    let init_data = init_val
        .get("data")
        .ok_or_else(|| "room_init 响应缺少 data".to_owned())?;
    let real_room_id = init_data
        .get("room_id")
        .and_then(|v| v.as_i64())
        .filter(|&id| id > 0)
        .unwrap_or(cfg.room_id);
    let anchor_uid = init_data.get("uid").and_then(|v| v.as_i64()).unwrap_or(0);

    // 2. Best-effort anchor name
    let mut anchor_name = format!("房间 {real_room_id}");
    if anchor_uid > 0 {
        let master_url = format!("{live_base}/live_user/v1/Master/info?uid={anchor_uid}");
        if let Ok(mv) = web_get_json(&http, &master_url, "https://live.bilibili.com/", &user_cookie).await {
            if mv.get("code").and_then(|v| v.as_i64()) == Some(0) {
                if let Some(name) = mv
                    .pointer("/data/info/uname")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    anchor_name = name.to_owned();
                }
            }
        }
    }

    // 3. Ensure buvid3 / buvid4
    let mut buvid3 = extract_cookie_value(&user_cookie, "buvid3").unwrap_or_default();
    let mut extra_cookies: Vec<(&str, String)> = Vec::new();
    if buvid3.is_empty() {
        let spi_url = format!("{main_base}/x/frontend/finger/spi");
        if let Ok(sv) = web_get_json(&http, &spi_url, "https://www.bilibili.com/", &user_cookie).await {
            if sv.get("code").and_then(|v| v.as_i64()) == Some(0) {
                if let Some(b3) = sv.pointer("/data/b_3").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    buvid3 = b3.to_owned();
                    extra_cookies.push(("buvid3", b3.to_owned()));
                }
                if let Some(b4) = sv.pointer("/data/b_4").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    extra_cookies.push(("buvid4", b4.to_owned()));
                }
            }
        }
    }
    let extra_refs: Vec<(&str, &str)> = extra_cookies.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let cookie_header = merge_cookies(&user_cookie, &extra_refs);

    // 4. Fetch WBI keys + login uid from /x/web-interface/nav (data.wbi_img exists even on code == -101)
    let nav_url = format!("{main_base}/x/web-interface/nav");
    let nav_val = web_get_json(&http, &nav_url, "https://www.bilibili.com/", &cookie_header).await?;
    let nav_code = nav_val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    let img_url = nav_val
        .pointer("/data/wbi_img/img_url")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let sub_url = nav_val
        .pointer("/data/wbi_img/sub_url")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let img_key = extract_wbi_key_stem(img_url);
    let sub_key = extract_wbi_key_stem(sub_url);
    let mixin_key = derive_wbi_mixin_key(&img_key, &sub_key)
        .ok_or_else(|| "获取 B 站 WBI 签名密钥失败".to_owned())?;

    let cookie_uid = extract_cookie_value(&cookie_header, "DedeUserID")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let login_uid = if nav_code == 0 {
        nav_val
            .pointer("/data/mid")
            .and_then(|v| v.as_i64())
            .filter(|&m| m > 0)
            .unwrap_or(cookie_uid)
    } else {
        cookie_uid
    };

    // 5. Fetch danmu host_list & token with WBI signature
    let signed_query = build_wbi_signed_query(
        &[("id", real_room_id.to_string()), ("type", "0".to_owned())],
        &mixin_key,
        unix_ts(),
    );
    let danmu_info_url = format!("{live_base}/xlive/web-room/v1/index/getDanmuInfo?{signed_query}");
    let room_referer = format!("https://live.bilibili.com/{real_room_id}");
    let danmu_val = web_get_json(&http, &danmu_info_url, &room_referer, &cookie_header).await?;
    let danmu_code = danmu_val.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if danmu_code != 0 {
        let msg = danmu_val
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("未知错误");
        return Err(format!("获取弹幕服务器失败 ({danmu_code}): {msg}"));
    }
    let danmu_data = danmu_val
        .get("data")
        .ok_or_else(|| "getDanmuInfo 响应缺少 data".to_owned())?;
    let token = danmu_data
        .get("token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();

    let hosts: Vec<DanmuHostEntry> = danmu_data
        .get("host_list")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let mut ws_urls: Vec<String> = hosts
        .into_iter()
        .filter(|h| !h.host.trim().is_empty())
        .map(|h| {
            let host = h.host.trim();
            if host == "127.0.0.1" || host == "localhost" {
                let port = h.ws_port.unwrap_or(h.wss_port);
                format!("ws://{host}:{port}/sub")
            } else {
                format!("wss://{host}:{}/sub", h.wss_port)
            }
        })
        .collect();
    if ws_urls.is_empty() {
        ws_urls.push("wss://broadcastlv.chat.bilibili.com:443/sub".to_owned());
    }

    // 6. Connect WebSocket to first reachable server
    let mut ws_stream_opt = None;
    let mut last_ws_err = String::new();
    for url in &ws_urls {
        let mut req = match url.as_str().into_client_request() {
            Ok(r) => r,
            Err(e) => {
                last_ws_err = e.to_string();
                continue;
            }
        };
        req.headers_mut()
            .insert("User-Agent", HeaderValue::from_static(WEB_USER_AGENT));
        req.headers_mut()
            .insert("Origin", HeaderValue::from_static("https://live.bilibili.com"));
        match tokio::time::timeout(Duration::from_secs(10), connect_async(req)).await {
            Ok(Ok((stream, _))) => {
                ws_stream_opt = Some(stream);
                break;
            }
            Ok(Err(e)) => {
                last_ws_err = e.to_string();
            }
            Err(_) => {
                last_ws_err = "连接 WebSocket 超时".to_owned();
            }
        }
    }
    let ws_stream = ws_stream_opt.ok_or_else(|| format!("连接 B 站弹幕 WebSocket 失败: {last_ws_err}"))?;

    let (mut ws_write, mut ws_read) = ws_stream.split();
    let auth_body = serde_json::json!({
        "uid": login_uid,
        "roomid": real_room_id,
        "protover": 3,
        "platform": "web",
        "type": 2,
        "buvid": buvid3,
        "key": token,
    })
    .to_string();
    let auth_pkt = encode_packet(VER_HEARTBEAT, OP_AUTH, 1, auth_body.as_bytes());
    if let Err(e) = ws_write.send(Message::Binary(auth_pkt.into())).await {
        return Err(format!("发送直连 WS 鉴权包失败: {e}"));
    }

    state.set_bili_status(BiliConnState::Connected {
        source: "direct".to_owned(),
        room_id: real_room_id,
        anchor_name: anchor_name.clone(),
        game_id: String::new(),
    });
    let guest_tip = if login_uid == 0 {
        "（游客模式，观众昵称可能被打码，可按需填 Cookie）"
    } else {
        ""
    };
    state.push_log(
        "info",
        "B站直连",
        &format!("已连接直播间 {real_room_id}（{anchor_name}）{guest_tip}"),
    );

    let mut ws_hb = tokio::time::interval(Duration::from_secs(30));
    ws_hb.tick().await;

    let mut end_reason: Result<(), String> = Ok(());
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = reload_rx.changed() => {
                break;
            }
            _ = ws_hb.tick() => {
                let hb = encode_packet(VER_HEARTBEAT, OP_HEARTBEAT, 1, b"[object Object]");
                if let Err(e) = ws_write.send(Message::Binary(hb.into())).await {
                    end_reason = Err(format!("直连 WS 心跳发送失败: {e}"));
                    break;
                }
            }
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Binary(bytes))) => {
                        match decode_packets(&bytes) {
                            Ok(pkts) => {
                                for pkt in pkts {
                                    match pkt.op {
                                        OP_AUTH_REPLY => {
                                            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&pkt.body) {
                                                let code = v.get("code").and_then(|c| c.as_i64()).unwrap_or(0);
                                                if code != 0 {
                                                    end_reason = Err(format!("直连弹幕房鉴权被拒绝 (code={code})"));
                                                    break;
                                                }
                                            }
                                        }
                                        OP_SEND_SMS_REPLY => {
                                            if let Some(dm) = parse_web_event(&pkt.body, real_room_id) {
                                                if dm.is_super_chat && !cfg.enable_super_chat {
                                                    continue;
                                                }
                                                state.handle_danmaku(dm);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                if end_reason.is_err() {
                                    break;
                                }
                            }
                            Err(e) => {
                                tracing::warn!("解包直连 WS 数据帧失败: {e}");
                            }
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = ws_write.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) => {
                        end_reason = Err("B站直连 WebSocket 已关闭".to_owned());
                        break;
                    }
                    Some(Err(e)) => {
                        end_reason = Err(format!("直连 WS 读取异常: {e}"));
                        break;
                    }
                    None => {
                        end_reason = Err("直连 WS 数据流已结束".to_owned());
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    let _ = ws_write.close().await;
    end_reason
}

pub async fn run_one_blc_session(
    state: Arc<AppState>,
    cfg: BiliConfig,
    reload_rx: &mut watch::Receiver<u64>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let parsed = normalize_blc_endpoint(&cfg.blc_url)?;
    let mut key_type = cfg.blc_key_type.clone();
    let mut room_id = cfg.room_id;
    let mut auth_code = cfg.auth_code.clone();

    let chosen_missing = match key_type {
        BlcKeyType::AuthCode => auth_code.trim().is_empty(),
        BlcKeyType::RoomId => room_id <= 0,
    };
    if chosen_missing {
        if let Some((inf_type, inf_val)) = parsed.inferred_key {
            key_type = inf_type.clone();
            match inf_type {
                BlcKeyType::AuthCode => auth_code = inf_val,
                BlcKeyType::RoomId => {
                    if let Ok(n) = inf_val.parse::<i64>() {
                        room_id = n;
                    }
                }
            }
        }
    }

    let join_payload = build_blc_join_payload(&key_type, room_id, &auth_code)?;

    state.set_bili_status(BiliConnState::Connecting);
    let (ws_stream, _) = tokio::time::timeout(Duration::from_secs(10), connect_async(&parsed.ws_url))
        .await
        .map_err(|_| format!("连接 BLCdanmu 超时 ({})", parsed.ws_url))?
        .map_err(|e| format!("连接 BLCdanmu 失败 ({}): {e}", parsed.ws_url))?;
    let (mut ws_write, mut ws_read) = ws_stream.split();

    if let Err(e) = ws_write.send(Message::Text(join_payload.into())).await {
        return Err(format!("向 BLCdanmu 发送加入房间请求失败: {e}"));
    }

    let (status_room_id, label) = match key_type {
        BlcKeyType::RoomId => (room_id, format!("房间 {room_id}")),
        BlcKeyType::AuthCode => (0, "身份码连接".to_owned()),
    };

    state.set_bili_status(BiliConnState::Connected {
        source: "blc".to_owned(),
        room_id: status_room_id,
        anchor_name: label.clone(),
        game_id: parsed.ws_url.clone(),
    });
    state.push_log(
        "info",
        "BLCdanmu",
        &format!("已连接 BLCdanmu 弹幕流（{label}）"),
    );

    // BLC closes clients after ~15s without heartbeat; send every 10s
    let mut blc_hb = tokio::time::interval(Duration::from_secs(10));
    blc_hb.tick().await;

    let mut end_reason: Result<(), String> = Ok(());
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = reload_rx.changed() => {
                break;
            }
            _ = blc_hb.tick() => {
                if let Err(e) = ws_write.send(Message::Text(blc_heartbeat_payload().into())).await {
                    end_reason = Err(format!("BLCdanmu 心跳发送失败: {e}"));
                    break;
                }
            }
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Text(txt))) => {
                        match parse_blc_event(&txt) {
                            BlcEvent::Danmaku(dm) => {
                                if dm.is_super_chat && !cfg.enable_super_chat {
                                    continue;
                                }
                                state.handle_danmaku(dm);
                            }
                            BlcEvent::FatalError(err) => {
                                end_reason = Err(err);
                                break;
                            }
                            BlcEvent::Ignore => {}
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        if let Ok(txt) = std::str::from_utf8(&bytes) {
                            match parse_blc_event(txt) {
                                BlcEvent::Danmaku(dm) => {
                                    if dm.is_super_chat && !cfg.enable_super_chat {
                                        continue;
                                    }
                                    state.handle_danmaku(dm);
                                }
                                BlcEvent::FatalError(err) => {
                                    end_reason = Err(err);
                                    break;
                                }
                                BlcEvent::Ignore => {}
                            }
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        let _ = ws_write.send(Message::Pong(p)).await;
                    }
                    Some(Ok(Message::Close(_))) => {
                        end_reason = Err("BLCdanmu WebSocket 连接已关闭".to_owned());
                        break;
                    }
                    Some(Err(e)) => {
                        end_reason = Err(format!("BLCdanmu WS 读取异常: {e}"));
                        break;
                    }
                    None => {
                        end_reason = Err("BLCdanmu WS 数据流已结束".to_owned());
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    let _ = ws_write.close().await;
    end_reason
}

pub async fn run_bili_supervisor(
    state: Arc<AppState>,
    mut reload_rx: watch::Receiver<u64>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let cfg = state.bili_config();
        let (log_tag, res) = match cfg.mode {
            BiliMode::Manual => {
                state.set_bili_status(BiliConnState::Disabled);
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() { break; }
                    }
                    _ = reload_rx.changed() => {}
                }
                continue;
            }
            BiliMode::Direct => (
                "B站直连",
                run_one_direct_session(
                    Arc::clone(&state),
                    cfg.clone(),
                    &mut reload_rx,
                    &mut shutdown_rx,
                )
                .await,
            ),
            BiliMode::Blc => (
                "BLCdanmu",
                run_one_blc_session(
                    Arc::clone(&state),
                    cfg.clone(),
                    &mut reload_rx,
                    &mut shutdown_rx,
                )
                .await,
            ),
            BiliMode::OpenLive => (
                "B站OpenLive",
                run_one_openlive_session(
                    Arc::clone(&state),
                    cfg.clone(),
                    &mut reload_rx,
                    &mut shutdown_rx,
                )
                .await,
            ),
        };

        if *shutdown_rx.borrow() {
            break;
        }
        if let Err(err) = res {
            state.set_bili_status(BiliConnState::Error {
                message: err.clone(),
            });
            state.push_log("warn", log_tag, &err);
            let delay = cfg.reconnect_delay_secs.max(1);
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() { break; }
                }
                _ = reload_rx.changed() => {}
            }
        }
    }
}
