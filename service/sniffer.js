export const MIN_CHUNK_BYTES = 32 * 1024;

let wasm = null;
let nextMediaStoreId = 1;
let nextRetainedStoreId = 1;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const loadWasm = async () => {
  if (typeof chrome !== "undefined" && chrome.runtime?.getURL) {
    const res = await fetch(chrome.runtime.getURL("service/sniffer.wasm"));
    const { instance } = await WebAssembly.instantiate(await res.arrayBuffer());
    wasm = instance.exports;
    return wasm;
  }
  const [{ readFileSync }, { fileURLToPath }] = await Promise.all([
    import("node:fs"),
    import("node:url"),
  ]);
  const bytes = readFileSync(fileURLToPath(new URL("./sniffer.wasm", import.meta.url)));
  const { instance } = await WebAssembly.instantiate(bytes);
  wasm = instance.exports;
  return wasm;
};

export const snifferReady = loadWasm();
export const isSnifferReady = () => Boolean(wasm);

const callWasm = (op, payload = {}) => {
  if (!wasm) throw new Error("sniffer.wasm not initialized; await snifferReady first");
  const input = encoder.encode(JSON.stringify({ op, now: Date.now(), ...payload }));
  const inPtr = wasm.alloc(input.length);
  new Uint8Array(wasm.memory.buffer, inPtr, input.length).set(input);
  const outPtr = wasm.call(inPtr, input.length);
  const len = wasm.out_len();
  const outText = decoder.decode(new Uint8Array(wasm.memory.buffer, outPtr, len));
  wasm.dealloc(inPtr, input.length);
  return JSON.parse(outText);
};

const toUndef = value => (value === null ? undefined : value);
const toStr = value => (value == null ? "" : String(value));

export const shouldProjectSidebar = opts => (
  wasm ? Boolean(callWasm("should_project_sidebar", opts || {})) : false
);
export const normalizeHttpsUrl = value => callWasm("normalize_https_url", { value: typeof value === "string" ? value : "" });
export const isNoiseSubframeTitle = title => callWasm("is_noise_subframe_title", { title: toStr(title) });
export const cleanPageTitle = (title, pageUrl) => callWasm("clean_page_title", { title: toStr(title), pageUrl: toStr(pageUrl) });
export const xhsNoteId = value => toUndef(callWasm("xhs_note_id", { value: toStr(value) }));
export const douyinVideoId = value => toUndef(callWasm("douyin_video_id", { value: toStr(value) }));
export const youtubeVideoId = value => toUndef(callWasm("youtube_video_id", { value: toStr(value) }));
export const bilibiliVideoInfo = value => callWasm("bilibili_video_info", { value: toStr(value) });
export const isPlatformVideoPage = value => callWasm("is_platform_video_page", { value: toStr(value) });
export const pageScopeKey = value => callWasm("page_scope_key", { value: toStr(value) });
export const isRawMseChunkUrl = (urlText, pageUrl) => callWasm("is_raw_mse_chunk_url", { urlText: toStr(urlText), pageUrl: toStr(pageUrl) });
export const extractPageVideoCandidate = opts => callWasm("extract_page_video_candidate", { opts: opts || {} });
export const dplayerStreamKey = value => toUndef(callWasm("dplayer_stream_key", { value: toStr(value) }));
export const normalizeBlockedDomains = input => callWasm("normalize_blocked_domains", { input: input ?? [] });
export const isDomainBlocked = (value, blockedDomains) => callWasm("is_domain_blocked", { value: toStr(value), blockedDomains: blockedDomains || [] });
export const getHeader = (headers, name) => toUndef(callWasm("get_header", { headers: headers ?? null, name: toStr(name) }));
export const extractRequestHeaders = headers => callWasm("extract_request_headers", { headers: headers ?? null });
export const mediaDedupKey = value => toUndef(callWasm("media_dedup_key", { value: toStr(value) }));
export const detectMediaCandidate = opts => callWasm("detect_media_candidate", { opts: opts || {} });

export const selectDouyinCard = ({ cards, currentVideoId, pageMedia, rememberedBySource } = {}) => {
  const rememberedObj = rememberedBySource instanceof Map
    ? Object.fromEntries(rememberedBySource.entries())
    : (rememberedBySource || {});
  const res = callWasm("select_douyin_card", {
    cards: Array.isArray(cards) ? cards : [],
    currentVideoId: currentVideoId ?? null,
    pageMedia: pageMedia ?? null,
    rememberedBySource: rememberedObj,
  });
  if (rememberedBySource instanceof Map && res?.remembered) {
    rememberedBySource.clear();
    for (const [k, v] of Object.entries(res.remembered)) rememberedBySource.set(k, v);
  }
  return toUndef(res?.selected ?? null);
};

export const selectXhsCard = ({ cards, currentNoteId, pageMedia } = {}) => toUndef(callWasm("select_xhs_card", {
  cards: Array.isArray(cards) ? cards : [],
  currentNoteId: currentNoteId ?? null,
  pageMedia: pageMedia ?? null,
}));

export const createMediaStore = () => {
  const storeId = nextMediaStoreId++;
  return {
    getBlockedDomains: () => callWasm("ms_get_blocked_domains", { storeId }),
    setBlockedDomains: list => { callWasm("ms_set_blocked_domains", { storeId, list: list ?? [] }); },
    recordRequestHeaders: (requestId, url, tabId, requestHeaders, pageUrl) => {
      if (requestId == null) return;
      callWasm("ms_record_request_headers", {
        storeId,
        requestId: String(requestId),
        url: toStr(url),
        tabId,
        requestHeaders: requestHeaders ?? null,
        pageUrl: toStr(pageUrl),
      });
    },
    takeRequestHeaders: requestId => toUndef(callWasm("ms_take_request_headers", {
      storeId,
      requestId: requestId == null ? "" : String(requestId),
    })),
    addCandidate: (tabId, candidate) => (
      candidate ? callWasm("ms_add_candidate", { storeId, tabId, candidate }) : null
    ),
    applyDplayerPairs: (tabId, pairs) => callWasm("ms_apply_dplayer_pairs", { storeId, tabId, pairs: Array.isArray(pairs) ? pairs : [] }),
    ensurePlatformCandidate: (tabId, { pageUrl = "", title = "" } = {}) => callWasm("ms_ensure_platform_candidate", { storeId, tabId, pageUrl, title }),
    setTopPageInfo: (tabId, { url = "", title = "" } = {}) => callWasm("ms_set_top_page_info", { storeId, tabId, url, title }),
    setActiveMediaSource: (tabId, media) => callWasm("ms_set_active_media_source", { storeId, tabId, media: media ?? null }),
    handleUrlChange: (tabId, newUrl) => callWasm("ms_handle_url_change", { storeId, tabId, newUrl: toStr(newUrl) }),
    updatePageProbe: (tabId, probe, { frameId = 0, topTitle = "", topUrl = "" } = {}) => callWasm("ms_update_page_probe", {
      storeId,
      tabId,
      probe: probe || {},
      frameId,
      topTitle,
      topUrl,
    }),
    getTabItems: (tabId, currentTabUrl) => callWasm("ms_get_tab_items", { storeId, tabId, currentTabUrl: toStr(currentTabUrl) }),
    getBadgeCount: (tabId, currentTabUrl) => callWasm("ms_get_tab_items", { storeId, tabId, currentTabUrl: toStr(currentTabUrl) }).length,
    getPageMeta: tabId => callWasm("ms_get_page_meta", { storeId, tabId }),
    dismissItem: (tabId, keyOrId, currentUrl) => callWasm("ms_dismiss_item", { storeId, tabId, keyOrId: toStr(keyOrId), currentUrl: toStr(currentUrl) }),
    removeItem: (tabId, keyOrId) => callWasm("ms_remove_item", { storeId, tabId, keyOrId: toStr(keyOrId) }),
    resetSuppression: tabId => { callWasm("ms_reset_suppression", { storeId, tabId }); },
    clearTab: (tabId, { suppressUrl = null } = {}) => { callWasm("ms_clear_tab", { storeId, tabId, suppressUrl: suppressUrl ?? "" }); },
    removeTab: tabId => callWasm("ms_remove_tab", { storeId, tabId }),
  };
};

export const createRetainedStore = () => {
  const storeId = nextRetainedStoreId++;
  return {
    list: () => callWasm("rs_list", { storeId }),
    has: tabId => callWasm("rs_has", { storeId, tabId }),
    get: tabId => callWasm("rs_get", { storeId, tabId }),
    upsert: (card, { promote = false, pauseOthers = false, force = false } = {}) => callWasm("rs_upsert", {
      storeId,
      card: card ?? null,
      promote,
      pauseOthers,
      force,
    }),
    markPaused: tabId => callWasm("rs_mark_paused", { storeId, tabId }),
    remove: (tabId, { suppressIfPlaying = false } = {}) => callWasm("rs_remove", { storeId, tabId, suppressIfPlaying }),
    clearSuppression: tabId => { callWasm("rs_clear_suppression", { storeId, tabId }); },
    hydrate: saved => callWasm("rs_hydrate", { storeId, saved: Array.isArray(saved) ? saved : [] }),
  };
};
