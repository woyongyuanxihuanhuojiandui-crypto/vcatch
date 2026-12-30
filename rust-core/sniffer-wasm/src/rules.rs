use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use url::{form_urlencoded, Url};

pub const MIN_CHUNK_BYTES: u64 = 32 * 1024;

const MEDIA_EXTS: &[&str] = &[
    "m3u8", "mpd", "mp4", "webm", "flv", "m4s", "mp3", "m4a", "aac",
];
const MANIFEST_EXTS: &[&str] = &["m3u8", "mpd"];
const SEGMENT_EXTS: &[&str] = &["m4s", "cmfv", "cmfa"];
const MANIFEST_MIMES: &[&str] = &[
    "application/vnd.apple.mpegurl",
    "application/x-mpegurl",
    "audio/mpegurl",
    "audio/x-mpegurl",
    "application/dash+xml",
];
const TRACKING_PARAMS: &[&str] = &["bytestart", "byteend", "range", "rn"];
const HTTPS_UPGRADE_HOSTS: &[&str] = &[
    "hdslb.com",
    "ytimg.com",
    "bilibili.com",
    "bilibili.tv",
    "bilivideo.com",
    "youtube.com",
    "ggpht.com",
    "googleusercontent.com",
    "xhscdn.com",
    "douyinpic.com",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BilibiliInfo {
    pub id: String,
    pub part: u32,
    pub key: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaCandidate {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default = "default_neg_one")]
    pub tab_id: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub page_url: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "default_ext")]
    pub ext: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub poster: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub preferred: bool,
    #[serde(default)]
    pub dplayer_key: Option<String>,
    #[serde(default)]
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xhs_note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub douyin_video_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urls: Option<Vec<String>>,
}

fn default_kind() -> String {
    "video".to_string()
}
fn default_ext() -> String {
    "mp4".to_string()
}
fn default_mode() -> String {
    "auto".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveMedia {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPageVideoInput {
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub site_title: String,
    #[serde(default)]
    pub og_title: String,
    #[serde(default)]
    pub og_image: String,
    #[serde(default)]
    pub poster: String,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub height: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub has_blob_video: bool,
    #[serde(default)]
    pub playing: bool,
    #[serde(default = "default_neg_one")]
    pub tab_id: i64,
    #[serde(default)]
    pub blocked_domains: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectMediaInput {
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_get")]
    pub method: String,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub response_headers: serde_json::Value,
    #[serde(default)]
    pub request_headers: serde_json::Value,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default = "default_neg_one")]
    pub tab_id: i64,
    #[serde(default)]
    pub blocked_domains: Vec<String>,
    #[serde(default = "default_web_request")]
    pub source: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub height: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
}

fn default_neg_one() -> i64 {
    -1
}
fn default_get() -> String {
    "GET".to_string()
}
fn default_web_request() -> String {
    "webRequest".to_string()
}

pub fn safe_url(value: &str) -> Option<Url> {
    let parsed = Url::parse(value).ok()?;
    match parsed.scheme() {
        "http" | "https" => Some(parsed),
        _ => None,
    }
}

pub fn url_origin(u: &Url) -> String {
    match u.port() {
        Some(port) => format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or(""), port),
        None => format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")),
    }
}

pub fn url_search(u: &Url) -> String {
    match u.query() {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => String::new(),
    }
}

pub fn host_matches(host: &str, domain: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let d = domain.to_ascii_lowercase();
    h == d || (h.len() > d.len() && h.ends_with(&d) && h.as_bytes()[h.len() - d.len() - 1] == b'.')
}

pub fn should_project_sidebar(
    is_active_card: bool,
    control_tab_id: Option<i64>,
    active_tab_id: Option<i64>,
    is_playing: bool,
    is_pip: bool,
) -> bool {
    is_active_card
        && control_tab_id.is_some()
        && active_tab_id.is_some()
        && control_tab_id != active_tab_id
        && is_playing
        && !is_pip
}

fn strip_ascii_ci_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() {
        return None;
    }
    if text.is_char_boundary(prefix.len()) && text[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

pub fn normalize_https_url(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("//") {
        return format!("https:{trimmed}");
    }
    if let Some(rest) = strip_ascii_ci_prefix(trimmed, "http://") {
        if let Some(parsed) = safe_url(trimmed) {
            let host = parsed.host_str().unwrap_or("");
            if HTTPS_UPGRADE_HOSTS.iter().any(|d| host_matches(host, d)) {
                return format!("https://{rest}");
            }
            return parsed.as_str().to_string();
        }
        return String::new();
    }
    if strip_ascii_ci_prefix(trimmed, "https://").is_some() {
        return trimmed.to_string();
    }
    String::new()
}

pub fn is_noise_subframe_title(title: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "about:blank" | "blank" | "iframe") {
        return true;
    }
    let compact: String = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let nospace: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    matches!(
        compact.as_str(),
        "leader iframe" | "header sync"
    ) || matches!(nospace.as_str(), "leaderiframe" | "headersync")
}

fn strip_leading_unread_count(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'(') {
        return text;
    }
    let mut i = 1;
    let start_digits = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start_digits {
        return text;
    }
    if i < bytes.len() && bytes[i] == b'+' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b')' {
        return text;
    }
    i += 1;
    let start_ws = i;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i == start_ws {
        return text;
    }
    &text[i..]
}

fn strip_youtube_suffix(text: &str) -> &str {
    let trimmed = text.trim_end();
    let Some(before_yt) = strip_ascii_ci_suffix(trimmed, "YouTube") else {
        return text;
    };
    let before = before_yt.trim_end();
    if let Some(rest) = before.strip_suffix('-') {
        rest.trim_end()
    } else {
        text
    }
}

fn strip_ascii_ci_suffix<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    if text.len() < suffix.len() {
        return None;
    }
    let split = text.len() - suffix.len();
    if text.is_char_boundary(split) && text[split..].eq_ignore_ascii_case(suffix) {
        Some(&text[..split])
    } else {
        None
    }
}

fn strip_bilibili_suffix(text: &str) -> String {
    let mut s = text.trim_end();
    // Strip optional trailing `_?bilibili` after `哔哩哔哩`
    let after_bili = strip_ascii_ci_suffix(s, "bilibili")
        .map(|r| r.strip_suffix('_').unwrap_or(r))
        .unwrap_or(s);
    if let Some(before_cn) = after_bili.strip_suffix("哔哩哔哩") {
        let before_ws = before_cn.trim_end();
        if let Some(last) = before_ws.chars().last() {
            if matches!(last, '_' | '-' | '－' | '—') {
                s = &before_ws[..before_ws.len() - last.len_utf8()];
            }
        }
    }
    // Strip standalone trailing `_?bilibili`
    let s_trimmed = s.trim_end();
    let final_s = if let Some(rest) = strip_ascii_ci_suffix(s_trimmed, "bilibili") {
        rest.strip_suffix('_').unwrap_or(rest)
    } else {
        s_trimmed
    };
    final_s.trim().to_string()
}

pub fn clean_page_title(title: &str, page_url: Option<&str>) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() || is_noise_subframe_title(trimmed) {
        return String::new();
    }
    let mut text = strip_leading_unread_count(trimmed).to_string();
    let host = page_url
        .and_then(safe_url)
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default();
    if host.ends_with("youtube.com") || host == "youtu.be" {
        text = strip_youtube_suffix(&text).to_string();
    } else if host.ends_with("bilibili.com") || host.ends_with("bilibili.tv") {
        text = strip_bilibili_suffix(&text);
    }
    text.trim().to_string()
}

pub fn xhs_note_id(value: &str) -> Option<String> {
    let u = safe_url(value)?;
    let host = u.host_str()?;
    if !host.to_ascii_lowercase().ends_with("xiaohongshu.com") {
        return None;
    }
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if segs.first() == Some(&"explore") && segs.len() >= 2 {
        return Some(segs[1].to_string());
    }
    if segs.first() == Some(&"discovery") && segs.get(1) == Some(&"item") && segs.len() >= 3 {
        return Some(segs[2].to_string());
    }
    if segs.first() == Some(&"user") && segs.get(1) == Some(&"profile") && segs.len() >= 4 {
        return Some(segs[3].to_string());
    }
    None
}

pub fn douyin_video_id(value: &str) -> Option<String> {
    let u = safe_url(value)?;
    let host = u.host_str()?;
    if !host.to_ascii_lowercase().ends_with("douyin.com") {
        return None;
    }
    for (k, v) in u.query_pairs() {
        if k == "modal_id" && !v.is_empty() {
            return Some(v.into_owned());
        }
    }
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if segs.first() == Some(&"video") && segs.len() >= 2 {
        return Some(segs[1].to_string());
    }
    None
}

pub fn youtube_video_id(value: &str) -> Option<String> {
    let u = safe_url(value)?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host == "youtu.be" {
        return u
            .path()
            .split('/')
            .find(|s| !s.is_empty())
            .map(ToString::to_string);
    }
    if !host.ends_with("youtube.com") {
        return None;
    }
    if u.path() == "/watch" {
        for (k, v) in u.query_pairs() {
            if k == "v" && !v.is_empty() {
                return Some(v.into_owned());
            }
        }
        return None;
    }
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if let Some(first) = segs.first() {
        if first.eq_ignore_ascii_case("shorts")
            || first.eq_ignore_ascii_case("live")
            || first.eq_ignore_ascii_case("embed")
        {
            if let Some(id) = segs.get(1) {
                return Some((*id).to_string());
            }
        }
    }
    None
}

pub fn bilibili_video_info(value: &str) -> Option<BilibiliInfo> {
    let u = safe_url(value)?;
    let host = u.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if host.ends_with("bilibili.com") {
        if segs.first() == Some(&"video") && segs.len() >= 2 {
            let id = segs[1];
            let valid_bv = strip_ascii_ci_prefix(id, "BV")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric()));
            let valid_av = strip_ascii_ci_prefix(id, "av")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
            if valid_bv || valid_av {
                let mut part = 1u32;
                for (k, v) in u.query_pairs() {
                    if k == "p" && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
                        if let Ok(n) = v.parse::<u32>() {
                            if n > 1 {
                                part = n;
                            }
                        }
                    }
                }
                let url = if part > 1 {
                    format!("https://www.bilibili.com/video/{id}?p={part}")
                } else {
                    format!("https://www.bilibili.com/video/{id}")
                };
                let key = if part > 1 {
                    format!("page:bilibili:{id}:p={part}")
                } else {
                    format!("page:bilibili:{id}")
                };
                return Some(BilibiliInfo {
                    id: id.to_string(),
                    part,
                    key,
                    url,
                });
            }
        }
        if segs.first() == Some(&"bangumi") && segs.get(1) == Some(&"play") && segs.len() >= 3 {
            let id = segs[2];
            let valid = strip_ascii_ci_prefix(id, "ep")
                .or_else(|| strip_ascii_ci_prefix(id, "ss"))
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
            if valid {
                return Some(BilibiliInfo {
                    id: id.to_string(),
                    part: 1,
                    key: format!("page:bilibili:{id}"),
                    url: format!("https://www.bilibili.com/bangumi/play/{id}"),
                });
            }
        }
        return None;
    }
    if host.ends_with("bilibili.tv") {
        for win in segs.windows(2) {
            if win[0].eq_ignore_ascii_case("video")
                && !win[1].is_empty()
                && win[1].bytes().all(|b| b.is_ascii_digit())
            {
                let id = win[1];
                return Some(BilibiliInfo {
                    id: id.to_string(),
                    part: 1,
                    key: format!("page:bilibili-tv:{id}"),
                    url: format!("{}{}", url_origin(&u), u.path()),
                });
            }
        }
    }
    None
}

pub fn is_platform_video_page(value: &str) -> bool {
    youtube_video_id(value).is_some() || bilibili_video_info(value).is_some()
}

pub fn page_scope_key(value: &str) -> String {
    if let Some(yt) = youtube_video_id(value) {
        return format!("youtube:{yt}");
    }
    if let Some(bili) = bilibili_video_info(value) {
        return bili.key;
    }
    if let Some(u) = safe_url(value) {
        return format!("{}{}{}", url_origin(&u), u.path(), url_search(&u));
    }
    String::new()
}

pub fn find_ext_in_path_query<'a>(path_and_query: &str, candidates: &'a [&'a str]) -> Option<&'a str> {
    let lower = path_and_query.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for (idx, b) in bytes.iter().enumerate() {
        if *b != b'.' {
            continue;
        }
        let rest = &lower[idx + 1..];
        for &ext in candidates {
            if let Some(after) = rest.strip_prefix(ext) {
                match after.as_bytes().first() {
                    None | Some(b'?') | Some(b'#') | Some(b'&') => return Some(ext),
                    _ => {}
                }
            }
        }
    }
    None
}

pub fn is_segment_url(url_text: &str) -> bool {
    find_ext_in_path_query(url_text, SEGMENT_EXTS).is_some()
        || find_ext_in_path_query(url_text, &["ts"]).is_some()
}

pub fn is_raw_mse_chunk_url(url_text: &str, page_url: Option<&str>) -> bool {
    let Some(u) = safe_url(url_text) else {
        return false;
    };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let path_and_query = format!("{}{}", u.path(), url_search(&u));

    if host.ends_with("googlevideo.com") && u.path().contains("/videoplayback") {
        return true;
    }
    if host.ends_with("bilivideo.com") || host.ends_with("bilivideo.cn") {
        return true;
    }
    if find_ext_in_path_query(&path_and_query, &["cmfv", "cmfa"]).is_some() {
        return true;
    }
    if find_ext_in_path_query(&path_and_query, SEGMENT_EXTS).is_some() {
        if let Some(pu) = page_url {
            if is_platform_video_page(pu) {
                return true;
            }
            if let Some(parsed_p) = safe_url(pu) {
                let p_host = parsed_p.host_str().unwrap_or("").to_ascii_lowercase();
                if p_host.ends_with("bilibili.com")
                    || p_host.ends_with("bilibili.tv")
                    || p_host.ends_with("youtube.com")
                {
                    return true;
                }
            }
        }
        for (k, _) in u.query_pairs() {
            if matches!(k.as_ref(), "bytestart" | "byteend" | "range") {
                return true;
            }
        }
    }
    false
}

pub fn dplayer_stream_key(value: &str) -> Option<String> {
    let u = safe_url(value)?;
    Some(format!("{}{}", url_origin(&u), u.path()))
}

pub fn normalize_blocked_domains(input: &serde_json::Value) -> Vec<String> {
    let mut raw_items = Vec::new();
    match input {
        serde_json::Value::Array(arr) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    raw_items.push(s);
                }
            }
        }
        serde_json::Value::String(s) => raw_items.push(s.as_str()),
        _ => {}
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in raw_items {
        for part in item.split(|c| matches!(c, '\r' | '\n' | ',' | ';')) {
            let mut s = part.trim().to_ascii_lowercase();
            if let Some(rest) = s.strip_prefix("http://") {
                s = rest.to_string();
            } else if let Some(rest) = s.strip_prefix("https://") {
                s = rest.to_string();
            }
            if let Some(slash) = s.find('/') {
                s.truncate(slash);
            }
            if let Some(rest) = s.strip_prefix("*.") {
                s = rest.to_string();
            }
            if let Some(colon) = s.rfind(':') {
                if s[colon + 1..].bytes().all(|b| b.is_ascii_digit()) && !s[colon + 1..].is_empty()
                {
                    s.truncate(colon);
                }
            }
            if !s.is_empty() && seen.insert(s.clone()) {
                out.push(s);
            }
        }
    }
    out
}

pub fn is_domain_blocked(value: &str, blocked_domains: &[String]) -> bool {
    if blocked_domains.is_empty() {
        return false;
    }
    let Some(u) = safe_url(value) else {
        return false;
    };
    let host = u.host_str().unwrap_or("");
    blocked_domains.iter().any(|d| host_matches(host, d))
}

pub fn get_header(headers: &serde_json::Value, name: &str) -> Option<String> {
    let target = name.to_ascii_lowercase();
    match headers {
        serde_json::Value::Array(arr) => {
            for item in arr {
                let h_name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if h_name.eq_ignore_ascii_case(&target) {
                    return item.get("value").and_then(|v| v.as_str()).map(ToString::to_string);
                }
            }
            None
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if k.eq_ignore_ascii_case(&target) {
                    return v.as_str().map(ToString::to_string);
                }
            }
            None
        }
        _ => None,
    }
}

pub fn extract_request_headers(headers: &serde_json::Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let canonical = |name: &str| -> Option<&'static str> {
        if name.eq_ignore_ascii_case("referer") {
            Some("Referer")
        } else if name.eq_ignore_ascii_case("user-agent") {
            Some("User-Agent")
        } else if name.eq_ignore_ascii_case("origin") {
            Some("Origin")
        } else {
            None
        }
    };
    match headers {
        serde_json::Value::Array(arr) => {
            for item in arr {
                let n = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let v = item.get("value").and_then(|v| v.as_str()).unwrap_or("").trim();
                if let Some(canon) = canonical(n) {
                    if !v.is_empty() {
                        out.insert(canon.to_string(), v.to_string());
                    }
                }
            }
        }
        serde_json::Value::Object(map) => {
            for (k, val) in map {
                let v = val.as_str().unwrap_or("").trim();
                if let Some(canon) = canonical(k) {
                    if !v.is_empty() {
                        out.insert(canon.to_string(), v.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn parse_mime(content_type: Option<String>) -> String {
    content_type
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn parse_size(response_headers: &serde_json::Value) -> (Option<u64>, Option<u64>) {
    let content_length = get_header(response_headers, "content-length")
        .and_then(|s| {
            let t = s.trim();
            if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
                t.parse::<u64>().ok()
            } else {
                None
            }
        });
    let total_size = get_header(response_headers, "content-range").and_then(|s| {
        let after = s.trim_end().rsplit('/').next()?;
        if !after.is_empty() && after.bytes().all(|b| b.is_ascii_digit()) {
            after.parse::<u64>().ok()
        } else {
            None
        }
    });
    (content_length, total_size.or(content_length))
}

fn ext_from_mime(mime: &str) -> &'static str {
    if mime == "application/dash+xml" {
        return "mpd";
    }
    if MANIFEST_MIMES.contains(&mime) {
        return "m3u8";
    }
    if mime.contains("webm") {
        return "webm";
    }
    if mime.contains("x-flv") || mime.contains("flv") {
        return "flv";
    }
    if mime.contains("mp4") {
        return if mime.starts_with("audio/") { "m4a" } else { "mp4" };
    }
    if mime.contains("mpeg") || mime.contains("mp3") {
        return "mp3";
    }
    if mime.contains("aac") {
        return "aac";
    }
    if mime.contains("ogg") {
        return "ogg";
    }
    if mime.starts_with("audio/") { "m4a" } else { "mp4" }
}

struct MediaClassification {
    kind: &'static str,
    ext: &'static str,
    is_manifest: bool,
    is_explicit_av_mime: bool,
}

fn classify_media(u: &Url, mime: &str) -> Option<MediaClassification> {
    let path_and_query = format!("{}{}", u.path(), url_search(u));
    let url_ext = find_ext_in_path_query(&path_and_query, MEDIA_EXTS);
    let is_manifest =
        find_ext_in_path_query(&path_and_query, MANIFEST_EXTS).is_some() || MANIFEST_MIMES.contains(&mime);
    let is_video_mime = mime.starts_with("video/");
    let is_audio_mime = mime.starts_with("audio/");

    if url_ext.is_none() && !is_manifest && !is_video_mime && !is_audio_mime {
        return None;
    }

    let kind = if url_ext == Some("m3u8")
        || (MANIFEST_MIMES.contains(&mime) && mime != "application/dash+xml")
    {
        "hls"
    } else if url_ext == Some("mpd") || mime == "application/dash+xml" {
        "dash"
    } else if matches!(url_ext, Some("mp3") | Some("m4a") | Some("aac")) || is_audio_mime {
        "audio"
    } else {
        "video"
    };

    let ext = url_ext.unwrap_or_else(|| ext_from_mime(mime));
    Some(MediaClassification {
        kind,
        ext,
        is_manifest,
        is_explicit_av_mime: is_video_mime || is_audio_mime,
    })
}

pub fn media_dedup_key(value: &str) -> Option<String> {
    let u = safe_url(value)?;
    for (k, v) in u.query_pairs() {
        if k == "video_id" && !v.is_empty() {
            return Some(format!("vid:{v}"));
        }
    }
    if let Some(tos_idx) = u.path().find("/video/tos/") {
        return Some(format!("tos:{}", &u.path()[tos_idx..]));
    }
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in u.query_pairs() {
        let kl = k.to_ascii_lowercase();
        if TRACKING_PARAMS.contains(&kl.as_str()) {
            continue;
        }
        ser.append_pair(&k, &v);
    }
    let query = ser.finish();
    if query.is_empty() {
        Some(format!("{}{}", url_origin(&u), u.path()))
    } else {
        Some(format!("{}{}?{}", url_origin(&u), u.path(), query))
    }
}

fn positive_u32(val: Option<f64>) -> Option<u32> {
    let v = val?;
    if v.is_finite() && v > 0.0 {
        Some(v as u32)
    } else {
        None
    }
}

fn positive_f64(val: Option<f64>) -> Option<f64> {
    let v = val?;
    if v.is_finite() && v > 0.0 {
        Some(v)
    } else {
        None
    }
}

pub fn extract_page_video_candidate(input: &ExtractPageVideoInput, now: u64) -> Option<MediaCandidate> {
    let parsed = safe_url(&input.page_url)?;
    if is_domain_blocked(parsed.as_str(), &input.blocked_domains) {
        return None;
    }
    let width = positive_u32(input.width);
    let height = positive_u32(input.height);
    let duration = positive_f64(input.duration);

    if let Some(yt_id) = youtube_video_id(parsed.as_str()) {
        let path_lower = parsed.path().to_ascii_lowercase();
        let canonical = if path_lower.starts_with("/shorts/") {
            format!("https://www.youtube.com/shorts/{yt_id}")
        } else if path_lower.starts_with("/live/") {
            format!("https://www.youtube.com/live/{yt_id}")
        } else {
            format!("https://www.youtube.com/watch?v={yt_id}")
        };
        let raw_title = if !input.site_title.is_empty() {
            &input.site_title
        } else if !input.og_title.is_empty() {
            &input.og_title
        } else {
            &input.title
        };
        let mut resolved = clean_page_title(raw_title, Some(&canonical));
        if resolved.is_empty() {
            resolved = format!("YouTube · {yt_id}");
        }
        let key = format!("page:youtube:{yt_id}");
        return Some(MediaCandidate {
            id: key.clone(),
            key,
            tab_id: input.tab_id,
            url: canonical,
            page_url: parsed.as_str().to_string(),
            kind: "video".to_string(),
            ext: "mp4".to_string(),
            mime: String::new(),
            size: None,
            headers: BTreeMap::new(),
            title: resolved,
            poster: format!("https://i.ytimg.com/vi/{yt_id}/hqdefault.jpg"),
            width,
            height,
            duration,
            source: "page-video".to_string(),
            platform: Some("youtube".to_string()),
            mode: "ytdlp".to_string(),
            preferred: true,
            dplayer_key: None,
            timestamp: now,
            xhs_note_id: None,
            douyin_video_id: None,
            urls: None,
        });
    }

    if let Some(bili) = bilibili_video_info(parsed.as_str()) {
        let raw_title = if !input.site_title.is_empty() {
            &input.site_title
        } else if !input.og_title.is_empty() {
            &input.og_title
        } else {
            &input.title
        };
        let mut resolved = clean_page_title(raw_title, Some(&bili.url));
        if resolved.is_empty() {
            resolved = format!("Bilibili · {}", bili.id);
        }
        let raw_poster = if !input.poster.is_empty() {
            &input.poster
        } else {
            &input.og_image
        };
        return Some(MediaCandidate {
            id: bili.key.clone(),
            key: bili.key,
            tab_id: input.tab_id,
            url: bili.url,
            page_url: parsed.as_str().to_string(),
            kind: "video".to_string(),
            ext: "mp4".to_string(),
            mime: String::new(),
            size: None,
            headers: BTreeMap::new(),
            title: resolved,
            poster: normalize_https_url(raw_poster),
            width,
            height,
            duration,
            source: "page-video".to_string(),
            platform: Some("bilibili".to_string()),
            mode: "ytdlp".to_string(),
            preferred: true,
            dplayer_key: None,
            timestamp: now,
            xhs_note_id: None,
            douyin_video_id: None,
            urls: None,
        });
    }

    let parsed_host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let is_yt_or_bili_feed = (parsed_host.ends_with("youtube.com")
        || parsed_host == "youtu.be"
        || parsed_host.ends_with("bilibili.com")
        || parsed_host.ends_with("bilibili.tv"))
        && !parsed_host.starts_with("live.");
    let real_mse_video = !is_yt_or_bili_feed
        && input.has_blob_video
        && (duration.is_some()
            || (width.unwrap_or(0) >= 200 && height.unwrap_or(0) >= 120)
            || input.playing);
    if real_mse_video {
        let key = format!(
            "page:mse:{}{}{}",
            url_origin(&parsed),
            parsed.path(),
            url_search(&parsed)
        );
        let raw_title = if !input.site_title.is_empty() {
            &input.site_title
        } else if !input.og_title.is_empty() {
            &input.og_title
        } else {
            &input.title
        };
        let mut resolved = clean_page_title(raw_title, Some(parsed.as_str()));
        if resolved.is_empty() {
            resolved = parsed.host_str().unwrap_or("").to_string();
        }
        let raw_poster = if !input.og_image.is_empty() {
            &input.og_image
        } else {
            &input.poster
        };
        return Some(MediaCandidate {
            id: key.clone(),
            key,
            tab_id: input.tab_id,
            url: parsed.as_str().to_string(),
            page_url: parsed.as_str().to_string(),
            kind: "video".to_string(),
            ext: "mp4".to_string(),
            mime: String::new(),
            size: None,
            headers: BTreeMap::new(),
            title: resolved,
            poster: normalize_https_url(raw_poster),
            width,
            height,
            duration,
            source: "page-mse".to_string(),
            platform: Some("mse".to_string()),
            mode: "ytdlp".to_string(),
            preferred: true,
            dplayer_key: None,
            timestamp: now,
            xhs_note_id: xhs_note_id(parsed.as_str()),
            douyin_video_id: douyin_video_id(parsed.as_str()),
            urls: None,
        });
    }
    None
}

pub fn detect_media_candidate(input: &DetectMediaInput, now: u64) -> Option<MediaCandidate> {
    let parsed = safe_url(&input.url)?;
    if input.method.eq_ignore_ascii_case("OPTIONS") || input.method.eq_ignore_ascii_case("HEAD") {
        return None;
    }
    if let Some(code) = input.status_code {
        if code >= 400 {
            return None;
        }
    }
    let page_url = input.page_url.as_deref().unwrap_or("");
    if is_domain_blocked(parsed.as_str(), &input.blocked_domains)
        || (!page_url.is_empty() && is_domain_blocked(page_url, &input.blocked_domains))
    {
        return None;
    }
    if is_raw_mse_chunk_url(parsed.as_str(), input.page_url.as_deref()) {
        return None;
    }
    if !page_url.is_empty() && is_platform_video_page(page_url) {
        return None;
    }

    let mime = parse_mime(get_header(&input.response_headers, "content-type"));
    let info = classify_media(&parsed, &mime)?;
    let (content_length, size) = parse_size(&input.response_headers);
    if !info.is_manifest
        && content_length.map(|n| n > 0 && n < MIN_CHUNK_BYTES).unwrap_or(false)
        && !info.is_explicit_av_mime
    {
        return None;
    }

    let key = media_dedup_key(parsed.as_str())?;
    let title = match input.title.as_deref() {
        Some(t) if !is_noise_subframe_title(t) => clean_page_title(t, input.page_url.as_deref()),
        _ => String::new(),
    };
    let raw_poster = input.poster.as_deref().unwrap_or("");
    let norm_poster = normalize_https_url(raw_poster);
    let poster = if !norm_poster.is_empty() {
        norm_poster
    } else {
        raw_poster.to_string()
    };

    Some(MediaCandidate {
        id: key.clone(),
        key,
        tab_id: input.tab_id,
        url: parsed.as_str().to_string(),
        page_url: page_url.to_string(),
        kind: info.kind.to_string(),
        ext: info.ext.to_string(),
        mime,
        size,
        headers: extract_request_headers(&input.request_headers),
        title,
        poster,
        width: positive_u32(input.width),
        height: positive_u32(input.height),
        duration: positive_f64(input.duration),
        source: input.source.clone(),
        platform: None,
        mode: if info.kind == "hls" || info.kind == "dash" {
            "ytdlp".to_string()
        } else {
            "auto".to_string()
        },
        preferred: true,
        dplayer_key: None,
        timestamp: now,
        xhs_note_id: xhs_note_id(page_url).or_else(|| xhs_note_id(parsed.as_str())),
        douyin_video_id: douyin_video_id(page_url).or_else(|| douyin_video_id(parsed.as_str())),
        urls: None,
    })
}

fn newest_item<'a>(items: &[&'a MediaCandidate]) -> Option<&'a MediaCandidate> {
    items.iter().copied().max_by_key(|c| c.timestamp)
}

pub fn select_douyin_card(
    cards: &[MediaCandidate],
    current_video_id: Option<&str>,
    page_media: Option<&ActiveMedia>,
    remembered_by_source: &mut BTreeMap<String, String>,
) -> Option<MediaCandidate> {
    if cards.is_empty() {
        return None;
    }
    let mut active_keys = HashSet::new();
    if let Some(pm) = page_media {
        if let Some(k) = media_dedup_key(&pm.source) {
            active_keys.insert(k);
        }
        for s in &pm.sources {
            if let Some(k) = media_dedup_key(s) {
                active_keys.insert(k);
            }
        }
    }
    if !active_keys.is_empty() {
        let matched: Vec<&MediaCandidate> = cards
            .iter()
            .filter(|card| {
                if media_dedup_key(&card.url)
                    .map(|k| active_keys.contains(&k))
                    .unwrap_or(false)
                {
                    return true;
                }
                if let Some(urls) = &card.urls {
                    return urls
                        .iter()
                        .any(|u| media_dedup_key(u).map(|k| active_keys.contains(&k)).unwrap_or(false));
                }
                false
            })
            .collect();
        if let Some(winner) = newest_item(&matched) {
            return Some(winner.clone());
        }
    }

    let blob_source = page_media
        .map(|pm| pm.source.as_str())
        .filter(|s| s.starts_with("blob:"));
    if let Some(blob) = blob_source {
        if let Some(rem_key) = remembered_by_source.get(blob).cloned() {
            if let Some(found) = cards.iter().find(|c| c.key == rem_key) {
                return Some(found.clone());
            }
            remembered_by_source.remove(blob);
        }
        let used_keys: HashSet<&str> = remembered_by_source.values().map(String::as_str).collect();
        let unbound: Vec<&MediaCandidate> = cards
            .iter()
            .filter(|c| !used_keys.contains(c.key.as_str()))
            .collect();
        let same_id_unbound: Vec<&MediaCandidate> = match current_video_id {
            Some(vid) => unbound
                .iter()
                .copied()
                .filter(|c| c.douyin_video_id.as_deref() == Some(vid))
                .collect(),
            None => Vec::new(),
        };
        let pool = if !same_id_unbound.is_empty() {
            &same_id_unbound
        } else {
            &unbound
        };
        if let Some(picked) = newest_item(pool) {
            remembered_by_source.insert(blob.to_string(), picked.key.clone());
            return Some(picked.clone());
        }
        return None;
    }

    let vid = current_video_id?;
    let matched: Vec<&MediaCandidate> = cards
        .iter()
        .filter(|c| c.douyin_video_id.as_deref() == Some(vid))
        .collect();
    newest_item(&matched).cloned()
}

pub fn select_xhs_card(
    cards: &[MediaCandidate],
    current_note_id: Option<&str>,
    page_media: Option<&ActiveMedia>,
) -> Option<MediaCandidate> {
    let note_id = current_note_id?;
    if cards.is_empty() {
        return None;
    }
    let mut active_keys = HashSet::new();
    if let Some(pm) = page_media {
        if let Some(k) = media_dedup_key(&pm.source) {
            active_keys.insert(k);
        }
        for s in &pm.sources {
            if let Some(k) = media_dedup_key(s) {
                active_keys.insert(k);
            }
        }
    }
    let pick_best = |list: &[&MediaCandidate]| -> Option<MediaCandidate> {
        if list.is_empty() {
            return None;
        }
        if !active_keys.is_empty() {
            let by_src: Vec<&MediaCandidate> = list
                .iter()
                .copied()
                .filter(|c| media_dedup_key(&c.url).map(|k| active_keys.contains(&k)).unwrap_or(false))
                .collect();
            if let Some(w) = newest_item(&by_src) {
                return Some(w.clone());
            }
        }
        let videos: Vec<&MediaCandidate> = list.iter().copied().filter(|c| c.kind != "audio").collect();
        let pool = if !videos.is_empty() { &videos } else { list };
        newest_item(pool).cloned()
    };

    let note_matched: Vec<&MediaCandidate> = cards
        .iter()
        .filter(|c| c.xhs_note_id.as_deref() == Some(note_id))
        .collect();
    if !note_matched.is_empty() {
        return pick_best(&note_matched);
    }
    if !active_keys.is_empty() {
        let by_src: Vec<&MediaCandidate> = cards
            .iter()
            .filter(|c| media_dedup_key(&c.url).map(|k| active_keys.contains(&k)).unwrap_or(false))
            .collect();
        if let Some(w) = newest_item(&by_src) {
            return Some(w.clone());
        }
    }
    None
}
