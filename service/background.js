import "./playback-session.js";
import { createNativeBridge } from "./native-bridge.js";
import { cleanPageTitle, createMediaStore, createRetainedStore, detectMediaCandidate, isSnifferReady, pageScopeKey, snifferReady } from "./sniffer.js";

chrome.sidePanel.setOptions({ enabled: true });
chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true });
chrome.action.setPopup({ popup: "" });

const CONTEXT_MENU_ID = "vcatch-download-page";
const PLAYBACK_SESSION_KEY = "vcatchPlaybackSession";
const RETAINED_CARDS_KEY = "vcatchRetainedCards";
const mediaStore = createMediaStore();
const retainedStore = createRetainedStore();
const tabUrls = new Map();
const tabTitles = new Map();
const taskMetaById = new Map();
let activeTabId = null;
let playbackSession = null;
const whenSnifferReady = fn => (isSnifferReady() ? fn() : snifferReady.then(fn).catch(() => {}));
let cachedSettings = { max_concurrent: 10, show_notification: true, blocked_domains: [], theme: "system" };
let cachedTasks = [];
let cachedHistory = [];
let cachedRules = [];
let downloadsDir = "";

const safeHost = urlText => {
  try {
    return new URL(urlText).hostname;
  } catch {
    return "";
  }
};

const safeBroadcast = message => {
  try {
    chrome.runtime.sendMessage(message, () => {
      void chrome.runtime.lastError;
    });
  } catch {}
};

const buildRetainedCard = (tabId, { playing = true, pip = false, prev = null } = {}) => {
  if (tabId == null) return null;
  const pageUrl = tabUrls.get(tabId) || mediaStore.getPageMeta(tabId)?.url || prev?.pageUrl || "";
  const items = mediaStore.getTabItems(tabId, pageUrl);
  const primary = items[0] || null;
  const pageMeta = mediaStore.getPageMeta(tabId);
  const title = primary?.title
    || cleanPageTitle(tabTitles.get(tabId) || pageMeta?.title || "", pageUrl)
    || prev?.title
    || safeHost(pageUrl)
    || "后台播放视频";
  const url = primary?.url || prev?.url || pageUrl;
  const key = primary?.key || prev?.key || `retained:${tabId}`;
  return {
    id: key,
    key,
    tabId,
    sourceHost: safeHost(pageUrl || url) || prev?.sourceHost || "",
    url,
    pageUrl,
    title,
    poster: primary?.poster || pageMeta?.poster || prev?.poster || "",
    width: primary?.width || pageMeta?.width || prev?.width || null,
    height: primary?.height || pageMeta?.height || prev?.height || null,
    duration: primary?.duration || pageMeta?.duration || prev?.duration || null,
    kind: primary?.kind || prev?.kind || "video",
    ext: primary?.ext || prev?.ext || "mp4",
    platform: primary?.platform || prev?.platform || null,
    mode: primary?.mode || prev?.mode || "ytdlp",
    headers: primary?.headers || prev?.headers || {},
    source: primary?.source || prev?.source || "retained",
    pip: Boolean(pip),
    playing: Boolean(playing),
    retained: true,
    retainedReason: pip ? "pip" : (playing ? "playing" : "paused"),
  };
};

const broadcastRetention = () => {
  const retainedCards = retainedStore.list();
  chrome.storage.session.set({ [RETAINED_CARDS_KEY]: retainedCards }).catch(() => {});
  safeBroadcast({
    type: "event",
    event: "retention_update",
    retainedCards,
  });
};

const upsertRetainedForTab = (tabId, { playing = true, pip = false, promote = false, pauseOthers = false, force = false } = {}) => {
  if (tabId == null) return false;
  const prev = retainedStore.get(tabId);
  const card = buildRetainedCard(tabId, { playing, pip, prev });
  if (retainedStore.upsert(card, { promote, pauseOthers, force })) {
    broadcastRetention();
    return true;
  }
  return false;
};

const refreshRetainedCard = tabId => {
  const prev = retainedStore.get(tabId);
  if (!prev) return;
  upsertRetainedForTab(tabId, { playing: prev.playing, pip: prev.pip });
};

const markRetainedPaused = tabId => {
  if (retainedStore.markPaused(tabId)) broadcastRetention();
};

const removeRetainedForTab = (tabId, { clearSession = true, suppressIfPlaying = false } = {}) => {
  if (tabId == null) return;
  const removed = retainedStore.remove(tabId, { suppressIfPlaying });
  if (clearSession && playbackSession?.tabId === tabId) {
    playbackSession = null;
    chrome.storage.session.remove(PLAYBACK_SESSION_KEY).catch(() => {});
  }
  if (removed) broadcastRetention();
};

const syncRetainedFromSession = (session, { isClaim = false } = {}) => {
  playbackSession = session || null;
  if (!playbackSession || playbackSession.tabId == null) return;
  const existing = retainedStore.get(playbackSession.tabId);
  if (isClaim) {
    upsertRetainedForTab(playbackSession.tabId, {
      playing: true,
      pip: Boolean(playbackSession.pip),
      promote: true,
      pauseOthers: true,
      force: false,
    });
    return;
  }
  if (existing || playbackSession.pip) {
    upsertRetainedForTab(playbackSession.tabId, {
      playing: existing ? existing.playing : true,
      pip: Boolean(playbackSession.pip),
      promote: false,
      pauseOthers: false,
      force: Boolean(playbackSession.pip),
    });
  }
};

const enrichTask = task => {
  if (!task?.taskId) return task;
  const meta = taskMetaById.get(task.taskId);
  if (!meta) return task;
  return {
    ...meta,
    ...task,
    title: task.title || meta.title,
    sourceHost: task.sourceHost || meta.sourceHost,
    tabId: task.tabId ?? meta.tabId,
    pageUrl: task.pageUrl || meta.pageUrl,
    poster: task.poster || meta.poster,
  };
};

const notifyMediaUpdate = tabId => {
  if (tabId == null || tabId < 0) return;
  const items = mediaStore.getTabItems(tabId, tabUrls.get(tabId));
  if (tabId === activeTabId) {
    const count = items.length;
    chrome.action.setBadgeText({ tabId, text: count > 0 ? String(count) : "" }).catch(() => {});
    chrome.action.setBadgeBackgroundColor({ tabId, color: "#FFD93D" }).catch(() => {});
    chrome.action.setBadgeTextColor?.({ tabId, color: "#000000" })?.catch?.(() => {});
  }
  if (retainedStore.has(tabId)) {
    refreshRetainedCard(tabId);
  }
  safeBroadcast({ type: "event", event: "media_update", tabId, items });
};

const syncSettings = settings => {
  if (!settings || typeof settings !== "object") return;
  cachedSettings = { ...cachedSettings, ...settings };
  whenSnifferReady(() => {
    mediaStore.setBlockedDomains(cachedSettings.blocked_domains || []);
    if (activeTabId != null) notifyMediaUpdate(activeTabId);
  });
};

const upsertTask = rawTask => {
  const task = enrichTask(rawTask);
  if (!task?.taskId) return null;
  const idx = cachedTasks.findIndex(item => item.taskId === task.taskId);
  if (idx >= 0) cachedTasks[idx] = { ...cachedTasks[idx], ...task };
  else cachedTasks.push(task);
  return idx >= 0 ? cachedTasks[idx] : task;
};

const recordTaskMeta = (payload = {}) => {
  if (!payload.taskId) return;
  const pageUrl = payload.pageUrl || tabUrls.get(payload.tabId) || payload.url || "";
  const prev = taskMetaById.get(payload.taskId) || {};
  taskMetaById.set(payload.taskId, {
    ...prev,
    tabId: payload.tabId ?? prev.tabId ?? null,
    pageUrl,
    sourceHost: safeHost(pageUrl || payload.url) || prev.sourceHost || "",
    title: cleanPageTitle(payload.title || tabTitles.get(payload.tabId) || "", pageUrl) || prev.title || "",
    poster: payload.poster || mediaStore.getPageMeta(payload.tabId)?.poster || prev.poster || "",
  });
};

const bridge = createNativeBridge({
  onEvent: event => {
    if (event.event === "task_update") {
      const task = upsertTask(event.task || {
        taskId: event.taskId,
        state: event.state,
        percent: event.percent ?? null,
        path: event.path,
        message: event.message,
      });
      if (task) event = { ...event, task };
      if (event.state === "done" && cachedSettings.show_notification !== false) {
        const name = (event.path || task?.title || "视频").split(/[\\/]/).pop();
        chrome.notifications.create({
          type: "basic",
          iconUrl: "/bitmaps/logo-128-color.png",
          title: "vcatch 下载完成",
          message: name,
        });
      }
    } else if (event.event === "history_update" && Array.isArray(event.history)) {
      cachedHistory = event.history;
    } else if (event.event === "settings_update" && event.settings) {
      syncSettings(event.settings);
      if (event.downloads_dir) downloadsDir = event.downloads_dir;
    } else if (event.event === "rules_update" && Array.isArray(event.rules)) {
      cachedRules = event.rules;
    } else if (event.event === "state_snapshot") {
      if (Array.isArray(event.tasks)) cachedTasks = event.tasks.map(enrichTask);
      if (Array.isArray(event.history)) cachedHistory = event.history;
      if (event.settings) syncSettings(event.settings);
      if (Array.isArray(event.rules)) cachedRules = event.rules;
      if (event.downloads_dir) downloadsDir = event.downloads_dir;
      event = { ...event, tasks: cachedTasks };
    }
    safeBroadcast(event);
  },
});

const hydrateBridgeState = async () => {
  const ping = await bridge.reconnect();
  if (ping?.ok === false) return ping;
  try {
    const state = await bridge.request("get_state");
    if (state?.ok) {
      if (Array.isArray(state.tasks)) cachedTasks = state.tasks.map(enrichTask);
      if (Array.isArray(state.history)) cachedHistory = state.history;
      if (state.settings) syncSettings(state.settings);
      if (Array.isArray(state.rules)) cachedRules = state.rules;
      if (state.downloads_dir) downloadsDir = state.downloads_dir;
      safeBroadcast({
        type: "event",
        event: "state_snapshot",
        tasks: cachedTasks,
        history: cachedHistory,
        settings: cachedSettings,
        rules: cachedRules,
        downloads_dir: downloadsDir,
      });
    }
  } catch {}
  return ping;
};

const setupContextMenu = () => {
  chrome.contextMenus.removeAll(() => {
    void chrome.runtime.lastError;
    chrome.contextMenus.create({
      id: CONTEXT_MENU_ID,
      title: "用 vcatch 下载当前页面视频",
      contexts: ["page", "video", "audio"],
      documentUrlPatterns: ["http://*/*", "https://*/*"],
    });
  });
};

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== CONTEXT_MENU_ID || !tab?.url || !/^https?:\/\//i.test(tab.url)) return;
  await snifferReady;
  const taskId = `ctx-${tab.id}-${Date.now()}`;
  const payload = {
    taskId,
    tabId: tab.id,
    url: tab.url,
    title: cleanPageTitle(tab.title || "", tab.url),
    pageUrl: tab.url,
    mode: "ytdlp",
    preferMkv: Boolean(cachedSettings.prefer_mkv),
    quality: cachedSettings.preferred_quality || undefined,
  };
  recordTaskMeta(payload);
  try {
    const res = await bridge.request("download", payload);
    if (res?.task) {
      const task = upsertTask(res.task);
      safeBroadcast({ type: "event", event: "task_update", taskId: task.taskId, state: task.state, task });
    }
  } catch (error) {
    chrome.notifications.create({
      type: "basic",
      iconUrl: "/bitmaps/logo-128-color.png",
      title: "vcatch 无法启动下载",
      message: error?.message || "未检测到 vcatch 桥接组件",
    });
  }
});

const URL_FILTER = { urls: ["http://*/*", "https://*/*"] };

chrome.webRequest.onBeforeSendHeaders.addListener(
  details => {
    if (details.tabId < 0) return;
    whenSnifferReady(() => {
      const pageUrl = tabUrls.get(details.tabId) || details.documentUrl || details.initiator || "";
      mediaStore.recordRequestHeaders(details.requestId, details.url, details.tabId, details.requestHeaders, pageUrl);
    });
  },
  URL_FILTER,
  ["requestHeaders", "extraHeaders"],
);

chrome.webRequest.onBeforeRequest.addListener(
  details => {
    if (details.tabId < 0) return;
    whenSnifferReady(() => {
      const pageUrl = tabUrls.get(details.tabId) || details.documentUrl || details.initiator || "";
      const candidate = detectMediaCandidate({
        url: details.url,
        method: details.method,
        pageUrl,
        tabId: details.tabId,
        blockedDomains: mediaStore.getBlockedDomains(),
        source: "webRequest",
        title: tabTitles.get(details.tabId) || "",
      });
      if (candidate && mediaStore.addCandidate(details.tabId, candidate)) {
        notifyMediaUpdate(details.tabId);
      }
    });
  },
  URL_FILTER,
);

chrome.webRequest.onHeadersReceived.addListener(
  details => {
    if (details.tabId < 0) return;
    whenSnifferReady(() => {
      const req = mediaStore.takeRequestHeaders(details.requestId);
      const pageUrl = tabUrls.get(details.tabId) || details.documentUrl || req?.pageUrl || "";
      const candidate = detectMediaCandidate({
        url: details.url,
        method: details.method,
        statusCode: details.statusCode,
        responseHeaders: details.responseHeaders,
        requestHeaders: req?.headers,
        pageUrl,
        tabId: details.tabId,
        blockedDomains: mediaStore.getBlockedDomains(),
        source: "webRequest",
        title: tabTitles.get(details.tabId) || "",
      });
      if (candidate && mediaStore.addCandidate(details.tabId, candidate)) {
        notifyMediaUpdate(details.tabId);
      }
    });
  },
  URL_FILTER,
  ["responseHeaders"],
);

chrome.webNavigation.onCommitted.addListener(details => {
  if (details.frameId !== 0 || details.tabId < 0) return;
  if (!/^https?:\/\//i.test(details.url || "")) return;
  whenSnifferReady(() => {
    mediaStore.clearTab(details.tabId);
    removeRetainedForTab(details.tabId);
    tabUrls.set(details.tabId, details.url);
    tabTitles.delete(details.tabId);
    mediaStore.ensurePlatformCandidate(details.tabId, { pageUrl: details.url });
    notifyMediaUpdate(details.tabId);
  });
});

const contentScripts = chrome.runtime.getManifest().content_scripts;
const recovering = new Set();

const peekFrame = (tabId, frameId) => chrome.tabs.sendMessage(
  tabId,
  { channel: "vcatch-page-media", action: "peek" },
  { frameId },
);

const recoverFrame = async (tabId, frame) => {
  const key = `${tabId}:${frame.frameId}`;
  if (recovering.has(key)) return;
  recovering.add(key);
  try {
    const alive = await peekFrame(tabId, frame.frameId).then(() => true, () => false);
    if (alive) {
      const probed = await chrome.tabs.sendMessage(
        tabId,
        { channel: "vcatch-ext", action: "probe-now" },
        { frameId: frame.frameId },
      ).then(res => Boolean(res?.ok), () => false);
      if (!probed) {
        await chrome.scripting.executeScript({
          target: { tabId, frameIds: [frame.frameId] },
          files: ["content/page-probe.js"],
          world: "ISOLATED",
        }).catch(() => {});
      }
      return;
    }
    for (const entry of contentScripts) {
      await chrome.scripting.executeScript({
        target: { tabId, frameIds: [frame.frameId] },
        files: entry.js,
        world: entry.world,
      });
    }
  } catch {} finally {
    recovering.delete(key);
  }
};

const recoverTab = async (tabId, tab) => {
  await snifferReady;
  const info = tab ?? await chrome.tabs.get(tabId).catch(() => null);
  if (!info || info.status === "loading" || !info.url?.startsWith("http")) return;
  tabUrls.set(tabId, info.url);
  if (info.title) tabTitles.set(tabId, info.title);
  if (mediaStore.setTopPageInfo(tabId, { url: info.url, title: info.title || tabTitles.get(tabId) || "" })
    || mediaStore.ensurePlatformCandidate(tabId, { pageUrl: info.url, title: info.title || tabTitles.get(tabId) || "" })) {
    notifyMediaUpdate(tabId);
  }
  const frames = await chrome.webNavigation.getAllFrames({ tabId }).catch(() => []);
  if (!frames?.length) return;
  await Promise.all(frames
    .filter(frame => /^https?:\/\//i.test(frame.url || ""))
    .map(frame => recoverFrame(tabId, frame)));
};

const recoverActiveTab = async windowId => {
  await snifferReady;
  const [tab] = await chrome.tabs.query(windowId == null
    ? { active: true, lastFocusedWindow: true }
    : { active: true, windowId });
  if (tab) {
    activeTabId = tab.id;
    if (tab.url) tabUrls.set(tab.id, tab.url);
    if (tab.title) tabTitles.set(tab.id, tab.title);
    notifyMediaUpdate(tab.id);
    await recoverTab(tab.id, tab);
  }
};

chrome.tabs.onActivated.addListener(({ tabId }) => {
  activeTabId = tabId;
  recoverTab(tabId);
  Promise.all([snifferReady, chrome.tabs.get(tabId)]).then(([, tab]) => {
    if (tab?.url) tabUrls.set(tabId, tab.url);
    if (tab?.title) {
      tabTitles.set(tabId, tab.title);
      mediaStore.setTopPageInfo(tabId, { url: tab.url, title: tab.title });
    }
    notifyMediaUpdate(tabId);
  }).catch(() => {});
});

chrome.tabs.onUpdated.addListener((tabId, info, tab) => {
  whenSnifferReady(() => {
    if (info.title) {
      tabTitles.set(tabId, info.title);
      if (mediaStore.setTopPageInfo(tabId, { url: info.url || tab?.url || tabUrls.get(tabId), title: info.title })) {
        notifyMediaUpdate(tabId);
      }
    }
    if (info.status === "loading" && !info.url) {
      mediaStore.clearTab(tabId);
      removeRetainedForTab(tabId);
      const knownUrl = tab?.url || tabUrls.get(tabId);
      if (knownUrl) mediaStore.ensurePlatformCandidate(tabId, { pageUrl: knownUrl, title: tab?.title || tabTitles.get(tabId) || "" });
      notifyMediaUpdate(tabId);
    }
    if (info.url) {
      const prevUrl = tabUrls.get(tabId);
      tabUrls.set(tabId, info.url);
      if (info.status === "loading" || prevUrl !== info.url) {
        if (info.status === "loading") {
          mediaStore.clearTab(tabId);
          removeRetainedForTab(tabId);
        } else {
          const prevRetained = retainedStore.get(tabId);
          const scopeChanged = mediaStore.handleUrlChange(tabId, info.url)
            || Boolean(prevRetained?.pageUrl && pageScopeKey(prevRetained.pageUrl) !== pageScopeKey(info.url));
          if (scopeChanged) removeRetainedForTab(tabId);
        }
        mediaStore.ensurePlatformCandidate(tabId, { pageUrl: info.url, title: info.title || tab?.title || tabTitles.get(tabId) || "" });
      }
      notifyMediaUpdate(tabId);
    }
    if (info.status === "complete") recoverTab(tabId, tab);
  });
});

chrome.tabs.onRemoved.addListener(tabId => {
  whenSnifferReady(() => {
    mediaStore.removeTab(tabId);
    tabUrls.delete(tabId);
    tabTitles.delete(tabId);
    if (activeTabId === tabId) activeTabId = null;
    removeRetainedForTab(tabId);
  });
});

const retentionReady = Promise.all([
  snifferReady,
  chrome.storage.session.get([RETAINED_CARDS_KEY, PLAYBACK_SESSION_KEY]),
]).then(async ([, data]) => {
  const savedCards = Array.isArray(data?.[RETAINED_CARDS_KEY]) ? data[RETAINED_CARDS_KEY] : [];
  const openTabs = await chrome.tabs.query({}).catch(() => null);
  const openTabIds = Array.isArray(openTabs) ? new Set(openTabs.map(t => t.id)) : null;
  const validCards = openTabIds ? savedCards.filter(c => c && openTabIds.has(c.tabId)) : savedCards;
  if (validCards.length) retainedStore.hydrate(validCards);
  const sess = data?.[PLAYBACK_SESSION_KEY];
  if (sess && (!openTabIds || openTabIds.has(sess.tabId))) {
    playbackSession = sess;
    if (!retainedStore.has(sess.tabId)) {
      upsertRetainedForTab(sess.tabId, { playing: true, pip: Boolean(sess.pip), promote: true });
    }
  }
  if (validCards.length !== savedCards.length || validCards.length > 0) broadcastRetention();
}).catch(() => {});

chrome.storage.onChanged.addListener((changes, area) => {
  if (area === "session" && changes[PLAYBACK_SESSION_KEY]) {
    whenSnifferReady(() => {
      const prev = changes[PLAYBACK_SESSION_KEY].oldValue || playbackSession || null;
      const next = changes[PLAYBACK_SESSION_KEY].newValue || null;
      const sameTarget = Boolean(
        prev && next
        && prev.tabId === next.tabId
        && prev.frameId === next.frameId
        && prev.mediaId === next.mediaId,
      );
      syncRetainedFromSession(next, { isClaim: Boolean(next && !sameTarget) });
    });
  }
});

chrome.windows.onFocusChanged.addListener(windowId => {
  if (windowId !== chrome.windows.WINDOW_ID_NONE) recoverActiveTab(windowId);
});

chrome.runtime.onInstalled.addListener(() => {
  setupContextMenu();
  recoverActiveTab();
  hydrateBridgeState();
});

chrome.runtime.onStartup.addListener(() => {
  setupContextMenu();
  recoverActiveTab();
  hydrateBridgeState();
});

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message?.channel === "vcatch-page-media" && message.action === "focus-tab") {
    const tabId = sender.tab?.id;
    if (tabId != null) {
      chrome.windows.update(sender.tab.windowId, { focused: true }).catch(() => {});
      chrome.tabs.update(tabId, { active: true }).catch(() => {});
    }
    respond({ ok: true });
    return;
  }

  if (message?.channel !== "vcatch-ext") return;

  const handleExtMessage = () => {
    if (message.action === "focus-tab") {
    const tabId = message.tabId;
    if (tabId != null) {
      chrome.tabs.get(tabId).then(tab => {
        if (tab?.windowId != null) chrome.windows.update(tab.windowId, { focused: true }).catch(() => {});
        return chrome.tabs.update(tabId, { active: true });
      }).catch(() => {});
    }
    respond({ ok: true });
    return;
  }

  if (message.action === "dismiss-retained") {
    if (message.tabId != null) {
      removeRetainedForTab(message.tabId, { clearSession: true, suppressIfPlaying: true });
    }
    respond({ ok: true });
    return;
  }

  if (message.action === "playback-paused") {
    markRetainedPaused(message.tabId);
    respond({ ok: true });
    return;
  }

  if (message.action === "active-page-media") {
    if (mediaStore.setActiveMediaSource(message.tabId, { source: message.source, sources: message.sources })) {
      notifyMediaUpdate(message.tabId);
    }
    respond({ ok: true });
    return;
  }

  if (message.action === "page-probe") {
    const tabId = sender.tab?.id;
    const frameId = sender.frameId ?? 0;
    if (tabId != null) {
      if (frameId === 0 && message.isTopFrame !== false) {
        if (message.pageUrl) {
          const prevRetained = retainedStore.get(tabId);
          if (prevRetained?.pageUrl && pageScopeKey(prevRetained.pageUrl) !== pageScopeKey(message.pageUrl)) {
            removeRetainedForTab(tabId);
          }
          tabUrls.set(tabId, message.pageUrl);
        }
        if (message.title) tabTitles.set(tabId, message.title);
      }
      const changed = mediaStore.updatePageProbe(tabId, message, {
        frameId,
        topTitle: tabTitles.get(tabId) || "",
        topUrl: tabUrls.get(tabId) || "",
      });
      if (changed) notifyMediaUpdate(tabId);
      const isOwner = playbackSession?.tabId === tabId;
      const canClaimPassive = !playbackSession && !message.hidden && !message.muted;
      if (message.playing && (isOwner || canClaimPassive) && (frameId === 0 || (message.width >= 200 && message.height >= 120))) {
        const existing = retainedStore.get(tabId);
        const pip = Boolean(isOwner && playbackSession.pip) || Boolean(existing?.pip);
        upsertRetainedForTab(tabId, {
          playing: true,
          pip,
          promote: !existing || !existing.playing,
          pauseOthers: true,
        });
      } else if ((message.paused || message.ended) && !message.playing) {
        markRetainedPaused(tabId);
      }
    }
    respond({ ok: true });
    return;
  }

  if (message.action === "get-tab-media") {
    (async () => {
      await retentionReady;
      const tabId = message.tabId ?? activeTabId;
      let url = message.tabUrl || tabUrls.get(tabId);
      let title = tabTitles.get(tabId) || "";
      if (tabId != null && (!url || !title)) {
        const tab = await chrome.tabs.get(tabId).catch(() => null);
        if (tab?.url) {
          url = url || tab.url;
          tabUrls.set(tabId, tab.url);
        }
        if (tab?.title) {
          title = title || tab.title;
          tabTitles.set(tabId, tab.title);
        }
      }
      if (tabId != null && url && /^https?:\/\//i.test(url)) {
        mediaStore.ensurePlatformCandidate(tabId, { pageUrl: url, title });
        const currentItems = mediaStore.getTabItems(tabId, url);
        if (currentItems.length === 0) {
          recoverTab(tabId).catch(() => {});
        }
        respond({
          ok: true,
          items: currentItems,
          pageMeta: mediaStore.getPageMeta(tabId),
          retainedCards: retainedStore.list(),
        });
        return;
      }
      respond({
        ok: true,
        items: mediaStore.getTabItems(tabId, url),
        pageMeta: mediaStore.getPageMeta(tabId),
        retainedCards: retainedStore.list(),
      });
    })();
    return true;
  }

  if (message.action === "remove-media") {
    mediaStore.dismissItem(message.tabId, message.key, tabUrls.get(message.tabId));
    const retained = retainedStore.get(message.tabId);
    if (retained && (retained.key === message.key || mediaStore.getTabItems(message.tabId, tabUrls.get(message.tabId)).length === 0)) {
      removeRetainedForTab(message.tabId, { clearSession: true, suppressIfPlaying: true });
    }
    notifyMediaUpdate(message.tabId);
    respond({ ok: true });
    return;
  }

  if (message.action === "clear-tab-media") {
    mediaStore.clearTab(message.tabId, { suppressUrl: tabUrls.get(message.tabId) });
    removeRetainedForTab(message.tabId, { clearSession: true, suppressIfPlaying: true });
    notifyMediaUpdate(message.tabId);
    respond({ ok: true });
    return;
  }

  if (message.action === "probe-tab") {
    const tabId = message.tabId;
    mediaStore.resetSuppression(tabId);
    retainedStore.clearSuppression(tabId);
    recoverTab(tabId).then(() => respond({ ok: true }));
    return true;
  }

  if (message.action === "get-app-state") {
    (async () => {
      await retentionReady;
      if (bridge.getStatus().bridgeState !== "ready") await hydrateBridgeState();
      const tabId = message.tabId ?? activeTabId;
      let url = message.tabUrl || tabUrls.get(tabId);
      let title = tabTitles.get(tabId) || "";
      if (tabId != null && (!url || !title)) {
        const tab = await chrome.tabs.get(tabId).catch(() => null);
        if (tab?.url) {
          url = url || tab.url;
          tabUrls.set(tabId, tab.url);
        }
        if (tab?.title) {
          title = title || tab.title;
          tabTitles.set(tabId, tab.title);
        }
      }
      if (tabId != null && url && /^https?:\/\//i.test(url)) {
        mediaStore.ensurePlatformCandidate(tabId, { pageUrl: url, title });
      }
      const items = mediaStore.getTabItems(tabId, url);
      if (tabId != null && items.length === 0 && url && /^https?:\/\//i.test(url)) {
        recoverTab(tabId).catch(() => {});
      }
      respond({
        ok: true,
        bridge: bridge.getStatus(),
        tasks: cachedTasks.map(enrichTask),
        history: cachedHistory,
        settings: cachedSettings,
        rules: cachedRules,
        downloads_dir: downloadsDir,
        media: items,
        retainedCards: retainedStore.list(),
      });
    })();
    return true;
  }

  if (message.action === "reconnect-bridge") {
    hydrateBridgeState().then(res => respond({ ok: res?.ok !== false, bridge: bridge.getStatus(), result: res }));
    return true;
  }

  if (message.action === "native") {
    const { nativeAction, payload = {} } = message;
    if (nativeAction === "download") recordTaskMeta(payload);
    bridge.request(nativeAction, payload).then(res => {
      if (res?.ok) {
        if (nativeAction === "download" && res.task) {
          const task = upsertTask(res.task);
          res = { ...res, task };
        }
        if (nativeAction === "update_settings" && res.settings) syncSettings(res.settings);
        if (nativeAction === "update_rules" && Array.isArray(res.rules)) cachedRules = res.rules;
        if (Array.isArray(res.history)) cachedHistory = res.history;
        if (Array.isArray(res.tasks)) cachedTasks = res.tasks.map(enrichTask);
        if (res.downloads_dir) downloadsDir = res.downloads_dir;
      }
      respond(res);
    }, error => respond({ ok: false, state: "error", message: error?.message || "原生桥接请求失败" }));
    return true;
  }
  };

  if (!isSnifferReady()) {
    snifferReady.then(() => handleExtMessage(), () => respond({ ok: false, message: "WASM 初始化失败" }));
    return true;
  }
  return handleExtMessage();
});

setupContextMenu();
recoverActiveTab();
hydrateBridgeState();
