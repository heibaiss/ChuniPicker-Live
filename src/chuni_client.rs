use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CatalogSong {
    pub id: i32,
    pub title: String,
    pub sort: String,
    pub artist: String,
    pub ver: i32,
    #[serde(rename = "verName")]
    pub ver_name: String,
    pub cats: Vec<i32>,
    #[serde(rename = "catNames")]
    pub cat_names: Vec<String>,
    pub we: bool,
    #[serde(rename = "weTag")]
    pub we_tag: String,
    #[serde(rename = "weStars")]
    pub we_stars: u8,
    #[serde(rename = "maxConst")]
    pub max_const: f64,
    pub diffs: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct SongsResponse {
    pub count: usize,
    pub songs: Vec<CatalogSong>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CurSongInfo {
    pub id: i32,
    pub title: String,
    pub artist: String,
    #[serde(rename = "verName")]
    pub ver_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GameStatus {
    pub game_running: bool,
    pub in_select: bool,
    pub hook_installed: Option<bool>,
    pub loader: Option<String>,
    pub cur_music_id: i32,
    pub cur_diff: i32,
    pub cur_song: Option<CurSongInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct JumpResponse {
    pub ok: bool,
    pub code: String,
    pub message: String,
    pub music_id: i32,
}

#[derive(Clone)]
pub struct ChuniClient {
    http: Client,
    base_url: String,
}

impl ChuniClient {
    pub fn new(base_url: &str) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(4))
            .no_proxy()
            .build()
            .expect("reqwest client");
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn fetch_songs(&self) -> Result<Vec<CatalogSong>, String> {
        let url = format!("{}/api/songs", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("连接 ChuniPicker 失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("GET /api/songs 返回状态 {}", resp.status()));
        }
        let body = resp
            .json::<SongsResponse>()
            .await
            .map_err(|e| format!("解析 /api/songs 失败: {e}"))?;
        Ok(body.songs)
    }

    pub async fn fetch_aliases(&self) -> Result<HashMap<String, Vec<String>>, String> {
        let url = format!("{}/api/aliases", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("获取别名库失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("GET /api/aliases 返回状态 {}", resp.status()));
        }
        resp.json::<HashMap<String, Vec<String>>>()
            .await
            .map_err(|e| format!("解析 /api/aliases 失败: {e}"))
    }

    pub async fn fetch_status(&self) -> Result<GameStatus, String> {
        let url = format!("{}/api/status", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("轮询状态失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("GET /api/status 返回状态 {}", resp.status()));
        }
        resp.json::<GameStatus>()
            .await
            .map_err(|e| format!("解析 /api/status 失败: {e}"))
    }

    pub async fn fetch_raw(&self, path: &str) -> Result<(String, Vec<u8>), String> {
        let rel = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        let url = format!("{}{rel}", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("GET {rel} 失败: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("GET {rel} 返回状态 {}", resp.status()));
        }
        let ctype = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .to_owned();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取 {rel} 失败: {e}"))?;
        Ok((ctype, bytes.to_vec()))
    }

    pub async fn request_jump(&self, music_id: i32) -> Result<JumpResponse, String> {
        let url = format!("{}/api/request", self.base_url);
        let payload = serde_json::json!({ "music_id": music_id });
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("发送跳歌请求失败: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("POST /api/request 返回 {status}: {text}"));
        }
        resp.json::<JumpResponse>()
            .await
            .map_err(|e| format!("解析 /api/request 响应失败: {e}"))
    }
}
