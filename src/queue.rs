use crate::bili_client::BiliConnState;
use crate::bili_proto::IncomingDanmaku;
use crate::chuni_client::ChuniClient;
use crate::config::{
    clamp_banner_offset, guard_meets_min, normalize_banner_align, normalize_banner_position,
    AppConfig, BannerConfigPatch, BiliConfig, BiliConfigPatch, BiliMode, BlcKeyType, QueueRules,
};
use crate::search::{SearchMatch, SongIndex};
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

const MAX_EVENT_LOGS: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiffOption {
    pub key: String,
    pub label: String,
    pub lv: String,
    pub box_class: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueItem {
    pub uid: u64,
    pub music_id: i32,
    pub title: String,
    pub artist: String,
    pub ver_name: String,
    pub difficulty: String,
    pub diff_label: String,
    pub box_class: String,
    pub box_level: String,
    pub available_diffs: Vec<DiffOption>,
    pub requester_id: String,
    pub requester_name: String,
    pub guard_level: u8,
    pub medal_level: u8,
    pub is_sc: bool,
    pub sc_price: f64,
    pub source_msg: String,
    pub requested_at: String,
}

const CANONICAL_DIFFS: [(&str, &str, &str, &str); 6] = [
    ("basic", "BASIC", "box-basic", ""),
    ("advanced", "ADV", "box-adv", ""),
    ("expert", "EXP", "box-exp", ""),
    ("master", "MAS", "box-mas", ""),
    ("ultima", "ULT", "box-ult", ""),
    ("worldsend", "WE", "box-we", "WE"),
];

pub fn normalize_diff_key(raw: &str) -> Option<&'static str> {
    let stripped = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '[' | ']' | '(' | ')' | '【' | '】' | '（' | '）'))
        .trim()
        .to_lowercase();
    match stripped.as_str() {
        "basic" | "bas" | "绿" | "绿谱" | "绿标" | "初级" => Some("basic"),
        "advanced" | "adv" | "黄" | "黄谱" | "黄标" | "中级" => Some("advanced"),
        "expert" | "exp" | "红" | "红谱" | "红标" | "高级" => Some("expert"),
        "master" | "mas" | "紫" | "紫谱" | "紫标" | "大师" => Some("master"),
        "ultima" | "ult" | "黑" | "黑谱" | "黑标" => Some("ultima"),
        "worldsend" | "world's end" | "we" | "彩" | "彩谱" | "世界末日" => Some("worldsend"),
        _ => None,
    }
}

pub fn diff_display_label(key: &str) -> &'static str {
    match key {
        "basic" => "BASIC",
        "advanced" => "ADV",
        "expert" => "EXP",
        "master" => "MAS",
        "ultima" => "ULT",
        "worldsend" => "WE",
        _ => "MAS",
    }
}

pub fn available_diffs(diffs: &serde_json::Value) -> Vec<DiffOption> {
    let mut out = Vec::new();
    for (key, label, box_class, fallback_lv) in CANONICAL_DIFFS {
        let Some(d) = diffs.get(key) else {
            continue;
        };
        if d.is_null() {
            continue;
        }
        let lv = d
            .get("lv")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_lv)
            .to_owned();
        out.push(DiffOption {
            key: key.to_owned(),
            label: label.to_owned(),
            lv,
            box_class: box_class.to_owned(),
        });
    }
    out
}

pub fn resolve_box_theme(
    diffs: &serde_json::Value,
    preferred_diff: Option<&str>,
) -> (DiffOption, bool) {
    let opts = available_diffs(diffs);
    if opts.is_empty() {
        return (
            DiffOption {
                key: "basic".to_owned(),
                label: "BASIC".to_owned(),
                lv: String::new(),
                box_class: "box-basic".to_owned(),
            },
            preferred_diff.is_none(),
        );
    }

    if let Some(pref_raw) = preferred_diff {
        if let Some(req_key) = normalize_diff_key(pref_raw) {
            if let Some(found) = opts.iter().find(|o| o.key == req_key) {
                return (found.clone(), true);
            }
            return (opts.last().unwrap().clone(), false);
        }
    }

    (opts.last().unwrap().clone(), true)
}

pub fn compute_box_theme(diffs: &serde_json::Value) -> (String, String) {
    let (opt, _) = resolve_box_theme(diffs, None);
    (opt.box_class, opt.lv)
}

pub fn extract_difficulty_candidates(query: &str) -> Vec<(String, &'static str)> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut candidates: Vec<(String, &'static str)> = Vec::new();
    let mut push_unique = |song_part: &str, diff_key: &'static str| {
        let cleaned = song_part.trim();
        if cleaned.is_empty() {
            return;
        }
        if !candidates
            .iter()
            .any(|(s, d)| s == cleaned && *d == diff_key)
        {
            candidates.push((cleaned.to_owned(), diff_key));
        }
    };

    // 1. Trailing token split by whitespace or '/'
    if let Some((pos, ch)) = trimmed
        .char_indices()
        .rev()
        .find(|&(_, c)| c.is_whitespace() || c == '/')
    {
        let head = trimmed[..pos].trim();
        let tail = trimmed[pos + ch.len_utf8()..].trim();
        if let Some(dk) = normalize_diff_key(tail) {
            push_unique(head, dk);
        }
    }

    // 2. Leading token split by whitespace or '/'
    if let Some((pos, ch)) = trimmed
        .char_indices()
        .find(|&(_, c)| c.is_whitespace() || c == '/')
    {
        let head = trimmed[..pos].trim();
        let tail = trimmed[pos + ch.len_utf8()..].trim();
        if let Some(dk) = normalize_diff_key(head) {
            push_unique(tail, dk);
        }
    }

    // 3. Explicit unspaced Chinese suffix/prefix (e.g. "千本樱红谱", "紫谱千本樱")
    const EXPLICIT_CN: [(&str, &str); 6] = [
        ("绿谱", "basic"),
        ("黄谱", "advanced"),
        ("红谱", "expert"),
        ("紫谱", "master"),
        ("黑谱", "ultima"),
        ("彩谱", "worldsend"),
    ];
    for (tag, dk) in EXPLICIT_CN {
        if let Some(song_part) = trimmed.strip_suffix(tag) {
            push_unique(song_part, dk);
        }
        if let Some(song_part) = trimmed.strip_prefix(tag) {
            push_unique(song_part, dk);
        }
    }

    candidates
}

#[derive(Debug, Clone, Serialize)]
pub struct EventLogEntry {
    pub ts: String,
    pub level: String,
    pub user: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestFeedback {
    pub seq: u64,
    pub ok: bool,
    pub user: String,
    pub message: String,
    pub ts_ms: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct GameRuntimeStatus {
    pub connected: bool,
    pub in_select: bool,
    pub cur_music_id: i32,
    pub cur_song_title: String,
    pub song_count: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BiliConfigRedacted {
    pub mode: BiliMode,
    pub room_id: i64,
    pub has_cookie: bool,
    pub blc_url: String,
    pub blc_key_type: BlcKeyType,
    pub api_base: String,
    pub access_key_id: String,
    pub has_secret: bool,
    pub app_id: i64,
    pub has_auth_code: bool,
    pub enable_super_chat: bool,
    pub reconnect_delay_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub accepting: bool,
    pub current: Option<QueueItem>,
    pub history: Vec<QueueItem>,
    pub queue: Vec<QueueItem>,
    pub game: GameRuntimeStatus,
    pub bili: BiliConnState,
    pub rules: QueueRules,
    pub bili_config: BiliConfigRedacted,
    pub last_feedback: Option<RequestFeedback>,
    pub events: Vec<EventLogEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DanmakuOutcome {
    pub accepted: bool,
    pub ignored: bool,
    pub reason: String,
    pub item: Option<QueueItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JumpActionResult {
    pub ok: bool,
    pub code: String,
    pub message: String,
    pub item: Option<QueueItem>,
}

struct QueueState {
    accepting: bool,
    current: Option<QueueItem>,
    history: VecDeque<QueueItem>,
    items: VecDeque<QueueItem>,
    user_last_req: HashMap<String, Instant>,
    last_global_req: Option<Instant>,
    events: VecDeque<EventLogEntry>,
    last_feedback: Option<RequestFeedback>,
    next_feedback_seq: u64,
    next_uid: u64,
}

impl Default for QueueState {
    fn default() -> Self {
        Self {
            accepting: true,
            current: None,
            history: VecDeque::new(),
            items: VecDeque::new(),
            user_last_req: HashMap::new(),
            last_global_req: None,
            events: VecDeque::with_capacity(MAX_EVENT_LOGS),
            last_feedback: None,
            next_feedback_seq: 1,
            next_uid: 1,
        }
    }
}

pub struct AppState {
    config: RwLock<AppConfig>,
    config_path: Option<PathBuf>,
    index: RwLock<SongIndex>,
    queue: Mutex<QueueState>,
    game_status: RwLock<GameRuntimeStatus>,
    bili_status: RwLock<BiliConnState>,
    sse_tx: broadcast::Sender<String>,
    pub chuni: ChuniClient,
    bili_reload_tx: watch::Sender<u64>,
    jump_op_lock: tokio::sync::Mutex<()>,
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let mut t_chars = text.char_indices();
    let mut end_byte = 0usize;
    for pc in prefix.chars() {
        let (idx, tc) = t_chars.next()?;
        if !tc.to_lowercase().eq(pc.to_lowercase()) {
            return None;
        }
        end_byte = idx + tc.len_utf8();
    }
    Some(&text[end_byte..])
}

pub fn extract_song_query(msg: &str, prefixes: &[String]) -> Option<String> {
    let trimmed = msg.trim();
    if trimmed.is_empty() {
        return None;
    }
    for p in prefixes {
        let p_trim = p.trim();
        if p_trim.is_empty() {
            continue;
        }
        if let Some(rest) = strip_prefix_ci(trimmed, p_trim) {
            let cleaned = rest
                .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：')
                .trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

impl AppState {
    pub fn new(
        cfg: AppConfig,
        config_path: Option<PathBuf>,
        bili_reload_tx: watch::Sender<u64>,
    ) -> Arc<Self> {
        let chuni = ChuniClient::new(&cfg.chuni_picker.base_url);
        let (sse_tx, _) = broadcast::channel(64);
        let init_bili = if cfg.bili.mode == BiliMode::Manual {
            BiliConnState::Disabled
        } else {
            BiliConnState::Connecting
        };
        Arc::new(Self {
            config: RwLock::new(cfg),
            config_path,
            index: RwLock::new(SongIndex::default()),
            queue: Mutex::new(QueueState::default()),
            game_status: RwLock::new(GameRuntimeStatus::default()),
            bili_status: RwLock::new(init_bili),
            sse_tx,
            chuni,
            bili_reload_tx,
            jump_op_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn subscribe_sse(&self) -> broadcast::Receiver<String> {
        self.sse_tx.subscribe()
    }

    pub fn bili_config(&self) -> BiliConfig {
        self.config.read().unwrap().bili.clone()
    }

    pub fn rules(&self) -> QueueRules {
        self.config.read().unwrap().rules.clone()
    }

    pub fn game_data_dir_config(&self) -> String {
        self.config.read().unwrap().chuni_picker.game_data_dir.clone()
    }

    pub fn set_bili_status(&self, st: BiliConnState) {
        {
            let mut w = self.bili_status.write().unwrap();
            *w = st;
        }
        self.broadcast_snapshot();
    }

    pub fn push_log(&self, level: &str, user: &str, message: &str) {
        {
            let mut q = self.queue.lock().unwrap();
            Self::push_log_locked(&mut q, level, user, message);
        }
        self.broadcast_snapshot();
    }

    fn push_log_locked(q: &mut QueueState, level: &str, user: &str, message: &str) {
        if q.events.len() >= MAX_EVENT_LOGS {
            q.events.pop_back();
        }
        q.events.push_front(EventLogEntry {
            ts: Local::now().format("%H:%M:%S").to_string(),
            level: level.to_owned(),
            user: user.to_owned(),
            message: message.to_owned(),
        });
    }

    fn set_feedback_locked(q: &mut QueueState, ok: bool, user: &str, message: String) {
        let seq = q.next_feedback_seq;
        q.next_feedback_seq += 1;
        q.last_feedback = Some(RequestFeedback {
            seq,
            ok,
            user: user.to_owned(),
            message,
            ts_ms: Local::now().timestamp_millis(),
        });
    }

fn redact_blc_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(pos) = trimmed.find("/room/") {
        trimmed[..pos].trim_end_matches('/').to_owned()
    } else {
        trimmed.to_owned()
    }
}

    pub fn snapshot(&self) -> Snapshot {
        let cfg = self.config.read().unwrap().clone();
        let game = self.game_status.read().unwrap().clone();
        let bili = self.bili_status.read().unwrap().clone();
        let q = self.queue.lock().unwrap();
        Snapshot {
            accepting: q.accepting,
            current: q.current.clone(),
            history: q.history.iter().cloned().collect(),
            queue: q.items.iter().cloned().collect(),
            game,
            bili,
            rules: cfg.rules,
            bili_config: BiliConfigRedacted {
                mode: cfg.bili.mode,
                room_id: cfg.bili.room_id,
                has_cookie: !cfg.bili.cookie.is_empty(),
                blc_url: Self::redact_blc_url(&cfg.bili.blc_url),
                blc_key_type: cfg.bili.blc_key_type,
                api_base: cfg.bili.api_base,
                access_key_id: cfg.bili.access_key_id,
                has_secret: !cfg.bili.access_key_secret.is_empty(),
                app_id: cfg.bili.app_id,
                has_auth_code: !cfg.bili.auth_code.is_empty(),
                enable_super_chat: cfg.bili.enable_super_chat,
                reconnect_delay_secs: cfg.bili.reconnect_delay_secs,
            },
            last_feedback: q.last_feedback.clone(),
            events: q.events.iter().cloned().collect(),
        }
    }

    pub fn broadcast_snapshot(&self) {
        if self.sse_tx.receiver_count() > 0 {
            if let Ok(json) = serde_json::to_string(&self.snapshot()) {
                let _ = self.sse_tx.send(json);
            }
        }
    }

    pub fn search_songs(&self, query: &str, limit: usize) -> Vec<SearchMatch> {
        let strict = self.rules().strict_match;
        self.index
            .read()
            .unwrap()
            .search_with_mode(query, limit, strict)
    }

    pub async fn reload_catalog(&self) -> Result<usize, String> {
        let songs = self.chuni.fetch_songs().await?;
        let mut aliases = self.chuni.fetch_aliases().await.unwrap_or_default();
        let aliases_path = self.config.read().unwrap().chuni_picker.aliases_path.clone();
        if aliases.is_empty() || !aliases_path.trim().is_empty() {
            let local_aliases = crate::game_assets::load_local_aliases(&aliases_path);
            for (k, vs) in local_aliases {
                let entry = aliases.entry(k).or_default();
                for v in vs {
                    if !entry.contains(&v) {
                        entry.push(v);
                    }
                }
            }
        }
        let count = songs.len();
        let new_index = SongIndex::build(songs, &aliases);
        {
            let mut idx_w = self.index.write().unwrap();
            *idx_w = new_index;
        }
        {
            let mut gs = self.game_status.write().unwrap();
            gs.song_count = count;
            gs.connected = true;
            gs.last_error = None;
        }
        self.push_log("info", "曲库", &format!("已同步 ChuniPicker 曲库与别名，共 {count} 首"));
        Ok(count)
    }

    pub fn handle_danmaku(&self, dm: IncomingDanmaku) -> DanmakuOutcome {
        let rules = self.rules();
        let query = if let Some(q) = extract_song_query(&dm.msg, &rules.prefixes) {
            q
        } else if dm.is_super_chat && !dm.msg.trim().is_empty() {
            dm.msg.trim().to_owned()
        } else {
            return DanmakuOutcome {
                accepted: false,
                ignored: true,
                reason: "非点歌指令".to_owned(),
                item: None,
            };
        };

        let reject = |reason: &str| -> DanmakuOutcome {
            {
                let mut q = self.queue.lock().unwrap();
                Self::push_log_locked(&mut q, "warn", &dm.uname, reason);
                Self::set_feedback_locked(
                    &mut q,
                    false,
                    &dm.uname,
                    format!("{} 点歌失败：{}", dm.uname, reason),
                );
            }
            self.broadcast_snapshot();
            DanmakuOutcome {
                accepted: false,
                ignored: false,
                reason: reason.to_owned(),
                item: None,
            }
        };

        if rules
            .blocked_users
            .iter()
            .any(|u| u == &dm.user_id || u == &dm.uname)
        {
            return reject("用户已被加入点歌黑名单");
        }

        if !guard_meets_min(dm.guard_level, rules.min_guard_level) {
            return reject("未达到点歌大航海等级门槛");
        }
        if rules.require_medal && dm.medal_level < rules.min_medal_level {
            return reject(&format!("需要至少 {} 级粉丝牌", rules.min_medal_level));
        }

        let (matched, requested_diff): (Option<SearchMatch>, Option<&'static str>) = {
            let idx = self.index.read().unwrap();
            if idx.is_empty() {
                return reject("曲库尚未加载，暂无法匹配曲目");
            }
            let full_match = idx.best_match_for_difficulty(&query, rules.strict_match, None);
            if full_match.as_ref().is_some_and(|m| m.score >= 155) {
                (full_match, None)
            } else {
                let mut diff_hit = None;
                for (song_part, dk) in extract_difficulty_candidates(&query) {
                    if let Some(m) =
                        idx.best_match_for_difficulty(&song_part, rules.strict_match, Some(dk))
                    {
                        diff_hit = Some((m, dk));
                        break;
                    }
                }
                if let Some((m, dk)) = diff_hit {
                    (Some(m), Some(dk))
                } else {
                    (full_match, None)
                }
            }
        };

        let Some(m) = matched else {
            if dm.is_super_chat && extract_song_query(&dm.msg, &rules.prefixes).is_none() {
                return DanmakuOutcome {
                    accepted: false,
                    ignored: true,
                    reason: "SC 未包含有效曲目".to_owned(),
                    item: None,
                };
            }
            return reject(&format!("未找到匹配曲目：「{query}」"));
        };

        if rules.blocked_music_ids.contains(&m.song.id) {
            return reject(&format!("曲目 #{} {} 已被禁止点歌", m.song.id, m.song.title));
        }

        let outcome = {
            let mut q = self.queue.lock().unwrap();
            let reject_locked = |q: &mut QueueState, msg: &str| -> DanmakuOutcome {
                Self::push_log_locked(q, "warn", &dm.uname, msg);
                Self::set_feedback_locked(
                    q,
                    false,
                    &dm.uname,
                    format!("{} 点歌失败：{}", dm.uname, msg),
                );
                DanmakuOutcome {
                    accepted: false,
                    ignored: false,
                    reason: msg.to_owned(),
                    item: None,
                }
            };
            if !q.accepting {
                reject_locked(&mut q, "当前已暂停接受点歌")
            } else if rules.max_queue_len > 0 && q.items.len() >= rules.max_queue_len {
                reject_locked(&mut q, "点歌队列已满")
            } else if rules.dedup_in_queue
                && (q.items.iter().any(|it| it.music_id == m.song.id)
                    || q.current.as_ref().is_some_and(|c| c.music_id == m.song.id))
            {
                let msg = format!("曲目「{}」已在队列中", m.song.title);
                reject_locked(&mut q, &msg)
            } else {
                let user_count = q
                    .items
                    .iter()
                    .filter(|it| it.requester_id == dm.user_id)
                    .count();
                if rules.max_per_user > 0 && user_count >= rules.max_per_user {
                    let msg = format!("每位观众最多同时排队 {} 首", rules.max_per_user);
                    reject_locked(&mut q, &msg)
                } else if rules.global_cooldown_secs > 0
                    && !dm.is_super_chat
                    && q.last_global_req
                        .is_some_and(|t| t.elapsed().as_secs() < rules.global_cooldown_secs)
                {
                    let elapsed = q
                        .last_global_req
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or(0);
                    let rem = rules.global_cooldown_secs.saturating_sub(elapsed).max(1);
                    let msg = format!("全局点歌间隔冷却中，请 {rem} 秒后再试");
                    reject_locked(&mut q, &msg)
                } else if rules.user_cooldown_secs > 0
                    && !dm.is_super_chat
                    && q.user_last_req
                        .get(&dm.user_id)
                        .is_some_and(|t| t.elapsed().as_secs() < rules.user_cooldown_secs)
                {
                    let elapsed = q
                        .user_last_req
                        .get(&dm.user_id)
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or(0);
                    let rem = rules.user_cooldown_secs.saturating_sub(elapsed).max(1);
                    let msg = format!("点歌冷却中，请 {rem} 秒后再试");
                    reject_locked(&mut q, &msg)
                } else {
                    let uid = q.next_uid;
                    q.next_uid += 1;
                    let avail = available_diffs(&m.song.diffs);
                    let (chosen, diff_matched) = resolve_box_theme(&m.song.diffs, requested_diff);
                    let item = QueueItem {
                        uid,
                        music_id: m.song.id,
                        title: m.song.title.clone(),
                        artist: m.song.artist.clone(),
                        ver_name: m.song.ver_name.clone(),
                        difficulty: chosen.key.clone(),
                        diff_label: chosen.label.clone(),
                        box_class: chosen.box_class.clone(),
                        box_level: chosen.lv.clone(),
                        available_diffs: avail,
                        requester_id: dm.user_id.clone(),
                        requester_name: dm.uname.clone(),
                        guard_level: dm.guard_level,
                        medal_level: dm.medal_level,
                        is_sc: dm.is_super_chat,
                        sc_price: dm.sc_price,
                        source_msg: dm.msg.clone(),
                        requested_at: Local::now().format("%H:%M:%S").to_string(),
                    };
                    let now = Instant::now();
                    if q.user_last_req.len() >= 1024 {
                        let prune_secs = rules.user_cooldown_secs.max(60);
                        q.user_last_req
                            .retain(|_, t| t.elapsed().as_secs() < prune_secs);
                    }
                    q.user_last_req.insert(dm.user_id.clone(), now);
                    q.last_global_req = Some(now);
                    if dm.is_super_chat && rules.sc_priority {
                        q.items.push_front(item.clone());
                    } else {
                        q.items.push_back(item.clone());
                    }
                    let tag = if dm.is_super_chat {
                        if rules.sc_priority {
                            " [SC插队]"
                        } else {
                            " [SC]"
                        }
                    } else {
                        ""
                    };
                    let diff_note = match (requested_diff, diff_matched) {
                        (Some(req_dk), false) => format!(
                            "（该曲无 {}，已自动选 {}）",
                            diff_display_label(req_dk),
                            item.diff_label
                        ),
                        _ => String::new(),
                    };
                    let diff_str = if item.box_level.is_empty() {
                        item.diff_label.clone()
                    } else {
                        format!("{} {}", item.diff_label, item.box_level)
                    };
                    Self::push_log_locked(
                        &mut q,
                        "ok",
                        &dm.uname,
                        &format!(
                            "点歌成功{}：#{} {} [{}]{}",
                            tag, item.music_id, item.title, diff_str, diff_note
                        ),
                    );
                    Self::set_feedback_locked(
                        &mut q,
                        true,
                        &dm.uname,
                        format!(
                            "{} 点歌成功：{} [{}]{}{}",
                            dm.uname, item.title, diff_str, tag, diff_note
                        ),
                    );
                    DanmakuOutcome {
                        accepted: true,
                        ignored: false,
                        reason: "已加入队列".to_owned(),
                        item: Some(item),
                    }
                }
            }
        };

        self.broadcast_snapshot();
        outcome
    }

    pub fn add_manual_song(
        &self,
        music_id: Option<i32>,
        query: Option<&str>,
        difficulty: Option<&str>,
    ) -> Result<QueueItem, String> {
        let strict = self.rules().strict_match;
        let (song, parsed_diff): (_, Option<&'static str>) = {
            let idx = self.index.read().unwrap();
            if idx.is_empty() {
                return Err("曲库尚未就绪".to_owned());
            }
            if let Some(id) = music_id {
                let s = idx
                    .get_by_id(id)
                    .cloned()
                    .ok_or_else(|| format!("未找到曲目 #{id}"))?;
                (s, None)
            } else if let Some(q) = query {
                let explicit_dk = difficulty.and_then(normalize_diff_key);
                let full = idx.best_match_for_difficulty(q, strict, explicit_dk);
                if difficulty.is_none() && !full.as_ref().is_some_and(|m| m.score >= 155) {
                    let mut found = None;
                    for (song_part, dk) in extract_difficulty_candidates(q) {
                        if let Some(m) = idx.best_match_for_difficulty(&song_part, strict, Some(dk)) {
                            found = Some((m.song, Some(dk)));
                            break;
                        }
                    }
                    if let Some((s, dk)) = found {
                        (s, dk)
                    } else {
                        (
                            full.map(|m| m.song)
                                .ok_or_else(|| format!("未匹配到曲目：{q}"))?,
                            None,
                        )
                    }
                } else {
                    (
                        full.map(|m| m.song)
                            .ok_or_else(|| format!("未匹配到曲目：{q}"))?,
                        None,
                    )
                }
            } else {
                return Err("需要提供 music_id 或 query".to_owned());
            }
        };

        let effective_diff = difficulty.or(parsed_diff);
        let item = {
            let mut q = self.queue.lock().unwrap();
            let uid = q.next_uid;
            q.next_uid += 1;
            let avail = available_diffs(&song.diffs);
            let (chosen, _) = resolve_box_theme(&song.diffs, effective_diff);
            let item = QueueItem {
                uid,
                music_id: song.id,
                title: song.title,
                artist: song.artist,
                ver_name: song.ver_name,
                difficulty: chosen.key,
                diff_label: chosen.label,
                box_class: chosen.box_class,
                box_level: chosen.lv,
                available_diffs: avail,
                requester_id: "host".to_owned(),
                requester_name: "主播手动".to_owned(),
                guard_level: 0,
                medal_level: 0,
                is_sc: false,
                sc_price: 0.0,
                source_msg: "手动添加".to_owned(),
                requested_at: Local::now().format("%H:%M:%S").to_string(),
            };
            q.items.push_back(item.clone());
            let diff_str = if item.box_level.is_empty() {
                item.diff_label.clone()
            } else {
                format!("{} {}", item.diff_label, item.box_level)
            };
            Self::push_log_locked(
                &mut q,
                "info",
                "主播手动",
                &format!("添加曲目：#{} {} [{}]", item.music_id, item.title, diff_str),
            );
            item
        };
        self.broadcast_snapshot();
        Ok(item)
    }

    pub fn set_item_difficulty(&self, uid: u64, diff_key: &str) -> Result<QueueItem, String> {
        let req_key =
            normalize_diff_key(diff_key).ok_or_else(|| format!("无效难度标识：{diff_key}"))?;
        let updated = {
            let mut q = self.queue.lock().unwrap();
            let target = if let Some(pos) = q.items.iter().position(|it| it.uid == uid) {
                &mut q.items[pos]
            } else if let Some(cur) = q.current.as_mut().filter(|it| it.uid == uid) {
                cur
            } else {
                return Err("队列中未找到该条目".to_owned());
            };

            let opt = target
                .available_diffs
                .iter()
                .find(|d| d.key == req_key)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "曲目「{}」不包含 {} 难度",
                        target.title,
                        diff_display_label(req_key)
                    )
                })?;

            target.difficulty = opt.key;
            target.diff_label = opt.label;
            target.box_class = opt.box_class;
            target.box_level = opt.lv;
            let cloned = target.clone();
            let diff_str = if cloned.box_level.is_empty() {
                cloned.diff_label.clone()
            } else {
                format!("{} {}", cloned.diff_label, cloned.box_level)
            };
            Self::push_log_locked(
                &mut q,
                "info",
                "主播操作",
                &format!("已切换 #{} {} 难度为 {}", cloned.music_id, cloned.title, diff_str),
            );
            cloned
        };
        self.broadcast_snapshot();
        Ok(updated)
    }

    async fn execute_jump(&self, item: QueueItem) -> JumpActionResult {
        match self.chuni.request_jump(item.music_id).await {
            Ok(resp) => {
                let level = if resp.ok { "ok" } else { "warn" };
                let msg = format!(
                    "跳转 #{} {} -> {}",
                    item.music_id, item.title, resp.message
                );
                self.push_log(level, &item.requester_name, &msg);
                JumpActionResult {
                    ok: resp.ok,
                    code: resp.code,
                    message: resp.message,
                    item: Some(item),
                }
            }
            Err(err) => {
                self.push_log("err", &item.requester_name, &err);
                JumpActionResult {
                    ok: false,
                    code: "REQUEST_ERROR".to_owned(),
                    message: err,
                    item: Some(item),
                }
            }
        }
    }

    fn push_history_locked(q: &mut QueueState, item: QueueItem, max_hist: usize) {
        if max_hist == 0 {
            return;
        }
        q.history.push_back(item);
        while q.history.len() > max_hist {
            q.history.pop_front();
        }
    }

    pub async fn jump_next(&self) -> Result<JumpActionResult, String> {
        let _op = self.jump_op_lock.lock().await;
        let max_hist = self.rules().max_history_len;
        let candidate = {
            let q = self.queue.lock().unwrap();
            q.items.front().cloned().ok_or_else(|| "当前队列为空".to_owned())?
        };
        let res = self.execute_jump(candidate.clone()).await;
        if res.ok {
            {
                let mut q = self.queue.lock().unwrap();
                let removed = if q.items.front().is_some_and(|it| it.uid == candidate.uid) {
                    q.items.pop_front()
                } else if let Some(pos) = q.items.iter().position(|it| it.uid == candidate.uid) {
                    q.items.remove(pos)
                } else {
                    None
                };
                if let Some(item) = removed {
                    if let Some(old_cur) = q.current.take() {
                        Self::push_history_locked(&mut q, old_cur, max_hist);
                    }
                    q.current = Some(item);
                }
            }
            self.broadcast_snapshot();
        }
        Ok(res)
    }

    pub async fn jump_prev(&self) -> Result<JumpActionResult, String> {
        let _op = self.jump_op_lock.lock().await;
        let candidate = {
            let q = self.queue.lock().unwrap();
            q.history
                .back()
                .cloned()
                .ok_or_else(|| "没有上一首历史记录".to_owned())?
        };
        let res = self.execute_jump(candidate.clone()).await;
        if res.ok {
            {
                let mut q = self.queue.lock().unwrap();
                let removed = if q.history.back().is_some_and(|it| it.uid == candidate.uid) {
                    q.history.pop_back()
                } else if let Some(pos) = q.history.iter().position(|it| it.uid == candidate.uid) {
                    q.history.remove(pos)
                } else {
                    None
                };
                if let Some(prev) = removed {
                    if let Some(old_cur) = q.current.take() {
                        q.items.push_front(old_cur);
                    }
                    q.current = Some(prev);
                }
            }
            self.broadcast_snapshot();
        }
        Ok(res)
    }

    pub async fn jump_item(&self, uid: u64) -> Result<JumpActionResult, String> {
        let _op = self.jump_op_lock.lock().await;
        let max_hist = self.rules().max_history_len;
        let candidate = {
            let q = self.queue.lock().unwrap();
            q.items
                .iter()
                .find(|it| it.uid == uid)
                .cloned()
                .ok_or_else(|| "队列中未找到该条目".to_owned())?
        };
        let res = self.execute_jump(candidate.clone()).await;
        if res.ok {
            {
                let mut q = self.queue.lock().unwrap();
                if let Some(pos) = q.items.iter().position(|it| it.uid == uid) {
                    if let Some(item) = q.items.remove(pos) {
                        if let Some(old_cur) = q.current.take() {
                            Self::push_history_locked(&mut q, old_cur, max_hist);
                        }
                        q.current = Some(item);
                    }
                }
            }
            self.broadcast_snapshot();
        }
        Ok(res)
    }

    pub async fn retry_current(&self) -> Result<JumpActionResult, String> {
        let _op = self.jump_op_lock.lock().await;
        let cur = {
            let q = self.queue.lock().unwrap();
            q.current.clone().ok_or_else(|| "当前没有已切曲目".to_owned())?
        };
        Ok(self.execute_jump(cur).await)
    }

    pub fn move_top(&self, uid: u64) -> bool {
        let ok = {
            let mut q = self.queue.lock().unwrap();
            if let Some(pos) = q.items.iter().position(|it| it.uid == uid) {
                if let Some(item) = q.items.remove(pos) {
                    q.items.push_front(item);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if ok {
            self.broadcast_snapshot();
        }
        ok
    }

    pub fn remove_item(&self, uid: u64) -> bool {
        let ok = {
            let mut q = self.queue.lock().unwrap();
            if let Some(pos) = q.items.iter().position(|it| it.uid == uid) {
                q.items.remove(pos);
                true
            } else {
                false
            }
        };
        if ok {
            self.broadcast_snapshot();
        }
        ok
    }

    pub fn clear_queue(&self) {
        {
            let mut q = self.queue.lock().unwrap();
            q.items.clear();
            Self::push_log_locked(&mut q, "info", "主播操作", "已清空点歌队列");
        }
        self.broadcast_snapshot();
    }

    pub fn set_accepting(&self, accepting: bool) {
        {
            let mut q = self.queue.lock().unwrap();
            q.accepting = accepting;
            let text = if accepting { "已恢复接受弹幕点歌" } else { "已暂停接受弹幕点歌" };
            Self::push_log_locked(&mut q, "info", "主播操作", text);
        }
        self.broadcast_snapshot();
    }

    pub fn update_rules(&self, mut new_rules: QueueRules) -> Result<(), String> {
        new_rules.max_queue_len = new_rules.max_queue_len.clamp(1, 50);
        new_rules.max_history_len = new_rules.max_history_len.min(50);
        new_rules.max_per_user = new_rules.max_per_user.min(50);
        new_rules.prefixes = new_rules
            .prefixes
            .into_iter()
            .map(|p| p.trim().chars().take(64).collect::<String>())
            .filter(|p| !p.is_empty())
            .take(32)
            .collect();
        new_rules.blocked_users.truncate(500);
        new_rules.blocked_music_ids.truncate(2000);
        new_rules.banner_text = new_rules.banner_text.trim().chars().take(500).collect();
        new_rules.card_style = if new_rules.card_style.eq_ignore_ascii_case("flat") {
            "flat".to_owned()
        } else {
            "arcade".to_owned()
        };
        new_rules.banner_position = normalize_banner_position(&new_rules.banner_position);
        new_rules.banner_align = normalize_banner_align(&new_rules.banner_align);
        new_rules.banner_offset_x = clamp_banner_offset(new_rules.banner_offset_x);
        new_rules.banner_offset_y = clamp_banner_offset(new_rules.banner_offset_y);
        let snapshot_cfg = {
            let mut cfg = self.config.write().unwrap();
            cfg.rules = new_rules;
            cfg.clone()
        };
        if let Some(path) = &self.config_path {
            snapshot_cfg.save(path)?;
        }
        self.push_log("info", "系统", "已更新点歌规则配置");
        Ok(())
    }

    pub fn update_banner_config(&self, patch: BannerConfigPatch) -> Result<QueueRules, String> {
        let snapshot_cfg = {
            let mut cfg = self.config.write().unwrap();
            cfg.rules.banner_enabled = patch.banner_enabled;
            cfg.rules.banner_text = patch.banner_text.trim().chars().take(500).collect();
            cfg.rules.banner_position = normalize_banner_position(&patch.banner_position);
            cfg.rules.banner_align = normalize_banner_align(&patch.banner_align);
            cfg.rules.banner_offset_x = clamp_banner_offset(patch.banner_offset_x);
            cfg.rules.banner_offset_y = clamp_banner_offset(patch.banner_offset_y);
            cfg.clone()
        };
        if let Some(path) = &self.config_path {
            snapshot_cfg.save(path)?;
        }
        self.push_log("info", "界面", "已更新四宫格点歌规则横幅设置");
        Ok(snapshot_cfg.rules)
    }

    pub fn set_card_style(&self, style: &str) -> Result<String, String> {
        let applied = if style.eq_ignore_ascii_case("flat") {
            "flat".to_owned()
        } else {
            "arcade".to_owned()
        };
        let snapshot_cfg = {
            let mut cfg = self.config.write().unwrap();
            cfg.rules.card_style = applied.clone();
            cfg.clone()
        };
        if let Some(path) = &self.config_path {
            snapshot_cfg.save(path)?;
        }
        let label = if applied == "flat" {
            "扁平风格"
        } else {
            "街机风格"
        };
        self.push_log("info", "界面", &format!("点歌卡片已切换为：{label}"));
        Ok(applied)
    }

    pub fn update_bili_config(&self, patch: BiliConfigPatch) -> Result<(), String> {
        let valid_api_base = match patch.api_base.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {
                if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err("OpenLive API 地址包含非法字符".to_owned());
                }
                let parsed = reqwest::Url::parse(s)
                    .map_err(|_| "OpenLive API 地址格式无效".to_owned())?;
                if !parsed.username().is_empty() || parsed.password().is_some() {
                    return Err("OpenLive API 地址不允许包含认证信息".to_owned());
                }
                let host = parsed.host_str().unwrap_or("");
                let is_local_http = parsed.scheme() == "http"
                    && (host.eq_ignore_ascii_case("localhost")
                        || host == "127.0.0.1"
                        || host == "[::1]");
                if !(parsed.scheme() == "https" && !host.is_empty()) && !is_local_http {
                    return Err("OpenLive API 地址必须是 https:// 或本机测试地址".to_owned());
                }
                Some(s.to_owned())
            }
            _ => None,
        };
        let (valid_blc_url, inferred_blc_auth) = match patch.blc_url.as_deref().map(str::trim) {
            Some(s) if !s.is_empty() => {
                if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err("BLCdanmu 地址包含非法字符".to_owned());
                }
                let parsed = crate::bili_proto::normalize_blc_endpoint(s)?;
                let extracted_code = match parsed.inferred_key {
                    Some((crate::config::BlcKeyType::AuthCode, code)) if !code.is_empty() => {
                        Some(code)
                    }
                    _ => None,
                };
                (Some(Self::redact_blc_url(s)), extracted_code)
            }
            _ => (None, None),
        };

        let snapshot_cfg = {
            let mut cfg = self.config.write().unwrap();
            cfg.bili.mode = patch.mode;
            if let Some(v) = patch.room_id {
                cfg.bili.room_id = v.max(0);
            }
            if patch.clear_cookie == Some(true) {
                cfg.bili.cookie.clear();
            } else if let Some(v) = patch.cookie {
                if !v.trim().is_empty() {
                    cfg.bili.cookie = v.trim().to_owned();
                }
            }
            if let Some(s) = valid_blc_url {
                cfg.bili.blc_url = s;
            }
            if let Some(v) = patch.blc_key_type {
                cfg.bili.blc_key_type = v;
            }
            if let Some(s) = valid_api_base {
                cfg.bili.api_base = s;
            }
            if let Some(v) = patch.access_key_id {
                cfg.bili.access_key_id = v.trim().to_owned();
            }
            if let Some(v) = patch.access_key_secret {
                if !v.trim().is_empty() {
                    cfg.bili.access_key_secret = v.trim().to_owned();
                }
            }
            if let Some(v) = patch.app_id {
                cfg.bili.app_id = v;
            }
            if let Some(v) = patch.auth_code.filter(|s| !s.trim().is_empty()) {
                cfg.bili.auth_code = v.trim().to_owned();
            } else if let Some(code) = inferred_blc_auth {
                cfg.bili.auth_code = code;
            }
            if let Some(v) = patch.enable_super_chat {
                cfg.bili.enable_super_chat = v;
            }
            cfg.clone()
        };
        if let Some(path) = &self.config_path {
            snapshot_cfg.save(path)?;
        }
        let next = *self.bili_reload_tx.borrow() + 1;
        let _ = self.bili_reload_tx.send(next);
        let msg = if snapshot_cfg.bili.mode == BiliMode::Manual {
            "已切换为仅本地/手动模式（已断开 B 站连接）"
        } else {
            "已更新 B 站连接配置并重新加载连接"
        };
        self.push_log("info", "系统", msg);
        Ok(())
    }
}

pub async fn run_chuni_poller(state: Arc<AppState>, mut shutdown_rx: watch::Receiver<bool>) {
    let mut prev_in_select = false;
    let mut prev_connected = false;
    let mut warned_no_hook = false;
    let mut last_catalog_try: Option<Instant> = None;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let need_catalog = state.index.read().unwrap().is_empty();
        if need_catalog && last_catalog_try.map_or(true, |t| t.elapsed() >= Duration::from_secs(3)) {
            last_catalog_try = Some(Instant::now());
            if let Err(err) = state.reload_catalog().await {
                let mut gs = state.game_status.write().unwrap();
                gs.connected = false;
                gs.last_error = Some(err);
                drop(gs);
                state.broadcast_snapshot();
            }
        }

        match state.chuni.fetch_status().await {
            Ok(st) => {
                if !prev_connected && !state.index.read().unwrap().is_empty() {
                    let _ = state.reload_catalog().await;
                }
                prev_connected = true;

                if st.hook_installed == Some(false) {
                    if !warned_no_hook {
                        warned_no_hook = true;
                        state.push_log(
                            "warn",
                            "系统",
                            "已连接 ChuniPicker，但游戏选歌 Hook 未安装（请确认游戏版本或检查 AppleChu 日志）",
                        );
                    }
                } else if st.hook_installed == Some(true) {
                    warned_no_hook = false;
                }

                let song_count = state.index.read().unwrap().len();
                let cur_title = st
                    .cur_song
                    .as_ref()
                    .map(|s| s.title.clone())
                    .unwrap_or_default();
                let changed = {
                    let mut gs = state.game_status.write().unwrap();
                    let diff = !gs.connected
                        || gs.in_select != st.in_select
                        || gs.cur_music_id != st.cur_music_id
                        || gs.cur_song_title != cur_title
                        || gs.song_count != song_count
                        || gs.last_error.is_some();
                    gs.connected = true;
                    gs.in_select = st.in_select;
                    gs.cur_music_id = st.cur_music_id;
                    gs.cur_song_title = cur_title;
                    gs.song_count = song_count;
                    gs.last_error = None;
                    diff
                };
                if changed {
                    state.broadcast_snapshot();
                }

                let auto_jump = state.rules().auto_jump_on_select;
                let has_queued = !state.queue.lock().unwrap().items.is_empty();
                if auto_jump && !prev_in_select && st.in_select && has_queued {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    let _ = state.jump_next().await;
                }
                prev_in_select = st.in_select;
            }
            Err(err) => {
                prev_in_select = false;
                prev_connected = false;
                warned_no_hook = false;
                let changed = {
                    let mut gs = state.game_status.write().unwrap();
                    let diff = gs.connected || gs.last_error.as_deref() != Some(&err);
                    gs.connected = false;
                    gs.in_select = false;
                    gs.last_error = Some(err);
                    diff
                };
                if changed {
                    state.broadcast_snapshot();
                }
            }
        }

        let interval_ms = state
            .config
            .read()
            .unwrap()
            .chuni_picker
            .poll_interval_ms
            .clamp(150, 5000);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(interval_ms)) => {}
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chuni_client::CatalogSong;

    #[test]
    fn command_extraction_and_queue_rules_work() {
        let prefixes = vec!["点歌".to_owned(), "!点歌".to_owned()];
        assert_eq!(
            extract_song_query("点歌 千本樱", &prefixes).as_deref(),
            Some("千本樱")
        );
        assert_eq!(
            extract_song_query("!点歌：#18", &prefixes).as_deref(),
            Some("#18")
        );
        assert!(extract_song_query("主播打得好", &prefixes).is_none());

        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.rules.user_cooldown_secs = 60;
        let state = AppState::new(cfg, None, tx);
        {
            let mut w = state.index.write().unwrap();
            *w = SongIndex::build(
                vec![
                    CatalogSong {
                        id: 18,
                        title: "千本桜".to_owned(),
                        ..Default::default()
                    },
                    CatalogSong {
                        id: 196,
                        title: "FREEDOM DiVE".to_owned(),
                        ..Default::default()
                    },
                ],
                &HashMap::new(),
            );
        }

        let r1 = state.handle_danmaku(IncomingDanmaku {
            user_id: "u1".to_owned(),
            uname: "观众1".to_owned(),
            msg: "点歌 千本桜".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 1,
        });
        assert!(r1.accepted);

        // Cooldown blocks normal second request
        let r2 = state.handle_danmaku(IncomingDanmaku {
            user_id: "u1".to_owned(),
            uname: "观众1".to_owned(),
            msg: "点歌 FREEDOM DiVE".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 2,
        });
        assert!(!r2.accepted);

        // SC bypasses cooldown and jumps to queue front
        let r3 = state.handle_danmaku(IncomingDanmaku {
            user_id: "u2".to_owned(),
            uname: "老板".to_owned(),
            msg: "点歌 FREEDOM DiVE".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: true,
            sc_price: 30.0,
            timestamp: 3,
        });
        assert!(r3.accepted);
        let snap = state.snapshot();
        assert_eq!(snap.queue[0].music_id, 196);
        assert_eq!(snap.queue[1].music_id, 18);
    }

    #[tokio::test]
    async fn history_4_plus_upcoming_4_and_prev_next_work() {
        // 1. Verify failed jump preserves all upcoming items
        let (tx_fail, _) = watch::channel(0u64);
        let mut cfg_fail = AppConfig::default();
        cfg_fail.chuni_picker.base_url = "http://127.0.0.1:9".to_owned();
        cfg_fail.rules.max_queue_len = 4;
        cfg_fail.rules.max_history_len = 4;
        let state_fail = AppState::new(cfg_fail, None, tx_fail);
        {
            let mut w = state_fail.index.write().unwrap();
            let songs: Vec<CatalogSong> = (1..=6)
                .map(|i| CatalogSong {
                    id: i,
                    title: format!("Song {i}"),
                    diffs: serde_json::json!({ "master": { "lv": "13+" } }),
                    ..Default::default()
                })
                .collect();
            *w = SongIndex::build(songs, &HashMap::new());
        }
        for i in 1..=4 {
            let res = state_fail.handle_danmaku(IncomingDanmaku {
                user_id: format!("u{i}"),
                uname: format!("观众{i}"),
                msg: format!("点歌 Song {i}"),
                guard_level: 0,
                medal_name: String::new(),
                medal_level: 0,
                is_super_chat: false,
                sc_price: 0.0,
                timestamp: i as i64,
            });
            assert!(res.accepted);
        }
        let fail_jump = state_fail.jump_next().await.unwrap();
        assert!(!fail_jump.ok);
        let snap_after_fail = state_fail.snapshot();
        assert!(snap_after_fail.current.is_none());
        assert_eq!(snap_after_fail.queue.len(), 4);
        assert_eq!(snap_after_fail.queue[0].music_id, 1);

        // 2. Verify successful jumps against a tiny mock /api/request
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock_app = axum::Router::new().route(
            "/api/request",
            axum::routing::post(|axum::Json(body): axum::Json<serde_json::Value>| async move {
                let mid = body["music_id"].as_i64().unwrap_or(0);
                axum::Json(serde_json::json!({
                    "ok": true,
                    "code": "OK_JUMPED",
                    "message": "ok",
                    "music_id": mid
                }))
            }),
        );
        tokio::spawn(async move {
            axum::serve(listener, mock_app).await.unwrap();
        });

        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.chuni_picker.base_url = format!("http://{addr}");
        cfg.rules.max_queue_len = 4;
        cfg.rules.max_history_len = 4;
        let state = AppState::new(cfg, None, tx);
        {
            let mut w = state.index.write().unwrap();
            let songs: Vec<CatalogSong> = (1..=10)
                .map(|i| CatalogSong {
                    id: i,
                    title: format!("Song {i}"),
                    diffs: serde_json::json!({ "master": { "lv": "13+" } }),
                    ..Default::default()
                })
                .collect();
            *w = SongIndex::build(songs, &HashMap::new());
        }

        // Fill upcoming queue up to max_queue_len = 4
        for i in 1..=4 {
            let res = state.handle_danmaku(IncomingDanmaku {
                user_id: format!("u{i}"),
                uname: format!("观众{i}"),
                msg: format!("点歌 Song {i}"),
                guard_level: 0,
                medal_name: String::new(),
                medal_level: 0,
                is_super_chat: false,
                sc_price: 0.0,
                timestamp: i as i64,
            });
            assert!(res.accepted);
        }
        // 5th upcoming request should be rejected while 4 slots are full
        let full_res = state.handle_danmaku(IncomingDanmaku {
            user_id: "u5".to_owned(),
            uname: "观众5".to_owned(),
            msg: "点歌 Song 5".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 5,
        });
        assert!(!full_res.accepted);

        // Advance through songs 1 -> 2 -> 3
        assert!(state.jump_next().await.unwrap().ok);
        assert!(state.jump_next().await.unwrap().ok);
        assert!(state.jump_next().await.unwrap().ok);
        let snap = state.snapshot();
        assert_eq!(snap.current.as_ref().unwrap().music_id, 3);
        assert_eq!(snap.current.as_ref().unwrap().box_class, "box-mas");
        assert_eq!(snap.current.as_ref().unwrap().box_level, "13+");
        assert_eq!(snap.history.len(), 2);
        assert_eq!(snap.history[0].music_id, 1);
        assert_eq!(snap.history[1].music_id, 2);
        assert_eq!(snap.queue.len(), 1);
        assert_eq!(snap.queue[0].music_id, 4);

        // Go back with PgUp (jump_prev): current becomes 2, 3 goes back to front of queue
        assert!(state.jump_prev().await.unwrap().ok);
        let snap2 = state.snapshot();
        assert_eq!(snap2.current.as_ref().unwrap().music_id, 2);
        assert_eq!(snap2.history.len(), 1);
        assert_eq!(snap2.history[0].music_id, 1);
        assert_eq!(snap2.queue[0].music_id, 3);
        assert_eq!(snap2.queue[1].music_id, 4);
    }

    #[test]
    fn difficulty_selection_and_fallback_work() {
        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.rules.user_cooldown_secs = 0;
        cfg.rules.dedup_in_queue = false;
        cfg.rules.max_queue_len = 8;
        cfg.rules.max_per_user = 8;
        let state = AppState::new(cfg, None, tx);

        let mut aliases = HashMap::new();
        aliases.insert("18".to_owned(), vec!["千本樱".to_owned()]);
        aliases.insert("196".to_owned(), vec!["fd".to_owned()]);
        {
            let mut w = state.index.write().unwrap();
            *w = SongIndex::build(
                vec![
                    CatalogSong {
                        id: 18,
                        title: "千本桜".to_owned(),
                        diffs: serde_json::json!({
                            "basic": { "lv": "4" },
                            "advanced": { "lv": "7+" },
                            "expert": { "lv": "10+" },
                            "master": { "lv": "12" }
                        }),
                        ..Default::default()
                    },
                    CatalogSong {
                        id: 196,
                        title: "FREEDOM DiVE".to_owned(),
                        diffs: serde_json::json!({
                            "expert": { "lv": "12+" },
                            "master": { "lv": "14+" },
                            "ultima": { "lv": "15" }
                        }),
                        ..Default::default()
                    },
                ],
                &aliases,
            );
        }

        let make_dm = |uid: &str, msg: &str| IncomingDanmaku {
            user_id: uid.to_owned(),
            uname: uid.to_owned(),
            msg: msg.to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 1,
        };

        // 1. Trailing Chinese difficulty: 红 -> expert
        let r1 = state.handle_danmaku(make_dm("u1", "点歌 千本樱 红"));
        assert!(r1.accepted);
        let it1 = r1.item.unwrap();
        assert_eq!(it1.music_id, 18);
        assert_eq!(it1.difficulty, "expert");
        assert_eq!(it1.diff_label, "EXP");
        assert_eq!(it1.box_class, "box-exp");
        assert_eq!(it1.box_level, "10+");
        assert_eq!(it1.available_diffs.len(), 4);

        // 2. Leading difficulty: 紫谱 -> master
        let r2 = state.handle_danmaku(make_dm("u2", "点歌 紫谱 千本樱"));
        assert!(r2.accepted);
        assert_eq!(r2.item.unwrap().difficulty, "master");

        // 3. Unspaced explicit suffix: 红谱 -> expert
        let r3 = state.handle_danmaku(make_dm("u3", "点歌 千本樱红谱"));
        assert!(r3.accepted);
        assert_eq!(r3.item.unwrap().difficulty, "expert");

        // 4. English shorthand: fd ult -> ultima
        let r4 = state.handle_danmaku(make_dm("u4", "点歌 fd ult"));
        assert!(r4.accepted);
        let it4 = r4.item.unwrap();
        assert_eq!(it4.music_id, 196);
        assert_eq!(it4.difficulty, "ultima");
        assert_eq!(it4.box_class, "box-ult");

        // 5. Unavailable ultima on #18 gracefully falls back to master
        let r5 = state.handle_danmaku(make_dm("u5", "点歌 千本樱 ult"));
        assert!(r5.accepted);
        assert_eq!(r5.item.unwrap().difficulty, "master");

        // 6. Host changes difficulty via set_item_difficulty
        let switched = state.set_item_difficulty(it1.uid, "basic").unwrap();
        assert_eq!(switched.difficulty, "basic");
        assert_eq!(switched.box_class, "box-basic");
        assert_eq!(switched.box_level, "4");
        assert!(state.set_item_difficulty(it1.uid, "ultima").is_err());

        // 7. Banner config update & clamp
        let rules = state
            .update_banner_config(BannerConfigPatch {
                banner_enabled: true,
                banner_text: "  新规则横幅  ".to_owned(),
                banner_position: "bottom".to_owned(),
                banner_align: "right".to_owned(),
                banner_offset_x: 999,
                banner_offset_y: -999,
            })
            .unwrap();
        assert_eq!(rules.banner_text, "新规则横幅");
        assert_eq!(rules.banner_position, "bottom");
        assert_eq!(rules.banner_align, "right");
        assert_eq!(rules.banner_offset_x, 300);
        assert_eq!(rules.banner_offset_y, -300);
    }

    #[test]
    fn request_feedback_tracks_success_and_failure_reasons() {
        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.rules.user_cooldown_secs = 60;
        let state = AppState::new(cfg, None, tx);
        {
            let mut w = state.index.write().unwrap();
            *w = SongIndex::build(
                vec![
                    CatalogSong {
                        id: 18,
                        title: "千本桜".to_owned(),
                        diffs: serde_json::json!({ "expert": { "lv": "10+" }, "master": { "lv": "12" } }),
                        ..Default::default()
                    },
                    CatalogSong {
                        id: 196,
                        title: "FREEDOM DiVE".to_owned(),
                        diffs: serde_json::json!({ "master": { "lv": "14+" } }),
                        ..Default::default()
                    },
                ],
                &HashMap::new(),
            );
        }

        let make_dm = |uid: &str, uname: &str, msg: &str| IncomingDanmaku {
            user_id: uid.to_owned(),
            uname: uname.to_owned(),
            msg: msg.to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 1,
        };

        // 1. Success -> user prefix + song & diff
        let ok_res = state.handle_danmaku(make_dm("u1", "测试小明", "点歌 千本桜 红"));
        assert!(ok_res.accepted);
        let fb1 = state.snapshot().last_feedback.unwrap();
        assert!(fb1.ok);
        assert_eq!(fb1.seq, 1);
        assert!(fb1.message.starts_with("测试小明 点歌成功："));
        assert!(fb1.message.contains("EXP 10+"));

        // 2. Ignored non-request chat -> does not overwrite feedback
        let ign_res = state.handle_danmaku(make_dm("u2", "路人", "主播真强"));
        assert!(ign_res.ignored);
        let fb_after_ign = state.snapshot().last_feedback.unwrap();
        assert_eq!(fb_after_ign.seq, 1);

        // 3. Failure (not found) -> user prefix + failure reason
        let fail_res = state.handle_danmaku(make_dm("u2", "观众B", "点歌 不存在的曲子"));
        assert!(!fail_res.accepted);
        let fb2 = state.snapshot().last_feedback.unwrap();
        assert!(!fb2.ok);
        assert_eq!(fb2.seq, 2);
        assert!(fb2.message.starts_with("观众B 点歌失败："));
        assert!(fb2.message.contains("未找到匹配曲目"));

        // 4. Failure (cooldown) -> user prefix + cooldown reason
        let cd_res = state.handle_danmaku(make_dm("u1", "测试小明", "点歌 FREEDOM DiVE"));
        assert!(!cd_res.accepted);
        let fb3 = state.snapshot().last_feedback.unwrap();
        assert!(!fb3.ok);
        assert_eq!(fb3.seq, 3);
        assert!(fb3.message.starts_with("测试小明 点歌失败："));
        assert!(fb3.message.contains("点歌冷却中"));
    }

    #[test]
    fn worldsend_request_and_global_cooldown_work() {
        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.rules.user_cooldown_secs = 0;
        cfg.rules.global_cooldown_secs = 60;
        cfg.rules.dedup_in_queue = false;
        let state = AppState::new(cfg, None, tx);

        let mut aliases = HashMap::new();
        aliases.insert("18".to_owned(), vec!["千本樱".to_owned()]);
        {
            let mut w = state.index.write().unwrap();
            *w = SongIndex::build(
                vec![
                    CatalogSong {
                        id: 18,
                        title: "千本桜".to_owned(),
                        we: false,
                        diffs: serde_json::json!({ "master": { "lv": "12" } }),
                        ..Default::default()
                    },
                    CatalogSong {
                        id: 8018,
                        title: "千本桜".to_owned(),
                        we: true,
                        we_tag: "狂".to_owned(),
                        diffs: serde_json::json!({ "worldsend": { "lv": "狂", "stars": 4 } }),
                        ..Default::default()
                    },
                ],
                &aliases,
            );
        }

        let make_dm = |uid: &str, msg: &str| IncomingDanmaku {
            user_id: uid.to_owned(),
            uname: uid.to_owned(),
            msg: msg.to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 1,
        };

        // Request WE chart via "彩"
        let we_res = state.handle_danmaku(make_dm("u1", "点歌 千本樱 彩"));
        assert!(we_res.accepted);
        let we_item = we_res.item.unwrap();
        assert_eq!(we_item.music_id, 8018);
        assert_eq!(we_item.difficulty, "worldsend");
        assert_eq!(we_item.box_class, "box-we");
        assert_eq!(we_item.box_level, "狂");

        // Another user within global cooldown -> blocked
        let blocked_res = state.handle_danmaku(make_dm("u2", "点歌 千本樱"));
        assert!(!blocked_res.accepted);
        let fb = state.snapshot().last_feedback.unwrap();
        assert!(!fb.ok);
        assert!(fb.message.contains("全局点歌间隔冷却中"));

        // Disable global cooldown -> another user succeeds on normal chart #18
        let mut r = state.rules();
        r.global_cooldown_secs = 0;
        state.update_rules(r).unwrap();
        let norm_res = state.handle_danmaku(make_dm("u2", "点歌 千本樱"));
        assert!(norm_res.accepted);
        let norm_item = norm_res.item.unwrap();
        assert_eq!(norm_item.music_id, 18);
        assert_eq!(norm_item.difficulty, "master");
    }

    #[test]
    fn fullwidth_space_and_unicode_prefix_never_panic() {
        let cands = extract_difficulty_candidates("千本樱\u{3000}红");
        assert_eq!(cands, vec![("千本樱".to_owned(), "expert")]);

        let cands_lead = extract_difficulty_candidates("紫谱\u{3000}千本樱");
        assert_eq!(cands_lead, vec![("千本樱".to_owned(), "master")]);

        let prefixes = vec!["i".to_owned(), "点歌".to_owned()];
        let _ = extract_song_query("İ\u{3000}千本樱", &prefixes);
        assert_eq!(
            extract_song_query("点歌\u{3000}千本樱\u{3000}红", &prefixes).as_deref(),
            Some("千本樱\u{3000}红")
        );
    }

    #[test]
    fn sc_without_priority_queues_at_back_and_omits_jump_label() {
        let (tx, _) = watch::channel(0u64);
        let mut cfg = AppConfig::default();
        cfg.rules.user_cooldown_secs = 0;
        cfg.rules.sc_priority = false;
        let state = AppState::new(cfg, None, tx);
        {
            let mut w = state.index.write().unwrap();
            *w = SongIndex::build(
                vec![
                    CatalogSong {
                        id: 18,
                        title: "千本桜".to_owned(),
                        diffs: serde_json::json!({ "master": { "lv": "12" } }),
                        ..Default::default()
                    },
                    CatalogSong {
                        id: 196,
                        title: "FREEDOM DiVE".to_owned(),
                        diffs: serde_json::json!({ "master": { "lv": "14+" } }),
                        ..Default::default()
                    },
                ],
                &HashMap::new(),
            );
        }

        let r1 = state.handle_danmaku(IncomingDanmaku {
            user_id: "u1".to_owned(),
            uname: "普通观众".to_owned(),
            msg: "点歌 千本桜".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp: 1,
        });
        assert!(r1.accepted);

        let r2 = state.handle_danmaku(IncomingDanmaku {
            user_id: "u2".to_owned(),
            uname: "SC观众".to_owned(),
            msg: "点歌 FREEDOM DiVE".to_owned(),
            guard_level: 0,
            medal_name: String::new(),
            medal_level: 0,
            is_super_chat: true,
            sc_price: 30.0,
            timestamp: 2,
        });
        assert!(r2.accepted);

        let snap = state.snapshot();
        assert_eq!(snap.queue[0].music_id, 18);
        assert_eq!(snap.queue[1].music_id, 196);
        let fb = snap.last_feedback.unwrap();
        assert!(fb.message.contains("[SC]"));
        assert!(!fb.message.contains("[SC插队]"));
    }

    #[test]
    fn bili_config_validation_rejects_evil_host_and_redacts_blc_auth_code() {
        let (tx, _) = watch::channel(0u64);
        let state = AppState::new(AppConfig::default(), None, tx);

        for bad_api in [
            "http://127.0.0.1.evil.com/v2",
            "http://localhost.evil.com/v2",
            "http://example.com/v2",
            "https://user:pass@live-open.biliapi.com",
        ] {
            let err = state
                .update_bili_config(crate::config::BiliConfigPatch {
                    mode: BiliMode::OpenLive,
                    room_id: None,
                    cookie: None,
                    clear_cookie: None,
                    blc_url: None,
                    blc_key_type: None,
                    api_base: Some(bad_api.to_owned()),
                    access_key_id: None,
                    access_key_secret: None,
                    app_id: None,
                    auth_code: None,
                    enable_super_chat: None,
                })
                .unwrap_err();
            assert!(!err.is_empty());
        }

        state
            .update_bili_config(crate::config::BiliConfigPatch {
                mode: BiliMode::Blc,
                room_id: None,
                cookie: None,
                clear_cookie: None,
                blc_url: Some("http://127.0.0.1:12450/room/SECRET_CODE?roomKeyType=2".to_owned()),
                blc_key_type: Some(crate::config::BlcKeyType::AuthCode),
                api_base: Some("https://live-open.biliapi.com".to_owned()),
                access_key_id: None,
                access_key_secret: None,
                app_id: None,
                auth_code: None,
                enable_super_chat: None,
            })
            .unwrap();

        let snap = state.snapshot();
        assert!(snap.bili_config.has_auth_code);
        assert!(!snap.bili_config.blc_url.contains("SECRET_CODE"));
        assert_eq!(snap.bili_config.blc_url, "http://127.0.0.1:12450");
        assert_eq!(state.bili_config().auth_code, "SECRET_CODE");
    }
}
