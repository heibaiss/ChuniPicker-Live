use crate::config::BlcKeyType;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use hmac::{Hmac, Mac};
use md5::{Digest as Md5Digest, Md5};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::io::{Read, Write};

pub const HEADER_LEN: usize = 16;
pub const VER_PLAIN: u16 = 0;
pub const VER_HEARTBEAT: u16 = 1;
pub const VER_ZLIB: u16 = 2;
pub const VER_BROTLI: u16 = 3;

pub const OP_HEARTBEAT: u32 = 2;
pub const OP_HEARTBEAT_REPLY: u32 = 3;
pub const OP_SEND_SMS_REPLY: u32 = 5;
pub const OP_AUTH: u32 = 7;
pub const OP_AUTH_REPLY: u32 = 8;

const MAX_DECOMPRESS_BYTES: usize = 4 * 1024 * 1024;
const MAX_DECODE_DEPTH: usize = 4;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct BiliPacket {
    pub proto_ver: u16,
    pub op: u32,
    pub seq: u32,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingDanmaku {
    pub user_id: String,
    pub uname: String,
    pub msg: String,
    pub guard_level: u8,
    pub medal_name: String,
    pub medal_level: u8,
    pub is_super_chat: bool,
    pub sc_price: f64,
    pub timestamp: i64,
}

pub fn sign_openlive_headers(
    access_key_id: &str,
    access_key_secret: &str,
    body: &str,
    timestamp: i64,
    nonce: &str,
) -> BTreeMap<String, String> {
    let mut md5_hasher = Md5::new();
    md5_hasher.update(body.as_bytes());
    let content_md5 = hex::encode(md5_hasher.finalize());

    let mut signed_headers = BTreeMap::new();
    signed_headers.insert("x-bili-accesskeyid".to_owned(), access_key_id.to_owned());
    signed_headers.insert("x-bili-content-md5".to_owned(), content_md5);
    signed_headers.insert("x-bili-signature-method".to_owned(), "HMAC-SHA256".to_owned());
    signed_headers.insert("x-bili-signature-nonce".to_owned(), nonce.to_owned());
    signed_headers.insert("x-bili-signature-version".to_owned(), "1.0".to_owned());
    signed_headers.insert("x-bili-timestamp".to_owned(), timestamp.to_string());

    let canonical = signed_headers
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut mac =
        HmacSha256::new_from_slice(access_key_secret.as_bytes()).expect("HMAC accepts any key");
    mac.update(canonical.as_bytes());
    let auth = hex::encode(mac.finalize().into_bytes());

    let mut out = signed_headers;
    out.insert("Authorization".to_owned(), auth);
    out.insert("Accept".to_owned(), "application/json".to_owned());
    out.insert("Content-Type".to_owned(), "application/json".to_owned());
    out
}

pub fn verify_openlive_signature(
    headers: &BTreeMap<String, String>,
    access_key_secret: &str,
    body: &str,
) -> Result<(), String> {
    let lower: BTreeMap<String, String> = headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        .collect();

    let access_key_id = lower
        .get("x-bili-accesskeyid")
        .ok_or_else(|| "缺少 x-bili-accesskeyid".to_owned())?;
    let content_md5 = lower
        .get("x-bili-content-md5")
        .ok_or_else(|| "缺少 x-bili-content-md5".to_owned())?;
    let sig_method = lower
        .get("x-bili-signature-method")
        .ok_or_else(|| "缺少 x-bili-signature-method".to_owned())?;
    let nonce = lower
        .get("x-bili-signature-nonce")
        .ok_or_else(|| "缺少 x-bili-signature-nonce".to_owned())?;
    let sig_ver = lower
        .get("x-bili-signature-version")
        .ok_or_else(|| "缺少 x-bili-signature-version".to_owned())?;
    let ts_str = lower
        .get("x-bili-timestamp")
        .ok_or_else(|| "缺少 x-bili-timestamp".to_owned())?;
    let auth = lower
        .get("authorization")
        .ok_or_else(|| "缺少 Authorization".to_owned())?;

    if sig_method != "HMAC-SHA256" || sig_ver != "1.0" {
        return Err("不支持的签名算法或版本".to_owned());
    }
    let timestamp: i64 = ts_str
        .parse()
        .map_err(|_| "x-bili-timestamp 格式无效".to_owned())?;

    let mut md5_hasher = Md5::new();
    md5_hasher.update(body.as_bytes());
    let actual_md5 = hex::encode(md5_hasher.finalize());
    if actual_md5 != *content_md5 {
        return Err("x-bili-content-md5 校验失败".to_owned());
    }

    let expected = sign_openlive_headers(access_key_id, access_key_secret, body, timestamp, nonce);
    let expected_auth = expected.get("Authorization").cloned().unwrap_or_default();
    if expected_auth != auth.to_ascii_lowercase() {
        return Err("Authorization HMAC-SHA256 签名不匹配".to_owned());
    }
    Ok(())
}

pub fn encode_packet(ver: u16, op: u32, seq: u32, body: &[u8]) -> Vec<u8> {
    let total_len = (HEADER_LEN + body.len()) as u32;
    let mut buf = Vec::with_capacity(HEADER_LEN + body.len());
    buf.extend_from_slice(&total_len.to_be_bytes());
    buf.extend_from_slice(&(HEADER_LEN as u16).to_be_bytes());
    buf.extend_from_slice(&ver.to_be_bytes());
    buf.extend_from_slice(&op.to_be_bytes());
    buf.extend_from_slice(&seq.to_be_bytes());
    buf.extend_from_slice(body);
    buf
}

pub fn encode_zlib_batch(packets: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let mut joined = Vec::new();
    for p in packets {
        joined.extend_from_slice(p);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&joined)
        .map_err(|e| format!("zlib 压缩失败: {e}"))?;
    let compressed = enc.finish().map_err(|e| format!("zlib 完成失败: {e}"))?;
    Ok(encode_packet(VER_ZLIB, OP_SEND_SMS_REPLY, 0, &compressed))
}

fn read_capped<R: Read>(mut reader: R) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|e| format!("解压读取失败: {e}"))?;
        if n == 0 {
            break;
        }
        if out.len() + n > MAX_DECOMPRESS_BYTES {
            return Err("解压数据超过大小限制".to_owned());
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

pub fn decode_packets(raw: &[u8]) -> Result<Vec<BiliPacket>, String> {
    let mut out = Vec::new();
    decode_packets_inner(raw, 0, &mut out)?;
    Ok(out)
}

fn decode_packets_inner(
    raw: &[u8],
    depth: usize,
    out: &mut Vec<BiliPacket>,
) -> Result<(), String> {
    if depth > MAX_DECODE_DEPTH {
        return Err("数据包嵌套解压层级过深".to_owned());
    }
    let mut off = 0usize;
    while off + HEADER_LEN <= raw.len() {
        let pkt_len = u32::from_be_bytes(raw[off..off + 4].try_into().unwrap()) as usize;
        let hdr_len = u16::from_be_bytes(raw[off + 4..off + 6].try_into().unwrap()) as usize;
        let ver = u16::from_be_bytes(raw[off + 6..off + 8].try_into().unwrap());
        let op = u32::from_be_bytes(raw[off + 8..off + 12].try_into().unwrap());
        let seq = u32::from_be_bytes(raw[off + 12..off + 16].try_into().unwrap());

        if pkt_len < HEADER_LEN || hdr_len < HEADER_LEN || hdr_len > pkt_len || off + pkt_len > raw.len() {
            return Err("无效的 Bilibili 数据包头部长度".to_owned());
        }
        let body = &raw[off + hdr_len..off + pkt_len];
        match ver {
            VER_ZLIB => {
                let decompressed = read_capped(ZlibDecoder::new(body))?;
                decode_packets_inner(&decompressed, depth + 1, out)?;
            }
            VER_BROTLI => {
                let decompressed = read_capped(brotli::Decompressor::new(body, 4096))?;
                decode_packets_inner(&decompressed, depth + 1, out)?;
            }
            _ => {
                out.push(BiliPacket {
                    proto_ver: ver,
                    op,
                    seq,
                    body: body.to_vec(),
                });
            }
        }
        off += pkt_len;
    }
    Ok(())
}

fn json_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned()
}

fn json_u8(v: &serde_json::Value, key: &str) -> u8 {
    v.get(key)
        .and_then(|x| x.as_u64())
        .map(|n| n.min(u8::MAX as u64) as u8)
        .unwrap_or(0)
}

pub fn parse_openlive_event(json_bytes: &[u8]) -> Option<IncomingDanmaku> {
    let val: serde_json::Value = serde_json::from_slice(json_bytes).ok()?;
    let cmd = val.get("cmd")?.as_str()?;
    let data = val.get("data")?;

    match cmd {
        "LIVE_OPEN_PLATFORM_DM" => {
            let user_id = json_str(data, "open_id");
            let uname = json_str(data, "uname");
            let msg = json_str(data, "msg");
            if msg.is_empty() {
                return None;
            }
            let guard_level = json_u8(data, "guard_level");
            let medal_name = json_str(data, "fans_medal_name");
            let medal_level = if data.get("fans_medal_wearing_status").and_then(|v| v.as_bool()).unwrap_or(true) {
                json_u8(data, "fans_medal_level")
            } else {
                0
            };
            let timestamp = data.get("timestamp").and_then(|x| x.as_i64()).unwrap_or(0);
            Some(IncomingDanmaku {
                user_id: if user_id.is_empty() { uname.clone() } else { user_id },
                uname,
                msg,
                guard_level,
                medal_name,
                medal_level,
                is_super_chat: false,
                sc_price: 0.0,
                timestamp,
            })
        }
        "LIVE_OPEN_PLATFORM_SUPER_CHAT" => {
            let user_id = json_str(data, "open_id");
            let uname = json_str(data, "uname");
            let msg = json_str(data, "message");
            if msg.is_empty() {
                return None;
            }
            let guard_level = json_u8(data, "guard_level");
            let medal_name = json_str(data, "fans_medal_name");
            let medal_level = json_u8(data, "fans_medal_level");
            let sc_price = data.get("rmb").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let timestamp = data.get("timestamp").and_then(|x| x.as_i64()).unwrap_or(0);
            Some(IncomingDanmaku {
                user_id: if user_id.is_empty() { uname.clone() } else { user_id },
                uname,
                msg,
                guard_level,
                medal_name,
                medal_level,
                is_super_chat: true,
                sc_price,
                timestamp,
            })
        }
        _ => None,
    }
}

const WBI_MIXIN_INDICES: [usize; 32] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19, 29,
    28, 14, 39, 12, 38, 41, 13,
];

pub fn extract_wbi_key_stem(url: &str) -> String {
    let no_query = url.split('?').next().unwrap_or(url);
    let filename = no_query.rsplit('/').next().unwrap_or(no_query);
    filename.split('.').next().unwrap_or(filename).to_owned()
}

pub fn derive_wbi_mixin_key(img_key: &str, sub_key: &str) -> Option<String> {
    let combined = format!("{img_key}{sub_key}");
    let bytes = combined.as_bytes();
    if bytes.len() <= 58 {
        return None;
    }
    let mut out = String::with_capacity(WBI_MIXIN_INDICES.len());
    for &idx in &WBI_MIXIN_INDICES {
        out.push(bytes[idx] as char);
    }
    Some(out)
}

fn wbi_percent_encode(val: &str) -> String {
    let mut out = String::with_capacity(val.len());
    for ch in val.chars() {
        if matches!(ch, '!' | '\'' | '(' | ')' | '*') {
            continue;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for b in ch.encode_utf8(&mut buf).as_bytes() {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

pub fn build_wbi_signed_query(params: &[(&str, String)], mixin_key: &str, wts: i64) -> String {
    let mut sorted = BTreeMap::new();
    for (k, v) in params {
        sorted.insert((*k).to_owned(), v.clone());
    }
    sorted.insert("wts".to_owned(), wts.to_string());

    let query = sorted
        .iter()
        .map(|(k, v)| format!("{k}={}", wbi_percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let mut hasher = Md5::new();
    hasher.update(format!("{query}{mixin_key}").as_bytes());
    let w_rid = hex::encode(hasher.finalize());
    format!("{query}&w_rid={w_rid}")
}

fn json_id_str(v: &serde_json::Value) -> String {
    if let Some(s) = v.as_str() {
        s.to_owned()
    } else if let Some(n) = v.as_i64() {
        n.to_string()
    } else if let Some(n) = v.as_u64() {
        n.to_string()
    } else {
        String::new()
    }
}

pub fn parse_web_event(json_bytes: &[u8], current_room_id: i64) -> Option<IncomingDanmaku> {
    let val: serde_json::Value = serde_json::from_slice(json_bytes).ok()?;
    let cmd = val.get("cmd")?.as_str()?;

    if cmd == "DANMU_MSG" || cmd.starts_with("DANMU_MSG:") {
        let info = val.get("info")?.as_array()?;
        // Ignore auto/red-packet danmaku (info[0][9] != 0)
        let dm_type = info
            .first()
            .and_then(|v| v.get(9))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if dm_type != 0 {
            return None;
        }
        let msg = info.get(1)?.as_str()?.to_owned();
        if msg.is_empty() {
            return None;
        }
        let user_arr = info.get(2).and_then(|v| v.as_array());
        let uid = user_arr
            .and_then(|a| a.first())
            .map(json_id_str)
            .unwrap_or_default();
        let uname = user_arr
            .and_then(|a| a.get(1))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("观众")
            .to_owned();
        let raw_ts = info
            .first()
            .and_then(|v| v.get(4))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let timestamp = if raw_ts > 10_000_000_000 {
            raw_ts / 1000
        } else {
            raw_ts
        };
        let guard_level = info
            .get(7)
            .and_then(|v| v.as_u64())
            .map(|n| n.min(u8::MAX as u64) as u8)
            .unwrap_or(0);

        let mut medal_level = 0u8;
        let mut medal_name = String::new();
        if let Some(medal_arr) = info.get(3).and_then(|v| v.as_array()) {
            if !medal_arr.is_empty() {
                medal_level = medal_arr
                    .first()
                    .and_then(|v| v.as_u64())
                    .map(|n| n.min(u8::MAX as u64) as u8)
                    .unwrap_or(0);
                medal_name = medal_arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned();
                let anchor_room = medal_arr.get(3).and_then(|v| v.as_i64()).unwrap_or(0);
                if anchor_room > 0 && current_room_id > 0 && anchor_room != current_room_id {
                    medal_level = 0;
                }
            }
        }

        let user_id = if uid.is_empty() || uid == "0" {
            uname.clone()
        } else {
            uid
        };

        return Some(IncomingDanmaku {
            user_id,
            uname,
            msg,
            guard_level,
            medal_name,
            medal_level,
            is_super_chat: false,
            sc_price: 0.0,
            timestamp,
        });
    }

    if cmd == "SUPER_CHAT_MESSAGE" || cmd == "SUPER_CHAT_MESSAGE_JPN" {
        let data = val.get("data")?;
        let msg = data.get("message")?.as_str()?.to_owned();
        if msg.is_empty() {
            return None;
        }
        let uid = data.get("uid").map(json_id_str).unwrap_or_default();
        let user_info = data.get("user_info");
        let uname = user_info
            .and_then(|u| u.get("uname"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("观众")
            .to_owned();
        let guard_level = user_info
            .map(|u| json_u8(u, "guard_level"))
            .unwrap_or(0);

        let medal_info = data.get("medal_info");
        let medal_name = medal_info
            .map(|m| json_str(m, "medal_name"))
            .unwrap_or_default();
        let mut medal_level = medal_info
            .map(|m| json_u8(m, "medal_level"))
            .unwrap_or(0);
        let anchor_room = medal_info
            .and_then(|m| m.get("anchor_roomid"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if anchor_room > 0 && current_room_id > 0 && anchor_room != current_room_id {
            medal_level = 0;
        }

        let sc_price = data.get("price").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let timestamp = data
            .get("ts")
            .and_then(|v| v.as_i64())
            .or_else(|| data.get("start_time").and_then(|v| v.as_i64()))
            .unwrap_or(0);

        let user_id = if uid.is_empty() || uid == "0" {
            uname.clone()
        } else {
            uid
        };

        return Some(IncomingDanmaku {
            user_id,
            uname,
            msg,
            guard_level,
            medal_name,
            medal_level,
            is_super_chat: true,
            sc_price,
            timestamp,
        });
    }

    None
}

#[derive(Debug, Clone)]
pub enum BlcEvent {
    Ignore,
    Danmaku(IncomingDanmaku),
    FatalError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBlcEndpoint {
    pub ws_url: String,
    pub inferred_key: Option<(BlcKeyType, String)>,
}

pub fn normalize_blc_endpoint(raw: &str) -> Result<ParsedBlcEndpoint, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请填写 BLCdanmu 地址".to_owned());
    }
    let no_frag = trimmed.split('#').next().unwrap_or(trimmed).trim();

    let (ws_scheme, rest) = if let Some(r) = no_frag.strip_prefix("ws://") {
        ("ws://", r)
    } else if let Some(r) = no_frag.strip_prefix("wss://") {
        ("wss://", r)
    } else if let Some(r) = no_frag.strip_prefix("http://") {
        ("ws://", r)
    } else if let Some(r) = no_frag.strip_prefix("https://") {
        ("wss://", r)
    } else if no_frag.contains("://") {
        return Err("BLCdanmu 地址协议仅支持 ws/wss/http/https".to_owned());
    } else {
        ("ws://", no_frag)
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(pos) => (&rest[..pos], &rest[pos..]),
        None => match rest.find('?') {
            Some(pos) => (&rest[..pos], &rest[pos..]),
            None => (rest, ""),
        },
    };
    if authority.is_empty() {
        return Err("BLCdanmu 地址缺少主机名或端口".to_owned());
    }

    let (raw_path, query_opt) = match path_and_query.find('?') {
        Some(pos) => (&path_and_query[..pos], Some(&path_and_query[pos + 1..])),
        None => (path_and_query, None),
    };

    let mut inferred_key = None;
    let final_path = if let Some(room_idx) = raw_path.find("/room/") {
        let after = &raw_path[room_idx + "/room/".len()..];
        let seg = after.split('/').next().unwrap_or("").trim();
        if !seg.is_empty() {
            let is_auth_type = query_opt.is_some_and(|q| {
                q.split('&')
                    .any(|kv| kv == "roomKeyType=2")
            });
            let key_type = if is_auth_type {
                BlcKeyType::AuthCode
            } else if seg.parse::<i64>().is_ok_and(|n| n > 0) {
                BlcKeyType::RoomId
            } else {
                BlcKeyType::AuthCode
            };
            inferred_key = Some((key_type, seg.to_owned()));
        }
        "/api/chat".to_owned()
    } else {
        let clean = raw_path.trim_end_matches('/');
        if clean.is_empty() {
            "/api/chat".to_owned()
        } else if clean.ends_with("/api/chat") {
            clean.to_owned()
        } else {
            format!("{clean}/api/chat")
        }
    };

    Ok(ParsedBlcEndpoint {
        ws_url: format!("{ws_scheme}{authority}{final_path}"),
        inferred_key,
    })
}

pub fn build_blc_join_payload(
    key_type: &BlcKeyType,
    room_id: i64,
    auth_code: &str,
) -> Result<String, String> {
    let room_key = match key_type {
        BlcKeyType::AuthCode => {
            let code = auth_code.trim();
            if code.is_empty() {
                return Err("请填写主播身份码".to_owned());
            }
            serde_json::json!({ "type": 2, "value": code })
        }
        BlcKeyType::RoomId => {
            if room_id <= 0 {
                return Err("请填写有效的直播间房间号".to_owned());
            }
            serde_json::json!({ "type": 1, "value": room_id })
        }
    };
    Ok(serde_json::json!({
        "cmd": 1,
        "data": {
            "roomKey": room_key,
            "config": { "autoTranslate": false }
        }
    })
    .to_string())
}

pub fn blc_heartbeat_payload() -> &'static str {
    r#"{"cmd":0,"data":{}}"#
}

pub fn parse_blc_event(text: &str) -> BlcEvent {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return BlcEvent::Ignore;
    };
    let Some(cmd) = val.get("cmd").and_then(|v| v.as_i64()) else {
        return BlcEvent::Ignore;
    };
    let Some(data) = val.get("data") else {
        return BlcEvent::Ignore;
    };

    match cmd {
        0 => BlcEvent::Ignore,
        2 => {
            let Some(arr) = data.as_array() else {
                return BlcEvent::Ignore;
            };
            let is_gift_dm = arr
                .get(6)
                .map(|v| v.as_i64() == Some(1) || v.as_bool() == Some(true))
                .unwrap_or(false);
            if is_gift_dm {
                return BlcEvent::Ignore;
            }
            let content_type = arr.get(13).and_then(|v| v.as_i64()).unwrap_or(0);
            if content_type == 1 {
                return BlcEvent::Ignore;
            }
            let msg = arr
                .get(4)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            if msg.is_empty() {
                return BlcEvent::Ignore;
            }
            let timestamp = arr.get(1).and_then(|v| v.as_i64()).unwrap_or(0);
            let uname = arr
                .get(2)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("观众")
                .to_owned();
            let guard_level = arr
                .get(5)
                .and_then(|v| v.as_u64())
                .map(|n| n.min(u8::MAX as u64) as u8)
                .unwrap_or(0);
            let medal_level = arr
                .get(10)
                .and_then(|v| v.as_u64())
                .map(|n| n.min(u8::MAX as u64) as u8)
                .unwrap_or(0);
            let uid = arr.get(16).map(json_id_str).unwrap_or_default();
            let medal_name = arr
                .get(17)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let user_id = if uid.is_empty() || uid == "0" {
                uname.clone()
            } else {
                uid
            };

            BlcEvent::Danmaku(IncomingDanmaku {
                user_id,
                uname,
                msg,
                guard_level,
                medal_name,
                medal_level,
                is_super_chat: false,
                sc_price: 0.0,
                timestamp,
            })
        }
        5 => {
            let msg = json_str(data, "content");
            if msg.is_empty() {
                return BlcEvent::Ignore;
            }
            let timestamp = data.get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
            let uname_raw = json_str(data, "authorName");
            let uname = if uname_raw.is_empty() {
                "观众".to_owned()
            } else {
                uname_raw
            };
            let sc_price = data.get("price").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let uid = data.get("uid").map(json_id_str).unwrap_or_default();
            let guard_level = json_u8(data, "privilegeType");
            let medal_level = json_u8(data, "medalLevel");
            let medal_name = json_str(data, "medalName");
            let user_id = if uid.is_empty() || uid == "0" {
                uname.clone()
            } else {
                uid
            };

            BlcEvent::Danmaku(IncomingDanmaku {
                user_id,
                uname,
                msg,
                guard_level,
                medal_name,
                medal_level,
                is_super_chat: true,
                sc_price,
                timestamp,
            })
        }
        8 => {
            let err_type = data.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
            let base = match err_type {
                1 => "BLCdanmu 身份码无效或已过期",
                2 => "BLCdanmu 重连次数过多",
                3 => "BLCdanmu 连接数已达上限",
                _ => "BLCdanmu 连接发生致命错误",
            };
            let detail = data
                .get("msg")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let msg = match detail {
                Some(d) => format!("{base}: {d}"),
                None => base.to_owned(),
            };
            BlcEvent::FatalError(msg)
        }
        _ => BlcEvent::Ignore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openlive_signature_roundtrip() {
        let body = r#"{"code":"ABC","app_id":123}"#;
        let headers = sign_openlive_headers("key1", "sec1", body, 1700000000, "nonce-1");
        assert!(verify_openlive_signature(&headers, "sec1", body).is_ok());
        assert!(verify_openlive_signature(&headers, "wrong_sec", body).is_err());
        assert!(verify_openlive_signature(&headers, "sec1", "{}").is_err());
    }

    #[test]
    fn zlib_batch_packet_decode_and_parse_dm() {
        let dm_json = r#"{"cmd":"LIVE_OPEN_PLATFORM_DM","data":{"open_id":"u-1","uname":"测试观众","msg":"点歌 千本樱","guard_level":3,"fans_medal_name":"音游人","fans_medal_level":10,"fans_medal_wearing_status":true,"timestamp":1700000001}}"#.as_bytes();
        let inner = encode_packet(VER_PLAIN, OP_SEND_SMS_REPLY, 0, dm_json);
        let batch = encode_zlib_batch(&[inner]).unwrap();

        let pkts = decode_packets(&batch).unwrap();
        assert_eq!(pkts.len(), 1);
        assert_eq!(pkts[0].op, OP_SEND_SMS_REPLY);

        let dm = parse_openlive_event(&pkts[0].body).unwrap();
        assert_eq!(dm.uname, "测试观众");
        assert_eq!(dm.msg, "点歌 千本樱");
        assert_eq!(dm.guard_level, 3);
        assert_eq!(dm.medal_level, 10);
        assert!(!dm.is_super_chat);
    }

    #[test]
    fn wbi_signing_produces_valid_query() {
        let img = extract_wbi_key_stem("https://i0.hdslb.com/bfs/wbi/7cd084941338484aae1ad9425b84077c.png");
        let sub = extract_wbi_key_stem("https://i0.hdslb.com/bfs/wbi/4932caff0ff746eab6f01bf08b70ac45.png");
        assert_eq!(img, "7cd084941338484aae1ad9425b84077c");
        assert_eq!(sub, "4932caff0ff746eab6f01bf08b70ac45");

        let mixin = derive_wbi_mixin_key(&img, &sub).unwrap();
        assert_eq!(mixin, "ea1db124af3c7062474693fa704f4ff8");

        let query = build_wbi_signed_query(
            &[("id", "123456".to_owned()), ("type", "0".to_owned())],
            &mixin,
            1700000000,
        );
        assert!(query.starts_with("id=123456&type=0&wts=1700000000&w_rid="));
        assert_eq!(query.len(), "id=123456&type=0&wts=1700000000&w_rid=".len() + 32);

        // Special characters in value should be stripped (!'()*)
        let q2 = build_wbi_signed_query(&[("foo", "a!b'c(d)e*f".to_owned())], &mixin, 1700000000);
        assert!(q2.starts_with("foo=abcdef&wts=1700000000&w_rid="));
    }

    #[test]
    fn web_danmaku_and_super_chat_parsing() {
        let dm_json = r#"{
            "cmd": "DANMU_MSG:4:0:2:2:2:0",
            "info": [
                [0, 1, 25, 16777215, 1700000005000, 0, 0, "abc", 0, 0],
                "点歌 千本樱",
                [123456, "直连观众", 0, 0, 0, 10000, 1, ""],
                [12, "牌子", "主播", 123456],
                [20],
                [],
                0,
                3
            ]
        }"#.as_bytes();
        let dm = parse_web_event(dm_json, 123456).unwrap();
        assert_eq!(dm.user_id, "123456");
        assert_eq!(dm.uname, "直连观众");
        assert_eq!(dm.msg, "点歌 千本樱");
        assert_eq!(dm.guard_level, 3);
        assert_eq!(dm.medal_level, 12);
        assert_eq!(dm.timestamp, 1700000005);
        assert!(!dm.is_super_chat);

        // Cross-room medal is zeroed out
        let dm_cross = parse_web_event(dm_json, 999999).unwrap();
        assert_eq!(dm_cross.medal_level, 0);

        // Red-packet / lottery danmaku (info[0][9] != 0) is ignored
        let lottery_json = r#"{
            "cmd": "DANMU_MSG",
            "info": [
                [0, 1, 25, 16777215, 1700000005, 0, 0, "abc", 0, 2],
                "点歌 千本樱",
                [123456, "观众"]
            ]
        }"#.as_bytes();
        assert!(parse_web_event(lottery_json, 123456).is_none());

        // SUPER_CHAT_MESSAGE
        let sc_json = r#"{
            "cmd": "SUPER_CHAT_MESSAGE",
            "data": {
                "uid": 778899,
                "price": 50,
                "message": "点歌 fd",
                "ts": 1700000010,
                "user_info": { "uname": "SC老板", "guard_level": 2 },
                "medal_info": { "anchor_roomid": 123456, "medal_name": "中二", "medal_level": 18 }
            }
        }"#.as_bytes();
        let sc = parse_web_event(sc_json, 123456).unwrap();
        assert_eq!(sc.user_id, "778899");
        assert_eq!(sc.uname, "SC老板");
        assert_eq!(sc.guard_level, 2);
        assert_eq!(sc.medal_level, 18);
        assert!(sc.is_super_chat);
        assert_eq!(sc.sc_price, 50.0);
    }

    #[test]
    fn blc_endpoint_normalization_and_event_parsing() {
        let p1 = normalize_blc_endpoint("127.0.0.1:12450").unwrap();
        assert_eq!(p1.ws_url, "ws://127.0.0.1:12450/api/chat");
        assert!(p1.inferred_key.is_none());

        let p2 = normalize_blc_endpoint("http://localhost:12450/room/ABC123?roomKeyType=2").unwrap();
        assert_eq!(p2.ws_url, "ws://localhost:12450/api/chat");
        assert_eq!(p2.inferred_key, Some((BlcKeyType::AuthCode, "ABC123".to_owned())));

        let p3 = normalize_blc_endpoint("https://example.com/room/123456").unwrap();
        assert_eq!(p3.ws_url, "wss://example.com/api/chat");
        assert_eq!(p3.inferred_key, Some((BlcKeyType::RoomId, "123456".to_owned())));

        let join_auth: serde_json::Value =
            serde_json::from_str(&build_blc_join_payload(&BlcKeyType::AuthCode, 0, "CODE1").unwrap()).unwrap();
        assert_eq!(join_auth["cmd"], 1);
        assert_eq!(join_auth["data"]["roomKey"]["type"], 2);
        assert_eq!(join_auth["data"]["roomKey"]["value"], "CODE1");

        let join_room: serde_json::Value =
            serde_json::from_str(&build_blc_join_payload(&BlcKeyType::RoomId, 123456, "").unwrap()).unwrap();
        assert_eq!(join_room["data"]["roomKey"]["type"], 1);
        assert_eq!(join_room["data"]["roomKey"]["value"], 123456);

        // ADD_TEXT normal danmaku
        let add_text = r#"{"cmd":2,"data":["",1700000010,"BLC观众",0,"点歌 千本樱",3,0,10,0,1,15,"id1","",0,[],[],"uid-1","中二",0]}"#;
        match parse_blc_event(add_text) {
            BlcEvent::Danmaku(dm) => {
                assert_eq!(dm.user_id, "uid-1");
                assert_eq!(dm.uname, "BLC观众");
                assert_eq!(dm.msg, "点歌 千本樱");
                assert_eq!(dm.guard_level, 3);
                assert_eq!(dm.medal_level, 15);
                assert!(!dm.is_super_chat);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Gift danmaku (index 6 == 1) and emoticon (index 13 == 1) ignored
        let gift_dm = r#"{"cmd":2,"data":["",1700000010,"观众",0,"点歌 千本樱",0,1,10,0,1,0,"id2","",0,[],[],"u2","",0]}"#;
        assert!(matches!(parse_blc_event(gift_dm), BlcEvent::Ignore));
        let emo_dm = r#"{"cmd":2,"data":["",1700000010,"观众",0,"[dog]",0,0,10,0,1,0,"id3","",1,[],[],"u3","",0]}"#;
        assert!(matches!(parse_blc_event(emo_dm), BlcEvent::Ignore));

        // ADD_SUPER_CHAT
        let add_sc = r#"{"cmd":5,"data":{"id":"sc1","timestamp":1700000020,"authorName":"BLC老板","price":30,"content":"点歌 fd","uid":"uid-sc","privilegeType":2,"medalLevel":9,"medalName":"牌"}}"#;
        match parse_blc_event(add_sc) {
            BlcEvent::Danmaku(dm) => {
                assert!(dm.is_super_chat);
                assert_eq!(dm.sc_price, 30.0);
                assert_eq!(dm.uname, "BLC老板");
                assert_eq!(dm.msg, "点歌 fd");
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // FATAL_ERROR
        let fatal = r#"{"cmd":8,"data":{"type":1,"msg":"bad code"}}"#;
        match parse_blc_event(fatal) {
            BlcEvent::FatalError(err) => assert!(err.contains("身份码无效") && err.contains("bad code")),
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
