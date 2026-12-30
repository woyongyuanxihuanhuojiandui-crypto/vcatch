use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use url::Url;

pub const NAME: &str = "com.vcatch.ytdlp";
pub const VERSION: &str = "2.0.0";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RequestHeaders {
    #[serde(rename = "Referer", alias = "referer", default)]
    pub referer: Option<String>,
    #[serde(rename = "User-Agent", alias = "user-agent", alias = "userAgent", default)]
    pub user_agent: Option<String>,
    #[serde(rename = "Origin", alias = "origin", default)]
    pub origin: Option<String>,
    #[serde(rename = "Cookie", alias = "cookie", default)]
    pub cookie: Option<String>,
}

impl RequestHeaders {
    pub fn into_pairs(self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (k, v) in [
            ("Referer", self.referer),
            ("User-Agent", self.user_agent),
            ("Origin", self.origin),
            ("Cookie", self.cookie),
        ] {
            if let Some(raw) = v {
                let clean: String = raw.chars().filter(|&c| c != '\r' && c != '\n').collect();
                let clean = clean.trim().to_string();
                if !clean.is_empty() {
                    out.push((k, clean));
                }
            }
        }
        out
    }
}

fn parse_num(value: &str) -> Option<f64> {
    let n = value.trim().parse::<f64>().ok()?;
    if n.is_nan() {
        None
    } else {
        Some(n)
    }
}

fn calc_stream_percent(
    status: &str,
    frag_idx: &str,
    frag_cnt: &str,
    dl_bytes: &str,
    total_bytes: &str,
    total_est: &str,
) -> Option<f64> {
    if let Some(cnt) = parse_num(frag_cnt).filter(|&n| n > 0.0) {
        if status == "finished" {
            return Some(100.0);
        }
        return parse_num(frag_idx).map(|idx| (idx * 100.0 / cnt).clamp(0.0, 100.0));
    }
    if status == "finished" {
        return Some(100.0);
    }
    let dl = parse_num(dl_bytes)?;
    let total = parse_num(total_bytes)
        .filter(|&n| n != 0.0)
        .or_else(|| parse_num(total_est))?;
    if total > 0.0 {
        Some((dl * 100.0 / total).clamp(0.0, 100.0))
    } else {
        None
    }
}

/// Maps yt-dlp stream progress lines into monotonic 0..=99 overall percentage.
#[derive(Debug, Clone)]
pub struct ProgressTracker {
    stream_ids: Vec<String>,
    max_percent: i32,
}

impl Default for ProgressTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgressTracker {
    pub fn new() -> Self {
        Self {
            stream_ids: Vec::new(),
            max_percent: -1,
        }
    }

    pub fn feed(&mut self, line: &str) -> (bool, Option<u8>) {
        let text = line.trim();
        if let Some(rest) = text.strip_prefix("streams:") {
            let parts: Vec<String> = rest
                .split('|')
                .filter(|p| !p.is_empty() && *p != "NA")
                .map(ToString::to_string)
                .collect();
            if !parts.is_empty() {
                self.stream_ids = parts;
            }
            return (true, None);
        }
        let Some(rest) = text.strip_prefix("progress:") else {
            return (false, None);
        };
        let parts: Vec<&str> = rest.split('|').collect();
        if parts.len() != 7 {
            return (true, None);
        }
        let (fmt_id, status, frag_idx, frag_cnt, dl_bytes, total_bytes, total_est) = (
            parts[0], parts[1], parts[2], parts[3], parts[4], parts[5], parts[6],
        );
        let Some(stream_pct) =
            calc_stream_percent(status, frag_idx, frag_cnt, dl_bytes, total_bytes, total_est)
        else {
            return (true, None);
        };
        let overall = if self.stream_ids.len() >= 2 {
            if let Some(idx) = self.stream_ids.iter().position(|s| s == fmt_id) {
                if idx == 0 {
                    (stream_pct * 0.89) as i32
                } else {
                    90 + (stream_pct * 0.09) as i32
                }
            } else {
                (stream_pct as i32).min(99)
            }
        } else {
            (stream_pct as i32).min(99)
        };
        if overall > self.max_percent {
            self.max_percent = overall;
            (true, Some(overall as u8))
        } else {
            (true, None)
        }
    }
}

pub fn parse_path(line: &str) -> Option<String> {
    static PATH_RE: OnceLock<Regex> = OnceLock::new();
    let re = PATH_RE.get_or_init(|| Regex::new(r"^file:(.+)$").expect("valid regex"));
    re.captures(line.trim())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn is_valid_http_url(raw: &str) -> bool {
    Url::parse(raw)
        .map(|u| matches!(u.scheme(), "http" | "https"))
        .unwrap_or(false)
}

pub fn format_download_error(url: &str, message: &str) -> String {
    let hostname = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_default();
    let bilibili = hostname == "bilibili.com"
        || hostname.ends_with(".bilibili.com")
        || hostname.ends_with(".bilibili.tv");
    let lower = message.to_lowercase();
    let network_error = [
        "unable to download video data",
        "connection reset",
        "timed out",
        "remote end closed",
        "fragment",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    if bilibili && network_error {
        "媒体 CDN 连接失败".to_string()
    } else {
        message.to_string()
    }
}

pub fn explicit_quality_tag(quality: Option<&str>) -> Option<String> {
    let q = quality.unwrap_or("").trim().to_ascii_lowercase();
    match q.as_str() {
        "" | "auto" | "best" => None,
        "audio" | "bestaudio" | "mp3" | "m4a" => Some("audio".to_string()),
        "4k" | "2160p" => Some("2160p".to_string()),
        "2k" | "1440p" => Some("1440p".to_string()),
        other
            if other.len() >= 2
                && other.ends_with('p')
                && other[..other.len() - 1].chars().all(|c| c.is_ascii_digit()) =>
        {
            Some(other.to_string())
        }
        _ => None,
    }
}

pub fn format_selector(quality: Option<&str>) -> String {
    let q = quality.unwrap_or("").trim().to_lowercase();
    match q.as_str() {
        "" | "auto" | "best" => "bv*+ba/b".to_string(),
        "audio" | "bestaudio" | "mp3" | "m4a" => "ba/b".to_string(),
        "4k" | "2160p" => "bv*[height<=2160]+ba/b[height<=2160]/bv*+ba/b".to_string(),
        "2k" | "1440p" => "bv*[height<=1440]+ba/b[height<=1440]/bv*+ba/b".to_string(),
        "1080p" | "720p" | "480p" | "360p" => {
            let h = &q[..q.len() - 1];
            format!("bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b")
        }
        other if other.ends_with('p') && other[..other.len() - 1].chars().all(|c| c.is_ascii_digit()) => {
            let h = &other[..other.len() - 1];
            format!("bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b")
        }
        _ => "bv*+ba/b".to_string(),
    }
}

/// Parity builder matching native-source/host.py::download_args.
pub fn download_args(
    executable: &str,
    ffmpeg_dir: &str,
    output_dir: &str,
    temp_dir: &str,
    url: &str,
) -> Vec<String> {
    let plugins_dir = Path::new(ffmpeg_dir)
        .join("yt-dlp-plugins")
        .to_string_lossy()
        .into_owned();
    build_download_args(
        executable,
        Some(ffmpeg_dir),
        Some(&plugins_dir),
        output_dir,
        temp_dir,
        url,
        None,
        false,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_download_args(
    executable: &str,
    ffmpeg_dir: Option<&str>,
    plugins_dir: Option<&str>,
    output_dir: &str,
    temp_dir: &str,
    url: &str,
    quality: Option<&str>,
    prefer_mkv: bool,
    output_template: Option<&str>,
    headers: Option<RequestHeaders>,
) -> Vec<String> {
    let mut args = vec![
        executable.to_string(),
        "--no-playlist".to_string(),
        "--newline".to_string(),
        "--no-colors".to_string(),
        "--no-quiet".to_string(),
        // Frozen PyInstaller yt-dlp.exe ignores PYTHONUTF8=1 on Windows; force UTF-8 output explicitly.
        "--encoding".to_string(),
        "utf-8".to_string(),
    ];
    if let Some(dir) = plugins_dir.filter(|s| !s.is_empty()) {
        args.push("--plugin-dirs".to_string());
        args.push(dir.to_string());
    }
    args.extend([
        "--print".to_string(),
        "before_dl:streams:%(requested_formats.0.format_id)s|%(requested_formats.1.format_id)s".to_string(),
        "--progress-template".to_string(),
        "download:progress:%(info.format_id)s|%(progress.status)s|%(progress.fragment_index)s|%(progress.fragment_count)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s".to_string(),
        "--print".to_string(),
        "after_move:file:%(filepath)s".to_string(),
    ]);
    if let Some(dir) = ffmpeg_dir.filter(|s| !s.is_empty()) {
        args.push("--ffmpeg-location".to_string());
        args.push(dir.to_string());
    }
    let default_template = match explicit_quality_tag(quality) {
        Some(tag) => format!("%(title).140B [%(id)s] [{tag}].%(ext)s"),
        None => "%(title).150B [%(id)s].%(ext)s".to_string(),
    };
    args.extend([
        "-f".to_string(),
        format_selector(quality),
        "--remux-video".to_string(),
        if prefer_mkv { "mkv" } else { "mp4" }.to_string(),
        "--force-overwrites".to_string(),
        "-N".to_string(), // shortcut: concurrent fragments only; single-stream HTTPS needs aria2c
        "8".to_string(),
        "-P".to_string(),
        format!("home:{output_dir}"),
        "-P".to_string(),
        format!("temp:{temp_dir}"),
        "-o".to_string(),
        output_template
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or(default_template),
    ]);
    if let Some(hdrs) = headers {
        for (k, v) in hdrs.into_pairs() {
            args.push("--add-header".to_string());
            args.push(format!("{k}: {v}"));
        }
    }
    args.push(url.to_string());
    args
}

pub fn is_valid_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

pub fn find_extension_ids(user_data: &Path) -> Vec<String> {
    let mut ids = BTreeSet::new();
    let Ok(entries) = fs::read_dir(user_data) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let profile_dir = entry.path();
        if !profile_dir.is_dir() {
            continue;
        }
        for name in ["Preferences", "Secure Preferences"] {
            let prefs = profile_dir.join(name);
            let Ok(text) = fs::read_to_string(&prefs) else {
                continue;
            };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let Some(settings) = json
                .get("extensions")
                .and_then(|v| v.get("settings"))
                .and_then(|v| v.as_object())
            else {
                continue;
            };
            for (ext_id, info) in settings {
                if !is_valid_extension_id(ext_id) {
                    continue;
                }
                let Some(obj) = info.as_object() else {
                    continue;
                };
                let manifest = match obj.get("manifest") {
                    Some(m) if !m.is_null() => Some(m.clone()),
                    _ => obj
                        .get("path")
                        .and_then(|p| p.as_str())
                        .and_then(|p| fs::read_to_string(Path::new(p).join("manifest.json")).ok())
                        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()),
                };
                if manifest
                    .as_ref()
                    .and_then(|m| m.get("name"))
                    .and_then(|v| v.as_str())
                    == Some("vcatch")
                {
                    ids.insert(ext_id.clone());
                }
            }
        }
    }
    ids.into_iter().collect()
}

pub fn default_browser_user_data_dirs() -> Vec<PathBuf> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let base = PathBuf::from(local);
    [
        "Google/Chrome/User Data",
        "Microsoft/Edge/User Data",
        "BraveSoftware/Brave-Browser/User Data",
    ]
    .into_iter()
    .map(|rel| base.join(rel))
    .filter(|p| p.is_dir())
    .collect()
}

pub fn find_all_extension_ids() -> Vec<String> {
    let mut all = BTreeSet::new();
    for dir in default_browser_user_data_dirs() {
        for id in find_extension_ids(&dir) {
            all.insert(id);
        }
    }
    all.into_iter().collect()
}

pub fn is_host_mode(args: &[String]) -> bool {
    args.iter()
        .skip(1)
        .any(|a| a == "--host" || a.starts_with("chrome-extension://"))
}

pub fn extract_id_from_exe_name(exe_path: &Path) -> Option<String> {
    let stem = exe_path.file_stem()?.to_string_lossy();
    static ID_RE: OnceLock<Regex> = OnceLock::new();
    let re = ID_RE.get_or_init(|| Regex::new(r"([a-p]{32})").expect("valid regex"));
    re.captures(&stem)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}
