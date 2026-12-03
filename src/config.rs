use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BiliMode {
    Manual,
    Direct,
    Blc,
    OpenLive,
}

impl Default for BiliMode {
    fn default() -> Self {
        Self::Manual
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BlcKeyType {
    AuthCode,
    RoomId,
}

impl Default for BlcKeyType {
    fn default() -> Self {
        Self::AuthCode
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:18088".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChuniPickerConfig {
    pub base_url: String,
    pub poll_interval_ms: u64,
    pub game_data_dir: String,
    pub aliases_path: String,
}

impl Default for ChuniPickerConfig {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:18080".to_owned(),
            poll_interval_ms: 500,
            game_data_dir: String::new(),
            aliases_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BiliConfig {
    pub mode: BiliMode,
    pub room_id: i64,
    pub cookie: String,
    pub blc_url: String,
    pub blc_key_type: BlcKeyType,
    pub api_base: String,
    pub access_key_id: String,
    pub access_key_secret: String,
    pub app_id: i64,
    pub auth_code: String,
    pub enable_super_chat: bool,
    pub reconnect_delay_secs: u64,
}

impl Default for BiliConfig {
    fn default() -> Self {
        Self {
            mode: BiliMode::Manual,
            room_id: 0,
            cookie: String::new(),
            blc_url: "http://127.0.0.1:12450".to_owned(),
            blc_key_type: BlcKeyType::AuthCode,
            api_base: "https://live-open.biliapi.com".to_owned(),
            access_key_id: String::new(),
            access_key_secret: String::new(),
            app_id: 0,
            auth_code: String::new(),
            enable_super_chat: true,
            reconnect_delay_secs: 5,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BiliConfigPatch {
    pub mode: BiliMode,
    pub room_id: Option<i64>,
    pub cookie: Option<String>,
    pub clear_cookie: Option<bool>,
    pub blc_url: Option<String>,
    pub blc_key_type: Option<BlcKeyType>,
    pub api_base: Option<String>,
    pub access_key_id: Option<String>,
    pub access_key_secret: Option<String>,
    pub app_id: Option<i64>,
    pub auth_code: Option<String>,
    pub enable_super_chat: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueRules {
    pub prefixes: Vec<String>,
    pub max_queue_len: usize,
    pub max_history_len: usize,
    pub max_per_user: usize,
    pub user_cooldown_secs: u64,
    pub global_cooldown_secs: u64,
    pub dedup_in_queue: bool,
    pub strict_match: bool,
    pub enable_global_hotkeys: bool,
    pub card_style: String,
    /// Bilibili guard_level: 0 = 全部观众, 3 = 舰长及以上, 2 = 提督及以上, 1 = 总督
    pub min_guard_level: u8,
    pub require_medal: bool,
    pub min_medal_level: u8,
    pub sc_priority: bool,
    pub auto_jump_on_select: bool,
    pub blocked_music_ids: Vec<i32>,
    pub blocked_users: Vec<String>,
    pub banner_enabled: bool,
    pub banner_text: String,
    pub banner_position: String,
    pub banner_align: String,
    pub banner_offset_x: i32,
    pub banner_offset_y: i32,
}

impl Default for QueueRules {
    fn default() -> Self {
        Self {
            prefixes: vec![
                "点歌".to_owned(),
                "!点歌".to_owned(),
                "！点歌".to_owned(),
                "#点歌".to_owned(),
                "点曲".to_owned(),
            ],
            max_queue_len: 4,
            max_history_len: 4,
            max_per_user: 2,
            user_cooldown_secs: 30,
            global_cooldown_secs: 0,
            dedup_in_queue: true,
            strict_match: true,
            enable_global_hotkeys: true,
            card_style: "arcade".to_owned(),
            min_guard_level: 0,
            require_medal: false,
            min_medal_level: 0,
            sc_priority: true,
            auto_jump_on_select: false,
            blocked_music_ids: Vec::new(),
            blocked_users: Vec::new(),
            banner_enabled: true,
            banner_text: "弹幕发送「点歌 曲名/别名/ID [难度]」即可点歌（例：点歌 千本樱 红）".to_owned(),
            banner_position: "top".to_owned(),
            banner_align: "center".to_owned(),
            banner_offset_x: 0,
            banner_offset_y: 0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BannerConfigPatch {
    pub banner_enabled: bool,
    pub banner_text: String,
    pub banner_position: String,
    pub banner_align: String,
    pub banner_offset_x: i32,
    pub banner_offset_y: i32,
}

pub fn normalize_banner_position(s: &str) -> String {
    if s.trim().eq_ignore_ascii_case("bottom") {
        "bottom".to_owned()
    } else {
        "top".to_owned()
    }
}

pub fn normalize_banner_align(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("left") {
        "left".to_owned()
    } else if trimmed.eq_ignore_ascii_case("right") {
        "right".to_owned()
    } else {
        "center".to_owned()
    }
}

pub fn clamp_banner_offset(v: i32) -> i32 {
    v.clamp(-300, 300)
}

pub fn guard_meets_min(user_guard: u8, min_guard: u8) -> bool {
    match min_guard {
        0 => true,
        3 => matches!(user_guard, 1..=3),
        2 => matches!(user_guard, 1 | 2),
        1 => user_guard == 1,
        _ => true,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub chuni_picker: ChuniPickerConfig,
    pub bili: BiliConfig,
    pub rules: QueueRules,
}

impl AppConfig {
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path).map_err(|e| format!("读取配置失败: {e}"))?;
        toml::from_str::<Self>(&raw).map_err(|e| format!("解析 TOML 配置失败: {e}"))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let txt = toml::to_string_pretty(self).map_err(|e| format!("序列化配置失败: {e}"))?;
        fs::write(path, txt).map_err(|e| format!("写入配置失败: {e}"))
    }
}
