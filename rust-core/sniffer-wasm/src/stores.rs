use crate::rules::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

const MAX_PENDING_HEADERS: usize = 500;
const MAX_ITEMS_PER_TAB: usize = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingHeader {
    pub headers: BTreeMap<String, String>,
    pub url: String,
    pub tab_id: i64,
    pub page_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageMeta {
    pub title: String,
    pub url: String,
    pub poster: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration: Option<f64>,
}

#[derive(Debug, Clone)]
struct DplayerTag {
    key: String,
    preferred: bool,
}

#[derive(Debug, Clone, Default)]
struct TabEntry {
    items: BTreeMap<String, MediaCandidate>,
    dplayer_map: HashMap<String, DplayerTag>,
    page_meta: Option<PageMeta>,
    active_media: Option<ActiveMedia>,
    douyin_card_by_source: BTreeMap<String, String>,
    dismissed_keys: HashSet<String>,
    dismiss_scope: String,
    cleared_scope: String,
    last_video_scope: String,
    prev_video_poster: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DplayerPair {
    #[serde(default)]
    pub h264: String,
    #[serde(default)]
    pub h265: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeMediaItem {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub width: Option<f64>,
    #[serde(default)]
    pub height: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageProbeInput {
    #[serde(default)]
    pub is_top_frame: Option<bool>,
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
    #[serde(default)]
    pub active_source: Option<String>,
    #[serde(default)]
    pub active_sources: Option<Vec<String>>,
    #[serde(default)]
    pub media: Vec<ProbeMediaItem>,
    #[serde(default)]
    pub dplayer_pairs: Vec<DplayerPair>,
}

fn is_placeholder_platform_title(title: &str) -> bool {
    let t = title.trim();
    for prefix in ["YouTube", "Bilibili"] {
        if let Some(rest) = t.strip_prefix(prefix) {
            if rest.trim_start().starts_with('·') {
                return true;
            }
        }
    }
    false
}

fn merge_candidate(prev: &MediaCandidate, next: &MediaCandidate) -> MediaCandidate {
    let mut headers = prev.headers.clone();
    for (k, v) in &next.headers {
        headers.insert(k.clone(), v.clone());
    }
    let use_next_title = !is_noise_subframe_title(&next.title)
        && !next.title.is_empty()
        && (!is_placeholder_platform_title(&next.title)
            || is_placeholder_platform_title(&prev.title)
            || prev.title.is_empty());

    MediaCandidate {
        id: prev.id.clone(),
        key: prev.key.clone(),
        tab_id: next.tab_id,
        url: if prev.source == "webRequest" && next.source == "page-probe" {
            prev.url.clone()
        } else {
            next.url.clone()
        },
        page_url: if !next.page_url.is_empty() {
            next.page_url.clone()
        } else {
            prev.page_url.clone()
        },
        kind: next.kind.clone(),
        ext: next.ext.clone(),
        mime: if !next.mime.is_empty() {
            next.mime.clone()
        } else {
            prev.mime.clone()
        },
        size: next.size.or(prev.size),
        headers,
        title: if use_next_title {
            next.title.clone()
        } else {
            prev.title.clone()
        },
        poster: if !next.poster.is_empty() {
            next.poster.clone()
        } else {
            prev.poster.clone()
        },
        width: next.width.or(prev.width),
        height: next.height.or(prev.height),
        duration: next.duration.or(prev.duration),
        source: next.source.clone(),
        platform: next.platform.clone().or_else(|| prev.platform.clone()),
        mode: if !next.mode.is_empty() {
            next.mode.clone()
        } else {
            prev.mode.clone()
        },
        preferred: if next.dplayer_key.is_some() {
            next.preferred
        } else {
            prev.preferred
        },
        dplayer_key: next.dplayer_key.clone().or_else(|| prev.dplayer_key.clone()),
        timestamp: prev.timestamp.max(next.timestamp),
        xhs_note_id: next.xhs_note_id.clone().or_else(|| prev.xhs_note_id.clone()),
        douyin_video_id: next
            .douyin_video_id
            .clone()
            .or_else(|| prev.douyin_video_id.clone()),
        urls: next.urls.clone().or_else(|| prev.urls.clone()),
    }
}

#[derive(Default)]
pub struct MediaStore {
    pending_order: VecDeque<String>,
    pending_headers: HashMap<String, PendingHeader>,
    tabs: HashMap<i64, TabEntry>,
    blocked_domains: Vec<String>,
}

impl MediaStore {
    pub fn get_blocked_domains(&self) -> Vec<String> {
        self.blocked_domains.clone()
    }

    pub fn set_blocked_domains(&mut self, list: &Value) {
        self.blocked_domains = normalize_blocked_domains(list);
        for entry in self.tabs.values_mut() {
            entry.items.retain(|_, item| {
                !is_domain_blocked(&item.url, &self.blocked_domains)
                    && (item.page_url.is_empty()
                        || !is_domain_blocked(&item.page_url, &self.blocked_domains))
            });
        }
    }

    pub fn record_request_headers(
        &mut self,
        request_id: String,
        url: String,
        tab_id: i64,
        request_headers: &Value,
        page_url: String,
    ) {
        if self.pending_headers.len() >= MAX_PENDING_HEADERS {
            while let Some(oldest) = self.pending_order.pop_front() {
                if self.pending_headers.remove(&oldest).is_some() {
                    break;
                }
            }
        }
        if !self.pending_headers.contains_key(&request_id) {
            self.pending_order.push_back(request_id.clone());
        }
        self.pending_headers.insert(
            request_id,
            PendingHeader {
                headers: extract_request_headers(request_headers),
                url,
                tab_id,
                page_url,
            },
        );
    }

    pub fn take_request_headers(&mut self, request_id: &str) -> Option<PendingHeader> {
        self.pending_headers.remove(request_id)
    }

    fn is_suppressed_for_scope(entry: &TabEntry, scope: &str, key: &str) -> bool {
        if !entry.cleared_scope.is_empty() && !scope.is_empty() && entry.cleared_scope == scope {
            return true;
        }
        if !key.is_empty()
            && entry.dismissed_keys.contains(key)
            && (entry.dismiss_scope.is_empty() || scope.is_empty() || entry.dismiss_scope == scope)
        {
            return true;
        }
        false
    }

    fn reset_suppression_if_scope_changed(entry: &mut TabEntry, scope: &str) {
        if scope.is_empty() {
            return;
        }
        if !entry.cleared_scope.is_empty() && entry.cleared_scope != scope {
            entry.cleared_scope.clear();
        }
        if !entry.dismiss_scope.is_empty() && entry.dismiss_scope != scope {
            entry.dismissed_keys.clear();
            entry.dismiss_scope.clear();
        }
    }

    fn apply_dplayer_tag(entry: &TabEntry, item: &mut MediaCandidate) {
        if let Some(dk) = dplayer_stream_key(&item.url) {
            if let Some(tag) = entry.dplayer_map.get(&dk) {
                item.dplayer_key = Some(tag.key.clone());
                item.preferred = tag.preferred;
            }
        }
    }

    fn prune_dplayer_duplicates(entry: &mut TabEntry) {
        let mut winners: HashMap<String, (String, bool)> = HashMap::new();
        for (k, item) in &entry.items {
            if let Some(dk) = &item.dplayer_key {
                match winners.get(dk) {
                    None => {
                        winners.insert(dk.clone(), (k.clone(), item.preferred));
                    }
                    Some((_, prev_pref)) => {
                        if item.preferred && !prev_pref {
                            winners.insert(dk.clone(), (k.clone(), true));
                        }
                    }
                }
            }
        }
        entry.items.retain(|k, item| match &item.dplayer_key {
            None => true,
            Some(dk) => winners.get(dk).map(|(wk, _)| wk == k).unwrap_or(true),
        });
    }

    fn prune_superseded_segments(entry: &mut TabEntry) {
        let has_platform = entry.items.values().any(|i| i.source == "page-video");
        let has_manifest = entry
            .items
            .values()
            .any(|i| i.kind == "hls" || i.kind == "dash");
        if !has_platform && !has_manifest {
            return;
        }
        entry.items.retain(|_, item| {
            if has_platform && item.source != "page-video" {
                return false;
            }
            if has_manifest
                && item.source != "page-video"
                && item.source != "page-mse"
                && is_segment_url(&item.url)
            {
                return false;
            }
            true
        });
    }

    fn trim_tab_items(entry: &mut TabEntry) {
        if entry.items.len() <= MAX_ITEMS_PER_TAB {
            return;
        }
        let mut pairs: Vec<(String, u64)> = entry
            .items
            .iter()
            .map(|(k, v)| (k.clone(), v.timestamp))
            .collect();
        pairs.sort_by_key(|(_, ts)| *ts);
        let drop_count = entry.items.len() - MAX_ITEMS_PER_TAB;
        for (k, _) in pairs.into_iter().take(drop_count) {
            entry.items.remove(&k);
        }
    }

    pub fn add_candidate(&mut self, tab_id: i64, mut candidate: MediaCandidate) -> Option<MediaCandidate> {
        if tab_id < 0 {
            return None;
        }
        if is_domain_blocked(&candidate.url, &self.blocked_domains)
            || (!candidate.page_url.is_empty()
                && is_domain_blocked(&candidate.page_url, &self.blocked_domains))
        {
            return None;
        }
        let entry = self.tabs.entry(tab_id).or_default();
        let active_page_url = if !candidate.page_url.is_empty() {
            candidate.page_url.clone()
        } else {
            entry
                .page_meta
                .as_ref()
                .map(|m| m.url.clone())
                .unwrap_or_default()
        };
        let scope = page_scope_key(if !active_page_url.is_empty() {
            &active_page_url
        } else {
            &candidate.url
        });
        Self::reset_suppression_if_scope_changed(entry, &scope);
        if Self::is_suppressed_for_scope(entry, &scope, &candidate.key) {
            return None;
        }

        let is_page_card = candidate.source == "page-video" || candidate.source == "page-mse";
        if !is_page_card {
            let page_opt = if active_page_url.is_empty() {
                None
            } else {
                Some(active_page_url.as_str())
            };
            if is_raw_mse_chunk_url(&candidate.url, page_opt) {
                return None;
            }
            if !active_page_url.is_empty() && is_platform_video_page(&active_page_url) {
                return None;
            }
            if entry.items.values().any(|i| i.source == "page-video") {
                return None;
            }
            let has_manifest = entry
                .items
                .values()
                .any(|i| i.kind == "hls" || i.kind == "dash");
            if has_manifest && is_segment_url(&candidate.url) {
                return None;
            }
        }

        candidate.tab_id = tab_id;
        Self::apply_dplayer_tag(entry, &mut candidate);

        if let Some(meta) = &entry.page_meta {
            if meta.url.is_empty() || page_scope_key(&meta.url) == scope {
                if is_noise_subframe_title(&candidate.title) && !meta.title.is_empty() {
                    candidate.title = meta.title.clone();
                }
                if candidate.page_url.is_empty() && !meta.url.is_empty() {
                    candidate.page_url = meta.url.clone();
                }
                if candidate.poster.is_empty() && !meta.poster.is_empty() {
                    candidate.poster = meta.poster.clone();
                }
                if candidate.width.is_none() {
                    candidate.width = meta.width;
                }
                if candidate.height.is_none() {
                    candidate.height = meta.height;
                }
                if candidate.duration.is_none() {
                    candidate.duration = meta.duration;
                }
            }
        }

        if let Some(dk) = &candidate.dplayer_key {
            if !candidate.preferred
                && entry
                    .items
                    .values()
                    .any(|item| item.dplayer_key.as_deref() == Some(dk.as_str()) && item.preferred)
            {
                return None;
            }
        }

        if candidate.source == "page-video" {
            let keep_key = candidate.key.clone();
            entry.items.retain(|k, item| {
                !((item.source == "page-video" || item.source == "page-mse") && k != &keep_key)
            });
        }

        let stored = match entry.items.get(&candidate.key) {
            Some(prev) => merge_candidate(prev, &candidate),
            None => candidate,
        };
        let key = stored.key.clone();
        let should_prune_dp = stored.dplayer_key.is_some() && stored.preferred;
        entry.items.insert(key, stored.clone());

        if should_prune_dp {
            Self::prune_dplayer_duplicates(entry);
        }
        Self::prune_superseded_segments(entry);
        Self::trim_tab_items(entry);
        Some(stored)
    }

    pub fn apply_dplayer_pairs(&mut self, tab_id: i64, pairs: &[DplayerPair]) -> bool {
        if tab_id < 0 {
            return false;
        }
        let entry = self.tabs.entry(tab_id).or_default();
        let mut changed = false;
        for (index, pair) in pairs.iter().enumerate() {
            let (Some(k264), Some(k265)) = (
                dplayer_stream_key(&pair.h264),
                dplayer_stream_key(&pair.h265),
            ) else {
                continue;
            };
            let pair_key = format!("dplayer:{tab_id}:{index}");
            entry.dplayer_map.insert(
                k264,
                DplayerTag {
                    key: pair_key.clone(),
                    preferred: true,
                },
            );
            entry.dplayer_map.insert(
                k265,
                DplayerTag {
                    key: pair_key,
                    preferred: false,
                },
            );
            changed = true;
        }
        if changed {
            let dplayer_map = entry.dplayer_map.clone();
            for item in entry.items.values_mut() {
                if let Some(dk) = dplayer_stream_key(&item.url) {
                    if let Some(tag) = dplayer_map.get(&dk) {
                        item.dplayer_key = Some(tag.key.clone());
                        item.preferred = tag.preferred;
                    }
                }
            }
            Self::prune_dplayer_duplicates(entry);
        }
        changed
    }

    pub fn ensure_platform_candidate(
        &mut self,
        tab_id: i64,
        page_url: &str,
        title: &str,
        now: u64,
    ) -> bool {
        if tab_id < 0 || page_url.is_empty() || !is_platform_video_page(page_url) {
            return false;
        }
        let scope = page_scope_key(page_url);
        let (same_scope_meta, suppressed, existed) = {
            let entry = self.tabs.entry(tab_id).or_default();
            Self::reset_suppression_if_scope_changed(entry, &scope);
            let meta = entry
                .page_meta
                .as_ref()
                .filter(|m| page_scope_key(&m.url) == scope)
                .cloned();
            let cand_key = youtube_video_id(page_url)
                .map(|id| format!("page:youtube:{id}"))
                .or_else(|| bilibili_video_info(page_url).map(|b| b.key))
                .unwrap_or_default();
            let sup = Self::is_suppressed_for_scope(entry, &scope, &cand_key);
            let ex = entry.items.contains_key(&cand_key);
            (meta, sup, ex)
        };
        if suppressed {
            return false;
        }
        let raw_title = if !title.is_empty() {
            title
        } else {
            same_scope_meta
                .as_ref()
                .map(|m| m.title.as_str())
                .unwrap_or("")
        };
        let cleaned = clean_page_title(raw_title, Some(page_url));
        let input = ExtractPageVideoInput {
            page_url: page_url.to_string(),
            title: cleaned.clone(),
            poster: same_scope_meta
                .as_ref()
                .map(|m| m.poster.clone())
                .unwrap_or_default(),
            width: same_scope_meta.as_ref().and_then(|m| m.width.map(f64::from)),
            height: same_scope_meta
                .as_ref()
                .and_then(|m| m.height.map(f64::from)),
            duration: same_scope_meta.as_ref().and_then(|m| m.duration),
            tab_id,
            blocked_domains: self.blocked_domains.clone(),
            ..Default::default()
        };
        let Some(candidate) = extract_page_video_candidate(&input, now) else {
            return false;
        };
        let Some(stored) = self.add_candidate(tab_id, candidate) else {
            return false;
        };
        !existed || (!cleaned.is_empty() && stored.title == cleaned)
    }

    pub fn set_top_page_info(&mut self, tab_id: i64, url: &str, title: &str, now: u64) -> bool {
        if tab_id < 0 {
            return false;
        }
        let next_url = if !url.is_empty() {
            url.to_string()
        } else {
            self.tabs
                .get(&tab_id)
                .and_then(|e| e.page_meta.as_ref().map(|m| m.url.clone()))
                .unwrap_or_default()
        };
        if !next_url.is_empty() {
            self.handle_url_change(tab_id, &next_url);
        }
        let cleaned = clean_page_title(title, if next_url.is_empty() { None } else { Some(&next_url) });
        let mut changed = false;
        {
            let entry = self.tabs.entry(tab_id).or_default();
            match &mut entry.page_meta {
                None => {
                    entry.page_meta = Some(PageMeta {
                        title: cleaned.clone(),
                        url: next_url.clone(),
                        poster: String::new(),
                        width: None,
                        height: None,
                        duration: None,
                    });
                }
                Some(meta) => {
                    if !next_url.is_empty() && meta.url != next_url {
                        meta.url = next_url.clone();
                        changed = true;
                    }
                    if !cleaned.is_empty() && meta.title != cleaned {
                        meta.title = cleaned.clone();
                        changed = true;
                    }
                }
            }
            if !cleaned.is_empty() {
                for item in entry.items.values_mut() {
                    if item.title.is_empty()
                        || is_noise_subframe_title(&item.title)
                        || is_placeholder_platform_title(&item.title)
                    {
                        if item.title != cleaned {
                            item.title = cleaned.clone();
                            changed = true;
                        }
                    }
                }
            }
        }
        if !next_url.is_empty() && self.ensure_platform_candidate(tab_id, &next_url, &cleaned, now) {
            changed = true;
        }
        changed
    }

    pub fn set_active_media_source(&mut self, tab_id: i64, media: Option<ActiveMedia>) -> bool {
        if tab_id < 0 {
            return false;
        }
        let entry = self.tabs.entry(tab_id).or_default();
        let next = media.and_then(|m| {
            let sources: Vec<String> = m.sources.into_iter().filter(|s| !s.is_empty()).collect();
            if m.source.is_empty() && sources.is_empty() {
                None
            } else {
                Some(ActiveMedia {
                    source: m.source,
                    sources,
                })
            }
        });
        if entry.active_media == next {
            return false;
        }
        entry.active_media = next;
        true
    }

    pub fn handle_url_change(&mut self, tab_id: i64, new_url: &str) -> bool {
        if tab_id < 0 || new_url.is_empty() {
            return false;
        }
        let prev_url = match self.tabs.get(&tab_id).and_then(|e| e.page_meta.as_ref()) {
            Some(m) if !m.url.is_empty() && m.url != new_url => m.url.clone(),
            _ => return false,
        };
        let (Some(prev_parsed), Some(next_parsed)) = (safe_url(&prev_url), safe_url(new_url)) else {
            return false;
        };
        if url_origin(&prev_parsed) != url_origin(&next_parsed) {
            self.clear_tab(tab_id, None);
            return true;
        }
        let next_host = next_parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if next_host.ends_with("douyin.com") || next_host.ends_with("xiaohongshu.com") {
            if let Some(entry) = self.tabs.get_mut(&tab_id) {
                let mut meta = entry.page_meta.clone().unwrap_or_default();
                meta.url = new_url.to_string();
                entry.page_meta = Some(meta);
            }
            return false;
        }
        let prev_scope = page_scope_key(prev_parsed.as_str());
        let next_scope = page_scope_key(next_parsed.as_str());
        if !prev_scope.is_empty() && !next_scope.is_empty() && prev_scope != next_scope {
            if let Some(entry) = self.tabs.get_mut(&tab_id) {
                let prev_poster = entry
                    .page_meta
                    .as_ref()
                    .map(|m| m.poster.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        entry
                            .items
                            .values()
                            .next()
                            .map(|i| i.poster.clone())
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or_default();
                if !prev_poster.is_empty() {
                    entry.prev_video_poster = prev_poster;
                }
                entry.last_video_scope = next_scope;
                entry.items.clear();
                entry.dplayer_map.clear();
                entry.dismissed_keys.clear();
                entry.dismiss_scope.clear();
                entry.cleared_scope.clear();
                entry.page_meta = Some(PageMeta {
                    title: String::new(),
                    url: new_url.to_string(),
                    poster: String::new(),
                    width: None,
                    height: None,
                    duration: None,
                });
            }
            return true;
        }
        false
    }

    pub fn update_page_probe(
        &mut self,
        tab_id: i64,
        probe: &PageProbeInput,
        frame_id: i64,
        top_title: &str,
        top_url: &str,
        now: u64,
    ) -> bool {
        if tab_id < 0 {
            return false;
        }
        let is_top_frame = frame_id == 0 && probe.is_top_frame != Some(false);
        let existing_meta_url = self
            .tabs
            .get(&tab_id)
            .and_then(|e| e.page_meta.as_ref().map(|m| m.url.clone()))
            .unwrap_or_default();
        let resolved_page_url = if is_top_frame {
            if !probe.page_url.is_empty() {
                probe.page_url.clone()
            } else if !top_url.is_empty() {
                top_url.to_string()
            } else {
                existing_meta_url
            }
        } else if !top_url.is_empty() {
            top_url.to_string()
        } else {
            existing_meta_url
        };
        let scope = page_scope_key(&resolved_page_url);
        {
            let entry = self.tabs.entry(tab_id).or_default();
            Self::reset_suppression_if_scope_changed(entry, &scope);
        }

        let probe_w = probe.width.unwrap_or(0.0);
        let probe_h = probe.height.unwrap_or(0.0);
        let probe_dur = probe.duration.unwrap_or(0.0);

        if !is_top_frame {
            let has_real_media = !probe.media.is_empty()
                || !probe.dplayer_pairs.is_empty()
                || (probe.has_blob_video
                    && ((probe_w >= 200.0 && probe_h >= 120.0) || probe_dur > 0.0 || probe.playing));
            if !has_real_media {
                return false;
            }
        }

        if is_top_frame {
            self.handle_url_change(tab_id, &resolved_page_url);
        }

        let existing_meta = self.tabs.get(&tab_id).and_then(|e| e.page_meta.clone());
        let raw_top_title = if is_top_frame {
            if !probe.site_title.is_empty() {
                &probe.site_title
            } else if !probe.og_title.is_empty() {
                &probe.og_title
            } else if !probe.title.is_empty() {
                &probe.title
            } else {
                top_title
            }
        } else if !top_title.is_empty() {
            top_title
        } else {
            existing_meta.as_ref().map(|m| m.title.as_str()).unwrap_or("")
        };
        let candidate_top_title = clean_page_title(raw_top_title, Some(&resolved_page_url));

        let raw_poster_in = if !probe.poster.is_empty() {
            &probe.poster
        } else {
            &probe.og_image
        };
        let raw_poster = normalize_https_url(raw_poster_in);
        let prev_video_poster = self
            .tabs
            .get(&tab_id)
            .map(|e| e.prev_video_poster.clone())
            .unwrap_or_default();
        let fresh_poster = if !prev_video_poster.is_empty()
            && !raw_poster.is_empty()
            && raw_poster == prev_video_poster
        {
            String::new()
        } else {
            raw_poster
        };

        if is_top_frame {
            let entry = self.tabs.entry(tab_id).or_default();
            let prev_meta = entry.page_meta.clone();
            let effective_poster = if let Some(yt_id) = youtube_video_id(&resolved_page_url) {
                format!("https://i.ytimg.com/vi/{yt_id}/hqdefault.jpg")
            } else if !fresh_poster.is_empty() {
                fresh_poster.clone()
            } else {
                prev_meta.as_ref().map(|m| m.poster.clone()).unwrap_or_default()
            };
            let next_title = if !candidate_top_title.is_empty() {
                candidate_top_title.clone()
            } else {
                prev_meta.as_ref().map(|m| m.title.clone()).unwrap_or_default()
            };
            entry.page_meta = Some(PageMeta {
                title: next_title,
                url: resolved_page_url.clone(),
                poster: effective_poster.clone(),
                width: probe
                    .width
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| v as u32)
                    .or_else(|| prev_meta.as_ref().and_then(|m| m.width)),
                height: probe
                    .height
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| v as u32)
                    .or_else(|| prev_meta.as_ref().and_then(|m| m.height)),
                duration: probe
                    .duration
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .or_else(|| prev_meta.as_ref().and_then(|m| m.duration)),
            });
            if !effective_poster.is_empty() && effective_poster != entry.prev_video_poster {
                entry.prev_video_poster.clear();
            }
        }

        if let Some(entry) = self.tabs.get(&tab_id) {
            if !entry.cleared_scope.is_empty() && !scope.is_empty() && entry.cleared_scope == scope {
                return false;
            }
        }

        let mut changed = false;
        if is_top_frame && probe.active_source.is_some() {
            let active = ActiveMedia {
                source: probe.active_source.clone().unwrap_or_default(),
                sources: probe.active_sources.clone().unwrap_or_default(),
            };
            changed = self.set_active_media_source(tab_id, Some(active)) || changed;
        }
        if !probe.dplayer_pairs.is_empty() {
            changed = self.apply_dplayer_pairs(tab_id, &probe.dplayer_pairs) || changed;
        }

        let meta_title = self
            .tabs
            .get(&tab_id)
            .and_then(|e| e.page_meta.as_ref().map(|m| m.title.clone()))
            .unwrap_or_default();
        let effective_title = if !candidate_top_title.is_empty() {
            candidate_top_title.clone()
        } else {
            meta_title
        };

        let page_video = if is_top_frame {
            extract_page_video_candidate(
                &ExtractPageVideoInput {
                    page_url: resolved_page_url.clone(),
                    title: effective_title.clone(),
                    site_title: probe.site_title.clone(),
                    og_title: probe.og_title.clone(),
                    og_image: fresh_poster.clone(),
                    poster: fresh_poster.clone(),
                    width: probe.width,
                    height: probe.height,
                    duration: probe.duration,
                    has_blob_video: probe.has_blob_video,
                    playing: probe.playing,
                    tab_id,
                    blocked_domains: self.blocked_domains.clone(),
                },
                now,
            )
        } else if probe.has_blob_video
            && !is_platform_video_page(&resolved_page_url)
            && probe_w >= 200.0
            && probe_h >= 120.0
        {
            extract_page_video_candidate(
                &ExtractPageVideoInput {
                    page_url: resolved_page_url.clone(),
                    title: effective_title.clone(),
                    poster: fresh_poster.clone(),
                    width: probe.width,
                    height: probe.height,
                    duration: probe.duration,
                    has_blob_video: true,
                    playing: probe.playing,
                    tab_id,
                    blocked_domains: self.blocked_domains.clone(),
                    ..Default::default()
                },
                now,
            )
        } else {
            None
        };

        if let Some(pv) = page_video {
            if self.add_candidate(tab_id, pv).is_some() {
                changed = true;
            }
        }

        if let Some(entry) = self.tabs.get_mut(&tab_id) {
            let meta = entry.page_meta.clone();
            for item in entry.items.values_mut() {
                if is_top_frame
                    && !candidate_top_title.is_empty()
                    && (is_noise_subframe_title(&item.title)
                        || item.title.is_empty()
                        || (!probe.site_title.is_empty() && item.source == "page-video"))
                {
                    if item.title != candidate_top_title {
                        item.title = candidate_top_title.clone();
                        changed = true;
                    }
                }
                if let Some(m) = &meta {
                    if item.poster.is_empty() && !m.poster.is_empty() {
                        item.poster = m.poster.clone();
                        changed = true;
                    }
                    if item.width.is_none() && m.width.is_some() {
                        item.width = m.width;
                        changed = true;
                    }
                    if item.height.is_none() && m.height.is_some() {
                        item.height = m.height;
                        changed = true;
                    }
                    if item.duration.is_none() && m.duration.is_some() {
                        item.duration = m.duration;
                        changed = true;
                    }
                }
            }
        }

        if !is_platform_video_page(&resolved_page_url) {
            let meta = self.tabs.get(&tab_id).and_then(|e| e.page_meta.clone());
            for media in &probe.media {
                let poster_str = media
                    .poster
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!fresh_poster.is_empty()).then_some(fresh_poster.as_str()))
                    .or_else(|| meta.as_ref().map(|m| m.poster.as_str()).filter(|s| !s.is_empty()))
                    .map(ToString::to_string);
                let det = DetectMediaInput {
                    url: media.url.clone(),
                    method: "GET".to_string(),
                    status_code: None,
                    response_headers: Value::Null,
                    request_headers: Value::Null,
                    page_url: Some(resolved_page_url.clone()),
                    tab_id,
                    blocked_domains: self.blocked_domains.clone(),
                    source: "page-probe".to_string(),
                    title: Some(effective_title.clone()),
                    poster: poster_str,
                    width: media
                        .width
                        .filter(|v| *v > 0.0)
                        .or(probe.width.filter(|v| *v > 0.0))
                        .or_else(|| meta.as_ref().and_then(|m| m.width.map(f64::from))),
                    height: media
                        .height
                        .filter(|v| *v > 0.0)
                        .or(probe.height.filter(|v| *v > 0.0))
                        .or_else(|| meta.as_ref().and_then(|m| m.height.map(f64::from))),
                    duration: media
                        .duration
                        .filter(|v| *v > 0.0)
                        .or(probe.duration.filter(|v| *v > 0.0))
                        .or_else(|| meta.as_ref().and_then(|m| m.duration)),
                };
                if let Some(cand) = detect_media_candidate(&det, now) {
                    if self.add_candidate(tab_id, cand).is_some() {
                        changed = true;
                    }
                }
            }
        }

        changed
    }

    pub fn get_tab_items(&mut self, tab_id: i64, current_tab_url: Option<&str>) -> Vec<MediaCandidate> {
        let Some(entry) = self.tabs.get_mut(&tab_id) else {
            return Vec::new();
        };
        let url_ref = current_tab_url
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| entry.page_meta.as_ref().map(|m| m.url.clone()))
            .unwrap_or_default();
        let scope = page_scope_key(&url_ref);
        if !entry.cleared_scope.is_empty() && !scope.is_empty() && entry.cleared_scope == scope {
            return Vec::new();
        }

        let mut items: Vec<MediaCandidate> = entry.items.values().cloned().collect();
        items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));

        let platform_items: Vec<MediaCandidate> = items
            .iter()
            .filter(|i| i.source == "page-video")
            .cloned()
            .collect();
        if !platform_items.is_empty() {
            let target_key = youtube_video_id(&url_ref)
                .map(|id| format!("page:youtube:{id}"))
                .or_else(|| bilibili_video_info(&url_ref).map(|b| b.key));
            if let Some(tk) = target_key {
                let exact: Vec<MediaCandidate> =
                    platform_items.iter().filter(|i| i.key == tk).cloned().collect();
                if !exact.is_empty() {
                    return exact;
                }
            }
            return vec![platform_items[0].clone()];
        }

        let direct_items: Vec<MediaCandidate> = items
            .iter()
            .filter(|i| i.source != "page-mse")
            .cloned()
            .collect();
        if !direct_items.is_empty() {
            items = direct_items;
        }

        let ref_host = safe_url(&url_ref)
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .unwrap_or_default();
        if ref_host.ends_with("xiaohongshu.com") {
            let picked = select_xhs_card(
                &items,
                xhs_note_id(&url_ref).as_deref(),
                entry.active_media.as_ref(),
            );
            items = picked.into_iter().collect();
        } else if ref_host.ends_with("douyin.com") {
            let picked = select_douyin_card(
                &items,
                douyin_video_id(&url_ref).as_deref(),
                entry.active_media.as_ref(),
                &mut entry.douyin_card_by_source,
            );
            items = picked.into_iter().collect();
        }

        let meta_title = entry.page_meta.as_ref().map(|m| m.title.clone()).unwrap_or_default();
        let host_fallback = safe_url(&url_ref)
            .and_then(|u| u.host_str().map(ToString::to_string))
            .unwrap_or_default();
        for item in &mut items {
            if is_noise_subframe_title(&item.title) {
                item.title = if !meta_title.is_empty() {
                    meta_title.clone()
                } else if !host_fallback.is_empty() {
                    host_fallback.clone()
                } else {
                    "媒体".to_string()
                };
            }
        }
        items
    }

    pub fn get_page_meta(&self, tab_id: i64) -> Option<PageMeta> {
        self.tabs.get(&tab_id).and_then(|e| e.page_meta.clone())
    }

    pub fn dismiss_item(&mut self, tab_id: i64, key_or_id: &str, current_url: Option<&str>) -> bool {
        let entry = self.tabs.entry(tab_id).or_default();
        let url_ref = current_url
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| entry.page_meta.as_ref().map(|m| m.url.clone()))
            .unwrap_or_default();
        let scope = page_scope_key(&url_ref);
        if !scope.is_empty() {
            if !entry.dismiss_scope.is_empty() && entry.dismiss_scope != scope {
                entry.dismissed_keys.clear();
            }
            entry.dismiss_scope = scope.clone();
        }
        entry.dismissed_keys.insert(key_or_id.to_string());
        let deleted = entry.items.remove(key_or_id).is_some();
        if let Some(note_id) = xhs_note_id(&url_ref) {
            let dup_keys: Vec<String> = entry
                .items
                .iter()
                .filter(|(_, item)| item.xhs_note_id.as_deref() == Some(note_id.as_str()))
                .map(|(k, _)| k.clone())
                .collect();
            for k in dup_keys {
                entry.dismissed_keys.insert(k.clone());
                entry.items.remove(&k);
            }
            if !scope.is_empty() {
                entry.cleared_scope = scope;
            }
        }
        deleted
    }

    pub fn remove_item(&mut self, tab_id: i64, key_or_id: &str) -> bool {
        self.tabs
            .get_mut(&tab_id)
            .map(|e| e.items.remove(key_or_id).is_some())
            .unwrap_or(false)
    }

    pub fn reset_suppression(&mut self, tab_id: i64) {
        if let Some(entry) = self.tabs.get_mut(&tab_id) {
            entry.dismissed_keys.clear();
            entry.dismiss_scope.clear();
            entry.cleared_scope.clear();
        }
    }

    pub fn clear_tab(&mut self, tab_id: i64, suppress_url: Option<&str>) {
        let entry = self.tabs.entry(tab_id).or_default();
        entry.items.clear();
        entry.dplayer_map.clear();
        entry.douyin_card_by_source.clear();
        if let Some(s_url) = suppress_url.filter(|s| !s.is_empty()) {
            entry.cleared_scope = page_scope_key(s_url);
        } else {
            entry.cleared_scope.clear();
            entry.dismissed_keys.clear();
            entry.dismiss_scope.clear();
            entry.page_meta = None;
            entry.active_media = None;
            entry.prev_video_poster.clear();
        }
    }

    pub fn remove_tab(&mut self, tab_id: i64) -> bool {
        self.tabs.remove(&tab_id).is_some()
    }
}

#[derive(Default)]
pub struct RetainedStore {
    cards: Vec<Map<String, Value>>,
    dismissed_tabs: HashSet<i64>,
}

impl RetainedStore {
    fn card_tab_id(card: &Map<String, Value>) -> Option<i64> {
        card.get("tabId").and_then(Value::as_i64)
    }

    fn normalize_card(card: &Map<String, Value>, prev: Option<&Map<String, Value>>) -> Map<String, Value> {
        let mut merged = prev.cloned().unwrap_or_default();
        for (k, v) in card {
            merged.insert(k.clone(), v.clone());
        }
        let pip = card.get("pip").and_then(Value::as_bool).unwrap_or(false);
        let playing = card
            .get("playing")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                prev.and_then(|p| p.get("playing").and_then(Value::as_bool))
                    .unwrap_or(true)
            });
        let reason = if pip {
            "pip"
        } else if playing {
            "playing"
        } else {
            "paused"
        };
        merged.insert("pip".to_string(), Value::Bool(pip));
        merged.insert("playing".to_string(), Value::Bool(playing));
        merged.insert("retained".to_string(), Value::Bool(true));
        merged.insert("retainedReason".to_string(), Value::String(reason.to_string()));
        merged
    }

    pub fn list(&self) -> Vec<Value> {
        self.cards.iter().cloned().map(Value::Object).collect()
    }

    pub fn has(&self, tab_id: i64) -> bool {
        self.cards.iter().any(|c| Self::card_tab_id(c) == Some(tab_id))
    }

    pub fn get(&self, tab_id: i64) -> Option<Value> {
        self.cards
            .iter()
            .find(|c| Self::card_tab_id(c) == Some(tab_id))
            .cloned()
            .map(Value::Object)
    }

    pub fn upsert(
        &mut self,
        card: &Map<String, Value>,
        promote: bool,
        pause_others: bool,
        force: bool,
    ) -> bool {
        let Some(tab_id) = Self::card_tab_id(card) else {
            return false;
        };
        if !force && self.dismissed_tabs.contains(&tab_id) {
            return false;
        }
        self.dismissed_tabs.remove(&tab_id);
        let before = self.cards.clone();
        let idx = self.cards.iter().position(|c| Self::card_tab_id(c) == Some(tab_id));
        let prev = idx.map(|i| &self.cards[i]);
        let next_card = Self::normalize_card(card, prev);

        let mut next_cards: Vec<Map<String, Value>> = self
            .cards
            .iter()
            .map(|c| {
                let c_tab = Self::card_tab_id(c);
                let is_playing = c.get("playing").and_then(Value::as_bool).unwrap_or(false);
                let is_pip = c.get("pip").and_then(Value::as_bool).unwrap_or(false);
                if pause_others && c_tab != Some(tab_id) && (is_playing || is_pip) {
                    let mut paused = c.clone();
                    paused.insert("playing".to_string(), Value::Bool(false));
                    paused.insert("pip".to_string(), Value::Bool(false));
                    Self::normalize_card(&paused, Some(c))
                } else {
                    c.clone()
                }
            })
            .collect();

        if let Some(i) = idx {
            if promote {
                next_cards.retain(|c| Self::card_tab_id(c) != Some(tab_id));
                next_cards.insert(0, next_card);
            } else {
                next_cards[i] = next_card;
            }
        } else {
            next_cards.insert(0, next_card);
        }

        let changed = next_cards != before;
        self.cards = next_cards;
        changed
    }

    pub fn mark_paused(&mut self, tab_id: i64) -> bool {
        let Some(idx) = self.cards.iter().position(|c| Self::card_tab_id(c) == Some(tab_id)) else {
            return false;
        };
        let cur = &self.cards[idx];
        let is_pip = cur.get("pip").and_then(Value::as_bool).unwrap_or(false);
        let is_playing = cur.get("playing").and_then(Value::as_bool).unwrap_or(false);
        if is_pip || !is_playing {
            return false;
        }
        let mut paused = cur.clone();
        paused.insert("playing".to_string(), Value::Bool(false));
        self.cards[idx] = Self::normalize_card(&paused, Some(cur));
        true
    }

    pub fn remove(&mut self, tab_id: i64, suppress_if_playing: bool) -> bool {
        let existing = self.cards.iter().find(|c| Self::card_tab_id(c) == Some(tab_id));
        let was_playing = existing
            .and_then(|c| c.get("playing").and_then(Value::as_bool))
            .unwrap_or(false);
        if suppress_if_playing && was_playing {
            self.dismissed_tabs.insert(tab_id);
        } else {
            self.dismissed_tabs.remove(&tab_id);
        }
        let before = self.cards.len();
        self.cards.retain(|c| Self::card_tab_id(c) != Some(tab_id));
        self.cards.len() != before
    }

    pub fn clear_suppression(&mut self, tab_id: i64) {
        self.dismissed_tabs.remove(&tab_id);
    }

    pub fn hydrate(&mut self, saved: &[Value]) -> bool {
        let mut seen = HashSet::new();
        let mut next = Vec::new();
        for item in saved {
            let Some(map) = item.as_object() else {
                continue;
            };
            let Some(tab_id) = Self::card_tab_id(map) else {
                continue;
            };
            if seen.insert(tab_id) {
                next.push(Self::normalize_card(map, None));
            }
        }
        self.cards = next;
        true
    }
}
