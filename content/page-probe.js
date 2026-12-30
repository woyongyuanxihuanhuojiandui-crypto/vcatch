(() => {
  if (globalThis.__vcatchPageProbe) return;
  globalThis.__vcatchPageProbe = true;

  let timer;
  let lastDigest = "";
  let lastHref = location.href;
  let spaPrevOgImage = "";
  let biliFetchedKey = "";
  let biliApiMeta = null;
  const isTopFrame = (() => {
    try {
      return window === window.top;
    } catch {
      return false;
    }
  })();

  const NOISE_TITLE_RE = /^(?:leader\s*iframe|header\s*sync|about:blank|blank|iframe)$/i;
  const HTTPS_UPGRADE_HOST_RE = /(?:^|\.)(?:hdslb\.com|ytimg\.com|bilibili\.com|bilibili\.tv|bilivideo\.com|youtube\.com|ggpht\.com|googleusercontent\.com|xhscdn\.com|douyinpic\.com)$/i;

  const isHttpUrl = value => {
    try {
      const parsed = new URL(value, location.href);
      return parsed.protocol === "http:" || parsed.protocol === "https:" ? parsed.href : null;
    } catch {
      return null;
    }
  };

  const normalizeHttps = value => {
    if (!value) return "";
    const trimmed = String(value).trim();
    if (trimmed.startsWith("//")) return `https:${trimmed}`;
    if (/^http:\/\//i.test(trimmed)) {
      try {
        const parsed = new URL(trimmed);
        return HTTPS_UPGRADE_HOST_RE.test(parsed.hostname) ? `https://${trimmed.slice(7)}` : parsed.href;
      } catch {
        return "";
      }
    }
    return /^https:\/\//i.test(trimmed) ? trimmed : "";
  };

  const cleanTitle = text => String(text || "")
    .trim()
    .replace(/^\(\d+\+?\)\s+/, "")
    .replace(/\s*-\s*YouTube$/i, "")
    .replace(/[_－—-]\s*哔哩哔哩(?:_?bilibili)?\s*$/i, "")
    .replace(/_?bilibili\s*$/i, "")
    .trim();

  const currentBvid = () => {
    if (!location.hostname.toLowerCase().endsWith("bilibili.com")) return null;
    return location.pathname.match(/^\/video\/(BV[0-9A-Za-z]+)/i)?.[1] || null;
  };

  const fetchBiliViewMeta = bvid => {
    if (!bvid || biliFetchedKey === bvid) return;
    biliFetchedKey = bvid;
    fetch(`https://api.bilibili.com/x/web-interface/view?bvid=${encodeURIComponent(bvid)}`, { credentials: "omit" })
      .then(r => (r.ok ? r.json() : null))
      .then(json => {
        const d = json?.data;
        if (!d || currentBvid() !== bvid) return;
        biliApiMeta = {
          bvid,
          title: cleanTitle(d.title || ""),
          poster: normalizeHttps(d.pic || ""),
          duration: Number(d.duration) || 0,
          width: Number(d.dimension?.width) || 0,
          height: Number(d.dimension?.height) || 0,
        };
        scan(true);
      })
      .catch(() => {});
  };

  const collectDplayerPairs = () => {
    const pairs = [];
    document.querySelectorAll(".dplayer[data-config]").forEach(el => {
      try {
        const cfg = JSON.parse(el.getAttribute("data-config"));
        const h264 = isHttpUrl(cfg?.video?.url);
        const h265 = isHttpUrl(cfg?.video_h265?.url);
        if (h264 && h265) pairs.push({ h264, h265 });
      } catch {}
    });
    return pairs;
  };

  const collectOgMeta = () => {
    if (!isTopFrame) return { siteTitle: "", ogTitle: "", ogImage: "" };
    const host = location.hostname.toLowerCase();
    let siteTitle = "";
    let ogImage = "";
    const bvid = currentBvid();
    const biliMatch = bvid && biliApiMeta?.bvid === bvid ? biliApiMeta : null;

    if (host.endsWith("youtube.com")) {
      siteTitle = document.querySelector("h1.ytd-watch-metadata yt-formatted-string, ytd-reel-video-renderer[is-active] h2.title")?.textContent?.trim() || "";
      // Never read YouTube's stale/signed og:image; sniffer uses deterministic i.ytimg.com/vi/<id>/hqdefault.jpg.
      ogImage = "";
    } else if (host.endsWith("bilibili.com") || host.endsWith("bilibili.tv")) {
      siteTitle = biliMatch?.title
        || document.querySelector("h1.video-title, .video-info-title-inner h1")?.textContent?.trim()
        || "";
      const rawOg = normalizeHttps(
        document.querySelector('meta[property="og:image"]')?.getAttribute("content")
        || document.querySelector('meta[itemprop="thumbnailUrl"]')?.getAttribute("content")
        || "",
      );
      ogImage = biliMatch?.poster || (spaPrevOgImage && rawOg === spaPrevOgImage ? "" : rawOg);
      if (bvid && (!ogImage || spaPrevOgImage)) fetchBiliViewMeta(bvid);
    } else {
      ogImage = normalizeHttps(
        document.querySelector('meta[property="og:image"]')?.getAttribute("content")
        || document.querySelector('meta[itemprop="thumbnailUrl"]')?.getAttribute("content")
        || "",
      );
    }

    const ogTitle = document.querySelector('meta[property="og:title"]')?.getAttribute("content")?.trim() || "";
    return { siteTitle: cleanTitle(siteTitle), ogTitle: cleanTitle(ogTitle), ogImage };
  };

  const visibleArea = el => {
    if (!(el instanceof HTMLVideoElement)) return 0;
    const rect = el.getBoundingClientRect();
    const w = Math.max(0, Math.min(rect.right, window.innerWidth) - Math.max(rect.left, 0));
    const h = Math.max(0, Math.min(rect.bottom, window.innerHeight) - Math.max(rect.top, 0));
    return w * h;
  };
  const compareMediaEl = (left, right) => visibleArea(right) - visibleArea(left)
    || Number(!right.paused) - Number(!left.paused)
    || Number(right.readyState > 0) - Number(left.readyState > 0)
    || right.clientWidth * right.clientHeight - left.clientWidth * left.clientHeight;
  const rawMediaSources = el => el ? [...new Set([
    el.currentSrc,
    el.getAttribute("src"),
    ...[...el.querySelectorAll("source")].map(source => source.src || source.getAttribute("src")),
  ].filter(Boolean))] : [];

  const collectMedia = () => {
    const seen = new Set();
    const media = [];
    const mediaEls = [...document.querySelectorAll("video, audio")];
    const videos = mediaEls.filter(el => el instanceof HTMLVideoElement);
    const activeEl = [...(videos.length ? videos : mediaEls)].sort(compareMediaEl)[0] || null;
    const activeSource = activeEl?.currentSrc || activeEl?.getAttribute("src") || "";
    const activeSources = rawMediaSources(activeEl);
    let poster = "";
    let width = 0;
    let height = 0;
    let duration = 0;
    let hasBlobVideo = false;
    let playing = false;
    let paused = false;
    let ended = false;
    let videoCount = 0;

    mediaEls.forEach(el => {
      const isVideo = el instanceof HTMLVideoElement;
      if (isVideo) {
        videoCount++;
        if (!poster && el.poster) poster = normalizeHttps(el.poster) || isHttpUrl(el.poster) || "";
        if (el.videoWidth > width) {
          width = el.videoWidth;
          height = el.videoHeight;
        }
        if (!el.paused && !el.ended && el.readyState >= 2) playing = true;
        if (el.paused) paused = true;
        if (el.ended) ended = true;
      }
      if (Number.isFinite(el.duration) && el.duration > duration) duration = el.duration;

      const cur = el.currentSrc || el.getAttribute("src") || "";
      if (isVideo && (cur.startsWith("blob:") || (!cur && (el.videoWidth > 0 || el.duration > 0 || el.readyState >= 1)))) {
        hasBlobVideo = true;
      }

      const rawUrls = [
        el.currentSrc,
        el.getAttribute("src"),
        ...[...el.querySelectorAll("source")].map(source => source.src || source.getAttribute("src")),
      ];
      for (const raw of rawUrls) {
        const href = raw ? isHttpUrl(raw) : null;
        if (!href || seen.has(href)) continue;
        seen.add(href);
        media.push({
          url: href,
          kind: el.tagName.toLowerCase(),
          poster: isVideo ? (normalizeHttps(el.poster) || isHttpUrl(el.poster) || "") : "",
          width: isVideo ? el.videoWidth : 0,
          height: isVideo ? el.videoHeight : 0,
          duration: Number.isFinite(el.duration) ? el.duration : 0,
        });
      }
    });

    const bvid = currentBvid();
    if (bvid && biliApiMeta?.bvid === bvid) {
      if (!width && biliApiMeta.width) { width = biliApiMeta.width; height = biliApiMeta.height; }
      if (!duration && biliApiMeta.duration) duration = biliApiMeta.duration;
    }

    return {
      media,
      activeSource,
      activeSources,
      muted: Boolean(activeEl && (activeEl.muted || activeEl.volume === 0)),
      hidden: Boolean(document.hidden),
      poster,
      width,
      height,
      duration,
      hasBlobVideo,
      playing,
      paused: videoCount > 0 && !playing && paused,
      ended: videoCount > 0 && !playing && ended,
    };
  };

  const scan = (force = false) => {
    const dplayerPairs = collectDplayerPairs();
    const { media, activeSource, activeSources, muted, hidden, poster, width, height, duration, hasBlobVideo, playing, paused, ended } = collectMedia();
    const rawTitle = document.title || "";

    if (!isTopFrame) {
      const hasUsefulMedia = media.length > 0
        || dplayerPairs.length > 0
        || (hasBlobVideo && ((width >= 200 && height >= 120) || duration > 0 || playing));
      if (!hasUsefulMedia || (NOISE_TITLE_RE.test(rawTitle.trim()) && width < 200)) return;
    }

    const { siteTitle, ogTitle, ogImage } = collectOgMeta();
    const payload = {
      channel: "vcatch-ext",
      action: "page-probe",
      isTopFrame,
      pageUrl: location.href,
      title: rawTitle,
      siteTitle,
      ogTitle,
      ogImage,
      poster: poster || ogImage,
      width,
      height,
      duration,
      hasBlobVideo,
      playing,
      paused,
      ended,
      muted,
      hidden,
      activeSource,
      activeSources,
      media,
      dplayerPairs,
    };
    const digest = JSON.stringify([
      payload.pageUrl,
      payload.title,
      payload.siteTitle,
      payload.ogTitle,
      payload.poster,
      payload.width,
      payload.height,
      Math.floor(payload.duration || 0),
      payload.hasBlobVideo,
      payload.playing,
      payload.paused,
      payload.ended,
      payload.activeSource,
      payload.activeSources,
      media,
      dplayerPairs,
    ]);
    if (!force && digest === lastDigest) return;
    lastDigest = digest;
    try {
      chrome.runtime.sendMessage(payload, () => {
        void chrome.runtime.lastError;
      });
    } catch {}
  };

  const scheduleScan = () => {
    clearTimeout(timer);
    timer = setTimeout(() => scan(false), 250);
  };

  const onSpaNavigate = () => {
    const rawOg = normalizeHttps(document.querySelector('meta[property="og:image"]')?.getAttribute("content") || "");
    if (rawOg) spaPrevOgImage = rawOg;
    biliApiMeta = null;
    biliFetchedKey = "";
    lastDigest = "";
    const bvid = currentBvid();
    if (bvid) fetchBiliViewMeta(bvid);
    scan(true);
    setTimeout(() => scan(true), 350);
    setTimeout(() => scan(true), 1200);
  };

  chrome.runtime.onMessage.addListener((message, _sender, respond) => {
    if (message?.channel === "vcatch-ext" && message.action === "probe-now") {
      scan(true);
      respond({ ok: true });
    }
  });

  document.addEventListener("loadedmetadata", scheduleScan, true);
  document.addEventListener("durationchange", scheduleScan, true);
  document.addEventListener("play", () => scan(true), true);
  document.addEventListener("pause", () => scan(true), true);
  document.addEventListener("ended", () => scan(true), true);
  window.addEventListener("popstate", () => {
    lastHref = location.href;
    onSpaNavigate();
  });
  window.addEventListener("hashchange", () => {
    lastHref = location.href;
    onSpaNavigate();
  });
  window.addEventListener("yt-navigate-finish", () => {
    lastHref = location.href;
    onSpaNavigate();
  });
  window.addEventListener("yt-page-data-updated", scheduleScan);

  if (isTopFrame) {
    setInterval(() => {
      if (location.href !== lastHref) {
        lastHref = location.href;
        onSpaNavigate();
      }
    }, 600);
  }

  const observer = new MutationObserver(scheduleScan);
  if (document.documentElement) {
    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["src", "poster", "data-config"],
    });
  }

  scan(true);
})();
