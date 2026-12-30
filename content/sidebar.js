import { shouldProjectSidebar, snifferReady } from "../service/sniffer.js";

const PLAYBACK_SESSION_KEY = "vcatchPlaybackSession";
const COLLAPSED_ALL = "__collapsed__";

const state = {
  tabId: null,
  tabUrl: "",
  tabTitle: "",
  host: "",
  bridge: { bridgeState: "connecting", lastError: null, version: null, engine: null, max_concurrent: 10 },
  media: [],
  retainedCards: [],
  tasks: [],
  history: [],
  settings: {
    theme: "system",
    max_concurrent: 10,
    download_dir: "",
    download_subdir: "",
    prefer_mkv: false,
    preferred_quality: "best",
    blocked_domains: [],
    show_notification: true,
  },
  rules: [],
  downloadsDir: "",
  activeCardKey: null,
  selectedStreamByCard: new Map(),
  frameIds: new Map(),
  playbackSession: null,
  pageMedia: null,
};

let projectionPeer = null;
let projectionTabId = null;
let projectionMediaId = null;
let projectionSource = null;
let lastMediaKeyDigest = "";
let lastTaskDigest = "";
let lastPruneAt = 0;
let toastTimer = null;
let draggingSeek = false;
let lastVolume = 1;
const lastActiveMediaDigestByTab = new Map();

const reportActivePageMedia = (tabId, pm) => {
  if (tabId == null) return;
  const source = pm?.count ? (pm.source || "") : "";
  const sources = pm?.count && Array.isArray(pm.sources) ? pm.sources : [];
  const digest = `${source}|${sources.join(",")}`;
  if (lastActiveMediaDigestByTab.get(tabId) === digest) return;
  lastActiveMediaDigestByTab.set(tabId, digest);
  sendExt("active-page-media", { tabId, source, sources });
};

const $ = sel => document.querySelector(sel);

const sendExt = (action, payload = {}) => new Promise(resolve => {
  chrome.runtime.sendMessage({ channel: "vcatch-ext", action, ...payload }, res => {
    void chrome.runtime.lastError;
    resolve(res || { ok: false, message: "扩展后台无响应" });
  });
});

const sendNative = (nativeAction, payload = {}) => sendExt("native", { nativeAction, payload });

const showToast = (text, timeout = 4500) => {
  const el = $("#toast");
  clearTimeout(toastTimer);
  el.textContent = text;
  el.hidden = false;
  if (timeout > 0) toastTimer = setTimeout(() => { el.hidden = true; }, timeout);
};

const applyTheme = theme => {
  const valid = theme === "light" || theme === "dark" || theme === "system" ? theme : "system";
  document.documentElement.setAttribute("theme", valid);
};

const formatTime = value => {
  const num = Number(value || 0);
  const s = num > 0 && num < 1 ? 1 : Math.max(0, Math.floor(num));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`
    : `${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
};

const formatBytes = bytes => {
  if (!Number.isFinite(bytes) || bytes <= 0) return "";
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)}KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)}MB`;
  return `${(bytes / 1024 / 1024 / 1024).toFixed(2)}GB`;
};

const safeHost = urlText => {
  try {
    return new URL(urlText).hostname;
  } catch {
    return "";
  }
};

const itemDisplayName = item => {
  if (item.title) return item.title;
  try {
    const parsed = new URL(item.url);
    const seg = parsed.pathname.split("/").filter(Boolean).pop();
    if (seg) return decodeURIComponent(seg);
  } catch {}
  return item.ext ? `媒体.${item.ext}` : "媒体";
};

const itemMetaText = item => {
  const parts = [item.platform ? item.platform.toUpperCase() : String(item.kind || item.ext || "VIDEO").toUpperCase()];
  if (item.width && item.height) parts.push(`${item.width}x${item.height}`);
  if (item.duration) parts.push(formatTime(item.duration));
  return parts.join(" · ");
};

const itemStreamLabel = item => {
  const tag = item.platform === "youtube"
    ? "YOUTUBE"
    : item.platform === "bilibili"
      ? "BILIBILI"
      : String(item.kind || item.ext || "VIDEO").toUpperCase();
  const parts = [tag];
  if (item.width && item.height) parts.push(`${item.width}x${item.height}`);
  const size = formatBytes(item.size);
  if (size) parts.push(size);
  if (item.source === "page-probe") parts.push("DOM");
  return parts.join(" · ");
};

const historyFileName = rec => rec?.name || String(rec?.path || "").split(/[\\/]/).pop() || "未知文件";

const makeSvg = (pathHtml, viewBox = "0 0 24 24") => {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", viewBox);
  svg.innerHTML = pathHtml;
  return svg;
};

const getVisibleCards = () => {
  const current = state.media.map(item => ({ ...item, tabId: item.tabId ?? state.tabId, isRetained: false }));
  const seenKeys = new Set(current.map(item => item.key));
  const retained = [];
  for (const card of state.retainedCards) {
    if (!card || card.tabId == null || card.tabId === state.tabId) continue;
    if (seenKeys.has(card.key)) continue;
    seenKeys.add(card.key);
    retained.push({ ...card, isRetained: true });
  }
  return [...current, ...retained];
};

const syncRetainedChip = (chip, item) => {
  const host = item.sourceHost || safeHost(item.url) || "原标签页";
  const label = item.pip ? "画中画" : (item.playing !== false ? "后台播放" : "已暂停");
  chip.className = `source-tab-chip${item.pip ? " pip" : (item.playing === false ? " paused" : "")}`;
  chip.textContent = `${label} · ${host} ↗`;
};

const getActiveCardItem = () => {
  if (state.activeCardKey === COLLAPSED_ALL) return null;
  const cards = getVisibleCards();
  return cards.find(c => c.key === state.activeCardKey) || cards[0] || null;
};

const getControlTabId = () => {
  const active = getActiveCardItem();
  return active?.tabId ?? state.tabId;
};

/* --- Shared Page Playback Controls --- */
const controls = document.createElement("section");
controls.id = "sidebar-page-controls";
controls.innerHTML = `
  <div class="sidebar-timeline-row">
    <button id="sidebar-play" type="button" title="播放" aria-label="播放">
      <svg fill="currentColor" viewBox="0 0 24 24"><polygon class="sidebar-play-glyph" points="6,4 20,12 6,20"/><path class="sidebar-pause-glyph" d="M5 4h5v16H5V4Zm9 0h5v16h-5V4Z"/></svg>
    </button>
    <div class="sidebar-timeline-stack">
      <input id="sidebar-time" aria-label="播放进度" type="range" min="0" max="0" step="0.1" value="0">
    </div>
    <div id="sidebar-time-label">00:00 / 00:00</div>
  </div>
  <div class="sidebar-mid-row">
    <div class="sidebar-volume-row">
      <button id="sidebar-volume-zero" type="button" title="静音" aria-label="静音">
        <svg fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="square" viewBox="0 0 24 24"><polygon points="4,9 9,9 14,4 14,20 9,15 4,15" fill="currentColor"/><path d="M18 9a4 4 0 0 1 0 6"/></svg>
      </button>
      <input id="sidebar-volume" aria-label="音量" type="range" min="0" max="1" step="0.01" value="1">
    </div>
    <div class="sidebar-speed-row">
      <input id="sidebar-speed-value" aria-label="播放倍速" type="number" min="0.1" max="16" step="0.1" value="2">
      <button id="sidebar-speed" type="button" title="倍速播放" aria-label="倍速播放">倍速</button>
    </div>
  </div>
  <div class="sidebar-action-grid">
    <button id="sidebar-loop" type="button" title="循环播放" aria-label="循环播放" aria-pressed="false">
      <svg fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="square" viewBox="0 0 24 24"><polyline points="17 2 21 6 17 10"/><path d="M3 11V9a3 3 0 0 1 3-3h15"/><polyline points="7 22 3 18 7 14"/><path d="M21 13v2a3 3 0 0 1-3 3H3"/></svg>
      <span>循环</span>
    </button>
    <button id="sidebar-pip" type="button" title="画中画" aria-label="画中画">
      <svg fill="none" stroke="currentColor" stroke-width="2.5" viewBox="0 0 24 24"><rect x="3" y="5" width="18" height="14"/><rect x="12" y="11" width="7" height="6" fill="currentColor"/></svg>
      <span>画中画</span>
    </button>
    <button id="sidebar-fullscreen" type="button" title="全屏" aria-label="全屏">
      <svg fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="square" viewBox="0 0 24 24"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg>
      <span>全屏</span>
    </button>
    <button id="sidebar-screenshot" type="button" title="截图" aria-label="截图">
      <svg fill="none" stroke="currentColor" stroke-width="2.5" viewBox="0 0 24 24"><path d="M4 7h4l2-3h4l2 3h4v12H4z"/><circle cx="12" cy="13" r="3.5"/></svg>
      <span>截图</span>
    </button>
  </div>
`;

const setPlayButtonState = isPlaying => {
  const play = controls.querySelector("#sidebar-play");
  play.dataset.action = isPlaying ? "pause" : "play";
  play.title = isPlaying ? "暂停" : "播放";
  play.setAttribute("aria-label", play.title);
  play.classList.toggle("playing", Boolean(isPlaying));
};

const updateRange = input => {
  const max = Math.max(0.01, Number(input.max) || 0);
  const pct = Number(input.max) > 0 ? Math.min(100, Math.max(0, (Number(input.value) / max) * 100)) : 0;
  input.style.setProperty("--range-progress", `${pct}%`);
};
updateRange(controls.querySelector("#sidebar-volume"));

const sendToPageMedia = (tabId, action, value) => new Promise(resolve => {
  if (tabId == null) return resolve(null);
  const message = { channel: "vcatch-page-media", action, value };
  const cachedFrame = state.frameIds.get(tabId);
  if (action !== "state") {
    chrome.tabs.sendMessage(tabId, message, { frameId: cachedFrame ?? 0 }, res => {
      void chrome.runtime.lastError;
      resolve(res || null);
    });
    return;
  }
  const scan = () => chrome.webNavigation.getAllFrames({ tabId }, frames => {
    void chrome.runtime.lastError;
    if (!frames?.length) return resolve(null);
    Promise.all(frames.map(({ frameId }) => new Promise(res => {
      chrome.tabs.sendMessage(tabId, message, { frameId }, reply => {
        void chrome.runtime.lastError;
        res(reply?.count ? { frameId, state: reply } : null);
      });
    }))).then(results => {
      const hits = results.filter(Boolean);
      const winner = hits.find(h => h.frameId === 0) || hits[0];
      if (winner) {
        state.frameIds.set(tabId, winner.frameId);
        resolve(winner.state);
      } else {
        resolve(null);
      }
    });
  });
  if (cachedFrame == null) return scan();
  chrome.tabs.sendMessage(tabId, message, { frameId: cachedFrame }, reply => {
    void chrome.runtime.lastError;
    if (reply?.count) resolve(reply);
    else {
      state.frameIds.delete(tabId);
      scan();
    }
  });
});

const closeProjection = () => {
  const prevTab = projectionTabId;
  projectionPeer?.close();
  projectionPeer = null;
  projectionTabId = null;
  projectionMediaId = null;
  projectionSource = null;
  if (prevTab != null) sendToPageMedia(prevTab, "projection-stop");
  document.querySelectorAll(".sidebar-stream-video").forEach(v => {
    v.onloadeddata = null;
    v.onplaying = null;
    v.onresize = null;
    v.pause();
    v.srcObject = null;
    v.hidden = true;
  });
  document.querySelectorAll(".preview-poster").forEach(img => { img.hidden = false; });
};

const renderControls = pm => {
  if (!pm) return;
  setPlayButtonState(!pm.paused);
  const loop = controls.querySelector("#sidebar-loop");
  loop.setAttribute("aria-pressed", String(Boolean(pm.loop)));
  loop.classList.toggle("active", Boolean(pm.loop));
  const speedInput = controls.querySelector("#sidebar-speed-value");
  controls.querySelector("#sidebar-speed").classList.toggle("active", Number(speedInput.value) === pm.speed);
  if (pm.volume > 0) lastVolume = pm.volume;
  const vol = controls.querySelector("#sidebar-volume");
  vol.value = pm.muted ? 0 : pm.volume;
  updateRange(vol);
  controls.querySelector("#sidebar-volume-zero").classList.toggle("active", Boolean(pm.muted || pm.volume === 0));
  controls.querySelector("#sidebar-pip").classList.toggle("active", Boolean(pm.pip));
  controls.querySelector("#sidebar-pip").disabled = pm.kind === "audio";
  controls.querySelector("#sidebar-fullscreen").classList.toggle("active", Boolean(pm.fullscreen));
  controls.querySelector("#sidebar-screenshot").disabled = pm.kind === "audio";
  controls.querySelector("#sidebar-time-label").textContent = `${formatTime(pm.currentTime)} / ${formatTime(pm.duration)}`;
  if (!draggingSeek) {
    const time = controls.querySelector("#sidebar-time");
    time.max = pm.duration || 0;
    time.value = pm.currentTime || 0;
    updateRange(time);
  }
};

const waitForIce = peer => peer.iceGatheringState === "complete"
  ? Promise.resolve()
  : new Promise(resolve => {
    let done = false;
    let timer;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      peer.removeEventListener("icegatheringstatechange", onState);
      peer.removeEventListener("icecandidate", onCand);
      resolve();
    };
    const onState = () => { if (peer.iceGatheringState === "complete") finish(); };
    const onCand = e => { if (!e?.candidate) finish(); };
    peer.addEventListener("icegatheringstatechange", onState);
    peer.addEventListener("icecandidate", onCand);
    timer = setTimeout(finish, 350);
  });

const maybeStartProjection = async targetTabId => {
  const activeCard = getActiveCardItem();
  if (!activeCard || targetTabId == null || targetTabId === state.tabId) return;
  const card = document.querySelector(`.media-card[data-key="${CSS.escape(activeCard.key)}"]`);
  const videoEl = card?.querySelector(".sidebar-stream-video");
  if (!card || !videoEl) return;
  if (projectionPeer && projectionTabId === targetTabId) return;
  if (projectionPeer && projectionTabId !== targetTabId) closeProjection();

  const offer = await sendToPageMedia(targetTabId, "projection-offer");
  if (!offer || offer.unsupported || !offer.description) {
    const fb = card.querySelector(".sidebar-stream-fallback");
    if (fb && targetTabId !== state.tabId) fb.hidden = false;
    return;
  }
  // Re-check 3-window mutual exclusion after async offer round-trip.
  if (getControlTabId() !== targetTabId || targetTabId === state.tabId) {
    sendToPageMedia(targetTabId, "projection-stop");
    return;
  }

  projectionTabId = targetTabId;
  projectionMediaId = offer.mediaId;
  projectionSource = offer.source;
  const peer = new RTCPeerConnection({ iceServers: [] });
  projectionPeer = peer;

  // Keep static poster visible until WebRTC has a live non-zero frame, and restore poster if bg track mutes/drops to 0x0.
  const syncStreamVisibility = () => {
    if (projectionPeer !== peer) return;
    const poster = card.querySelector(".preview-poster");
    const fb = card.querySelector(".sidebar-stream-fallback");
    if (videoEl.videoWidth > 0 && videoEl.videoHeight > 0 && !videoEl.paused) {
      videoEl.hidden = false;
      if (poster) poster.hidden = true;
      if (fb) fb.hidden = true;
    } else {
      videoEl.hidden = true;
      if (poster) poster.hidden = false;
    }
  };
  videoEl.onloadeddata = syncStreamVisibility;
  videoEl.onplaying = syncStreamVisibility;
  videoEl.onresize = syncStreamVisibility;
  videoEl.onemptied = syncStreamVisibility;

  peer.ontrack = e => {
    videoEl.srcObject = e.streams[0];
    videoEl.play().catch(() => {});
    syncStreamVisibility();
    e.track.onmute = () => {
      if (projectionPeer !== peer) return;
      videoEl.hidden = true;
      const poster = card.querySelector(".preview-poster");
      if (poster) poster.hidden = false;
    };
    e.track.onunmute = syncStreamVisibility;
    e.track.onended = () => { if (projectionPeer === peer) closeProjection(); };
  };
  await peer.setRemoteDescription(offer.description);
  await peer.setLocalDescription(await peer.createAnswer());
  await waitForIce(peer);
  if (projectionPeer !== peer) return;
  await sendToPageMedia(targetTabId, "projection-answer", {
    mediaId: offer.mediaId,
    description: { type: peer.localDescription.type, sdp: peer.localDescription.sdp },
  });
};

const pollPageMedia = async () => {
  const activeCard = getActiveCardItem();
  const targetTabId = activeCard?.tabId ?? state.tabId;
  if (targetTabId == null) {
    closeProjection();
    return;
  }
  const pm = await sendToPageMedia(targetTabId, "state");
  reportActivePageMedia(targetTabId, pm);
  if (state.tabId != null && state.tabId !== targetTabId) {
    sendToPageMedia(state.tabId, "state").then(tabPm => reportActivePageMedia(state.tabId, tabPm));
  }
  state.pageMedia = pm?.count ? pm : null;
  if (state.pageMedia) renderControls(state.pageMedia);

  const isPip = Boolean(
    state.pageMedia?.pip
    || (state.playbackSession?.tabId === targetTabId && state.playbackSession?.pip)
    || activeCard?.pip,
  );
  const isPlaying = Boolean(state.pageMedia && !state.pageMedia.paused);

  if (state.pageMedia?.paused && activeCard?.isRetained && !isPip && activeCard.playing !== false) {
    sendExt("playback-paused", { tabId: targetTabId });
  }

  const wantProject = shouldProjectSidebar({
    isActiveCard: Boolean(activeCard),
    controlTabId: targetTabId,
    activeTabId: state.tabId,
    isPlaying,
    isPip,
  });

  if (!wantProject) {
    if (projectionPeer || projectionTabId != null) closeProjection();
    return;
  }
  if (projectionMediaId != null && (projectionMediaId !== pm.mediaId || projectionSource !== pm.source)) {
    closeProjection();
  }
  if (projectionPeer && projectionTabId === targetTabId) {
    const activeEl = document.querySelector(`.media-card[data-key="${CSS.escape(activeCard.key)}"]`);
    const vEl = activeEl?.querySelector(".sidebar-stream-video");
    const pEl = activeEl?.querySelector(".preview-poster");
    if (vEl && !vEl.hidden && (vEl.videoWidth === 0 || vEl.videoHeight === 0)) {
      vEl.hidden = true;
      if (pEl) pEl.hidden = false;
    }
  }
  maybeStartProjection(targetTabId);
};

controls.querySelector("#sidebar-play").onclick = () => {
  const targetTabId = getControlTabId();
  const action = controls.querySelector("#sidebar-play").dataset.action || "play";
  sendToPageMedia(targetTabId, action).then(() => {
    if (action === "pause") {
      closeProjection();
      sendExt("playback-paused", { tabId: targetTabId });
    }
    pollPageMedia();
  });
};
controls.querySelector("#sidebar-speed").onclick = e =>
  sendToPageMedia(getControlTabId(), "speed", e.currentTarget.classList.contains("active") ? 1 : Number(controls.querySelector("#sidebar-speed-value").value)).then(pollPageMedia);
controls.querySelector("#sidebar-pip").onclick = () => {
  closeProjection();
  sendToPageMedia(getControlTabId(), "pip").then(pollPageMedia);
};
controls.querySelector("#sidebar-fullscreen").onclick = () => {
  const targetTabId = getControlTabId();
  if (targetTabId != null && targetTabId !== state.tabId) sendExt("focus-tab", { tabId: targetTabId });
  sendToPageMedia(targetTabId, "fullscreen").then(pollPageMedia);
};
controls.querySelector("#sidebar-screenshot").onclick = () => sendToPageMedia(getControlTabId(), "screenshot");
controls.querySelector("#sidebar-loop").onclick = e =>
  sendToPageMedia(getControlTabId(), "loop", e.currentTarget.getAttribute("aria-pressed") !== "true").then(pollPageMedia);
controls.querySelector("#sidebar-volume-zero").onclick = () => {
  const targetTabId = getControlTabId();
  const muted = Number(controls.querySelector("#sidebar-volume").value) === 0;
  sendToPageMedia(targetTabId, "muted", !muted);
  if (muted && lastVolume > 0) sendToPageMedia(targetTabId, "volume", lastVolume);
  pollPageMedia();
};
controls.querySelector("#sidebar-volume").oninput = e => {
  const targetTabId = getControlTabId();
  const v = Number(e.currentTarget.value);
  updateRange(e.currentTarget);
  if (v > 0) sendToPageMedia(targetTabId, "muted", false);
  sendToPageMedia(targetTabId, "volume", v);
};
controls.querySelector("#sidebar-time").onpointerdown = () => { draggingSeek = true; };
controls.querySelector("#sidebar-time").oninput = e => updateRange(e.currentTarget);
controls.querySelector("#sidebar-time").onchange = e => {
  sendToPageMedia(getControlTabId(), "seek", Number(e.currentTarget.value)).then(pollPageMedia);
  draggingSeek = false;
};

/* --- Download Actions & Prune --- */
const findTaskForKey = key => {
  const hits = state.tasks.filter(t => t.taskId === key);
  return hits.length ? hits[hits.length - 1] : null;
};

const upsertTaskLocal = task => {
  if (!task?.taskId) return;
  const idx = state.tasks.findIndex(t => t.taskId === task.taskId);
  if (idx >= 0) state.tasks[idx] = { ...state.tasks[idx], ...task };
  else state.tasks.push(task);
};

const pruneMissingFiles = async (force = false) => {
  const now = Date.now();
  if (!force && now - lastPruneAt < 2500) return;
  lastPruneAt = now;
  const res = await sendNative("prune");
  if (!res?.ok) return;
  const missingSet = new Set(Array.isArray(res.missing) ? res.missing : []);
  let changed = false;
  if (Array.isArray(res.history)) {
    state.history = res.history;
    changed = true;
  }
  if (Array.isArray(res.tasks)) {
    state.tasks = res.tasks;
    changed = true;
  } else if (missingSet.size) {
    const before = state.tasks.length;
    state.tasks = state.tasks.filter(t => !(t.state === "done" && missingSet.has(t.path)));
    if (state.tasks.length !== before) changed = true;
  }
  if (changed) {
    renderQueueStrip();
    syncTaskCardStates();
    renderOrphanTasks();
    renderHistoryViews();
  }
};

const startDownload = async ({ taskId, tabId, url, title, pageUrl, poster, headers, mode = "auto", quality }) => {
  if (!url || !/^https?:\/\//i.test(url)) {
    showToast("请先打开 HTTP/HTTPS 视频网页。");
    return;
  }
  const res = await sendNative("download", {
    taskId,
    tabId: tabId ?? state.tabId,
    url,
    title: title || state.tabTitle || "",
    pageUrl: pageUrl || state.tabUrl || url,
    poster: poster || "",
    headers: headers || {},
    mode,
    quality: quality || state.settings.preferred_quality || "best",
    preferMkv: Boolean(state.settings.prefer_mkv),
  });
  if (!res?.ok) {
    showToast(res?.message || "无法启动下载，请检查桥接组件。");
    return;
  }
  if (res.task) upsertTaskLocal(res.task);
  renderAll();
};

const stopTask = async taskId => {
  const res = await sendNative("stop", { taskId });
  if (!res?.ok) showToast(res?.message || "取消下载失败");
  renderAll();
};

const deleteDownloadedFile = async (path, taskId) => {
  const res = await sendNative("delete", { path });
  if (!res?.ok && res?.state !== "missing") {
    showToast(res?.message || "删除文件失败");
    return;
  }
  const matchingTaskIds = [...new Set([
    taskId,
    ...state.tasks.filter(item => item.path === path).map(item => item.taskId),
  ].filter(Boolean))];
  await Promise.all(matchingTaskIds.map(id => sendNative("clear_task", { taskId: id })));
  state.history = state.history.filter(item => item.path !== path);
  state.tasks = state.tasks.filter(item => item.path !== path && !matchingTaskIds.includes(item.taskId));
  renderAll();
};

const configureActionBar = ({ dlBtn, sideBtn, menu, task, targetTabId, onDownload, onYtdlpPage }) => {
  const fill = dlBtn.querySelector(".sidebar-download-progress-fill");
  const text = dlBtn.querySelector(".sidebar-download-progress-text");
  dlBtn.classList.remove("active", "undefined");
  fill.style.width = "0";
  dlBtn.disabled = false;
  sideBtn.classList.remove("is-open");
  sideBtn.dataset.sideMode = "menu";
  sideBtn.replaceChildren(makeSvg('<path d="m3 6 5 5 5-5" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="square"/>', "0 0 16 16"));
  sideBtn.title = "更多下载方式";
  sideBtn.setAttribute("aria-label", "更多下载方式");
  sideBtn.onclick = e => {
    e.stopPropagation();
    const open = menu.hidden;
    document.querySelectorAll(".sidebar-ytdlp-menu").forEach(m => { m.hidden = true; });
    document.querySelectorAll(".action-side").forEach(b => b.classList.remove("is-open"));
    menu.hidden = !open;
    sideBtn.classList.toggle("is-open", open);
  };

  if (task?.state === "queued") {
    dlBtn.dataset.dlState = "queued";
    dlBtn.classList.add("active", "undefined");
    text.textContent = "排队中…";
    dlBtn.disabled = true;
    menu.hidden = true;
    sideBtn.dataset.sideMode = "cancel";
    sideBtn.title = "取消排队";
    sideBtn.replaceChildren(makeSvg('<path d="M6 6l12 12M18 6 6 18" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="square"/>'));
    sideBtn.onclick = () => stopTask(task.taskId);
    return;
  }

  if (task?.state === "downloading") {
    const known = typeof task.percent === "number" && Number.isFinite(task.percent);
    dlBtn.dataset.dlState = "progress";
    dlBtn.classList.add("active");
    dlBtn.classList.toggle("undefined", !known);
    fill.style.width = known ? `${Math.max(0, Math.min(100, task.percent))}%` : "";
    text.textContent = known ? `${Math.floor(task.percent)}%` : "正在连接…";
    dlBtn.disabled = true;
    menu.hidden = true;
    sideBtn.dataset.sideMode = "cancel";
    sideBtn.title = "取消下载";
    sideBtn.replaceChildren(makeSvg('<path d="M6 6l12 12M18 6 6 18" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="square"/>'));
    sideBtn.onclick = () => stopTask(task.taskId);
    return;
  }

  if (task?.state === "done" && task.path) {
    dlBtn.dataset.dlState = "complete";
    dlBtn.classList.add("active");
    fill.style.width = "100%";
    text.textContent = "打开文件夹";
    dlBtn.onclick = () => sendNative("show", { path: task.path }).then(res => {
      if (res?.state === "missing") {
        showToast("文件已不存在，已同步状态");
        state.tasks = state.tasks.filter(t => t.taskId !== task.taskId && t.path !== task.path);
        state.history = state.history.filter(h => h.path !== task.path);
        renderAll();
      }
    });
    menu.hidden = true;
    sideBtn.dataset.sideMode = "remove";
    sideBtn.title = "删除文件";
    sideBtn.replaceChildren(makeSvg('<path d="M4 7h16M9 3h6l1 4H8l1-4ZM7 7l1 14h8l1-14M10 11v6M14 11v6" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="square"/>'));
    sideBtn.onclick = () => deleteDownloadedFile(task.path, task.taskId);
    return;
  }

  if (task?.state === "error") {
    dlBtn.dataset.dlState = "error";
    text.textContent = task.message || "下载失败，重试";
    dlBtn.onclick = onDownload;
    return;
  }

  dlBtn.dataset.dlState = "idle";
  text.textContent = "下载";
  dlBtn.onclick = onDownload;
  menu.replaceChildren();
  const ytdlpBtn = document.createElement("button");
  ytdlpBtn.type = "button";
  ytdlpBtn.textContent = "用 yt-dlp 下载当前页面";
  ytdlpBtn.onclick = () => {
    menu.hidden = true;
    sideBtn.classList.remove("is-open");
    onYtdlpPage();
  };
  const probeBtn = document.createElement("button");
  probeBtn.type = "button";
  probeBtn.textContent = "强制刷新探测";
  probeBtn.onclick = () => {
    menu.hidden = true;
    sideBtn.classList.remove("is-open");
    sendExt("probe-tab", { tabId: targetTabId ?? state.tabId }).then(refreshTabMedia);
  };
  menu.append(ytdlpBtn, probeBtn);
};

/* --- Rendering --- */
const renderBridgeBanner = () => {
  const missing = state.bridge.bridgeState === "missing";
  $("#bridge-banner").hidden = !missing;
  if (missing) {
    $("#bridge-banner-desc").textContent = state.bridge.lastError || "请先运行安装程序后再使用 yt-dlp 下载与历史管理。";
  }
};

const renderQueueStrip = () => {
  const downloading = state.tasks.filter(t => t.state === "downloading").length;
  const queued = state.tasks.filter(t => t.state === "queued").length;
  const finished = state.tasks.filter(t => t.state === "done" || t.state === "error" || t.state === "stopped").length;
  const strip = $("#queue-strip");
  const show = downloading > 0 || queued > 0 || finished > 0;
  strip.hidden = !show;
  if (!show) return;
  const maxConc = state.settings.max_concurrent || state.bridge.max_concurrent || 10;
  $("#queue-strip-dot").classList.toggle("queued", downloading === 0 && queued > 0);
  $("#queue-strip-text").textContent = queued > 0
    ? `下载中 ${downloading} · 排队中 ${queued} / 并发上限 ${maxConc}`
    : `下载中 ${downloading} / 并发上限 ${maxConc}`;
  $("#queue-strip-clear").hidden = finished === 0;
};

const syncEmptyState = () => {
  const cards = getVisibleCards();
  const visibleKeys = new Set(cards.map(c => c.key));
  const hasOrphans = state.tasks.some(t => !visibleKeys.has(t.taskId));
  $("#nomedia").hidden = cards.length > 0 || hasOrphans;
};

const isYtdlpCard = item => item.mode === "ytdlp" && (item.source === "page-video" || item.source === "page-mse" || item.source === "retained");

const buildQualityOptions = (qSelect, item, allItems) => {
  qSelect.replaceChildren();
  if (isYtdlpCard(item)) {
    const opts = [
      ["best", `yt-dlp 最佳画质${item.width && item.height ? ` (${item.width}x${item.height})` : ""}`],
      ["1080p", "yt-dlp 1080p"],
      ["720p", "yt-dlp 720p"],
      ["480p", "yt-dlp 480p"],
    ];
    for (const [val, label] of opts) {
      const opt = document.createElement("option");
      opt.value = val;
      opt.textContent = label;
      qSelect.append(opt);
    }
    const def = state.settings.preferred_quality === "highest" ? "best" : (state.settings.preferred_quality || "best");
    const chosen = state.selectedStreamByCard.get(item.key) || def;
    qSelect.value = [...qSelect.options].some(o => o.value === chosen) ? chosen : "best";
    return;
  }

  allItems.forEach(optItem => {
    const opt = document.createElement("option");
    opt.value = optItem.key;
    opt.textContent = itemStreamLabel(optItem);
    qSelect.append(opt);
  });
  const pageUrl = item.pageUrl || state.tabUrl;
  if (pageUrl && /^https?:\/\//i.test(pageUrl)) {
    const opt = document.createElement("option");
    opt.value = "__ytdlp_page__";
    opt.textContent = `yt-dlp 当前页面 (${state.settings.preferred_quality || "best"})`;
    qSelect.append(opt);
  }
  const chosenVal = state.selectedStreamByCard.get(item.key) || item.key;
  qSelect.value = [...qSelect.options].some(o => o.value === chosenVal) ? chosenVal : item.key;
};

const triggerCardDownload = (item, qSelect, itemsByKey) => {
  if (isYtdlpCard(item)) {
    startDownload({
      taskId: item.key,
      tabId: item.tabId,
      url: item.url,
      title: item.title || state.tabTitle,
      pageUrl: item.pageUrl || item.url,
      poster: item.poster,
      mode: "ytdlp",
      quality: qSelect.value || "best",
    });
    return;
  }
  if (qSelect.value === "__ytdlp_page__") {
    startDownload({
      taskId: item.key,
      tabId: item.tabId,
      url: item.pageUrl || state.tabUrl,
      title: item.title || state.tabTitle,
      pageUrl: item.pageUrl || state.tabUrl,
      poster: item.poster,
      mode: "ytdlp",
    });
    return;
  }
  const chosen = itemsByKey.get(qSelect.value) || item;
  const mode = chosen.kind === "hls" || chosen.kind === "dash" ? "ytdlp" : (chosen.mode || "auto");
  startDownload({
    taskId: item.key,
    tabId: chosen.tabId ?? item.tabId,
    url: chosen.url,
    title: chosen.title || state.tabTitle,
    pageUrl: chosen.pageUrl || state.tabUrl,
    poster: chosen.poster,
    headers: chosen.headers,
    mode,
  });
};

const updateCardInPlace = (card, item, allItems, itemsByKey) => {
  const titleEl = card.querySelector(".sidebar-card-title");
  if (titleEl) titleEl.textContent = itemDisplayName(item);

  const chipEl = card.querySelector(".preview-meta-chip");
  if (chipEl) chipEl.textContent = itemMetaText(item);

  const sourceChipEl = card.querySelector(".card-source-bar .source-tab-chip");
  if (sourceChipEl && item.isRetained) syncRetainedChip(sourceChipEl, item);

  // Preserve already-loaded <img> when poster URL has not changed.
  const posterEl = card.querySelector(".preview-poster");
  if (posterEl) {
    const nextSrc = item.poster || "../bitmaps/empty-thumbnail.png";
    if (posterEl.dataset.rawSrc !== nextSrc) {
      posterEl.dataset.rawSrc = nextSrc;
      posterEl.src = nextSrc;
    }
    posterEl.alt = itemDisplayName(item);
  }

  const qSelect = card.querySelector(".sidebar-quality-row > select");
  if (qSelect && isYtdlpCard(item)) {
    const bestOpt = qSelect.querySelector('option[value="best"]');
    if (bestOpt) {
      bestOpt.textContent = `yt-dlp 最佳画质${item.width && item.height ? ` (${item.width}x${item.height})` : ""}`;
    }
  }

  const dlBtn = card.querySelector(".action-download");
  const sideBtn = card.querySelector(".action-side");
  const menu = card.querySelector(".sidebar-ytdlp-menu");
  if (dlBtn && sideBtn && menu && qSelect) {
    configureActionBar({
      dlBtn,
      sideBtn,
      menu,
      task: findTaskForKey(item.key),
      targetTabId: item.tabId,
      onDownload: () => triggerCardDownload(item, qSelect, itemsByKey),
      onYtdlpPage: () => startDownload({
        taskId: item.key,
        tabId: item.tabId,
        url: item.pageUrl || item.url || state.tabUrl,
        title: item.title || state.tabTitle,
        pageUrl: item.pageUrl || state.tabUrl,
        poster: item.poster,
        mode: "ytdlp",
      }),
    });
  }
};

const syncTaskCardStates = () => {
  const cards = getVisibleCards();
  const itemsByKey = new Map(cards.map(i => [i.key, i]));
  document.querySelectorAll(".media-card[data-key]").forEach(card => {
    const item = itemsByKey.get(card.dataset.key);
    if (item) updateCardInPlace(card, item, cards, itemsByKey);
  });
};

const renderMediaList = ({ force = false } = {}) => {
  const list = $("#media-list");
  const items = getVisibleCards();
  const itemsByKey = new Map(items.map(i => [i.key, i]));
  $("#sidebar-current-count").textContent = `当前页面 · ${state.media.length}`;

  // Respect explicit user collapse; otherwise default-expand current tab's primary card.
  if (items.length > 0 && state.activeCardKey !== COLLAPSED_ALL) {
    if (!items.some(i => i.key === state.activeCardKey)) {
      state.activeCardKey = items[0].key;
    }
  } else if (items.length === 0) {
    state.activeCardKey = null;
  }

  const keyDigest = `${state.tabId}|${state.activeCardKey || ""}|${items.map(i => `${i.key}:${i.tabId ?? ""}:${i.isRetained ? 1 : 0}`).join(",")}`;
  if (!force && keyDigest === lastMediaKeyDigest && list.children.length === items.length) {
    items.forEach(item => {
      const card = list.querySelector(`.media-card[data-key="${CSS.escape(item.key)}"]`);
      if (card) updateCardInPlace(card, item, items, itemsByKey);
    });
    syncEmptyState();
    return;
  }
  lastMediaKeyDigest = keyDigest;

  const cards = items.map(item => {
    const card = document.createElement("article");
    const isOpen = item.key === state.activeCardKey;
    card.className = `media-card${isOpen ? "" : " sidebar-collapsed"}`;
    card.dataset.key = item.key;

    const header = document.createElement("div");
    header.className = "sidebar-card-header";
    const select = document.createElement("input");
    select.type = "checkbox";
    select.className = "sidebar-card-select";
    select.checked = isOpen;
    select.setAttribute("aria-label", "选择当前媒体");
    const title = document.createElement("strong");
    title.className = "sidebar-card-title";
    title.textContent = itemDisplayName(item);
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "sidebar-card-dismiss";
    dismiss.title = "移除";
    dismiss.setAttribute("aria-label", "移除");
    dismiss.append(makeSvg('<path d="M3 3 13 13M13 3 3 13" stroke-width="3" stroke-linecap="square"/>', "0 0 16 16"));
    const chevron = document.createElement("button");
    chevron.type = "button";
    chevron.className = "sidebar-card-chevron";
    chevron.title = "展开或收起";
    chevron.setAttribute("aria-label", "展开或收起");
    header.append(select, title, dismiss, chevron);

    const toggleOpen = nextOpen => {
      if (nextOpen) {
        state.activeCardKey = item.key;
        closeProjection();
      } else if (state.activeCardKey === item.key) {
        state.activeCardKey = COLLAPSED_ALL;
        closeProjection();
      }
      renderMediaList({ force: true });
      pollPageMedia();
    };
    select.onclick = e => e.stopPropagation();
    select.onchange = () => toggleOpen(select.checked);
    dismiss.onclick = e => {
      e.stopPropagation();
      if (item.isRetained) {
        sendExt("dismiss-retained", { tabId: item.tabId }).then(() => {
          state.retainedCards = state.retainedCards.filter(c => c.tabId !== item.tabId);
          if (state.activeCardKey === item.key) state.activeCardKey = null;
          if (projectionTabId === item.tabId) closeProjection();
          renderMediaList({ force: true });
          renderOrphanTasks();
        });
      } else {
        if (state.activeCardKey === item.key) state.activeCardKey = null;
        sendExt("remove-media", { tabId: item.tabId, key: item.key }).then(refreshTabMedia);
      }
    };
    chevron.onclick = e => {
      e.stopPropagation();
      toggleOpen(!isOpen);
    };
    header.onclick = () => toggleOpen(!isOpen);

    card.append(header);

    if (item.isRetained) {
      const sourceBar = document.createElement("div");
      sourceBar.className = "card-source-bar";
      const chip = document.createElement("button");
      chip.type = "button";
      syncRetainedChip(chip, item);
      chip.title = "切回来源标签页";
      chip.onclick = e => {
        e.stopPropagation();
        sendExt("focus-tab", { tabId: item.tabId });
      };
      sourceBar.append(chip);
      card.append(sourceBar);
    }

    const content = document.createElement("div");
    content.className = "sidebar-card-content";

    const stage = document.createElement("div");
    stage.className = "preview-stage";
    const poster = document.createElement("img");
    poster.className = "preview-poster";
    poster.referrerPolicy = "no-referrer";
    poster.alt = itemDisplayName(item);
    const posterUrl = item.poster || "../bitmaps/empty-thumbnail.png";
    poster.dataset.rawSrc = posterUrl;
    poster.src = posterUrl;
    poster.onerror = () => {
      if (poster.dataset.fallbackApplied) return;
      poster.dataset.fallbackApplied = "1";
      poster.src = "../bitmaps/empty-thumbnail.png";
    };
    const streamVideo = document.createElement("video");
    streamVideo.className = "sidebar-stream-video";
    streamVideo.autoplay = true;
    streamVideo.muted = true;
    streamVideo.playsInline = true;
    streamVideo.hidden = true;
    const fallback = document.createElement("div");
    fallback.className = "sidebar-stream-fallback";
    fallback.hidden = true;
    const pipFallbackBtn = document.createElement("button");
    pipFallbackBtn.type = "button";
    pipFallbackBtn.textContent = "使用画中画";
    pipFallbackBtn.onclick = () => {
      closeProjection();
      sendToPageMedia(item.tabId, "pip").then(pollPageMedia);
    };
    fallback.append(pipFallbackBtn);
    stage.append(poster, streamVideo, fallback);

    const chip = document.createElement("span");
    chip.className = "preview-meta-chip";
    chip.textContent = itemMetaText(item);
    stage.append(chip);
    content.append(stage);

    if (isOpen) {
      if (item.isRetained) {
        setPlayButtonState(item.playing !== false);
      }
      content.append(controls);
    }

    const qRow = document.createElement("div");
    qRow.className = "sidebar-quality-row";
    const qLabel = document.createElement("span");
    qLabel.textContent = "画质";
    const qSelect = document.createElement("select");
    qSelect.setAttribute("aria-label", "选择流或画质");
    buildQualityOptions(qSelect, item, items.filter(i => !isYtdlpCard(i)));
    qSelect.onchange = () => state.selectedStreamByCard.set(item.key, qSelect.value);
    qRow.append(qLabel, qSelect);

    const combo = document.createElement("div");
    combo.className = "box-combo";
    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "action-copy";
    copyBtn.append(makeSvg('<rect x="9" y="9" width="11" height="11" fill="none" stroke="currentColor" stroke-width="2.8"/><path d="M5 15H4V4h11v1" fill="none" stroke="currentColor" stroke-width="2.8"/>'));
    const copyLabel = document.createElement("span");
    copyLabel.textContent = "复制";
    copyBtn.append(copyLabel);
    copyBtn.onclick = async () => {
      const target = isYtdlpCard(item) || qSelect.value === "__ytdlp_page__"
        ? (item.url || item.pageUrl || state.tabUrl)
        : (itemsByKey.get(qSelect.value)?.url || item.url);
      await navigator.clipboard.writeText(target).catch(() => {});
      copyBtn.classList.add("active");
      copyLabel.textContent = "已复制";
      setTimeout(() => {
        copyBtn.classList.remove("active");
        copyLabel.textContent = "复制";
      }, 1200);
    };

    const dlBtn = document.createElement("button");
    dlBtn.type = "button";
    dlBtn.className = "action-download";
    dlBtn.innerHTML = '<div class="sidebar-download-progress-fill"></div><span class="sidebar-download-progress-text">下载</span>';
    const sideBtn = document.createElement("button");
    sideBtn.type = "button";
    sideBtn.className = "action-side";
    const menu = document.createElement("div");
    menu.className = "sidebar-ytdlp-menu";
    menu.hidden = true;
    menu.onclick = e => e.stopPropagation();

    configureActionBar({
      dlBtn,
      sideBtn,
      menu,
      task: findTaskForKey(item.key),
      targetTabId: item.tabId,
      onDownload: () => triggerCardDownload(item, qSelect, itemsByKey),
      onYtdlpPage: () => startDownload({
        taskId: item.key,
        tabId: item.tabId,
        url: item.pageUrl || item.url || state.tabUrl,
        title: item.title || state.tabTitle,
        pageUrl: item.pageUrl || state.tabUrl,
        poster: item.poster,
        mode: "ytdlp",
      }),
    });

    combo.append(copyBtn, dlBtn, sideBtn, menu);
    content.append(qRow, combo);
    card.append(content);
    return card;
  });

  list.replaceChildren(...cards);
  syncEmptyState();
};

const renderOrphanTasks = () => {
  const visibleKeys = new Set(getVisibleCards().map(m => m.key));
  const orphanTasks = state.tasks.filter(t => !visibleKeys.has(t.taskId));
  const container = $("#task-list");
  container.hidden = orphanTasks.length === 0;
  if (!orphanTasks.length) {
    lastTaskDigest = "";
    container.replaceChildren();
    syncEmptyState();
    return;
  }

  const keyDigest = orphanTasks.map(t => `${t.taskId}`).join("|");
  if (keyDigest !== lastTaskDigest || container.children.length !== orphanTasks.length) {
    lastTaskDigest = keyDigest;
    const nodes = orphanTasks.map(task => {
      const card = document.createElement("div");
      card.className = "task-card";
      card.dataset.taskId = task.taskId;
      const head = document.createElement("div");
      head.className = "task-card-head";
      const title = document.createElement("div");
      title.className = "task-card-title";
      head.append(title);
      const sourceChip = document.createElement("button");
      sourceChip.type = "button";
      sourceChip.className = "source-tab-chip downloading";
      sourceChip.hidden = true;
      head.append(sourceChip);
      const meta = document.createElement("div");
      meta.className = "task-card-meta";
      const combo = document.createElement("div");
      combo.className = "box-combo";
      const dlBtn = document.createElement("button");
      dlBtn.type = "button";
      dlBtn.className = "action-download";
      dlBtn.innerHTML = '<div class="sidebar-download-progress-fill"></div><span class="sidebar-download-progress-text">下载</span>';
      const sideBtn = document.createElement("button");
      sideBtn.type = "button";
      sideBtn.className = "action-side";
      const menu = document.createElement("div");
      menu.className = "sidebar-ytdlp-menu";
      menu.hidden = true;
      menu.onclick = e => e.stopPropagation();
      combo.append(dlBtn, sideBtn, menu);
      card.append(head, meta, combo);
      return card;
    });
    container.replaceChildren(...nodes);
  }

  orphanTasks.forEach(task => {
    const card = container.querySelector(`.task-card[data-task-id="${CSS.escape(task.taskId)}"]`);
    if (!card) return;
    card.querySelector(".task-card-title").textContent = task.title || task.url || task.taskId;
    const sourceChip = card.querySelector(".source-tab-chip");
    const host = task.sourceHost || safeHost(task.pageUrl || task.url);
    if (host || task.tabId != null) {
      sourceChip.hidden = false;
      sourceChip.textContent = `${task.state === "queued" ? "排队" : task.state === "downloading" ? "下载中" : "任务"} · ${host || "来源页"}${task.tabId != null ? " ↗" : ""}`;
      sourceChip.onclick = () => {
        if (task.tabId != null) sendExt("focus-tab", { tabId: task.tabId });
      };
    } else {
      sourceChip.hidden = true;
    }
    card.querySelector(".task-card-meta").textContent = task.state === "done"
      ? `已完成 · ${historyFileName({ path: task.path })}`
      : task.state === "queued"
        ? "排队中"
        : task.state === "error"
          ? `失败：${task.message || "未知错误"}`
          : task.state === "stopped"
            ? "已取消"
            : `下载中${typeof task.percent === "number" ? ` · ${Math.floor(task.percent)}%` : "…"}`;
    configureActionBar({
      dlBtn: card.querySelector(".action-download"),
      sideBtn: card.querySelector(".action-side"),
      menu: card.querySelector(".sidebar-ytdlp-menu"),
      task,
      targetTabId: task.tabId,
      onDownload: () => startDownload({
        taskId: task.taskId,
        tabId: task.tabId,
        url: task.url,
        title: task.title,
        pageUrl: task.pageUrl,
        mode: "ytdlp",
      }),
      onYtdlpPage: () => startDownload({
        taskId: task.taskId,
        tabId: task.tabId,
        url: task.pageUrl || task.url,
        title: task.title,
        pageUrl: task.pageUrl,
        mode: "ytdlp",
      }),
    });
  });

  syncEmptyState();
};

const createHistoryItemNode = rec => {
  const row = document.createElement("div");
  row.className = "history-item";
  const name = document.createElement("div");
  name.className = "history-item-name";
  name.textContent = historyFileName(rec);
  const sub = document.createElement("div");
  sub.className = "history-item-sub";
  sub.textContent = rec.url || rec.path || "";
  const actions = document.createElement("div");
  actions.className = "history-item-actions";

  const openBtn = document.createElement("button");
  openBtn.type = "button";
  openBtn.className = "vb-btn-mint";
  openBtn.textContent = "播放";
  openBtn.onclick = () => sendNative("open", { path: rec.path }).then(res => {
    if (res?.state === "missing") {
      showToast("文件已不存在，已同步状态");
      pruneMissingFiles(true);
    }
  });
  const showBtn = document.createElement("button");
  showBtn.type = "button";
  showBtn.textContent = "打开文件夹";
  showBtn.onclick = () => sendNative("show", { path: rec.path }).then(res => {
    if (res?.state === "missing") {
      showToast("文件已不存在，已同步状态");
      pruneMissingFiles(true);
    }
  });
  const rmRecordBtn = document.createElement("button");
  rmRecordBtn.type = "button";
  rmRecordBtn.textContent = "移除记录";
  rmRecordBtn.onclick = () => sendNative("remove_history", { path: rec.path }).then(res => {
    if (Array.isArray(res?.history)) state.history = res.history;
    else state.history = state.history.filter(i => i.path !== rec.path);
    renderHistoryViews();
  });
  const delBtn = document.createElement("button");
  delBtn.type = "button";
  delBtn.className = "vb-btn-coral";
  delBtn.textContent = "删除文件";
  delBtn.onclick = () => deleteDownloadedFile(rec.path);

  actions.append(openBtn, showBtn, rmRecordBtn, delBtn);
  row.append(name, sub, actions);
  return row;
};

const renderHistoryViews = () => {
  const sorted = [...state.history].sort((a, b) => (b.timestamp || b.completed_at || 0) - (a.timestamp || a.completed_at || 0));
  const recentContainer = $("#downloaded_container");
  recentContainer.replaceChildren(...sorted.slice(0, 8).map(createHistoryItemNode));
  $("#downloaded").hidden = sorted.length === 0;

  const fullContainer = $("#history-list");
  fullContainer.replaceChildren(...sorted.map(createHistoryItemNode));
  $("#history-empty").hidden = sorted.length > 0;
};

const renderRulesView = () => {
  const container = $("#rules-list");
  $("#rules-empty").hidden = state.rules.length > 0;
  const nodes = state.rules.map((rule, index) => {
    const item = document.createElement("div");
    item.className = "rule-item";
    const head = document.createElement("div");
    head.className = "rule-item-head";
    const toggle = document.createElement("input");
    toggle.type = "checkbox";
    toggle.checked = rule.enabled !== false;
    toggle.onchange = () => saveRules(state.rules.map((r, i) => (i === index ? { ...r, enabled: toggle.checked } : r)));
    const label = document.createElement("span");
    label.textContent = `${rule.domain} → ${rule.template}`;
    head.append(toggle, label);
    const meta = document.createElement("div");
    meta.className = "rule-item-meta";
    meta.textContent = [rule.regex ? `正则: ${rule.regex}` : "", rule.subdir ? `子目录: ${rule.subdir}` : ""].filter(Boolean).join(" · ") || "全域名匹配";
    const actions = document.createElement("div");
    actions.className = "rule-item-actions";
    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "vb-btn-coral";
    delBtn.textContent = "删除";
    delBtn.onclick = () => saveRules(state.rules.filter((_, i) => i !== index));
    actions.append(delBtn);
    item.append(head, meta, actions);
    return item;
  });
  container.replaceChildren(...nodes);
};

const effectiveDownloadsDir = () => {
  const custom = state.settings.download_dir?.trim();
  const sub = state.settings.download_subdir?.trim();
  if (custom) return sub ? `${custom.replace(/[\\/]+$/, "")}\\${sub.replace(/^[\\/]+/, "")}` : custom;
  return state.downloadsDir || "系统下载目录";
};

const renderEngineStatus = () => {
  const b = state.bridge;
  const eng = b.engine || {};
  $("#engine-status").textContent = [
    `状态: ${b.bridgeState}${b.version ? ` (v${b.version})` : ""}`,
    b.lastError ? `错误: ${b.lastError}` : "",
    `yt-dlp: ${eng.yt_dlp || "未检测到"}`,
    `ffmpeg: ${eng.ffmpeg || "未检测到"}`,
    `ffprobe: ${eng.ffprobe || "未检测到"}`,
    `plugins: ${eng.plugins_dir || "默认"}`,
    `默认下载目录: ${effectiveDownloadsDir()}`,
  ].filter(Boolean).join("\n");
};

const renderSettingsView = () => {
  const s = state.settings;
  applyTheme(s.theme);
  const radio = document.querySelector(`input[name="theme"][value="${s.theme || "system"}"]`);
  if (radio) radio.checked = true;
  $("#set-max-concurrent").value = String(s.max_concurrent ?? 10);
  $("#set-download-dir").value = s.download_dir || "";
  $("#set-download-subdir").value = s.download_subdir || "";
  const qSel = $("#set-quality");
  const qVal = s.preferred_quality === "highest" ? "best" : (s.preferred_quality || "best");
  qSel.value = [...qSel.options].some(o => o.value === qVal) ? qVal : "best";
  $("#set-prefer-mkv").checked = Boolean(s.prefer_mkv);
  $("#set-show-notification").checked = s.show_notification !== false;
  $("#set-blocked-domains").value = Array.isArray(s.blocked_domains) ? s.blocked_domains.join("\n") : "";
  renderEngineStatus();
};

const renderAll = ({ syncSettingsForm = false } = {}) => {
  renderBridgeBanner();
  renderQueueStrip();
  renderMediaList();
  renderOrphanTasks();
  renderHistoryViews();
  renderRulesView();
  applyTheme(state.settings.theme);
  if (syncSettingsForm) renderSettingsView();
  else renderEngineStatus();
};

const saveRules = async nextRules => {
  const res = await sendNative("update_rules", { rules: nextRules });
  if (!res?.ok) {
    showToast(res?.message || "保存规则失败");
    return;
  }
  state.rules = Array.isArray(res.rules) ? res.rules : nextRules;
  renderRulesView();
  showToast("命名规则已保存", 2500);
};

/* --- Panels & Navigation --- */
const setMenuOpen = open => {
  $("#toolbar").classList.toggle("sidebar-menu-open", open);
  $("#sidebar-page-more").setAttribute("aria-expanded", String(open));
};

const openPanel = panelId => {
  setMenuOpen(false);
  document.querySelectorAll(".subpanel").forEach(p => { p.hidden = p.id !== panelId; });
  document.body.classList.toggle("subpanel-open", Boolean(panelId));
  if (panelId === "panel-smartnaming" && !$("#preview-url").value && state.tabUrl) {
    $("#preview-url").value = state.tabUrl;
    $("#preview-title").value = state.tabTitle || "示例视频标题";
  }
  if (panelId === "panel-history") pruneMissingFiles(true);
  if (panelId === "panel-settings") renderSettingsView();
};

/* --- Data Sync --- */
const refreshTabMedia = async () => {
  if (state.tabId == null) return;
  const res = await sendExt("get-tab-media", { tabId: state.tabId, tabUrl: state.tabUrl });
  if (Array.isArray(res?.items)) state.media = res.items;
  if (Array.isArray(res?.retainedCards)) state.retainedCards = res.retainedCards;
  renderAll();
};

const updateActiveTab = async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const tabChanged = tab?.id !== state.tabId;
  if (tabChanged) {
    closeProjection();
    state.activeCardKey = null;
  }
  state.tabId = tab?.id ?? null;
  state.tabUrl = tab?.url || "";
  state.tabTitle = tab?.title || "";
  state.host = safeHost(state.tabUrl);
  $("#sidebar-current-host").textContent = state.host;
  if (state.tabId != null) {
    await refreshTabMedia();
    pollPageMedia();
    if (tabChanged) pruneMissingFiles();
  }
};

const hydrateApp = async () => {
  await snifferReady;
  await updateActiveTab();
  const res = await sendExt("get-app-state", { tabId: state.tabId, tabUrl: state.tabUrl });
  if (res?.ok) {
    if (res.bridge) state.bridge = res.bridge;
    if (Array.isArray(res.tasks)) state.tasks = res.tasks;
    if (Array.isArray(res.history)) state.history = res.history;
    if (res.settings) state.settings = { ...state.settings, ...res.settings };
    if (Array.isArray(res.rules)) state.rules = res.rules;
    if (res.downloads_dir) state.downloadsDir = res.downloads_dir;
    if (Array.isArray(res.media)) state.media = res.media;
    if (Array.isArray(res.retainedCards)) state.retainedCards = res.retainedCards;
    renderAll({ syncSettingsForm: true });
    pruneMissingFiles(true);
  }
};

/* --- Wire Static Controls --- */
$("#sidebar-page-refresh").onclick = () => state.tabId != null && chrome.tabs.reload(state.tabId);
$("#sidebar-page-clear").onclick = () => {
  if (state.tabId == null) return;
  state.activeCardKey = null;
  closeProjection();
  sendExt("clear-tab-media", { tabId: state.tabId }).then(refreshTabMedia);
};
$("#sidebar-page-more").onclick = e => {
  e.stopPropagation();
  setMenuOpen(!$("#toolbar").classList.contains("sidebar-menu-open"));
};
$("#toolbar").onclick = e => e.stopPropagation();
document.addEventListener("click", () => {
  setMenuOpen(false);
  document.querySelectorAll(".sidebar-ytdlp-menu").forEach(m => { m.hidden = true; });
  document.querySelectorAll(".action-side").forEach(b => b.classList.remove("is-open"));
});
document.addEventListener("keydown", e => {
  if (e.key !== "Escape") return;
  setMenuOpen(false);
  document.querySelectorAll(".sidebar-ytdlp-menu").forEach(m => { m.hidden = true; });
  document.querySelectorAll(".action-side").forEach(b => b.classList.remove("is-open"));
});

$("#menu-history").onclick = () => openPanel("panel-history");
$("#menu-smartnaming").onclick = () => openPanel("panel-smartnaming");
$("#menu-settings").onclick = () => openPanel("panel-settings");
$("#menu-open-dir").onclick = () => {
  setMenuOpen(false);
  sendNative("open_downloads_dir");
};
$("#menu-clear-done").onclick = async () => {
  setMenuOpen(false);
  const res = await sendNative("clear_completed");
  if (Array.isArray(res?.tasks)) state.tasks = res.tasks;
  renderAll();
};
const reconnectBridge = async () => {
  setMenuOpen(false);
  showToast("正在检测桥接组件…", 2000);
  const res = await sendExt("reconnect-bridge");
  if (res?.bridge) state.bridge = res.bridge;
  renderAll();
  if (res?.ok) {
    showToast("桥接已就绪", 2500);
    hydrateApp();
  } else {
    showToast(res?.result?.message || state.bridge.lastError || "未检测到桥接组件");
  }
};
$("#menu-reconnect").onclick = reconnectBridge;
$("#bridge-banner-retry").onclick = reconnectBridge;
$("#settings-reconnect").onclick = reconnectBridge;

$("#queue-strip-clear").onclick = async () => {
  const res = await sendNative("clear_completed");
  if (Array.isArray(res?.tasks)) state.tasks = res.tasks;
  renderAll();
};

$("#button_ytdlp_page").onclick = () => {
  if (!state.tabUrl || !/^https?:\/\//i.test(state.tabUrl)) {
    showToast("请先打开 HTTP/HTTPS 视频网页。");
    return;
  }
  startDownload({
    taskId: `ytdlp-page-${state.tabId ?? 0}-${Date.now()}`,
    tabId: state.tabId,
    url: state.tabUrl,
    title: state.tabTitle,
    pageUrl: state.tabUrl,
    mode: "ytdlp",
  });
};
$("#button_super_reload").onclick = () => state.tabId != null && chrome.tabs.reload(state.tabId);

document.querySelectorAll("[data-close-panel]").forEach(btn => {
  btn.onclick = () => openPanel(null);
});

$("#history-prune").onclick = async () => {
  const res = await sendNative("prune");
  if (Array.isArray(res?.history)) state.history = res.history;
  if (Array.isArray(res?.tasks)) state.tasks = res.tasks;
  renderAll();
  showToast(`已清理 ${(res?.missing || []).length} 条失效记录`, 2500);
};
$("#history-open-dir").onclick = () => sendNative("open_downloads_dir");
$("#history-clear").onclick = async () => {
  const res = await sendNative("clear_history");
  if (res?.ok) {
    state.history = [];
    renderHistoryViews();
    showToast("已清空下载历史", 2500);
  }
};

$("#rule-add").onclick = () => {
  const domain = $("#rule-domain").value.trim().toLowerCase();
  const template = $("#rule-template").value.trim();
  if (!domain || !template) {
    showToast("请填写域名和文件名模板。");
    return;
  }
  const id = globalThis.crypto?.randomUUID?.() || `rule-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`;
  const next = [
    ...state.rules,
    {
      id,
      enabled: true,
      domain,
      regex: $("#rule-regex").value.trim() || undefined,
      template,
      subdir: $("#rule-subdir").value.trim() || undefined,
    },
  ];
  $("#rule-domain").value = "";
  $("#rule-regex").value = "";
  $("#rule-subdir").value = "";
  saveRules(next);
};

$("#rule-preview-btn").onclick = async () => {
  const res = await sendNative("preview_name", {
    url: $("#preview-url").value.trim() || state.tabUrl || "https://example.com/video/1",
    title: $("#preview-title").value.trim() || "示例视频",
    ext: $("#preview-ext").value.trim() || "mp4",
    quality: $("#preview-quality").value.trim() || "1080p",
  });
  const box = $("#preview-result");
  box.hidden = false;
  box.textContent = res?.ok
    ? `文件名: ${res.filename}\n子目录: ${res.subdir || "(根目录)"}\n完整路径: ${res.full_path}`
    : `预览失败: ${res?.message || "未连接桥接组件"}`;
};

document.querySelectorAll('input[name="theme"]').forEach(radio => {
  radio.onchange = () => {
    if (radio.checked) applyTheme(radio.value);
  };
});

$("#settings-save").onclick = async () => {
  const theme = document.querySelector('input[name="theme"]:checked')?.value || "system";
  const maxConc = Math.max(1, Math.min(20, Math.round(Number($("#set-max-concurrent").value) || 10)));
  const blocked = $("#set-blocked-domains").value
    .split(/[\r\n,;]+/)
    .map(s => s.trim())
    .filter(Boolean);
  const payload = {
    theme,
    max_concurrent: maxConc,
    download_dir: $("#set-download-dir").value.trim(),
    download_subdir: $("#set-download-subdir").value.trim(),
    preferred_quality: $("#set-quality").value,
    prefer_mkv: $("#set-prefer-mkv").checked,
    show_notification: $("#set-show-notification").checked,
    blocked_domains: blocked,
  };
  const res = await sendNative("update_settings", { settings: payload });
  if (!res?.ok) {
    showToast(res?.message || "保存设置失败");
    return;
  }
  state.settings = { ...state.settings, ...(res.settings || payload) };
  if (res.downloads_dir) {
    state.downloadsDir = res.downloads_dir;
  } else {
    const snap = await sendNative("get_state");
    if (snap?.downloads_dir) state.downloadsDir = snap.downloads_dir;
  }
  renderAll({ syncSettingsForm: true });
  showToast("设置已保存", 2500);
};
$("#settings-open-dir").onclick = () => sendNative("open_downloads_dir");

/* --- Background Push Events --- */
chrome.runtime.onMessage.addListener(msg => {
  if (!msg || msg.type !== "event") return;
  if (msg.event === "media_update" && msg.tabId === state.tabId) {
    state.media = Array.isArray(msg.items) ? msg.items : [];
    renderMediaList();
    renderOrphanTasks();
  } else if (msg.event === "retention_update") {
    state.retainedCards = Array.isArray(msg.retainedCards) ? msg.retainedCards : [];
    if (projectionTabId != null) {
      const stillPlaying = state.retainedCards.some(c => c.tabId === projectionTabId && c.playing && !c.pip);
      if (!stillPlaying) closeProjection();
    }
    renderMediaList();
    renderOrphanTasks();
    pollPageMedia();
  } else if (msg.event === "bridge_state") {
    state.bridge = {
      ...state.bridge,
      bridgeState: msg.bridgeState || state.bridge.bridgeState,
      lastError: msg.error ?? null,
      version: msg.version ?? state.bridge.version,
      engine: msg.engine ?? state.bridge.engine,
      max_concurrent: msg.max_concurrent ?? state.bridge.max_concurrent,
    };
    renderBridgeBanner();
    renderEngineStatus();
  } else if (msg.event === "task_update") {
    upsertTaskLocal(msg.task || {
      taskId: msg.taskId,
      state: msg.state,
      percent: msg.percent ?? null,
      path: msg.path,
      message: msg.message,
    });
    renderQueueStrip();
    syncTaskCardStates();
    renderOrphanTasks();
  } else if (msg.event === "history_update" && Array.isArray(msg.history)) {
    state.history = msg.history;
    renderHistoryViews();
  } else if (msg.event === "settings_update" && msg.settings) {
    state.settings = { ...state.settings, ...msg.settings };
    if (msg.downloads_dir) state.downloadsDir = msg.downloads_dir;
    renderAll({ syncSettingsForm: true });
  } else if (msg.event === "rules_update" && Array.isArray(msg.rules)) {
    state.rules = msg.rules;
    renderRulesView();
  } else if (msg.event === "state_snapshot") {
    if (Array.isArray(msg.tasks)) state.tasks = msg.tasks;
    if (Array.isArray(msg.history)) state.history = msg.history;
    if (msg.settings) state.settings = { ...state.settings, ...msg.settings };
    if (Array.isArray(msg.rules)) state.rules = msg.rules;
    if (msg.downloads_dir) state.downloadsDir = msg.downloads_dir;
    renderAll({ syncSettingsForm: true });
    syncTaskCardStates();
  }
});

chrome.storage?.session?.get(PLAYBACK_SESSION_KEY).then(data => {
  state.playbackSession = data?.[PLAYBACK_SESSION_KEY] || null;
});
chrome.storage?.onChanged?.addListener((changes, area) => {
  if (area === "session" && changes[PLAYBACK_SESSION_KEY]) {
    state.playbackSession = changes[PLAYBACK_SESSION_KEY].newValue || null;
    if (state.playbackSession?.pip) closeProjection();
    pollPageMedia();
  }
});

window.addEventListener("focus", () => pruneMissingFiles());
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") pruneMissingFiles();
});
document.documentElement.addEventListener("mouseenter", () => pruneMissingFiles());

chrome.tabs.onActivated.addListener(updateActiveTab);
chrome.tabs.onRemoved.addListener(id => lastActiveMediaDigestByTab.delete(id));
chrome.tabs.onUpdated.addListener((id, info) => {
  if (info.status === "loading") lastActiveMediaDigestByTab.delete(id);
  if (id === state.tabId && (info.url || info.title)) updateActiveTab();
});

setInterval(pollPageMedia, 600);
window.addEventListener("pagehide", closeProjection);
hydrateApp();
