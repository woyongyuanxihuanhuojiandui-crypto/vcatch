(() => {
  const SESSION_CHANNEL = "vcatch-playback-session";
  const mediaIds = new WeakMap();
  const mediaById = new Map();
  const pipPlayback = new WeakMap();
  const watchedVideos = new WeakSet();
  let nextMediaId = 1;
  let pageContext;
  let activeSession;
  let pipElement;

  const idFor = media => {
    if (!mediaIds.has(media)) {
      mediaIds.set(media, nextMediaId);
      mediaById.set(nextMediaId, new WeakRef(media));
      nextMediaId++;
    }
    return mediaIds.get(media);
  };
  const visibleArea = item => {
    if (!(item instanceof HTMLVideoElement)) return 0;
    const rect = item.getBoundingClientRect();
    const width = Math.max(0, Math.min(rect.right, window.innerWidth) - Math.max(rect.left, 0));
    const height = Math.max(0, Math.min(rect.bottom, window.innerHeight) - Math.max(rect.top, 0));
    return width * height;
  };
  const compareMedia = (left, right) => visibleArea(right) - visibleArea(left)
    || Number(!right.paused) - Number(!left.paused)
    || Number(right.readyState > 0) - Number(left.readyState > 0)
    || right.clientWidth * right.clientHeight - left.clientWidth * left.clientHeight;
  const mediaSources = media => [...new Set([
    media.currentSrc,
    media.getAttribute("src"),
    ...[...media.querySelectorAll("source")].map(source => source.src || source.getAttribute("src")),
  ].filter(Boolean))];
  const isPipElement = item => Boolean(item && (
    pipElement === item
    || document.pictureInPictureElement === item
    || pagePip?.getVideo() === item
  ));
  const currentMedia = mediaId => {
    const media = [...document.querySelectorAll("video, audio")];
    const pipVideo = pagePip?.getVideo();
    if (pipVideo) {
      if (!media.includes(pipVideo)) media.unshift(pipVideo);
      return { media, current: pipVideo };
    }
    const tracked = mediaById.get(mediaId)?.deref();
    const playing = media.filter(item => !item.paused).sort(compareMedia)[0];
    const keepTracked = tracked?.isConnected && (
      isPipElement(tracked)
      || (!tracked.paused && (!playing || playing === tracked || visibleArea(tracked) >= visibleArea(playing)))
      || (!playing && (!(tracked instanceof HTMLVideoElement) || visibleArea(tracked) > 0))
    );
    const current = keepTracked ? tracked : playing || primaryVideo() || (tracked?.isConnected ? tracked : media[0]);
    return { media, current };
  };
  const localSessionMediaId = () => activeSession && pageContext
    && activeSession.tabId === pageContext.tabId
    && activeSession.frameId === pageContext.frameId ? activeSession.mediaId : undefined;
  const mediaState = (media, count = 1) => ({
    count,
    mediaId: idFor(media),
    paused: media.paused,
    loop: media.loop,
    muted: media.muted,
    volume: media.volume,
    speed: media.playbackRate,
    currentTime: media.currentTime,
    duration: Number.isFinite(media.duration) ? media.duration : 0,
    source: media.currentSrc,
    sources: mediaSources(media),
    kind: media.tagName.toLowerCase(),
    pip: isPipElement(media),
    fullscreen: Boolean(document.fullscreenElement && (document.fullscreenElement === media || document.fullscreenElement.contains?.(media))),
  });
  const applyState = (media, state) => {
    media.loop = state.loop;
    media.muted = state.muted;
    media.volume = state.volume;
    media.playbackRate = state.speed;
    media.currentTime = state.currentTime;
  };
  const claimMedia = (media, playing = !media.paused) => {
    const state = mediaState(media);
    state.paused = !playing;
    if (pageContext) activeSession = { ...pageContext, mediaId: idFor(media) };
    chrome.runtime.sendMessage({
      channel: SESSION_CHANNEL,
      event: "claim",
      mediaId: idFor(media),
      state,
    });
  };
  const primaryVideo = () => [...document.querySelectorAll("video")].sort(compareMedia)[0];
  const syncKeepVisible = () => {
    const keep = Boolean(pagePip?.isOpen() || projectionStream);
    if (keep) document.documentElement.dataset.vcatchKeepVisible = "1";
    else delete document.documentElement.dataset.vcatchKeepVisible;
  };
  const pagePip = globalThis.vcatchCreatePagePipWindow?.({
    onBeforeMount: () => {
      closeProjection();
      syncKeepVisible();
    },
    onEnter: video => {
      syncKeepVisible();
      claimMedia(video, !video.paused);
      chrome.runtime.sendMessage({ channel: SESSION_CHANNEL, event: "pip-enter", mediaId: idFor(video) });
    },
    onLeave: video => {
      syncKeepVisible();
      chrome.runtime.sendMessage({ channel: SESSION_CHANNEL, event: "pip-leave", mediaId: idFor(video) });
    },
    onFocusTab: () => {
      chrome.runtime.sendMessage({ channel: "vcatch-page-media", action: "focus-tab" });
    },
  });
  const togglePip = async media => {
    if (pagePip?.isOpen()) {
      pagePip.close();
      return { ok: true, pip: false };
    }
    if (document.pictureInPictureElement) {
      await document.exitPictureInPicture();
      return { ok: true, pip: false };
    }
    const video = media instanceof HTMLVideoElement ? media : primaryVideo();
    if (!video) return { ok: false, error: "NotFoundError" };
    if (pagePip) {
      const result = await pagePip.open(video);
      if (result?.supported) return result;
    }
    // Fallback to native video PiP when Document PiP is unavailable (e.g. non-HTTPS http:// pages).
    video.disablePictureInPicture = false;
    video.removeAttribute("disablepictureinpicture");
    await video.requestPictureInPicture();
    return { ok: true, pip: true };
  };
  let fullscreenPromptHost;
  let fullscreenPromptTimer;
  const clearFullscreenPrompt = () => {
    globalThis.clearTimeout?.(fullscreenPromptTimer);
    fullscreenPromptTimer = undefined;
    fullscreenPromptHost?.remove();
    fullscreenPromptHost = undefined;
  };
  const requestVideoFullscreen = async video => {
    if (typeof video.requestFullscreen === "function") return await video.requestFullscreen();
    if (typeof video.webkitRequestFullscreen === "function") return video.webkitRequestFullscreen();
    if (typeof video.webkitEnterFullscreen === "function") return video.webkitEnterFullscreen();
    throw Object.assign(new Error("Fullscreen unsupported"), { name: "NotSupportedError" });
  };
  const showFullscreenPrompt = video => {
    clearFullscreenPrompt();
    if (typeof document.createElement !== "function" || !document.documentElement?.append) return;
    const rect = typeof video.getBoundingClientRect === "function" ? video.getBoundingClientRect() : null;
    const visible = Boolean(rect && rect.width >= 120 && rect.height >= 80
      && rect.bottom > 40 && rect.top < (window.innerHeight || 0) - 40
      && rect.right > 40 && rect.left < (window.innerWidth || 0) - 40);
    const posCss = visible
      ? `top:${Math.round(rect.top + rect.height / 2)}px;left:${Math.round(rect.left + rect.width / 2)}px;transform:translate(-50%,-50%);`
      : "top:16px;right:16px;";
    const host = document.createElement("div");
    host.style.cssText = `position:fixed;${posCss}z-index:2147483647;`;
    const shadow = host.attachShadow({ mode: "open" });
    shadow.innerHTML = `
      <style>
        .fs-wrap { display: inline-flex; align-items: stretch; border: 3px solid #000000; box-shadow: 4px 4px 0 #000000; background: #FFD93D; }
        button {
          margin: 0; border: 0; border-radius: 0; cursor: pointer;
          font: 900 13px/1.35 "Bahnschrift", "Microsoft YaHei UI", sans-serif;
          color: #000000; background: #FFD93D;
        }
        .fs-go { display: inline-flex; align-items: center; gap: 6px; padding: 11px 16px; }
        .fs-go:hover { background: #23E6A8; }
        .fs-close { padding: 0 11px; border-left: 3px solid #000000; background: #FFFFFF; font-size: 16px; }
        .fs-close:hover { background: #FF5252; }
        .fs-wrap:has(button:active) { transform: translate(3px, 3px); box-shadow: 0 0 0 #000000; }
      </style>
      <div class="fs-wrap">
        <button type="button" class="fs-go">点击进入全屏</button>
        <button type="button" class="fs-close" aria-label="关闭">×</button>
      </div>
    `;
    shadow.querySelector(".fs-go").onclick = () => {
      clearFullscreenPrompt();
      requestVideoFullscreen(video).catch(() => video.parentElement?.requestFullscreen?.().catch(() => {}));
    };
    shadow.querySelector(".fs-close").onclick = clearFullscreenPrompt;
    document.documentElement.append(host);
    fullscreenPromptHost = host;
    fullscreenPromptTimer = globalThis.setTimeout?.(clearFullscreenPrompt, 8000);
  };
  const toggleFullscreen = async media => {
    clearFullscreenPrompt();
    if (document.fullscreenElement) {
      await document.exitFullscreen();
      return { ok: true, fullscreen: false };
    }
    const video = media instanceof HTMLVideoElement ? media : primaryVideo() || media;
    if (!video) return { ok: false, error: "NotFoundError" };
    if (pagePip?.getVideo() === video) pagePip.close();
    if (typeof navigator !== "undefined" && navigator.userActivation && !navigator.userActivation.isActive) {
      chrome.runtime.sendMessage({ channel: "vcatch-page-media", action: "focus-tab" });
      showFullscreenPrompt(video);
      return { ok: false, needsGesture: true, error: "NotAllowedError" };
    }
    try {
      await requestVideoFullscreen(video);
      return { ok: true, fullscreen: true };
    } catch (error) {
      const target = video.parentElement;
      if (target && navigator.userActivation?.isActive && typeof target.requestFullscreen === "function") {
        try {
          await target.requestFullscreen();
          return { ok: true, fullscreen: true };
        } catch {}
      }
      chrome.runtime.sendMessage({ channel: "vcatch-page-media", action: "focus-tab" });
      showFullscreenPrompt(video);
      return { ok: false, needsGesture: true, error: error?.name || "Error" };
    }
  };
  document.addEventListener?.("fullscreenchange", () => {
    if (document.fullscreenElement) clearFullscreenPrompt();
  });
  const runSessionCommand = async message => {
    const media = mediaById.get(message.mediaId)?.deref();
    if (!media) return { count: 0 };
    if (message.action === "stop") {
      closeProjection();
      if (pagePip?.getVideo() === media) pagePip.close();
      pipPlayback.set(media, false);
      media.pause();
      if (document.pictureInPictureElement === media) await document.exitPictureInPicture();
    }
    if (message.action === "resume") {
      applyState(media, message.state);
      message.state.paused ? media.pause() : await media.play();
    }
    return mediaState(media);
  };

  let projectionPeer;
  let projectionStream;
  let projectionMediaId;
  const waitForIce = peer => peer.iceGatheringState === "complete"
    ? Promise.resolve()
    : new Promise(resolve => {
      let settled = false;
      let hostTimer;
      let capTimer;
      const finish = () => {
        if (settled) return;
        settled = true;
        globalThis.clearTimeout?.(hostTimer);
        globalThis.clearTimeout?.(capTimer);
        peer.removeEventListener("icegatheringstatechange", onState);
        peer.removeEventListener("icecandidate", onCandidate);
        resolve();
      };
      const onState = () => {
        if (peer.iceGatheringState === "complete") finish();
      };
      const onCandidate = event => {
        const cand = event?.candidate;
        if (!cand) {
          finish();
          return;
        }
        if (hostTimer === undefined && (cand.type === "host" || /\btyp host\b/.test(cand.candidate || ""))) {
          hostTimer = globalThis.setTimeout?.(finish, 80);
        }
      };
      peer.addEventListener("icegatheringstatechange", onState);
      peer.addEventListener("icecandidate", onCandidate);
      capTimer = globalThis.setTimeout?.(finish, 350);
    });
  const closeProjection = () => {
    projectionPeer?.close();
    projectionStream?.getTracks().forEach(track => track.stop());
    projectionPeer = undefined;
    projectionStream = undefined;
    projectionMediaId = undefined;
    syncKeepVisible();
  };
  const openProjection = async media => {
    closeProjection();
    projectionStream = media.captureStream();
    syncKeepVisible();
    projectionPeer = new RTCPeerConnection({ iceServers: [] });
    projectionMediaId = idFor(media);
    projectionPeer.addTrack(projectionStream.getVideoTracks()[0], projectionStream);
    await projectionPeer.setLocalDescription(await projectionPeer.createOffer());
    await waitForIce(projectionPeer);
    return {
      mediaId: projectionMediaId,
      source: media.currentSrc,
      description: {
        type: projectionPeer.localDescription.type,
        sdp: projectionPeer.localDescription.sdp,
      },
    };
  };
  const answerProjection = async ({ mediaId, description }) => {
    if (mediaId !== projectionMediaId || !projectionPeer) return;
    if (projectionPeer.signalingState !== "have-local-offer") return;
    await projectionPeer.setRemoteDescription(description).catch(() => {});
  };

  chrome.runtime.onMessage.addListener((message, _sender, respond) => {
    if (message?.channel === SESSION_CHANNEL) {
      if (message.event === "identify") {
        pageContext = message.context;
        activeSession = message.session;
        return;
      }
      if (message.event === "state") {
        activeSession = message.session;
        return;
      }
      runSessionCommand(message).then(respond);
      return true;
    }
    if (message?.channel !== "vcatch-page-media") return;
    if (message.action === "projection-stop") {
      closeProjection();
      respond({ ok: true });
      return;
    }
    if (message.action === "dplayer-pairs") {
      const pairs = [];
      document.querySelectorAll(".dplayer[data-config]").forEach(el => {
        try {
          const cfg = JSON.parse(el.getAttribute("data-config"));
          const h264 = cfg?.video?.url;
          const h265 = cfg?.video_h265?.url;
          if (h264 && h265) pairs.push({ h264, h265 });
        } catch {}
      });
      respond(pairs);
      return;
    }

    const { media, current } = currentMedia(localSessionMediaId());
    if (!current) {
      respond({ count: 0 });
      return;
    }

    if (message.action === "projection-offer") {
      openProjection(current).then(respond, () => {
        closeProjection();
        respond({ unsupported: true });
      });
      return true;
    }
    if (message.action === "projection-answer") {
      answerProjection(message.value).then(() => respond({ ok: true }));
      return true;
    }

    if (["state", "peek", "handoff", "resume"].includes(message.action)) {
      if (message.action === "resume") {
        current.loop = message.value.loop;
        current.muted = message.value.muted;
        current.volume = message.value.volume;
        current.playbackRate = message.value.speed;
        current.currentTime = message.value.currentTime;
        message.value.paused ? current.pause() : current.play()?.catch?.(() => {});
      }
      respond(mediaState(current, media.length));
      if (message.action === "handoff") current.pause();
      return;
    }

    if (message.action === "play") {
      claimMedia(current, true);
      current.play()?.catch?.(() => {});
    }
    if (message.action === "pause") current.pause();
    if (message.action === "speed") current.playbackRate = message.value;
    if (message.action === "loop") current.loop = message.value;
    if (message.action === "muted") current.muted = message.value;
    if (message.action === "volume") current.volume = message.value;
    if (message.action === "seek") current.currentTime = message.value;
    if (message.action === "pip") {
      togglePip(current).then(respond, error => respond({ ok: false, error: error?.name || "Error" }));
      return true;
    }
    if (message.action === "fullscreen") {
      toggleFullscreen(current).then(respond, error => respond({ ok: false, error: error?.name || "Error" }));
      return true;
    }
    if (message.action === "screenshot") {
      const canvas = document.createElement("canvas");
      canvas.width = current.videoWidth;
      canvas.height = current.videoHeight;
      canvas.getContext("2d").drawImage(current, 0, 0);
      const link = document.createElement("a");
      link.href = canvas.toDataURL("image/jpeg");
      link.download = `${location.hostname}-${Math.floor(current.currentTime)}.jpg`;
      link.click();
    }

    respond({ ok: true });
  });

  chrome.runtime.sendMessage({ channel: SESSION_CHANNEL, event: "identify" });
  const watchVideo = media => {
    if (watchedVideos.has(media)) return;
    watchedVideos.add(media);
    media.addEventListener("play", () => {
      if (media !== primaryVideo()) return;
      const hasGesture = Boolean(navigator.userActivation?.isActive);
      // Ignore unsolicited background-tab autoplay (e.g. background reload) and muted autoplay.
      if (!hasGesture && (document.hidden || media.muted || media.volume === 0)) return;
      claimMedia(media, true);
    });
  };
  document.querySelectorAll("video").forEach(watchVideo);
  new MutationObserver(records => records.forEach(record => record.addedNodes.forEach(node => {
    if (node instanceof HTMLVideoElement) watchVideo(node);
    else if (node instanceof Element) node.querySelectorAll("video").forEach(watchVideo);
  }))).observe(document, { childList: true, subtree: true });
  setInterval(() => {
    const pip = document.documentElement.dataset.vcatchPip === "1";
    if (pip === Boolean(pipElement)) return;
    if (pip) {
      pipElement = document.pictureInPictureElement || currentMedia(localSessionMediaId()).current;
      if (!pipElement) return;
      pipPlayback.set(pipElement, !pipElement.paused);
      chrome.runtime.sendMessage({
        channel: SESSION_CHANNEL,
        event: "pip-enter",
        mediaId: idFor(pipElement),
      });
      return;
    }
    const previous = pipElement;
    pipElement = undefined;
    if (pipPlayback.get(previous) && previous.paused) previous.play();
    chrome.runtime.sendMessage({
      channel: SESSION_CHANNEL,
      event: "pip-leave",
      mediaId: idFor(previous),
    });
  }, 100);
})();
