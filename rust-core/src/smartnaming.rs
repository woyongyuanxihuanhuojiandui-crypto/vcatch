use crate::core;
use crate::store::{NamingRule, Settings};
use regex::Regex;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub const DEFAULT_TEMPLATE: &str = "{title} [{id}]";
const MAX_STEM_CHARS: usize = 150;
const MAX_SUBDIR_CHARS: usize = 64;

#[derive(Debug, Clone, Serialize)]
pub struct PreviewResult {
    pub filename: String,
    pub subdir: String,
    pub full_path: String,
    pub matched_rule: Option<String>,
}

fn is_windows_reserved(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn sanitize_segment(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        let mapped = if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || (ch as u32) < 0x20
        {
            '_'
        } else if ch.is_whitespace() {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    let trimmed = out.trim_matches(|c: char| c == ' ' || c == '.');
    let mut clamped: String = trimmed.chars().take(max_chars).collect();
    clamped = clamped
        .trim_end_matches(|c: char| c == ' ' || c == '.')
        .to_string();
    if clamped.is_empty() {
        return "video".to_string();
    }
    if is_windows_reserved(&clamped) {
        clamped.insert(0, '_');
    }
    clamped
}

pub fn sanitize_subdir(raw: &str) -> PathBuf {
    let mut path = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        let trimmed = part.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            continue;
        }
        path.push(sanitize_segment(trimmed, MAX_SUBDIR_CHARS));
    }
    path
}

pub fn sanitize_ext(ext: Option<&str>, prefer_mkv: bool) -> String {
    let fallback = if prefer_mkv { "mkv" } else { "mp4" };
    let cleaned: String = ext
        .unwrap_or("")
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

pub fn host_from_url(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_default()
}

pub fn extract_video_id(url: &str) -> String {
    let Ok(parsed) = Url::parse(url) else {
        return "video".to_string();
    };
    if let Some((_, v)) = parsed.query_pairs().find(|(k, v)| k == "v" && !v.is_empty()) {
        return sanitize_segment(&v, 48);
    }
    if let Some(id) = regex_first_capture(r"(BV[0-9A-Za-z]{6,}|av\d+)", url) {
        return id;
    }
    if let Some(id) = regex_first_capture(r"/(?:shorts|video|archives)/([A-Za-z0-9_-]+)", parsed.path()) {
        return id;
    }
    if let Some(host) = parsed.host_str() {
        if host.eq_ignore_ascii_case("youtu.be") {
            if let Some(seg) = parsed.path_segments().and_then(|mut s| s.find(|p| !p.is_empty())) {
                return sanitize_segment(seg, 48);
            }
        }
    }
    if let Some(last) = parsed
        .path_segments()
        .and_then(|s| s.filter(|p| !p.is_empty()).last())
    {
        let stem = last.rsplit_once('.').map(|(a, _)| a).unwrap_or(last);
        if !stem.is_empty() {
            return sanitize_segment(stem, 48);
        }
    }
    "video".to_string()
}

fn regex_first_capture(pattern: &str, text: &str) -> Option<String> {
    Regex::new(pattern)
        .ok()?
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn current_date_ymd() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    date_from_days(secs.div_euclid(86_400))
}

// Howard Hinnant civil-from-days algorithm avoids pulling in chrono/time.
pub fn date_from_days(days_since_epoch: i64) -> String {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn domain_matches(rule_domain: &str, url_host: &str) -> bool {
    let pat = rule_domain.trim().trim_start_matches('.').to_lowercase();
    if pat.is_empty() || pat == "*" {
        return true;
    }
    let host = url_host.to_lowercase();
    host == pat || host.ends_with(&format!(".{pat}"))
}

pub fn match_rule<'a>(rules: &'a [NamingRule], url: &str, title: &str) -> Option<&'a NamingRule> {
    let host = host_from_url(url);
    rules.iter().find(|r| {
        if !r.enabled {
            return false;
        }
        if !domain_matches(&r.domain, &host) {
            return false;
        }
        if let Some(ref rx) = r.regex {
            let rx = rx.trim();
            if !rx.is_empty() {
                let Ok(re) = Regex::new(rx) else {
                    return false;
                };
                if !re.is_match(url) && !re.is_match(title) {
                    return false;
                }
            }
        }
        true
    })
}

pub fn expand_template(
    template: &str,
    title: &str,
    host: &str,
    id: &str,
    ext: &str,
    date: &str,
    quality: &str,
) -> String {
    let tpl = if template.trim().is_empty() {
        DEFAULT_TEMPLATE
    } else {
        template
    };
    tpl.replace("{title}", title)
        .replace("{host}", host)
        .replace("{id}", id)
        .replace("{ext}", ext)
        .replace("{date}", date)
        .replace("{quality}", quality)
}

pub fn deduplicate_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match filename.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (filename, String::new()),
    };
    for idx in 1..=9999 {
        let next = dir.join(format!("{stem} ({idx}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    candidate
}

pub fn preview_name(
    url: &str,
    title: &str,
    ext: Option<&str>,
    quality: Option<&str>,
    rules: &[NamingRule],
    settings: &Settings,
    base_downloads_dir: &Path,
) -> PreviewResult {
    let matched = match_rule(rules, url, title);
    let host = host_from_url(url);
    let id = extract_video_id(url);
    let clean_ext = sanitize_ext(ext, settings.prefer_mkv);
    let date = current_date_ymd();
    let qual = quality
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&settings.preferred_quality);
    let clean_title = if title.trim().is_empty() {
        "video"
    } else {
        title.trim()
    };
    let template = matched
        .map(|r| r.template.as_str())
        .unwrap_or(DEFAULT_TEMPLATE);
    let mut raw_stem = expand_template(template, clean_title, &host, &id, &clean_ext, &date, qual);
    if !template.contains("{quality}") {
        if let Some(tag) = core::explicit_quality_tag(Some(qual)) {
            let suffix = format!(".{clean_ext}");
            if let Some(base_stem) = raw_stem.strip_suffix(&suffix) {
                raw_stem = format!("{base_stem} [{tag}]{suffix}");
            } else {
                raw_stem = format!("{raw_stem} [{tag}]");
            }
        }
    }
    let suffix = format!(".{clean_ext}");
    let stem_without_ext = raw_stem
        .strip_suffix(&suffix)
        .unwrap_or(&raw_stem);
    let stem = sanitize_segment(stem_without_ext, MAX_STEM_CHARS);
    let filename = format!("{stem}.{clean_ext}");

    let raw_subdir = matched
        .and_then(|r| r.subdir.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&settings.download_subdir);
    let sub_path = sanitize_subdir(raw_subdir);
    let dir = if sub_path.as_os_str().is_empty() {
        base_downloads_dir.to_path_buf()
    } else {
        base_downloads_dir.join(&sub_path)
    };
    let full = deduplicate_path(&dir, &filename);
    let final_filename = full
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or(filename);
    PreviewResult {
        filename: final_filename,
        subdir: sub_path.to_string_lossy().into_owned(),
        full_path: full.to_string_lossy().into_owned(),
        matched_rule: matched.map(|r| r.id.clone()),
    }
}

/// Returns (target_output_dir, optional_ytdlp_template) for a download task.
pub fn resolve_download_target(
    url: &str,
    title: &str,
    quality: Option<&str>,
    rules: &[NamingRule],
    settings: &Settings,
) -> (PathBuf, Option<String>) {
    let base = settings.base_downloads_dir();
    let matched = match_rule(rules, url, title);
    let raw_subdir = matched
        .and_then(|r| r.subdir.as_deref())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&settings.download_subdir);
    let sub_path = sanitize_subdir(raw_subdir);
    let out_dir = if sub_path.as_os_str().is_empty() {
        base
    } else {
        base.join(sub_path)
    };
    let Some(rule) = matched else {
        return (out_dir, None);
    };
    let host = host_from_url(url);
    let id = extract_video_id(url);
    let date = current_date_ymd();
    let qual = quality
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&settings.preferred_quality);
    // Keep yt-dlp's %(title).150B placeholder when the caller gave no title.
    let title_token = if title.trim().is_empty() {
        "%(title).150B"
    } else {
        title.trim()
    };
    let raw = expand_template(&rule.template, title_token, &host, &id, "%(ext)s", &date, qual);
    let raw = raw.strip_suffix(".%(ext)s").unwrap_or(&raw);
    let mut stem = if title.trim().is_empty() && raw.contains("%(title).150B") {
        // Avoid replacing % or () in the placeholder; sanitize only literal pieces around it.
        raw.split("%(title).150B")
            .map(|part| {
                if part.is_empty() {
                    String::new()
                } else {
                    sanitize_segment(part, MAX_STEM_CHARS)
                }
            })
            .collect::<Vec<_>>()
            .join("%(title).150B")
    } else {
        sanitize_segment(raw, MAX_STEM_CHARS)
    };
    if !rule.template.contains("{quality}") {
        if let Some(tag) = core::explicit_quality_tag(Some(qual)) {
            stem = format!("{stem} [{tag}]");
        }
    }
    (out_dir, Some(format!("{stem}.%(ext)s")))
}
