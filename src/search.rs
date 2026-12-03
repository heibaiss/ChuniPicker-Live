use crate::chuni_client::CatalogSong;
use serde::Serialize;
use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Serialize)]
pub struct SearchMatch {
    pub song: CatalogSong,
    pub score: i32,
}

#[derive(Clone)]
struct IndexedSong {
    song: CatalogSong,
    title_norm: String,
    aliases_norm: Vec<String>,
    q: String,
    words: Vec<String>,
}

#[derive(Default, Clone)]
pub struct SongIndex {
    entries: Vec<IndexedSong>,
}

fn map_jp_sc(ch: char) -> char {
    match ch {
        '東' => '东', '楽' => '乐', '響' => '响', '桜' => '樱', '竜' | '龍' => '龙',
        '悪' => '恶', '業' => '业', '剣' => '剑', '黒' => '黑', '蒼' => '苍',
        '紅' => '红', '銀' => '银', '鉄' => '铁', '鋼' => '钢', '風' => '风',
        '雲' => '云', '電' => '电', '車' => '车', '飛' => '飞', '鳥' => '鸟',
        '魚' => '鱼', '獣' => '兽', '夢' => '梦', '愛' => '爱', '涙' => '泪',
        '終' => '终', '絶' => '绝', '無' => '无', '調' => '调', '賛' => '赞',
        '連' => '连', '撃' => '击', '辺' => '边', '転' => '转', '変' => '变',
        '読' => '读', '写' => '写', '体' => '体', '国' => '国', '学' => '学',
        '会' => '会', '万' => '万', '為' => '为', '従' => '从', '時' => '时',
        '間' => '间', '関' => '关', '開' => '开', '門' => '门', '問' => '问',
        '題' => '题', '難' => '难', '線' => '线', '緑' => '绿', '藍' => '蓝',
        '輝' => '辉', '閃' => '闪', '鏡' => '镜', '鎖' => '锁', '銃' => '枪',
        '弾' => '弹', '壊' => '坏', '滅' => '灭', '遠' => '远', '記' => '记',
        '憶' => '忆', '約' => '约', '運' => '运', '跡' => '迹', '現' => '现',
        '実' => '实', '仮' => '假', '過' => '过', '鳴' => '鸣', '輪' => '轮',
        '覚' => '觉', '釈' => '释', '喚' => '唤', '願' => '愿', '声' => '声',
        '葉' => '叶', '語' => '语', '伝' => '传', '説' => '说', '話' => '话',
        '歴' => '历', '姫' => '姬', '聖' => '圣', '霊' => '灵', '華' => '华',
        '嵐' => '岚', '園' => '园', '鍵' => '键', '焼' => '烧', '脳' => '脑',
        '漿' => '浆', '強' => '强', '勝' => '胜', '負' => '负', '戦' => '战',
        '闘' => '斗', '動' | '働' => '动', '気' => '气', '陽' => '阳', '陰' => '阴',
        '暁' => '晓', '霧' => '雾', '氷' => '冰', '焔' => '焰', '蓮' => '莲',
        '対' => '对', '幾' => '几', '隣' => '邻', '創' => '创', '復' => '复',
        '帰' => '归', '罰' => '罚', '審' => '审', '絆' => '绊', '繋' => '系',
        '継' => '继', '続' => '续', '極' => '极', '鳳' => '凤', '獅' => '狮',
        '鶴' => '鹤', '亀' => '龟', '鯨' => '鲸', '様' => '样', '達' => '达',
        '僕' => '仆', '誰' => '谁', '偽' => '伪', '絵' => '绘', '闇' => '暗',
        '発' | '髪' => '发', '歯' => '齿', '傷' => '伤', '臓' => '脏', '仏' => '佛',
        '貝' => '贝', '穀' => '谷', '麦' => '麦', '湯' => '汤', '長' => '长',
        '広' => '广', '軽' => '轻', '遅' => '迟', '満' => '满', '個' => '个',
        '組' => '组', '数' => '数', '計' => '计', '増' => '增', '減' => '减',
        '並' => '并', '揃' => '齐', '離' => '离', '結' => '结', '断' => '断',
        '潰' => '溃', '墜' => '坠', '駆' => '驱', '進' => '进', '斬' => '斩',
        '凍' => '冻', '閉' => '闭', '隠' => '隐', '見' => '见', '観' => '观',
        '視' => '视', '聴' => '听', '聞' => '闻', '識' => '识', '習' => '习',
        '悩' => '恼', '驚' => '惊', '遊' => '游', '戯' => '戏', '競' => '竞',
        '敗' => '败', '装' => '装', '飾' => '饰', '掃' => '扫', '築' => '筑',
        '設' => '设', '書' => '书', '録' => '录', '訳' => '译', '証' => '证',
        '館' => '馆', '郷' => '乡', '場' => '场', '処' => '处', '橋' => '桥',
        '駅' => '站', '艦' => '舰', '機' => '机', '砲' => '炮', '槍' => '枪',
        '鎧' => '铠', '紋' => '纹', '帯' => '带', '針' => '针', '糸' => '丝',
        '縄' => '绳', '鐘' => '钟', '鈴' => '铃', '紙' => '纸', '冊' => '册',
        '巻' => '卷', '頁' => '页', '詩' => '诗', '詞' => '词', '節' => '节',
        other => other,
    }
}

fn kana_romaji_pair(s: &str) -> Option<&'static str> {
    match s {
        "きゃ" => Some("kya"), "きゅ" => Some("kyu"), "きょ" => Some("kyo"),
        "しゃ" => Some("sha"), "しゅ" => Some("shu"), "しょ" => Some("sho"),
        "ちゃ" => Some("cha"), "ちゅ" => Some("chu"), "ちょ" => Some("cho"),
        "にゃ" => Some("nya"), "にゅ" => Some("nyu"), "にょ" => Some("nyo"),
        "ひゃ" => Some("hya"), "ひゅ" => Some("hyu"), "ひょ" => Some("hyo"),
        "みゃ" => Some("mya"), "みゅ" => Some("myu"), "みょ" => Some("myo"),
        "りゃ" => Some("rya"), "りゅ" => Some("ryu"), "りょ" => Some("ryo"),
        "ぎゃ" => Some("gya"), "ぎゅ" => Some("gyu"), "ぎょ" => Some("gyo"),
        "じゃ" => Some("ja"),  "じゅ" => Some("ju"),  "じょ" => Some("jo"),
        "びゃ" => Some("bya"), "びゅ" => Some("byu"), "びょ" => Some("byo"),
        "ぴゃ" => Some("pya"), "ぴゅ" => Some("pyu"), "ぴょ" => Some("pyo"),
        _ => None,
    }
}

fn kana_romaji_single(ch: char) -> Option<&'static str> {
    match ch {
        'あ' | 'ぁ' => Some("a"), 'い' | 'ぃ' => Some("i"), 'う' | 'ぅ' => Some("u"),
        'え' | 'ぇ' => Some("e"), 'お' | 'ぉ' => Some("o"),
        'か' => Some("ka"), 'き' => Some("ki"), 'く' => Some("ku"), 'け' => Some("ke"), 'こ' => Some("ko"),
        'さ' => Some("sa"), 'し' => Some("shi"), 'す' => Some("su"), 'せ' => Some("se"), 'そ' => Some("so"),
        'た' => Some("ta"), 'ち' => Some("chi"), 'つ' => Some("tsu"), 'て' => Some("te"), 'と' => Some("to"),
        'な' => Some("na"), 'に' => Some("ni"), 'ぬ' => Some("nu"), 'ね' => Some("ne"), 'の' => Some("no"),
        'は' => Some("ha"), 'ひ' => Some("hi"), 'ふ' => Some("fu"), 'へ' => Some("he"), 'ほ' => Some("ho"),
        'ま' => Some("ma"), 'み' => Some("mi"), 'む' => Some("mu"), 'め' => Some("me"), 'も' => Some("mo"),
        'や' | 'ゃ' => Some("ya"), 'ゆ' | 'ゅ' => Some("yu"), 'よ' | 'ょ' => Some("yo"),
        'ら' => Some("ra"), 'り' => Some("ri"), 'る' => Some("ru"), 'れ' => Some("re"), 'ろ' => Some("ro"),
        'わ' => Some("wa"), 'を' => Some("wo"), 'ん' => Some("n"),
        'が' => Some("ga"), 'ぎ' => Some("gi"), 'ぐ' => Some("gu"), 'げ' => Some("ge"), 'ご' => Some("go"),
        'ざ' => Some("za"), 'じ' | 'ぢ' => Some("ji"), 'ず' | 'づ' => Some("zu"), 'ぜ' => Some("ze"), 'ぞ' => Some("zo"),
        'だ' => Some("da"), 'で' => Some("de"), 'ど' => Some("do"),
        'ば' => Some("ba"), 'び' => Some("bi"), 'ぶ' => Some("bu"), 'べ' => Some("be"), 'ぼ' => Some("bo"),
        'ぱ' => Some("pa"), 'ぴ' => Some("pi"), 'ぷ' => Some("pu"), 'ぺ' => Some("pe"), 'ぽ' => Some("po"),
        'ゔ' => Some("vu"),
        _ => None,
    }
}

pub fn to_hiragana(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.nfkc().flat_map(|c| c.to_lowercase()) {
        let code = ch as u32;
        if (0x30A1..=0x30F6).contains(&code) {
            if let Some(h) = char::from_u32(code - 0x60) {
                out.push(h);
                continue;
            }
        }
        out.push(ch);
    }
    out
}

pub fn kana_to_romaji(text: &str) -> String {
    let hira: Vec<char> = to_hiragana(text).chars().collect();
    let mut out = String::with_capacity(hira.len() * 2);
    let mut i = 0usize;
    while i < hira.len() {
        let ch = hira[i];
        if ch == 'っ' && i + 1 < hira.len() {
            let pair: String = hira[i + 1..(i + 3).min(hira.len())].iter().collect();
            let rom = kana_romaji_pair(&pair).or_else(|| kana_romaji_single(hira[i + 1]));
            if let Some(r) = rom {
                if let Some(first) = r.chars().next() {
                    out.push(first);
                }
            }
            i += 1;
            continue;
        }
        if ch == 'ー' && !out.is_empty() {
            i += 1;
            continue;
        }
        if i + 1 < hira.len() {
            let pair: String = [hira[i], hira[i + 1]].iter().collect();
            if let Some(r) = kana_romaji_pair(&pair) {
                out.push_str(r);
                i += 2;
                continue;
            }
        }
        if let Some(r) = kana_romaji_single(ch) {
            out.push_str(r);
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

pub fn normalize_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.nfkc().flat_map(|c| c.to_lowercase()) {
        let code = ch as u32;
        if (0x30A1..=0x30F6).contains(&code) {
            if let Some(h) = char::from_u32(code - 0x60) {
                out.push(h);
                continue;
            }
        }
        out.push(map_jp_sc(ch));
    }
    out
}

fn compact_token(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            c.is_ascii_alphanumeric()
                || ('\u{4e00}'..='\u{9fff}').contains(&c)
                || ('\u{3040}'..='\u{309f}').contains(&c)
        })
        .collect()
}

fn is_subsequence(needle: &[char], haystack: &[char]) -> bool {
    let mut i = 0usize;
    for &hc in haystack {
        if i >= needle.len() {
            break;
        }
        if hc == needle[i] {
            i += 1;
        }
    }
    i == needle.len()
}

fn edit_distance_at_most_2(a: &[char], b: &[char]) -> usize {
    let la = a.len();
    let lb = b.len();
    if la.abs_diff(lb) > 2 {
        return 3;
    }
    let mut dp: Vec<usize> = (0..=lb).collect();
    for i in 1..=la {
        let mut prev = dp[0];
        dp[0] = i;
        let mut row_min = dp[0];
        for j in 1..=lb {
            let cur = dp[j];
            if a[i - 1] == b[j - 1] {
                dp[j] = prev;
            } else {
                dp[j] = 1 + prev.min(dp[j]).min(dp[j - 1]);
            }
            prev = cur;
            row_min = row_min.min(dp[j]);
        }
        if row_min > 2 {
            return 3;
        }
    }
    dp[lb]
}

impl SongIndex {
    pub fn build(songs: Vec<CatalogSong>, aliases: &HashMap<String, Vec<String>>) -> Self {
        let mut title_aliases: HashMap<String, Vec<String>> = HashMap::new();
        for song in &songs {
            let title_norm = normalize_query(&song.title);
            if title_norm.is_empty() {
                continue;
            }
            if let Some(raw_list) = aliases.get(&song.id.to_string()) {
                let entry = title_aliases.entry(title_norm).or_default();
                for raw in raw_list {
                    let norm = normalize_query(raw);
                    if !norm.is_empty() && !entry.contains(&norm) {
                        entry.push(norm);
                    }
                }
            }
        }

        let entries = songs
            .into_iter()
            .map(|song| {
                let title_norm = normalize_query(&song.title);
                let artist_norm = normalize_query(&song.artist);
                let sort_norm = song.sort.to_lowercase();
                let romaji_raw = kana_to_romaji(&format!("{} {}", song.title, song.artist));
                let romaji: String = romaji_raw
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c.is_whitespace() { c } else { ' ' })
                    .collect();

                let mut aliases_norm: Vec<String> = Vec::new();
                if let Some(raw_aliases) = aliases.get(&song.id.to_string()) {
                    for a in raw_aliases {
                        let norm = normalize_query(a);
                        if !norm.is_empty() && !aliases_norm.contains(&norm) {
                            aliases_norm.push(norm);
                        }
                    }
                }
                if let Some(shared) = title_aliases.get(&title_norm) {
                    for a in shared {
                        if !aliases_norm.contains(a) {
                            aliases_norm.push(a.clone());
                        }
                    }
                }

                let mut parts = vec![
                    song.id.to_string(),
                    format!("#{}", song.id),
                    title_norm.clone(),
                    artist_norm,
                    sort_norm,
                    romaji,
                ];
                if !aliases_norm.is_empty() {
                    parts.push(aliases_norm.join(" "));
                }
                let q = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" | ");
                let words: Vec<String> = q
                    .split(|c: char| c.is_whitespace() || matches!(c, '|' | '/' | '_' | '-'))
                    .filter(|w| w.chars().count() >= 2)
                    .map(|w| w.to_owned())
                    .collect();

                IndexedSong {
                    song,
                    title_norm,
                    aliases_norm,
                    q,
                    words,
                }
            })
            .collect();

        Self { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get_by_id(&self, music_id: i32) -> Option<&CatalogSong> {
        self.entries
            .iter()
            .find(|e| e.song.id == music_id)
            .map(|e| &e.song)
    }

    fn score_entry_strict(entry: &IndexedSong, tokens: &[String], raw_norm: &str) -> i32 {
        if tokens.is_empty() {
            return 0;
        }
        let id_norm = raw_norm.strip_prefix('#').unwrap_or(raw_norm);
        if entry.song.id.to_string() == id_norm {
            return 200;
        }
        if entry.title_norm == raw_norm {
            return 160;
        }
        if entry.aliases_norm.iter().any(|a| a == raw_norm) {
            return 155;
        }
        if raw_norm.chars().count() < 2 {
            return 0;
        }
        if entry.title_norm.starts_with(raw_norm) {
            return 110;
        }
        if entry.title_norm.contains(raw_norm) {
            return 85;
        }
        if tokens.len() >= 2
            && tokens
                .iter()
                .all(|tok| !tok.is_empty() && entry.title_norm.contains(tok))
        {
            return 80;
        }
        if entry.aliases_norm.iter().any(|a| a.starts_with(raw_norm)) {
            return 75;
        }
        if entry.aliases_norm.iter().any(|a| a.contains(raw_norm)) {
            return 65;
        }
        0
    }

    fn score_entry_loose(entry: &IndexedSong, tokens: &[String], raw_norm: &str) -> i32 {
        if tokens.is_empty() {
            return 0;
        }
        let id_norm = raw_norm.strip_prefix('#').unwrap_or(raw_norm);
        let mut score = 0i32;

        if entry.song.id.to_string() == id_norm {
            score += 200;
        } else if entry.title_norm == raw_norm {
            score += 160;
        } else if entry.aliases_norm.iter().any(|a| a == raw_norm) {
            score += 155;
        } else if entry.title_norm.starts_with(raw_norm) {
            score += 110;
        } else if entry.title_norm.contains(raw_norm) {
            score += 80;
        }

        let q_chars: Vec<char> = entry.q.chars().collect();
        for tok in tokens {
            if entry.q.contains(tok) {
                score += 35;
                continue;
            }
            let compact = compact_token(tok);
            let compact_chars: Vec<char> = compact.chars().collect();
            if compact_chars.len() >= 2 && is_subsequence(&compact_chars, &q_chars) {
                score += 14;
                continue;
            }
            if compact_chars.len() >= 3 {
                let max_dist = if compact_chars.len() >= 6 { 2 } else { 1 };
                let mut fuzzy_hit = false;
                for w in &entry.words {
                    let w_chars: Vec<char> = w.chars().collect();
                    if w_chars.len().abs_diff(compact_chars.len()) > max_dist {
                        continue;
                    }
                    if edit_distance_at_most_2(&compact_chars, &w_chars) <= max_dist {
                        fuzzy_hit = true;
                        break;
                    }
                }
                if fuzzy_hit {
                    score += 10;
                    continue;
                }
            }
            return 0;
        }
        score
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchMatch> {
        self.search_with_mode(query, limit, true)
    }

    pub fn search_with_mode(&self, query: &str, limit: usize, strict: bool) -> Vec<SearchMatch> {
        let raw_norm = normalize_query(query.trim());
        if raw_norm.is_empty() {
            return self
                .entries
                .iter()
                .take(limit)
                .map(|e| SearchMatch {
                    song: e.song.clone(),
                    score: 1,
                })
                .collect();
        }
        let tokens: Vec<String> = raw_norm
            .split_whitespace()
            .filter(|t| !t.is_empty())
            .map(|t| t.to_owned())
            .collect();
        if tokens.is_empty() {
            return Vec::new();
        }

        let min_score = if strict { 65 } else { 14 };
        let mut hits: Vec<SearchMatch> = self
            .entries
            .iter()
            .filter_map(|e| {
                let sc = if strict {
                    Self::score_entry_strict(e, &tokens, &raw_norm)
                } else {
                    Self::score_entry_loose(e, &tokens, &raw_norm)
                };
                if sc >= min_score {
                    Some(SearchMatch {
                        song: e.song.clone(),
                        score: sc,
                    })
                } else {
                    None
                }
            })
            .collect();

        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.song.we.cmp(&b.song.we))
                .then_with(|| a.song.id.cmp(&b.song.id))
        });
        hits.truncate(limit);
        hits
    }

    pub fn best_match(&self, query: &str) -> Option<SearchMatch> {
        self.best_match_with_mode(query, true)
    }

    pub fn best_match_with_mode(&self, query: &str, strict: bool) -> Option<SearchMatch> {
        let raw_norm = normalize_query(query.trim());
        if raw_norm.is_empty() {
            return None;
        }
        self.search_with_mode(query, 1, strict).into_iter().next()
    }

    pub fn best_match_for_difficulty(
        &self,
        query: &str,
        strict: bool,
        diff_key: Option<&str>,
    ) -> Option<SearchMatch> {
        let raw_norm = normalize_query(query.trim());
        if raw_norm.is_empty() {
            return None;
        }
        let hits = self.search_with_mode(query, 24, strict);
        if hits.is_empty() {
            return None;
        }

        match diff_key {
            Some("worldsend") => {
                if let Some(we_hit) = hits.iter().find(|h| song_has_diff(&h.song, "worldsend")) {
                    return Some(we_hit.clone());
                }
                let top = &hits[0];
                let top_title = normalize_query(&top.song.title);
                if !top_title.is_empty() {
                    if let Some(we_entry) = self
                        .entries
                        .iter()
                        .find(|e| e.title_norm == top_title && song_has_diff(&e.song, "worldsend"))
                    {
                        return Some(SearchMatch {
                            song: we_entry.song.clone(),
                            score: top.score,
                        });
                    }
                }
                Some(hits.into_iter().next().unwrap())
            }
            Some(dk) => {
                if let Some(hit) = hits
                    .iter()
                    .find(|h| !h.song.we && song_has_diff(&h.song, dk))
                {
                    return Some(hit.clone());
                }
                if let Some(hit) = hits.iter().find(|h| !h.song.we) {
                    return Some(hit.clone());
                }
                Some(hits.into_iter().next().unwrap())
            }
            None => Some(hits.into_iter().next().unwrap()),
        }
    }
}

fn song_has_diff(song: &CatalogSong, diff_key: &str) -> bool {
    if diff_key == "worldsend" {
        song.we
            || song
                .diffs
                .get("worldsend")
                .is_some_and(|v| !v.is_null())
    } else {
        song.diffs.get(diff_key).is_some_and(|v| !v.is_null())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_songs() -> (Vec<CatalogSong>, HashMap<String, Vec<String>>) {
        let songs = vec![
            CatalogSong {
                id: 18,
                title: "千本桜".to_owned(),
                artist: "黒うさP".to_owned(),
                ver_name: "ORIGIN".to_owned(),
                ..Default::default()
            },
            CatalogSong {
                id: 196,
                title: "FREEDOM DiVE".to_owned(),
                artist: "xi".to_owned(),
                ver_name: "AIR".to_owned(),
                ..Default::default()
            },
            CatalogSong {
                id: 2689,
                title: "メズマライザー".to_owned(),
                artist: "サツキ".to_owned(),
                ver_name: "VERSE".to_owned(),
                ..Default::default()
            },
        ];
        let mut aliases = HashMap::new();
        aliases.insert("18".to_owned(), vec!["千本樱".to_owned(), "senbonzakura".to_owned()]);
        aliases.insert("196".to_owned(), vec!["fd".to_owned(), "自由潜水".to_owned()]);
        aliases.insert("2689".to_owned(), vec!["催眠术".to_owned(), "mesmerizer".to_owned()]);
        (songs, aliases)
    }

    #[test]
    fn matches_by_id_alias_kanji_and_romaji() {
        let (songs, aliases) = sample_songs();
        let idx = SongIndex::build(songs, &aliases);

        // Strict mode: ID, exact/partial title, exact/partial alias match
        assert_eq!(idx.best_match("#18").unwrap().song.id, 18);
        assert_eq!(idx.best_match("千本樱").unwrap().song.id, 18);
        assert_eq!(idx.best_match("FREEDOM").unwrap().song.id, 196);
        assert_eq!(idx.best_match("fd").unwrap().song.id, 196);
        assert_eq!(idx.best_match("催眠").unwrap().song.id, 2689);

        // Strict mode: artist-only, romaji not in aliases, and typos are rejected
        assert!(idx.best_match("黒うさP").is_none());
        assert!(idx.best_match("mezumaraiza").is_none());
        assert!(idx.best_match("不存在的乱码曲名xyz999").is_none());

        // Loose mode retains romaji & artist matching
        assert_eq!(idx.best_match_with_mode("mezumaraiza", false).unwrap().song.id, 2689);
        assert_eq!(idx.best_match_with_mode("黒うさP", false).unwrap().song.id, 18);
    }

    #[test]
    fn matches_worldsend_chart_via_title_alias_and_id() {
        let songs = vec![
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
        ];
        let mut aliases = HashMap::new();
        aliases.insert("18".to_owned(), vec!["千本樱".to_owned()]);
        let idx = SongIndex::build(songs, &aliases);

        // No difficulty specified -> standard chart wins tie
        assert_eq!(idx.best_match_for_difficulty("千本樱", true, None).unwrap().song.id, 18);
        // Requesting worldsend via alias or ID finds #8018
        assert_eq!(
            idx.best_match_for_difficulty("千本樱", true, Some("worldsend"))
                .unwrap()
                .song
                .id,
            8018
        );
        assert_eq!(
            idx.best_match_for_difficulty("#18", true, Some("worldsend"))
                .unwrap()
                .song
                .id,
            8018
        );
        assert_eq!(
            idx.best_match_for_difficulty("#8018", true, None)
                .unwrap()
                .song
                .id,
            8018
        );
    }
}
