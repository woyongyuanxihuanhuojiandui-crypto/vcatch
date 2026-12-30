import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { createNativeBridge } from "../service/native-bridge.js";
import {
  MIN_CHUNK_BYTES,
  bilibiliVideoInfo,
  cleanPageTitle,
  createMediaStore,
  createRetainedStore,
  detectMediaCandidate,
  douyinVideoId,
  extractPageVideoCandidate,
  extractRequestHeaders,
  isDomainBlocked,
  isNoiseSubframeTitle,
  isRawMseChunkUrl,
  mediaDedupKey,
  normalizeBlockedDomains,
  normalizeHttpsUrl,
  selectDouyinCard,
  selectXhsCard,
  shouldProjectSidebar,
  snifferReady,
  xhsNoteId,
  youtubeVideoId,
} from "../service/sniffer.js";

await snifferReady;

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const EXT_ROOT = path.resolve(__dirname, "..");

const collectJsFiles = dir => {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (["tests", "rust-core", "dist", "scripts", "yt-dlp-plugins"].includes(entry.name)) continue;
      out.push(...collectJsFiles(full));
    } else if (entry.name.endsWith(".js")) {
      out.push(full);
    }
  }
  return out;
};

/* --- sniffer.js tests --- */

test("sniffer detects supported media extensions and MIME types", () => {
  const cases = [
    { url: "https://cdn.example.com/live/master.m3u8?token=1", kind: "hls", ext: "m3u8" },
    { url: "https://cdn.example.com/dash/manifest.mpd", kind: "dash", ext: "mpd" },
    { url: "https://cdn.example.com/video/clip.mp4", kind: "video", ext: "mp4" },
    { url: "https://cdn.example.com/video/clip.webm", kind: "video", ext: "webm" },
    { url: "https://cdn.example.com/video/live.flv", kind: "video", ext: "flv" },
    { url: "https://cdn.example.com/seg/chunk.m4s", kind: "video", ext: "m4s" },
    { url: "https://cdn.example.com/audio/track.mp3", kind: "audio", ext: "mp3" },
    { url: "https://cdn.example.com/audio/track.m4a", kind: "audio", ext: "m4a" },
    { url: "https://cdn.example.com/audio/track.aac", kind: "audio", ext: "aac" },
    {
      url: "https://cdn.example.com/opaque-endpoint",
      responseHeaders: [{ name: "Content-Type", value: "application/vnd.apple.mpegurl; charset=utf-8" }],
      kind: "hls",
      ext: "m3u8",
    },
    {
      url: "https://cdn.example.com/dash-endpoint",
      responseHeaders: [{ name: "content-type", value: "application/dash+xml" }],
      kind: "dash",
      ext: "mpd",
    },
    {
      url: "https://cdn.example.com/stream-v",
      responseHeaders: [{ name: "Content-Type", value: "video/mp4" }],
      kind: "video",
      ext: "mp4",
    },
    {
      url: "https://cdn.example.com/stream-a",
      responseHeaders: [{ name: "Content-Type", value: "audio/mpeg" }],
      kind: "audio",
      ext: "mp3",
    },
  ];

  for (const tc of cases) {
    const res = detectMediaCandidate({ ...tc, tabId: 1 });
    assert.ok(res, `expected match for ${tc.url}`);
    assert.equal(res.kind, tc.kind);
    assert.equal(res.ext, tc.ext);
  }
});

test("sniffer ignores non-media, OPTIONS/HEAD, errors, and tiny non-manifest chunks", () => {
  assert.equal(detectMediaCandidate({ url: "https://example.com/app.js", tabId: 1 }), null);
  assert.equal(detectMediaCandidate({ url: "https://example.com/video.mp4", method: "HEAD", tabId: 1 }), null);
  assert.equal(detectMediaCandidate({ url: "https://example.com/video.mp4", method: "OPTIONS", tabId: 1 }), null);
  assert.equal(detectMediaCandidate({ url: "https://example.com/video.mp4", statusCode: 404, tabId: 1 }), null);

  // Tiny non-manifest .m4s chunk without explicit video/audio MIME -> skipped
  assert.equal(
    detectMediaCandidate({
      url: "https://cdn.example.com/chunk-1.m4s",
      responseHeaders: [
        { name: "Content-Type", value: "application/octet-stream" },
        { name: "Content-Length", value: String(MIN_CHUNK_BYTES - 1) },
      ],
      tabId: 1,
    }),
    null,
  );

  // Tiny manifest -> NEVER skipped
  assert.ok(
    detectMediaCandidate({
      url: "https://cdn.example.com/master.m3u8",
      responseHeaders: [
        { name: "Content-Type", value: "application/x-mpegurl" },
        { name: "Content-Length", value: "512" },
      ],
      tabId: 1,
    }),
  );

  // Tiny explicit video/* MIME -> kept
  assert.ok(
    detectMediaCandidate({
      url: "https://cdn.example.com/tiny.mp4",
      responseHeaders: [
        { name: "Content-Type", value: "video/mp4" },
        { name: "Content-Length", value: "1024" },
      ],
      tabId: 1,
    }),
  );
});

test("sniffer extracts Referer, User-Agent, Origin headers and drops others", () => {
  const headers = extractRequestHeaders([
    { name: "referer", value: "https://www.bilibili.com/video/BV1test" },
    { name: "USER-AGENT", value: "Mozilla/5.0 Test" },
    { name: "Origin", value: "https://www.bilibili.com" },
    { name: "Authorization", value: "Bearer secret" },
    { name: "X-Custom", value: "drop-me" },
  ]);
  assert.deepEqual(headers, {
    Referer: "https://www.bilibili.com/video/BV1test",
    "User-Agent": "Mozilla/5.0 Test",
    Origin: "https://www.bilibili.com",
  });
});

test("sniffer handles Douyin video_id / tos dedup, XHS noteId filtering, and DPlayer H.264 > H.265 preference", () => {
  assert.equal(
    mediaDedupKey("https://v26.douyinvod.com/abc?video_id=98765&sign=1"),
    "vid:98765",
  );
  assert.equal(
    mediaDedupKey("https://v3-web.douyinvod.com/prefix/video/tos/cn/tos-cn-ve-15/item1?a=1"),
    "tos:/video/tos/cn/tos-cn-ve-15/item1",
  );
  assert.equal(
    mediaDedupKey("https://cdn.example.com/v.mp4?bytestart=0&byteend=999&id=42"),
    "https://cdn.example.com/v.mp4?id=42",
  );
  assert.equal(xhsNoteId("https://www.xiaohongshu.com/explore/65abc123?xsec=1"), "65abc123");
  assert.equal(douyinVideoId("https://www.douyin.com/discover?modal_id=778899"), "778899");
  assert.equal(douyinVideoId("https://www.douyin.com/video/112233"), "112233");

  const store = createMediaStore();
  // DPlayer H.265 arrives first, then H.264 arrives -> H.264 wins!
  store.addCandidate(7, detectMediaCandidate({
    url: "https://cdn.example.com/hls/h265/index.m3u8?v=1",
    tabId: 7,
  }));
  store.addCandidate(7, detectMediaCandidate({
    url: "https://cdn.example.com/hls/h264/index.m3u8?v=1",
    tabId: 7,
  }));
  assert.equal(store.getTabItems(7).length, 2);

  store.applyDplayerPairs(7, [
    {
      h264: "https://cdn.example.com/hls/h264/index.m3u8",
      h265: "https://cdn.example.com/hls/h265/index.m3u8",
    },
  ]);
  const afterPair = store.getTabItems(7);
  assert.equal(afterPair.length, 1);
  assert.ok(afterPair[0].url.includes("/h264/"));

  // Late H.265 request is suppressed when H.264 already exists
  const rejected = store.addCandidate(7, detectMediaCandidate({
    url: "https://cdn.example.com/hls/h265/index.m3u8?retry=2",
    tabId: 7,
  }));
  assert.equal(rejected, null);
  assert.equal(store.getTabItems(7).length, 1);

  // XHS note filtering keeps strictly 1 card for active note (dedups multi-CDN / untagged feed / clears on feed)
  assert.equal(xhsNoteId("https://www.xiaohongshu.com/discovery/item/noteC?x=1"), "noteC");
  assert.equal(xhsNoteId("https://www.xiaohongshu.com/user/profile/uid1/noteD"), "noteD");
  assert.equal(xhsNoteId("https://www.xiaohongshu.com/user/profile/uid1"), undefined);

  store.addCandidate(9, detectMediaCandidate({
    url: "https://sns-video-bd.xhscdn.com/stream/feed-untagged.mp4",
    pageUrl: "https://www.xiaohongshu.com/explore",
    tabId: 9,
  }));
  store.addCandidate(9, detectMediaCandidate({
    url: "https://sns-video-bd.xhscdn.com/stream/note-a.mp4",
    pageUrl: "https://www.xiaohongshu.com/explore/noteA",
    tabId: 9,
  }));
  store.addCandidate(9, {
    ...detectMediaCandidate({
      url: "https://sns-video-bd.xhscdn.com/stream/note-b-110.mp4",
      pageUrl: "https://www.xiaohongshu.com/explore/noteB",
      tabId: 9,
    }),
    timestamp: 1000,
  });
  store.addCandidate(9, {
    ...detectMediaCandidate({
      url: "https://sns-video-hw.xhscdn.com/stream/note-b-259.mp4",
      pageUrl: "https://www.xiaohongshu.com/explore/noteB",
      tabId: 9,
    }),
    timestamp: 2000,
  });
  const xhsItems = store.getTabItems(9, "https://www.xiaohongshu.com/explore/noteB");
  assert.equal(xhsItems.length, 1, "XHS note must never duplicate cards across multiple CDN/codec streams");
  assert.ok(xhsItems[0].url.includes("note-b-259.mp4"));

  // Active <video> source selects the exact playing XHS stream
  store.setActiveMediaSource(9, { source: "https://sns-video-bd.xhscdn.com/stream/note-b-110.mp4", sources: [] });
  const xhsActive = store.getTabItems(9, "https://www.xiaohongshu.com/explore/noteB");
  assert.equal(xhsActive.length, 1);
  assert.ok(xhsActive[0].url.includes("note-b-110.mp4"));

  // Leaving note modal back to /explore clears note cards
  assert.equal(store.getTabItems(9, "https://www.xiaohongshu.com/explore").length, 0);

  // Dismissing an XHS card removes all duplicate streams for that note so no backup stream resurrects
  store.dismissItem(9, xhsActive[0].key, "https://www.xiaohongshu.com/explore/noteB");
  assert.equal(store.getTabItems(9, "https://www.xiaohongshu.com/explore/noteB").length, 0);
});

test("Douyin aligns with pre-Rust selectDouyinCard: 1 active card from preloaded feed, sticky blob binding, and SPA preservation", () => {
  const store = createMediaStore();
  // Simulate 7 preloaded videos on Douyin homepage feed (www.douyin.com, no modal_id)
  for (let i = 1; i <= 7; i++) {
    store.addCandidate(15, {
      ...detectMediaCandidate({
        url: `https://v26.douyinvod.com/prefix/video/tos/cn/tos-cn-ve-15/clip-${i}?mime_type=video_mp4`,
        responseHeaders: [{ name: "Content-Type", value: "video/mp4" }],
        pageUrl: "https://www.douyin.com/",
        tabId: 15,
      }),
      timestamp: i * 100,
    });
  }
  // Without active video or modal_id, never flood sidebar with all 7 preloaded videos
  assert.equal(store.getTabItems(15, "https://www.douyin.com/").length, 0);

  // Active HTTP(S) <video> source matches normalized /video/tos/ path -> strictly 1 card
  store.setActiveMediaSource(15, {
    source: "https://v3-web.douyinvod.com/other/video/tos/cn/tos-cn-ve-15/clip-3?sign=fresh",
    sources: [],
  });
  const activeDirect = store.getTabItems(15, "https://www.douyin.com/");
  assert.equal(activeDirect.length, 1);
  assert.ok(activeDirect[0].url.includes("clip-3"));

  // Active blob: MSE source gets sticky binding, distinct blobs never collide
  store.setActiveMediaSource(15, { source: "blob:https://www.douyin.com/b-1", sources: [] });
  const blob1 = store.getTabItems(15, "https://www.douyin.com/");
  assert.equal(blob1.length, 1);
  assert.ok(blob1[0].url.includes("clip-7"), "first blob binds newest unbound card");

  store.setActiveMediaSource(15, { source: "blob:https://www.douyin.com/b-2", sources: [] });
  const blob2 = store.getTabItems(15, "https://www.douyin.com/");
  assert.equal(blob2.length, 1);
  assert.notEqual(blob2[0].key, blob1[0].key, "second blob must not collide with first blob");

  // Scrolling back to b-1 restores its sticky card
  store.setActiveMediaSource(15, { source: "blob:https://www.douyin.com/b-1", sources: [] });
  assert.equal(store.getTabItems(15, "https://www.douyin.com/")[0].key, blob1[0].key);

  // SPA modal_id change preserves buffered items and selects matching video_id when no pageMedia
  store.setTopPageInfo(15, { url: "https://www.douyin.com/", title: "抖音精选" });
  store.addCandidate(15, {
    ...detectMediaCandidate({
      url: "https://v26.douyinvod.com/play?video_id=vid888",
      responseHeaders: [{ name: "Content-Type", value: "video/mp4" }],
      pageUrl: "https://www.douyin.com/?modal_id=888",
      tabId: 15,
    }),
    timestamp: 900,
  });
  store.handleUrlChange(15, "https://www.douyin.com/?modal_id=888");
  store.setActiveMediaSource(15, null);
  const byModal = store.getTabItems(15, "https://www.douyin.com/?modal_id=888");
  assert.equal(byModal.length, 1);
  assert.equal(byModal[0].key, "vid:vid888");

  // Direct unit check on exported selectDouyinCard & selectXhsCard
  const remembered = new Map();
  const cards = [
    { key: "k1", url: "https://v1.douyinvod.com/a?video_id=1", douyinVideoId: "100", timestamp: 10 },
    { key: "k2", url: "https://v2.douyinvod.com/b?video_id=2", douyinVideoId: "200", timestamp: 20 },
  ];
  assert.equal(selectDouyinCard({ cards, currentVideoId: undefined, pageMedia: null, rememberedBySource: remembered }), undefined);
  assert.equal(selectDouyinCard({ cards, currentVideoId: "100", pageMedia: null, rememberedBySource: remembered })?.key, "k1");
  assert.equal(selectXhsCard({ cards: [{ key: "x1", url: "https://a.xhscdn.com/1.mp4", xhsNoteId: "n1", timestamp: 1 }], currentNoteId: undefined, pageMedia: null }), undefined);
});

test("sniffer respects blocked_domains for both media URL and pageUrl", () => {
  const blocked = normalizeBlockedDomains(["*.BlockedSite.com", "https://ads.example.org/path", "foo.net\nbar.net"]);
  assert.deepEqual(blocked, ["blockedsite.com", "ads.example.org", "foo.net", "bar.net"]);
  assert.equal(isDomainBlocked("https://cdn.blockedsite.com/a.mp4", blocked), true);
  assert.equal(isDomainBlocked("https://allowed.com/a.mp4", blocked), false);

  const store = createMediaStore();
  store.addCandidate(1, detectMediaCandidate({ url: "https://cdn.blockedsite.com/v.mp4", tabId: 1 }));
  store.addCandidate(1, detectMediaCandidate({ url: "https://good.com/v.mp4", pageUrl: "https://foo.net/watch", tabId: 1 }));
  store.addCandidate(1, detectMediaCandidate({ url: "https://good.com/keep.mp4", pageUrl: "https://ok.com/watch", tabId: 1 }));
  assert.equal(store.getTabItems(1).length, 3);

  store.setBlockedDomains(blocked);
  const remaining = store.getTabItems(1);
  assert.equal(remaining.length, 1);
  assert.equal(remaining[0].url, "https://good.com/keep.mp4");
  assert.equal(
    detectMediaCandidate({ url: "https://cdn.bar.net/new.mp4", tabId: 1, blockedDomains: blocked }),
    null,
  );
});

/* --- native-bridge.js tests --- */

const createMockPortFactory = () => {
  const ports = [];
  let lastError = null;
  const connectNative = hostName => {
    const msgListeners = new Set();
    const discListeners = new Set();
    const sent = [];
    const port = {
      hostName,
      sent,
      disconnected: false,
      onMessage: { addListener: fn => msgListeners.add(fn) },
      onDisconnect: { addListener: fn => discListeners.add(fn) },
      postMessage(msg) {
        if (this.disconnected) throw new Error("Port disconnected");
        sent.push(msg);
      },
      disconnect() {
        this.disconnected = true;
      },
      emitMessage(msg) {
        for (const fn of msgListeners) fn(msg);
      },
      emitDisconnect(errText) {
        this.disconnected = true;
        lastError = errText || null;
        for (const fn of discListeners) fn();
      },
    };
    ports.push(port);
    return port;
  };
  return { ports, connectNative, getLastError: () => lastError };
};

test("native-bridge maintains one persistent port, correlates reqId, and fans out push events", async () => {
  const mock = createMockPortFactory();
  const events = [];
  const bridge = createNativeBridge({
    connectNative: mock.connectNative,
    getLastError: mock.getLastError,
    onEvent: ev => events.push(ev),
    requestTimeoutMs: 1000,
  });

  const p1 = bridge.request("ping");
  const p2 = bridge.request("get_state");
  assert.equal(mock.ports.length, 1, "should reuse one persistent port");
  const port = mock.ports[0];
  assert.equal(port.hostName, "com.vcatch.ytdlp");
  assert.equal(port.sent.length, 2);

  // Reply out-of-order to verify reqId correlation
  port.emitMessage({
    type: "response",
    reqId: port.sent[1].reqId,
    ok: true,
    state: "ready",
    tasks: [],
    history: [],
  });
  port.emitMessage({
    type: "event",
    event: "task_update",
    taskId: "t1",
    state: "downloading",
    percent: 42,
  });
  port.emitMessage({
    type: "response",
    reqId: port.sent[0].reqId,
    ok: true,
    state: "ready",
    version: "2.0.0",
    engine: { yt_dlp: "yt-dlp.exe", ffmpeg: "ffmpeg.exe" },
    max_concurrent: 10,
  });

  const [r1, r2] = await Promise.all([p1, p2]);
  assert.equal(r1.version, "2.0.0");
  assert.equal(r2.state, "ready");
  assert.equal(bridge.getStatus().bridgeState, "ready");
  assert.equal(bridge.getStatus().max_concurrent, 10);
  assert.ok(events.some(e => e.event === "task_update" && e.percent === 42));
});

test("native-bridge handles disconnect and reconnect cleanly", async () => {
  const mock = createMockPortFactory();
  const events = [];
  const bridge = createNativeBridge({
    connectNative: mock.connectNative,
    getLastError: mock.getLastError,
    onEvent: ev => events.push(ev),
    requestTimeoutMs: 1000,
  });

  const inflight = bridge.request("download", { url: "https://example.com/v.mp4" });
  mock.ports[0].emitDisconnect("Specified native messaging host not found.");
  await assert.rejects(inflight, /not found/);
  assert.equal(bridge.getStatus().bridgeState, "missing");
  assert.equal(bridge.isConnected(), false);

  const reconPromise = bridge.reconnect();
  assert.equal(mock.ports.length, 2, "reconnect opens a new port");
  const port2 = mock.ports[1];
  assert.equal(port2.sent[0].action, "ping");
  port2.emitMessage({
    type: "response",
    reqId: port2.sent[0].reqId,
    ok: true,
    state: "ready",
    version: "2.0.0",
    max_concurrent: 10,
  });
  const reconRes = await reconPromise;
  assert.equal(reconRes.ok, true);
  assert.equal(bridge.getStatus().bridgeState, "ready");
  assert.ok(events.some(e => e.event === "bridge_state" && e.bridgeState === "missing"));
  assert.ok(events.some(e => e.event === "bridge_state" && e.bridgeState === "ready"));
});

/* --- manifest & syntax validation --- */

test("manifest.json is clean zero-FreeVDH MV3 manifest and all referenced files exist", () => {
  const manifestPath = path.join(EXT_ROOT, "manifest.json");
  const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  assert.equal(manifest.manifest_version, 3);
  assert.equal(manifest.name, "vcatch");
  assert.equal(manifest.version, "2.0.0");
  assert.equal(manifest.background?.service_worker, "service/background.js");
  assert.equal(manifest.background?.type, "module");
  assert.equal(manifest.side_panel?.default_path, "content/sidebar.html");
  assert.match(manifest.content_security_policy?.extension_pages || "", /'wasm-unsafe-eval'/);
  assert.ok(fs.existsSync(path.join(EXT_ROOT, "service/sniffer.wasm")), "missing compiled service/sniffer.wasm");

  for (const perm of ["tabs", "sidePanel", "webRequest", "webNavigation", "scripting", "storage", "notifications", "contextMenus", "nativeMessaging"]) {
    assert.ok(manifest.permissions.includes(perm), `missing permission ${perm}`);
  }
  assert.ok(manifest.host_permissions.includes("<all_urls>"));

  assert.ok(fs.existsSync(path.join(EXT_ROOT, manifest.background.service_worker)));
  assert.ok(fs.existsSync(path.join(EXT_ROOT, manifest.side_panel.default_path)));
  assert.ok(fs.existsSync(path.join(EXT_ROOT, manifest.icons["128"])));
  for (const cs of manifest.content_scripts) {
    for (const file of cs.js) {
      assert.ok(fs.existsSync(path.join(EXT_ROOT, file)), `missing content script ${file}`);
    }
  }

  // Ensure no FreeVDH bloat leaked in
  for (const forbidden of ["service/main.js", "injected", "download_worker", "content/panel.js", "content/history.js"]) {
    assert.equal(fs.existsSync(path.join(EXT_ROOT, forbidden)), false, `forbidden FreeVDH artifact present: ${forbidden}`);
  }

  // Quality option must align with Rust store.rs default ("best")
  const sidebarHtml = fs.readFileSync(path.join(EXT_ROOT, "content/sidebar.html"), "utf8");
  assert.match(sidebarHtml, /<option value="best">/);
  assert.doesNotMatch(sidebarHtml, /<option value="highest">/);
});

test("sniffer detects YouTube watch/shorts/live MSE pages and suppresses googlevideo chunks", () => {
  assert.equal(youtubeVideoId("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=12"), "dQw4w9WgXcQ");
  assert.equal(youtubeVideoId("https://www.youtube.com/shorts/abc123XYZ"), "abc123XYZ");
  assert.equal(youtubeVideoId("https://www.youtube.com/live/liveID99"), "liveID99");
  assert.equal(youtubeVideoId("https://youtu.be/shortId1"), "shortId1");
  assert.equal(youtubeVideoId("https://www.youtube.com/"), undefined);

  assert.equal(cleanPageTitle("(3) Never Gonna Give You Up - YouTube", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"), "Never Gonna Give You Up");
  assert.equal(isRawMseChunkUrl("https://rr4---sn-abc.googlevideo.com/videoplayback?expire=1&itag=137", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"), true);
  assert.equal(detectMediaCandidate({
    url: "https://rr4---sn-abc.googlevideo.com/videoplayback?expire=1&mime=video%2Fmp4",
    responseHeaders: [{ name: "Content-Type", value: "video/mp4" }, { name: "Content-Length", value: "500000" }],
    pageUrl: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
    tabId: 10,
  }), null);

  const store = createMediaStore();
  // Home feed hover preview must NOT create a bogus MSE card
  store.updatePageProbe(10, {
    isTopFrame: true,
    pageUrl: "https://www.youtube.com/",
    title: "YouTube",
    hasBlobVideo: true,
    width: 640,
    height: 360,
    duration: 15,
    media: [],
  }, { frameId: 0 });
  assert.equal(store.getTabItems(10, "https://www.youtube.com/").length, 0);

  // Actual video page creates 1 clean ytdlp card even with blob: src
  store.updatePageProbe(10, {
    isTopFrame: true,
    pageUrl: "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=5s",
    title: "(2) Rick Astley - YouTube",
    ogTitle: "Rick Astley - Never Gonna Give You Up",
    hasBlobVideo: true,
    width: 1920,
    height: 1080,
    duration: 212,
    media: [],
  }, { frameId: 0 });
  const items = store.getTabItems(10, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
  assert.equal(items.length, 1);
  assert.equal(items[0].platform, "youtube");
  assert.equal(items[0].mode, "ytdlp");
  assert.equal(items[0].url, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
  assert.equal(items[0].title, "Rick Astley - Never Gonna Give You Up");
  assert.equal(items[0].poster, "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg");

  // SPA navigation to another video replaces stale card
  store.handleUrlChange(10, "https://www.youtube.com/shorts/newShort42");
  store.updatePageProbe(10, {
    isTopFrame: true,
    pageUrl: "https://www.youtube.com/shorts/newShort42",
    title: "Short Clip - YouTube",
    hasBlobVideo: true,
    width: 1080,
    height: 1920,
    duration: 30,
    media: [],
  }, { frameId: 0 });
  const nextItems = store.getTabItems(10, "https://www.youtube.com/shorts/newShort42");
  assert.equal(nextItems.length, 1);
  assert.equal(nextItems[0].key, "page:youtube:newShort42");
});

test("sniffer produces 1 clean Bilibili card, drops Leader Iframe / header sync / .m4s / bilivideo, and clears on reload", () => {
  assert.equal(bilibiliVideoInfo("https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333.1007")?.url, "https://www.bilibili.com/video/BV1xx411c7mD");
  assert.equal(bilibiliVideoInfo("https://www.bilibili.com/video/BV1xx411c7mD?p=2&vd_source=abc")?.url, "https://www.bilibili.com/video/BV1xx411c7mD?p=2");
  assert.equal(cleanPageTitle("斯坦福必读书_哔哩哔哩_bilibili", "https://www.bilibili.com/video/BV1xx411c7mD"), "斯坦福必读书");
  assert.equal(isNoiseSubframeTitle("Leader Iframe"), true);
  assert.equal(isNoiseSubframeTitle("header sync"), true);

  const store = createMediaStore();
  // Noise background iframes are ignored
  store.updatePageProbe(20, { isTopFrame: false, pageUrl: "https://www.bilibili.com/iframe", title: "Leader Iframe", media: [] }, { frameId: 4, topTitle: "斯坦福必读书_哔哩哔哩_bilibili", topUrl: "https://www.bilibili.com/video/BV1xx411c7mD" });
  store.updatePageProbe(20, { isTopFrame: false, pageUrl: "https://www.bilibili.com/sync", title: "header sync", media: [] }, { frameId: 5, topTitle: "斯坦福必读书_哔哩哔哩_bilibili", topUrl: "https://www.bilibili.com/video/BV1xx411c7mD" });
  // Raw bilivideo / .m4s DASH chunks are rejected
  assert.equal(detectMediaCandidate({
    url: "https://upos-sz-mirrorcos.bilivideo.com/upgcxcode/12/34/video-1.m4s?deadline=1",
    responseHeaders: [{ name: "Content-Type", value: "video/mp4" }, { name: "Content-Length", value: "900000" }],
    pageUrl: "https://www.bilibili.com/video/BV1xx411c7mD",
    tabId: 20,
  }), null);
  assert.equal(store.getTabItems(20, "https://www.bilibili.com/video/BV1xx411c7mD").length, 0);

  // Top frame creates exactly 1 clean card with HTTPS poster
  store.updatePageProbe(20, {
    isTopFrame: true,
    pageUrl: "https://www.bilibili.com/video/BV1xx411c7mD?spm_id_from=333",
    title: "斯坦福必读书_哔哩哔哩_bilibili",
    ogImage: "//i0.hdslb.com/bfs/archive/cover.jpg",
    hasBlobVideo: true,
    width: 1920,
    height: 1080,
    duration: 600,
    media: [],
  }, { frameId: 0 });
  const biliItems = store.getTabItems(20, "https://www.bilibili.com/video/BV1xx411c7mD");
  assert.equal(biliItems.length, 1);
  assert.equal(biliItems[0].platform, "bilibili");
  assert.equal(biliItems[0].title, "斯坦福必读书");
  assert.equal(biliItems[0].poster, "https://i0.hdslb.com/bfs/archive/cover.jpg");

  // Reload clears stale tab items cleanly
  store.clearTab(20);
  assert.equal(store.getTabItems(20, "https://www.bilibili.com/video/BV1xx411c7mD").length, 0);

  // General MSE page emits 1 fallback card when no direct stream exists, suppressed once direct stream arrives
  assert.ok(extractPageVideoCandidate({
    pageUrl: "https://mse.example.com/watch/1",
    title: "MSE Video",
    hasBlobVideo: true,
    width: 1280,
    height: 720,
    duration: 90,
  }));
});

test("background & sidebar implement cross-tab retention, no-referrer thumbnails, and reload clearing", () => {
  const bg = fs.readFileSync(path.join(EXT_ROOT, "service/background.js"), "utf8");
  const sidebar = fs.readFileSync(path.join(EXT_ROOT, "content/sidebar.js"), "utf8");
  const sidebarHtml = fs.readFileSync(path.join(EXT_ROOT, "content/sidebar.html"), "utf8");

  assert.match(bg, /webNavigation\.onCommitted/);
  assert.match(bg, /retainedCards/);
  assert.match(bg, /retention_update/);
  assert.match(bg, /focus-tab/);
  assert.match(bg, /recordTaskMeta/);

  assert.match(sidebar, /referrerPolicy\s*=\s*"no-referrer"/);
  assert.match(sidebar, /getControlTabId/);
  assert.match(sidebar, /getVisibleCards/);
  assert.match(sidebar, /后台播放/);
  assert.match(sidebar, /已暂停/);
  assert.match(sidebar, /(?:hasCards|cards\.length > 0) \|\| hasOrphans/);
  assert.ok(sidebarHtml.indexOf('id="task-list"') < sidebarHtml.indexOf('id="media-list"'));
});

test("already-open YouTube/Bilibili tabs synthesize cards immediately and normalizeHttpsUrl preserves localhost", () => {
  assert.equal(normalizeHttpsUrl("http://127.0.0.1:8080/poster.jpg"), "http://127.0.0.1:8080/poster.jpg");
  assert.equal(normalizeHttpsUrl("http://localhost:3000/thumb.png"), "http://localhost:3000/thumb.png");
  assert.equal(normalizeHttpsUrl("//i0.hdslb.com/bfs/archive/a.jpg"), "https://i0.hdslb.com/bfs/archive/a.jpg");
  assert.equal(normalizeHttpsUrl("http://i0.hdslb.com/bfs/archive/a.jpg"), "https://i0.hdslb.com/bfs/archive/a.jpg");
  assert.equal(normalizeHttpsUrl("http://i.ytimg.com/vi/abc/hqdefault.jpg"), "https://i.ytimg.com/vi/abc/hqdefault.jpg");

  const store = createMediaStore();
  // Synthesize YouTube & Bilibili cards directly from tab URL + title BEFORE page-probe runs
  assert.equal(store.ensurePlatformCandidate(1, {
    pageUrl: "https://www.youtube.com/watch?v=jNQXAC9IVRw",
    title: "Me at the zoo - YouTube",
  }), true);
  const yt = store.getTabItems(1, "https://www.youtube.com/watch?v=jNQXAC9IVRw");
  assert.equal(yt.length, 1);
  assert.equal(yt[0].title, "Me at the zoo");
  assert.equal(yt[0].mode, "ytdlp");
  assert.equal(yt[0].poster, "https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg");

  assert.equal(store.ensurePlatformCandidate(2, {
    pageUrl: "https://www.bilibili.com/video/BV1JfSLzQETH/",
    title: "测试视频_哔哩哔哩_bilibili",
  }), true);
  const bili = store.getTabItems(2, "https://www.bilibili.com/video/BV1JfSLzQETH/");
  assert.equal(bili.length, 1);
  assert.equal(bili[0].title, "测试视频");
  assert.equal(bili[0].mode, "ytdlp");

  // Non-video page must not synthesize a fake card
  assert.equal(store.ensurePlatformCandidate(3, { pageUrl: "https://example.com/", title: "Example" }), false);
  assert.equal(store.getTabItems(3, "https://example.com/").length, 0);

  // Guard projection answer signalingState race in page-media-control.js
  const pmc = fs.readFileSync(path.join(EXT_ROOT, "content/page-media-control.js"), "utf8");
  assert.match(pmc, /signalingState !== "have-local-offer"/);
});

test("3-window mutual exclusion predicate enforces Page / PiP / Sidebar exclusivity", () => {
  // Active video tab itself -> NEVER project in sidebar
  assert.equal(shouldProjectSidebar({ isActiveCard: true, controlTabId: 5, activeTabId: 5, isPlaying: true, isPip: false }), false);
  // PiP active -> NEVER project in sidebar
  assert.equal(shouldProjectSidebar({ isActiveCard: true, controlTabId: 5, activeTabId: 9, isPlaying: true, isPip: true }), false);
  // Paused -> NEVER project in sidebar
  assert.equal(shouldProjectSidebar({ isActiveCard: true, controlTabId: 5, activeTabId: 9, isPlaying: false, isPip: false }), false);
  // Card collapsed -> NEVER project
  assert.equal(shouldProjectSidebar({ isActiveCard: false, controlTabId: 5, activeTabId: 9, isPlaying: true, isPip: false }), false);
  // Background tab actively playing, not PiP, active card -> project!
  assert.equal(shouldProjectSidebar({ isActiveCard: true, controlTabId: 5, activeTabId: 9, isPlaying: true, isPip: false }), true);
});

test("YouTube uses deterministic ytimg poster, SPA invalidates stale poster/meta, and Bilibili suffix without underscore strips cleanly", () => {
  assert.equal(cleanPageTitle("逆天小游戏2442_哔哩哔哩bilibili", "https://www.bilibili.com/video/BV1wCSuzzEsw"), "逆天小游戏2442");
  assert.equal(cleanPageTitle("视频标题-哔哩哔哩_bilibili", "https://www.bilibili.com/video/BV1wCSuzzEsw"), "视频标题");

  // YouTube always ignores signed/stale og:image in favor of deterministic ytimg URL
  const ytCard = extractPageVideoCandidate({
    pageUrl: "https://www.youtube.com/watch?v=0PT5c1z3LL8",
    title: "Microplastics - YouTube",
    ogImage: "https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg",
    poster: "https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg",
    tabId: 1,
  });
  assert.equal(ytCard.poster, "https://i.ytimg.com/vi/0PT5c1z3LL8/hqdefault.jpg");

  // Bilibili SPA navigation invalidates stale poster/width/height/duration from previous BVID
  const store = createMediaStore();
  store.updatePageProbe(12, {
    isTopFrame: true,
    pageUrl: "https://www.bilibili.com/video/BV1wCSuzzEsw",
    title: "逆天小游戏2442_哔哩哔哩bilibili",
    siteTitle: "逆天小游戏2442",
    ogImage: "https://i0.hdslb.com/bfs/archive/old-cover.jpg",
    width: 360,
    height: 640,
    duration: 116,
    hasBlobVideo: true,
  }, { frameId: 0 });
  assert.equal(store.getTabItems(12)[0].poster, "https://i0.hdslb.com/bfs/archive/old-cover.jpg");

  // SPA click to BV2 arrives with stale og:image still matching old cover
  store.updatePageProbe(12, {
    isTopFrame: true,
    pageUrl: "https://www.bilibili.com/video/BV1KkSszsE8m",
    title: "逆天小游戏2442_哔哩哔哩bilibili",
    siteTitle: "新视频标题",
    ogImage: "https://i0.hdslb.com/bfs/archive/old-cover.jpg",
    width: 1920,
    height: 1080,
    duration: 42,
    hasBlobVideo: true,
  }, { frameId: 0 });
  const bv2 = store.getTabItems(12, "https://www.bilibili.com/video/BV1KkSszsE8m");
  assert.equal(bv2.length, 1);
  assert.equal(bv2[0].key, "page:bilibili:BV1KkSszsE8m");
  assert.equal(bv2[0].title, "新视频标题");
  assert.equal(bv2[0].poster, "", "stale og:image from old BVID must be rejected");
  assert.equal(bv2[0].width, 1920);
});

test("dismiss and clear suppress platform card resurrection until reload or URL change", () => {
  const store = createMediaStore();
  const url = "https://www.bilibili.com/video/BV1wCSuzzEsw";
  store.ensurePlatformCandidate(30, { pageUrl: url, title: "逆天小游戏2442_哔哩哔哩bilibili" });
  assert.equal(store.getTabItems(30, url).length, 1);

  // Dismiss (×) suppresses resurrection on same URL
  store.dismissItem(30, "page:bilibili:BV1wCSuzzEsw", url);
  assert.equal(store.ensurePlatformCandidate(30, { pageUrl: url, title: "逆天小游戏2442_哔哩哔哩bilibili" }), false);
  assert.equal(store.getTabItems(30, url).length, 0);

  // Reload (clearTab without suppressUrl) restores detection cleanly
  store.clearTab(30);
  assert.equal(store.ensurePlatformCandidate(30, { pageUrl: url, title: "逆天小游戏2442_哔哩哔哩bilibili" }), true);
  assert.equal(store.getTabItems(30, url).length, 1);

  // Clear (清空当前媒体 with suppressUrl) suppresses resurrection until reload or new video
  store.clearTab(30, { suppressUrl: url });
  assert.equal(store.ensurePlatformCandidate(30, { pageUrl: url, title: "逆天小游戏2442_哔哩哔哩bilibili" }), false);
  assert.equal(store.getTabItems(30, url).length, 0);

  // Navigating to a different video clears suppression
  const url2 = "https://www.bilibili.com/video/BV1KkSszsE8m";
  assert.equal(store.ensurePlatformCandidate(30, { pageUrl: url2, title: "另一个视频_哔哩哔哩bilibili" }), true);
  assert.equal(store.getTabItems(30, url2).length, 1);
});

test("retained cards persist across interruptions and manual pauses until dismissed or tab closed", () => {
  const store = createRetainedStore();

  // Tab 1 starts playing
  assert.equal(store.upsert({ tabId: 1, key: "page:youtube:A", title: "Video A", playing: true }, { promote: true, pauseOthers: true, force: true }), true);
  assert.deepEqual(store.list().map(c => [c.tabId, c.playing, c.retainedReason]), [[1, true, "playing"]]);

  // Tab 2 starts playing -> Tab 1 is interrupted (paused) but stays retained!
  assert.equal(store.upsert({ tabId: 2, key: "page:bilibili:B", title: "Video B", playing: true }, { promote: true, pauseOthers: true, force: true }), true);
  assert.deepEqual(store.list().map(c => [c.tabId, c.playing, c.retainedReason]), [
    [2, true, "playing"],
    [1, false, "paused"],
  ]);

  // Tab 3 starts playing -> both Tab 2 and Tab 1 stay retained as paused
  store.upsert({ tabId: 3, key: "page:youtube:C", title: "Video C", playing: true }, { promote: true, pauseOthers: true, force: true });
  assert.deepEqual(store.list().map(c => [c.tabId, c.playing, c.retainedReason]), [
    [3, true, "playing"],
    [2, false, "paused"],
    [1, false, "paused"],
  ]);

  // Manual pause on Tab 3 keeps Tab 3 in place as paused
  assert.equal(store.markPaused(3), true);
  assert.equal(store.markPaused(3), false);
  assert.deepEqual(store.list().map(c => [c.tabId, c.playing, c.retainedReason]), [
    [3, false, "paused"],
    [2, false, "paused"],
    [1, false, "paused"],
  ]);

  // Metadata refresh on paused Tab 2 preserves order & paused state
  assert.equal(store.upsert({ tabId: 2, key: "page:bilibili:B", title: "Video B HD", playing: false }, { promote: false }), true);
  assert.equal(store.list()[1].title, "Video B HD");
  assert.equal(store.list()[1].playing, false);

  // Resuming Tab 1 promotes it to front
  store.upsert({ tabId: 1, key: "page:youtube:A", title: "Video A", playing: true }, { promote: true, pauseOthers: true, force: true });
  assert.deepEqual(store.list().map(c => [c.tabId, c.playing]), [[1, true], [3, false], [2, false]]);

  // Dismissing playing Tab 1 removes it and stays suppressed even across pause -> resume until reload/probe
  assert.equal(store.remove(1, { suppressIfPlaying: true }), true);
  assert.equal(store.upsert({ tabId: 1, key: "page:youtube:A", title: "Video A", playing: true }), false);
  assert.equal(store.markPaused(1), false);
  assert.equal(store.upsert({ tabId: 1, key: "page:youtube:A", title: "Video A", playing: true }, { promote: true, pauseOthers: true, force: false }), false);
  assert.deepEqual(store.list().map(c => c.tabId), [3, 2]);

  // Reload / explicit clearSuppression allows Tab 1 back
  store.clearSuppression(1);
  assert.equal(store.upsert({ tabId: 1, key: "page:youtube:A", title: "Video A", playing: true }, { promote: true, pauseOthers: true, force: false }), true);
  assert.deepEqual(store.list().map(c => c.tabId), [1, 3, 2]);

  // Dismissing paused Tab 2 removes only Tab 2 without blocking future playback
  assert.equal(store.remove(2, { suppressIfPlaying: true }), true);
  assert.deepEqual(store.list().map(c => c.tabId), [1, 3]);
  assert.equal(store.upsert({ tabId: 2, key: "page:bilibili:B", title: "Video B HD", playing: true }, { promote: true }), true);

  // Closing/navigating Tab 3 removes only Tab 3
  assert.equal(store.remove(3), true);
  assert.deepEqual(store.list().map(c => c.tabId), [2, 1]);

  // Hydrate restores deduplicated snapshot after service worker restart
  const restored = createRetainedStore();
  restored.hydrate([...store.list(), store.list()[0]]);
  assert.deepEqual(restored.list().map(c => c.tabId), [2, 1]);

  const bg = fs.readFileSync(path.join(EXT_ROOT, "service/background.js"), "utf8");
  const sidebar = fs.readFileSync(path.join(EXT_ROOT, "content/sidebar.js"), "utf8");
  const pmc = fs.readFileSync(path.join(EXT_ROOT, "content/page-media-control.js"), "utf8");
  const ps = fs.readFileSync(path.join(EXT_ROOT, "service/playback-session.js"), "utf8");

  assert.match(bg, /platform:\s*primary\?\.platform/);
  assert.match(bg, /markRetainedPaused/);
  assert.match(bg, /removeRetainedForTab/);
  assert.match(bg, /playback-paused/);
  assert.match(bg, /dismissItem/);
  assert.match(bg, /suppressUrl/);
  assert.match(bg, /canClaimPassive/);
  assert.match(bg, /clearSession:\s*true/);
  assert.match(bg, /chrome\.tabs\.get\(tabId\)/);
  assert.match(pmc, /document\.hidden/);
  assert.match(ps, /event:\s*"identify"[\s\S]*?\.catch\(\(\) => \{\}\)/);

  assert.match(sidebar, /shouldProjectSidebar/);
  assert.match(sidebar, /videoEl\.videoWidth > 0 && videoEl\.videoHeight > 0/);
  assert.match(sidebar, /e\.track\.onmute/);
  assert.match(sidebar, /vEl\.videoWidth === 0 \|\| vEl\.videoHeight === 0/);
  assert.match(sidebar, /pruneMissingFiles/);
  assert.match(sidebar, /COLLAPSED_ALL/);
  assert.match(sidebar, /syncRetainedChip/);
  assert.match(sidebar, /setPlayButtonState\(item\.playing !== false\)/);
});

test("UTF-8 multibyte Chinese/Emoji titles and URLs never panic or poison sniffer.wasm", () => {
  // Previously strip_youtube_suffix sliced [len-7..] on UTF-8 bytes, trapping WASM and poisoning RefCell forever!
  assert.equal(cleanPageTitle("基努里维斯这句话封神！", "https://www.youtube.com/watch?v=abc"), "基努里维斯这句话封神！");
  assert.equal(cleanPageTitle("正在加载中...", "https://www.youtube.com/"), "正在加载中...");
  assert.equal(cleanPageTitle("(2) 中文标题🎬 - YouTube", "https://www.youtube.com/watch?v=abc"), "中文标题🎬");
  assert.equal(normalizeHttpsUrl("中文字符串测试超过八字节"), "");
  assert.equal(bilibiliVideoInfo("https://www.bilibili.com/video/中文测试"), null);
  assert.equal(bilibiliVideoInfo("https://www.bilibili.com/bangumi/play/中文番剧"), null);
  // Verify WASM remains completely healthy afterward
  assert.equal(bilibiliVideoInfo("https://www.bilibili.com/video/BV1AQ2MzYESY/")?.id, "BV1AQ2MzYESY");
  assert.equal(youtubeVideoId("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), "dQw4w9WgXcQ");
});

test("every extension .js file passes node --check", () => {
  const files = collectJsFiles(EXT_ROOT);
  assert.ok(files.length >= 8, `expected >= 8 js files, got ${files.length}`);
  for (const file of files) {
    execFileSync(process.execPath, ["--check", file], { stdio: "pipe" });
  }
});
