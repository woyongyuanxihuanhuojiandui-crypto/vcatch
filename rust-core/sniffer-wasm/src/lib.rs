pub mod rules;
pub mod stores;

use rules::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use stores::*;

struct Engine {
    media_stores: HashMap<u32, MediaStore>,
    retained_stores: HashMap<u32, RetainedStore>,
    out_buf: Vec<u8>,
}

impl Engine {
    fn new() -> Self {
        Self {
            media_stores: HashMap::new(),
            retained_stores: HashMap::new(),
            out_buf: Vec::new(),
        }
    }

    fn media(&mut self, id: u32) -> &mut MediaStore {
        self.media_stores.entry(id).or_default()
    }

    fn retained(&mut self, id: u32) -> &mut RetainedStore {
        self.retained_stores.entry(id).or_default()
    }
}

thread_local! {
    static ENGINE: RefCell<Engine> = RefCell::new(Engine::new());
}

fn str_arg<'a>(req: &'a Value, key: &str) -> &'a str {
    req.get(key).and_then(Value::as_str).unwrap_or("")
}

fn opt_str_arg<'a>(req: &'a Value, key: &str) -> Option<&'a str> {
    req.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn i64_arg(req: &Value, key: &str) -> Option<i64> {
    req.get(key).and_then(Value::as_i64)
}

fn u32_arg(req: &Value, key: &str) -> u32 {
    req.get(key).and_then(Value::as_u64).unwrap_or(1) as u32
}

fn bool_arg(req: &Value, key: &str) -> bool {
    req.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn dispatch_json(input: &str) -> String {
    let req: Value = match serde_json::from_str(input) {
        Ok(v) => v,
        Err(err) => return json!({ "error": format!("invalid json: {err}") }).to_string(),
    };
    let op = str_arg(&req, "op");
    let now = req.get("now").and_then(Value::as_u64).unwrap_or(0);

    let res: Value = ENGINE.with(|cell| {
        let mut eng = cell.borrow_mut();
        match op {
            "should_project_sidebar" => Value::Bool(should_project_sidebar(
                bool_arg(&req, "isActiveCard"),
                i64_arg(&req, "controlTabId"),
                i64_arg(&req, "activeTabId"),
                bool_arg(&req, "isPlaying"),
                bool_arg(&req, "isPip"),
            )),
            "normalize_https_url" => Value::String(normalize_https_url(str_arg(&req, "value"))),
            "is_noise_subframe_title" => {
                Value::Bool(is_noise_subframe_title(str_arg(&req, "title")))
            }
            "clean_page_title" => Value::String(clean_page_title(
                str_arg(&req, "title"),
                opt_str_arg(&req, "pageUrl"),
            )),
            "xhs_note_id" => match xhs_note_id(str_arg(&req, "value")) {
                Some(id) => Value::String(id),
                None => Value::Null,
            },
            "douyin_video_id" => match douyin_video_id(str_arg(&req, "value")) {
                Some(id) => Value::String(id),
                None => Value::Null,
            },
            "youtube_video_id" => match youtube_video_id(str_arg(&req, "value")) {
                Some(id) => Value::String(id),
                None => Value::Null,
            },
            "bilibili_video_info" => serde_json::to_value(bilibili_video_info(str_arg(&req, "value")))
                .unwrap_or(Value::Null),
            "is_platform_video_page" => Value::Bool(is_platform_video_page(str_arg(&req, "value"))),
            "page_scope_key" => Value::String(page_scope_key(str_arg(&req, "value"))),
            "is_raw_mse_chunk_url" => Value::Bool(is_raw_mse_chunk_url(
                str_arg(&req, "urlText"),
                opt_str_arg(&req, "pageUrl"),
            )),
            "dplayer_stream_key" => match dplayer_stream_key(str_arg(&req, "value")) {
                Some(k) => Value::String(k),
                None => Value::Null,
            },
            "normalize_blocked_domains" => {
                let input_val = req.get("input").unwrap_or(&Value::Null);
                serde_json::to_value(normalize_blocked_domains(input_val)).unwrap_or(Value::Null)
            }
            "is_domain_blocked" => {
                let domains: Vec<String> = req
                    .get("blockedDomains")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                Value::Bool(is_domain_blocked(str_arg(&req, "value"), &domains))
            }
            "get_header" => match get_header(
                req.get("headers").unwrap_or(&Value::Null),
                str_arg(&req, "name"),
            ) {
                Some(v) => Value::String(v),
                None => Value::Null,
            },
            "extract_request_headers" => serde_json::to_value(extract_request_headers(
                req.get("headers").unwrap_or(&Value::Null),
            ))
            .unwrap_or_else(|_| json!({})),
            "media_dedup_key" => match media_dedup_key(str_arg(&req, "value")) {
                Some(k) => Value::String(k),
                None => Value::Null,
            },
            "extract_page_video_candidate" => {
                let opts = req.get("opts").cloned().unwrap_or_else(|| json!({}));
                let parsed: Result<ExtractPageVideoInput, _> = serde_json::from_value(opts);
                match parsed.ok().and_then(|i| extract_page_video_candidate(&i, now)) {
                    Some(c) => serde_json::to_value(c).unwrap_or(Value::Null),
                    None => Value::Null,
                }
            }
            "detect_media_candidate" => {
                let opts = req.get("opts").cloned().unwrap_or_else(|| json!({}));
                let parsed: Result<DetectMediaInput, _> = serde_json::from_value(opts);
                match parsed.ok().and_then(|i| detect_media_candidate(&i, now)) {
                    Some(c) => serde_json::to_value(c).unwrap_or(Value::Null),
                    None => Value::Null,
                }
            }
            "select_douyin_card" => {
                let cards: Vec<MediaCandidate> = req
                    .get("cards")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let current_video_id = opt_str_arg(&req, "currentVideoId");
                let page_media: Option<ActiveMedia> = req
                    .get("pageMedia")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let mut remembered: BTreeMap<String, String> = req
                    .get("rememberedBySource")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let selected = select_douyin_card(
                    &cards,
                    current_video_id,
                    page_media.as_ref(),
                    &mut remembered,
                );
                json!({
                    "selected": selected,
                    "remembered": remembered,
                })
            }
            "select_xhs_card" => {
                let cards: Vec<MediaCandidate> = req
                    .get("cards")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let current_note_id = opt_str_arg(&req, "currentNoteId");
                let page_media: Option<ActiveMedia> = req
                    .get("pageMedia")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                serde_json::to_value(select_xhs_card(
                    &cards,
                    current_note_id,
                    page_media.as_ref(),
                ))
                .unwrap_or(Value::Null)
            }

            // --- MediaStore ops ---
            "ms_get_blocked_domains" => {
                let id = u32_arg(&req, "storeId");
                serde_json::to_value(eng.media(id).get_blocked_domains()).unwrap_or_else(|_| json!([]))
            }
            "ms_set_blocked_domains" => {
                let id = u32_arg(&req, "storeId");
                let list = req.get("list").unwrap_or(&Value::Null);
                eng.media(id).set_blocked_domains(list);
                Value::Bool(true)
            }
            "ms_record_request_headers" => {
                let id = u32_arg(&req, "storeId");
                if let Some(req_id) = opt_str_arg(&req, "requestId") {
                    eng.media(id).record_request_headers(
                        req_id.to_string(),
                        str_arg(&req, "url").to_string(),
                        i64_arg(&req, "tabId").unwrap_or(-1),
                        req.get("requestHeaders").unwrap_or(&Value::Null),
                        str_arg(&req, "pageUrl").to_string(),
                    );
                }
                Value::Bool(true)
            }
            "ms_take_request_headers" => {
                let id = u32_arg(&req, "storeId");
                match opt_str_arg(&req, "requestId")
                    .and_then(|rid| eng.media(id).take_request_headers(rid))
                {
                    Some(h) => serde_json::to_value(h).unwrap_or(Value::Null),
                    None => Value::Null,
                }
            }
            "ms_add_candidate" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Null;
                };
                let parsed: Result<MediaCandidate, _> =
                    serde_json::from_value(req.get("candidate").cloned().unwrap_or(Value::Null));
                match parsed.ok().and_then(|c| eng.media(id).add_candidate(tab_id, c)) {
                    Some(stored) => serde_json::to_value(stored).unwrap_or(Value::Null),
                    None => Value::Null,
                }
            }
            "ms_apply_dplayer_pairs" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                let pairs: Vec<DplayerPair> = req
                    .get("pairs")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                Value::Bool(eng.media(id).apply_dplayer_pairs(tab_id, &pairs))
            }
            "ms_ensure_platform_candidate" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).ensure_platform_candidate(
                    tab_id,
                    str_arg(&req, "pageUrl"),
                    str_arg(&req, "title"),
                    now,
                ))
            }
            "ms_set_top_page_info" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).set_top_page_info(
                    tab_id,
                    str_arg(&req, "url"),
                    str_arg(&req, "title"),
                    now,
                ))
            }
            "ms_set_active_media_source" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                let media: Option<ActiveMedia> = req
                    .get("media")
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                Value::Bool(eng.media(id).set_active_media_source(tab_id, media))
            }
            "ms_handle_url_change" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).handle_url_change(tab_id, str_arg(&req, "newUrl")))
            }
            "ms_update_page_probe" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                let parsed: Result<PageProbeInput, _> =
                    serde_json::from_value(req.get("probe").cloned().unwrap_or_else(|| json!({})));
                let Ok(probe) = parsed else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).update_page_probe(
                    tab_id,
                    &probe,
                    i64_arg(&req, "frameId").unwrap_or(0),
                    str_arg(&req, "topTitle"),
                    str_arg(&req, "topUrl"),
                    now,
                ))
            }
            "ms_get_tab_items" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return json!([]);
                };
                serde_json::to_value(
                    eng.media(id)
                        .get_tab_items(tab_id, opt_str_arg(&req, "currentTabUrl")),
                )
                .unwrap_or_else(|_| json!([]))
            }
            "ms_get_page_meta" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Null;
                };
                serde_json::to_value(eng.media(id).get_page_meta(tab_id)).unwrap_or(Value::Null)
            }
            "ms_dismiss_item" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).dismiss_item(
                    tab_id,
                    str_arg(&req, "keyOrId"),
                    opt_str_arg(&req, "currentUrl"),
                ))
            }
            "ms_remove_item" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).remove_item(tab_id, str_arg(&req, "keyOrId")))
            }
            "ms_reset_suppression" => {
                let id = u32_arg(&req, "storeId");
                if let Some(tab_id) = i64_arg(&req, "tabId") {
                    eng.media(id).reset_suppression(tab_id);
                }
                Value::Bool(true)
            }
            "ms_clear_tab" => {
                let id = u32_arg(&req, "storeId");
                if let Some(tab_id) = i64_arg(&req, "tabId") {
                    eng.media(id)
                        .clear_tab(tab_id, opt_str_arg(&req, "suppressUrl"));
                }
                Value::Bool(true)
            }
            "ms_remove_tab" => {
                let id = u32_arg(&req, "storeId");
                let Some(tab_id) = i64_arg(&req, "tabId") else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.media(id).remove_tab(tab_id))
            }

            // --- RetainedStore ops ---
            "rs_list" => {
                let id = u32_arg(&req, "storeId");
                Value::Array(eng.retained(id).list())
            }
            "rs_has" => {
                let id = u32_arg(&req, "storeId");
                Value::Bool(
                    i64_arg(&req, "tabId")
                        .map(|t| eng.retained(id).has(t))
                        .unwrap_or(false),
                )
            }
            "rs_get" => {
                let id = u32_arg(&req, "storeId");
                i64_arg(&req, "tabId")
                    .and_then(|t| eng.retained(id).get(t))
                    .unwrap_or(Value::Null)
            }
            "rs_upsert" => {
                let id = u32_arg(&req, "storeId");
                let Some(card) = req.get("card").and_then(Value::as_object) else {
                    return Value::Bool(false);
                };
                Value::Bool(eng.retained(id).upsert(
                    card,
                    bool_arg(&req, "promote"),
                    bool_arg(&req, "pauseOthers"),
                    bool_arg(&req, "force"),
                ))
            }
            "rs_mark_paused" => {
                let id = u32_arg(&req, "storeId");
                Value::Bool(
                    i64_arg(&req, "tabId")
                        .map(|t| eng.retained(id).mark_paused(t))
                        .unwrap_or(false),
                )
            }
            "rs_remove" => {
                let id = u32_arg(&req, "storeId");
                Value::Bool(
                    i64_arg(&req, "tabId")
                        .map(|t| eng.retained(id).remove(t, bool_arg(&req, "suppressIfPlaying")))
                        .unwrap_or(false),
                )
            }
            "rs_clear_suppression" => {
                let id = u32_arg(&req, "storeId");
                if let Some(t) = i64_arg(&req, "tabId") {
                    eng.retained(id).clear_suppression(t);
                }
                Value::Bool(true)
            }
            "rs_hydrate" => {
                let id = u32_arg(&req, "storeId");
                let saved = req
                    .get("saved")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                Value::Bool(eng.retained(id).hydrate(&saved))
            }

            _ => json!({ "error": format!("unknown op: {op}") }),
        }
    });

    res.to_string()
}

// --- Minimal zero-dependency WASM C ABI ---

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buf = Vec::<u8>::with_capacity(len.max(1));
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

#[no_mangle]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        let _ = Vec::from_raw_parts(ptr, 0, len.max(1));
    }
}

#[no_mangle]
pub unsafe extern "C" fn call(ptr: *const u8, len: usize) -> *const u8 {
    let slice = if ptr.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    };
    let input = std::str::from_utf8(slice).unwrap_or("{}");
    let out = dispatch_json(input);
    ENGINE.with(|cell| {
        let mut eng = cell.borrow_mut();
        eng.out_buf = out.into_bytes();
        eng.out_buf.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn out_len() -> usize {
    ENGINE.with(|cell| cell.borrow().out_buf.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    #[test]
    fn test_douyin_and_xhs_and_retained_rules_in_rust() {
        assert_eq!(
            xhs_note_id("https://www.xiaohongshu.com/explore/65abc123?xsec=1").as_deref(),
            Some("65abc123")
        );
        assert_eq!(
            xhs_note_id("https://www.xiaohongshu.com/discovery/item/note9").as_deref(),
            Some("note9")
        );
        assert_eq!(
            douyin_video_id("https://www.douyin.com/discover?modal_id=778899").as_deref(),
            Some("778899")
        );
        assert_eq!(
            clean_page_title("逆天小游戏2442_哔哩哔哩bilibili", Some("https://www.bilibili.com/video/BV1wCSuzzEsw")),
            "逆天小游戏2442"
        );
        assert_eq!(
            clean_page_title("(3) Never Gonna Give You Up - YouTube", Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")),
            "Never Gonna Give You Up"
        );

        let mut ms = MediaStore::default();
        for i in 1..=7u64 {
            let mut c = detect_media_candidate(
                &DetectMediaInput {
                    url: format!("https://v26.douyinvod.com/p/video/tos/cn/tos-cn/clip-{i}"),
                    response_headers: json!([{ "name": "Content-Type", "value": "video/mp4" }]),
                    page_url: Some("https://www.douyin.com/".to_string()),
                    tab_id: 1,
                    ..Default::default()
                },
                i * 100,
            )
            .unwrap();
            c.timestamp = i * 100;
            ms.add_candidate(1, c);
        }
        assert_eq!(ms.get_tab_items(1, Some("https://www.douyin.com/")).len(), 0);
        ms.set_active_media_source(
            1,
            Some(ActiveMedia {
                source: "https://v3.douyinvod.com/x/video/tos/cn/tos-cn/clip-4?sig=9".to_string(),
                sources: vec![],
            }),
        );
        let picked = ms.get_tab_items(1, Some("https://www.douyin.com/"));
        assert_eq!(picked.len(), 1);
        assert!(picked[0].url.contains("clip-4"));

        let mut rs = RetainedStore::default();
        let mut a = Map::new();
        a.insert("tabId".into(), json!(1));
        a.insert("playing".into(), json!(true));
        let mut b = Map::new();
        b.insert("tabId".into(), json!(2));
        b.insert("playing".into(), json!(true));
        assert!(rs.upsert(&a, true, true, true));
        assert!(rs.upsert(&b, true, true, true));
        let list = rs.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["tabId"], json!(2));
        assert_eq!(list[0]["playing"], json!(true));
        assert_eq!(list[1]["tabId"], json!(1));
        assert_eq!(list[1]["playing"], json!(false));
        assert_eq!(list[1]["retainedReason"], json!("paused"));
    }
}
