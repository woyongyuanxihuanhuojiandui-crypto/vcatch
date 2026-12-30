(() => {
  const SPEED_OPTIONS = [2, 1.5, 1.25, 1, 0.75, 0.5];

  const formatTime = value => {
    const seconds = Math.max(0, Math.floor(value || 0));
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor((seconds % 3600) / 60);
    const secs = seconds % 60;
    return hours > 0
      ? `${hours}:${String(minutes).padStart(2, "0")}:${String(secs).padStart(2, "0")}`
      : `${String(minutes).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  };

  const PIP_CSS = `
    * { box-sizing: border-box; user-select: none; }
    html, body {
      margin: 0; width: 100%; height: 100%; overflow: hidden;
      background: #000000; color: #FFFFFF;
      font-family: "Bahnschrift", "Segoe UI Black", "Microsoft YaHei UI", system-ui, sans-serif;
    }
    .pip-root { position: relative; width: 100%; height: 100%; background: #000000; overflow: hidden; }
    .pip-root > video {
      position: static !important; inset: auto !important;
      width: 100% !important; height: 100% !important;
      max-width: none !important; max-height: none !important;
      min-width: 0 !important; min-height: 0 !important;
      margin: 0 !important; padding: 0 !important;
      transform: none !important;
      object-fit: contain !important;
      display: block !important; visibility: visible !important; opacity: 1 !important;
      background: #000000 !important;
    }
    .pip-overlay {
      position: absolute; inset: auto 0 0 0; z-index: 20; display: flex; flex-direction: column;
      padding: 32px 0 0;
      background: linear-gradient(to top, rgba(18, 17, 24, .96) 0%, rgba(18, 17, 24, .68) 58%, transparent 100%);
      opacity: 0; transition: opacity .16s ease;
    }
    .pip-root:hover .pip-overlay,
    .pip-root.pip-active .pip-overlay { opacity: 1; }

    /* 波普新野兽派全宽粗进度条 */
    .pip-progress-wrap {
      position: relative; z-index: 2; width: 100%; height: 22px;
      display: flex; align-items: center;
      cursor: pointer; touch-action: none;
    }
    .pip-progress-track {
      position: relative; box-sizing: content-box; width: 100%; height: 6px;
      background: #121118;
      border-top: 2px solid #FFFFFF;
      border-bottom: 2px solid #FFFFFF;
      transition: height .12s ease;
    }
    .pip-progress-wrap:hover .pip-progress-track,
    .pip-progress-wrap.dragging .pip-progress-track { height: 10px; }
    .pip-progress-fill {
      position: absolute; inset: 0 auto 0 0; width: 0%;
      background: #23E6A8;
      border-right: 2px solid #000000;
      box-shadow: none;
    }
    .pip-progress-thumb {
      position: absolute; top: 50%; left: 0%; width: 14px; height: 18px;
      border-radius: 0; background: #FFD93D; border: 2.5px solid #000000;
      box-shadow: 2px 2px 0 #000000;
      transform: translate(-50%, -50%) scale(1); transition: transform .1s ease;
      pointer-events: none;
    }
    .pip-progress-wrap:hover .pip-progress-thumb,
    .pip-progress-wrap.dragging .pip-progress-thumb { transform: translate(-50%, -50%) scale(1.1); }
    .pip-progress-tip {
      position: absolute; bottom: 26px; left: 0; padding: 3px 7px; border-radius: 0;
      background: #000000; color: #FFD93D;
      border: 2px solid #FFD93D;
      box-shadow: 2px 2px 0 #000000;
      font-family: "Cascadia Mono", "Consolas", monospace;
      font-size: 11px; font-weight: 800; line-height: 1.25;
      font-variant-numeric: tabular-nums;
      transform: translateX(-50%); pointer-events: none; opacity: 0; transition: opacity .1s ease;
      white-space: nowrap;
    }
    .pip-progress-wrap:hover .pip-progress-tip,
    .pip-progress-wrap.dragging .pip-progress-tip { opacity: 1; }

    .pip-bar {
      display: flex; align-items: center; gap: 8px; height: 46px; padding: 0 12px;
      background: rgba(18, 17, 24, 0.94);
      border-top: 2.5px solid #FFD93D;
    }
    .pip-btn {
      position: relative; display: inline-grid; place-items: center;
      min-width: 32px; height: 32px; padding: 0 6px;
      border: 2px solid #FFFFFF; border-radius: 0;
      background: #282536; color: #FFFFFF;
      box-shadow: 2px 2px 0 #FFD93D;
      font-family: "Bahnschrift", "Segoe UI Black", "Microsoft YaHei UI", sans-serif;
      font-size: 12px; font-weight: 900; line-height: 1.35; cursor: pointer;
      flex-shrink: 0;
      transition: transform .06s ease, box-shadow .06s ease, background-color .1s ease, color .1s ease;
    }
    .pip-btn:hover { background: #FFD93D; color: #000000; }
    .pip-btn:active { transform: translate(2px, 2px); box-shadow: none; }
    .pip-btn:focus-visible { outline: 2px solid #23E6A8; outline-offset: 2px; }
    .pip-btn.active {
      background: #FFD93D; color: #000000; border-color: #FFFFFF;
      box-shadow: 2px 2px 0 #23E6A8;
    }
    .pip-btn.active:hover { background: #FFE566; color: #000000; }
    .pip-btn.active:active { transform: translate(2px, 2px); box-shadow: none; }
    .pip-btn svg { width: 16px; height: 16px; display: block; }

    #pip-play {
      background: #23E6A8; color: #000000; border-color: #FFFFFF;
      box-shadow: 2px 2px 0 #FFD93D;
    }
    #pip-play:hover { background: #4CF0BC; color: #000000; }
    #pip-play.playing {
      background: #FFD93D; color: #000000; border-color: #FFFFFF;
      box-shadow: 2px 2px 0 #23E6A8;
    }
    #pip-play.playing:hover { background: #FFE566; color: #000000; }
    #pip-play:active,
    #pip-play.playing:active { transform: translate(2px, 2px); box-shadow: none; }
    #pip-play .pause-glyph, #pip-play.playing .play-glyph { display: none; }
    #pip-play.playing .pause-glyph { display: block; }

    #pip-speed {
      padding: 0 7px;
      font-family: "Cascadia Mono", "Consolas", "Microsoft YaHei UI", monospace;
      font-size: 11.5px; white-space: nowrap;
    }

    .pip-time {
      margin-right: auto; min-width: 0; overflow: hidden; text-overflow: ellipsis;
      padding: 4px 6px;
      background: #FFFFFF; color: #000000;
      border: 2px solid #FFFFFF;
      box-shadow: 2px 2px 0 #23E6A8;
      font-family: "Cascadia Mono", "Consolas", monospace;
      font-size: 11px; font-weight: 900; line-height: 1;
      font-variant-numeric: tabular-nums; white-space: nowrap;
    }

    .pip-popover-wrap { position: relative; display: flex; align-items: center; flex-shrink: 0; }
    .pip-popover {
      position: absolute; bottom: 40px; left: 50%; transform: translateX(-50%);
      padding: 6px; border-radius: 0;
      background: #1D1B27;
      border: 2.5px solid #FFFFFF;
      box-shadow: 4px 4px 0 #FFD93D;
      display: none; z-index: 10;
    }
    .pip-popover-wrap::after {
      content: ""; position: absolute; left: 0; right: 0; bottom: 30px; height: 14px;
    }
    .pip-popover-wrap:hover .pip-popover,
    .pip-popover-wrap.open .pip-popover { display: flex; }

    .pip-speed-menu { flex-direction: column; min-width: 66px; gap: 3px; }
    .pip-speed-item {
      width: 100%; padding: 5px 8px; border: 2px solid transparent; border-radius: 0;
      background: transparent; color: #FFFFFF;
      font-family: "Cascadia Mono", "Consolas", monospace;
      font-size: 12px; font-weight: 800; line-height: 1.1; cursor: pointer;
      text-align: center;
      transition: background-color .08s ease, color .08s ease, border-color .08s ease;
    }
    .pip-speed-item:hover { background: #282536; color: #FFD93D; border-color: #FFFFFF; }
    .pip-speed-item.active {
      background: #FFD93D; color: #000000; border-color: #000000; font-weight: 900;
    }
    .pip-speed-item.active:hover { background: #FFE566; color: #000000; border-color: #000000; }

    .pip-volume-box {
      flex-direction: column; align-items: center; gap: 8px; min-width: 48px; padding: 8px 6px;
    }
    .pip-volume-value {
      padding: 2px 4px;
      background: #000000; color: #FFD93D;
      border: 1.5px solid #FFD93D;
      font-family: "Cascadia Mono", "Consolas", monospace;
      font-size: 11px; font-weight: 900; line-height: 1;
      font-variant-numeric: tabular-nums;
    }
    .pip-volume-slider-wrap {
      position: relative; width: 26px; height: 84px;
    }
    #pip-volume-range {
      position: absolute; top: 50%; left: 50%;
      width: 80px; height: 10px; margin: 0;
      transform: translate(-50%, -50%) rotate(-90deg);
      -webkit-appearance: none; appearance: none;
      border: 2px solid #FFFFFF; border-radius: 0; cursor: pointer; outline: none;
      background: linear-gradient(to right, #23E6A8 0 var(--vol, 100%), #121118 var(--vol, 100%) 100%);
    }
    #pip-volume-range::-webkit-slider-runnable-track { height: 6px; background: transparent; }
    #pip-volume-range::-webkit-slider-thumb {
      width: 14px; height: 16px; margin-top: -5px;
      -webkit-appearance: none; appearance: none; border-radius: 0;
      background: #FFD93D; border: 2px solid #000000;
      box-shadow: -2px 2px 0 #000000;
    }

    #pip-mute .muted-glyph, #pip-mute.muted .sound-glyph { display: none; }
    #pip-mute.muted {
      background: #FF5252; color: #000000; border-color: #FFFFFF;
      box-shadow: 2px 2px 0 #FFD93D;
    }
    #pip-mute.muted:hover { background: #FF6E6E; color: #000000; }
    #pip-mute.muted:active { transform: translate(2px, 2px); box-shadow: none; }
    #pip-mute.muted .muted-glyph { display: block; color: #000000; }

    @media (prefers-reduced-motion: reduce) {
      .pip-overlay,
      .pip-progress-track,
      .pip-progress-thumb,
      .pip-progress-tip,
      .pip-btn,
      .pip-speed-item {
        transition: none !important;
      }
      .pip-btn:active,
      .pip-btn.active:active,
      #pip-play:active,
      #pip-play.playing:active,
      #pip-mute.muted:active {
        transform: none;
      }
      .pip-progress-wrap:hover .pip-progress-thumb,
      .pip-progress-wrap.dragging .pip-progress-thumb {
        transform: translate(-50%, -50%);
      }
    }
  `;

  const computeWindowSize = video => {
    const vw = video.videoWidth || video.clientWidth || 16;
    const vh = video.videoHeight || video.clientHeight || 9;
    if (vh > vw) {
      const width = 300;
      const height = Math.max(360, Math.min(560, Math.round(width * vh / vw)));
      return { width, height };
    }
    const width = 480;
    const height = Math.max(240, Math.min(400, Math.round(width * vh / vw)));
    return { width, height };
  };

  globalThis.vcatchCreatePagePipWindow = ({ onBeforeMount, onEnter, onLeave, onFocusTab }) => {
    let pipWin;
    let activeVideo;
    let placeholder;
    let savedParent;
    let savedNext;
    let savedCssText = "";
    let cleanupVideoListeners;
    let promptHost;
    let promptTimer;

    const clearPrompt = () => {
      clearTimeout(promptTimer);
      promptTimer = undefined;
      promptHost?.remove();
      promptHost = undefined;
    };

    const isOpen = () => Boolean(pipWin && !pipWin.closed);
    const getVideo = () => (isOpen() ? activeVideo : undefined);

    const placeVideoBack = (video, slot, parent, next, cssText) => {
      video.style.cssText = cssText;
      if (slot?.isConnected) {
        slot.replaceWith(video);
      } else if (parent?.isConnected) {
        parent.insertBefore(video, next && next.parentNode === parent ? next : null);
      } else {
        return false;
      }
      return true;
    };

    const restoreVideo = () => {
      const video = activeVideo;
      const slot = placeholder;
      const parent = savedParent;
      const next = savedNext;
      const cssText = savedCssText;
      const unbind = cleanupVideoListeners;
      const wasPlaying = Boolean(video && !video.paused);

      pipWin = undefined;
      activeVideo = undefined;
      placeholder = undefined;
      savedParent = undefined;
      savedNext = undefined;
      savedCssText = "";
      cleanupVideoListeners = undefined;
      unbind?.();

      if (!video) return;
      if (!placeVideoBack(video, slot, parent, next, cssText)) {
        video.pause();
      }
      if (wasPlaying && video.isConnected) {
        const resume = () => {
          if (video.isConnected && video.paused) video.play().catch(() => {});
        };
        resume();
        queueMicrotask(resume);
      }
      onLeave?.(video);
    };

    const close = () => {
      clearPrompt();
      const target = pipWin;
      if (target && !target.closed) {
        target.close();
      } else if (activeVideo) {
        restoreVideo();
      }
    };

    const mountIntoWindow = (win, video) => {
      const doc = win.document;
      doc.title = document.title || "vcatch 画中画";
      const style = doc.createElement("style");
      style.textContent = PIP_CSS;
      doc.head.append(style);

      const root = doc.createElement("div");
      root.className = "pip-root";
      root.innerHTML = `
        <div class="pip-overlay">
          <div class="pip-progress-wrap">
            <div class="pip-progress-tip">00:00</div>
            <div class="pip-progress-track">
              <div class="pip-progress-fill"></div>
              <div class="pip-progress-thumb"></div>
            </div>
          </div>
          <div class="pip-bar">
            <button id="pip-play" class="pip-btn" title="播放" aria-label="播放">
              <svg class="play-glyph" fill="currentColor" viewBox="0 0 24 24"><path d="m8 5 11 7-11 7V5Z"/></svg>
              <svg class="pause-glyph" fill="currentColor" viewBox="0 0 24 24"><path d="M7 5h4v14H7V5Zm6 0h4v14h-4V5Z"/></svg>
            </button>
            <span class="pip-time">00:00 / 00:00</span>
            <div class="pip-popover-wrap" id="pip-speed-wrap">
              <button id="pip-speed" class="pip-btn" title="倍速播放">倍速</button>
              <div class="pip-popover pip-speed-menu">
                ${SPEED_OPTIONS.map(s => `<button class="pip-speed-item" data-speed="${s}">${s}x</button>`).join("")}
              </div>
            </div>
            <div class="pip-popover-wrap" id="pip-volume-wrap">
              <button id="pip-mute" class="pip-btn" title="静音" aria-label="静音">
                <svg class="sound-glyph" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" viewBox="0 0 24 24"><path d="M5 9v6h4l5 4V5L9 9H5Z"/><path d="M17 9.5a4 4 0 0 1 0 5M19.5 7a7.5 7.5 0 0 1 0 10"/></svg>
                <svg class="muted-glyph" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" viewBox="0 0 24 24"><path d="M5 9v6h4l5 4V5L9 9H5Z"/><path d="m21 9-6 6M15 9l6 6"/></svg>
              </button>
              <div class="pip-popover pip-volume-box">
                <span class="pip-volume-value">100</span>
                <div class="pip-volume-slider-wrap">
                  <input id="pip-volume-range" type="range" min="0" max="1" step="0.01" value="1" aria-label="音量">
                </div>
              </div>
            </div>
            <button id="pip-focus-tab" class="pip-btn" title="回到原标签页" aria-label="回到原标签页">
              <svg fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" viewBox="0 0 24 24"><path d="M14 3h7v7"/><path d="M10 14 21 3"/><path d="M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5"/></svg>
            </button>
          </div>
        </div>
      `;

      const wasPlaying = !video.paused;
      savedParent = video.parentNode;
      savedNext = video.nextSibling;
      savedCssText = video.style.cssText;
      placeholder = document.createComment("vcatch-pip-slot");
      if (savedParent) savedParent.insertBefore(placeholder, video);

      // Attach root to pipWin.document first so video moves directly into a connected DOM tree.
      doc.body.append(root);
      root.prepend(video);
      void video.offsetHeight;
      if (wasPlaying) {
        const resume = () => {
          if (pipWin === win && !win.closed && video.paused) video.play().catch(() => {});
        };
        if (win.requestAnimationFrame) win.requestAnimationFrame(resume);
        else resume();
      }

      const els = {
        root,
        progressWrap: root.querySelector(".pip-progress-wrap"),
        progressFill: root.querySelector(".pip-progress-fill"),
        progressThumb: root.querySelector(".pip-progress-thumb"),
        progressTip: root.querySelector(".pip-progress-tip"),
        play: root.querySelector("#pip-play"),
        time: root.querySelector(".pip-time"),
        speedWrap: root.querySelector("#pip-speed-wrap"),
        speedBtn: root.querySelector("#pip-speed"),
        speedItems: [...root.querySelectorAll(".pip-speed-item")],
        mute: root.querySelector("#pip-mute"),
        volumeRange: root.querySelector("#pip-volume-range"),
        volumeValue: root.querySelector(".pip-volume-value"),
        focusTab: root.querySelector("#pip-focus-tab"),
      };

      let lastNonZeroVolume = video.volume > 0 ? video.volume : 1;
      let dragging = false;
      let pendingSeek = 0;

      const renderProgress = (currentTime, duration) => {
        const total = Number.isFinite(duration) && duration > 0 ? duration : 0;
        const ratio = total > 0 ? Math.min(1, Math.max(0, currentTime / total)) : 0;
        const pct = `${ratio * 100}%`;
        els.progressFill.style.width = pct;
        els.progressThumb.style.left = pct;
        els.time.textContent = `${formatTime(currentTime)} / ${formatTime(total)}`;
      };

      const renderVolume = () => {
        if (video.volume > 0) lastNonZeroVolume = video.volume;
        const muted = video.muted || video.volume === 0;
        const effective = muted ? 0 : video.volume;
        const pct = Math.round(effective * 100);
        els.mute.classList.toggle("muted", muted);
        els.mute.title = muted ? "取消静音" : "静音";
        els.volumeRange.value = String(effective);
        els.volumeRange.style.setProperty("--vol", `${pct}%`);
        els.volumeValue.textContent = String(pct);
      };

      const renderSpeed = () => {
        const speed = Number(video.playbackRate || 1);
        els.speedBtn.textContent = speed === 1 ? "倍速" : `${speed}x`;
        els.speedBtn.classList.toggle("active", speed !== 1);
        els.speedItems.forEach(item => item.classList.toggle("active", Number(item.dataset.speed) === speed));
      };

      const renderPlay = () => {
        els.play.classList.toggle("playing", !video.paused);
        els.play.title = video.paused ? "播放" : "暂停";
      };

      const renderAll = () => {
        renderPlay();
        renderVolume();
        renderSpeed();
        if (!dragging) renderProgress(video.currentTime, video.duration);
      };

      const seekFromPointer = clientX => {
        const rect = els.progressWrap.getBoundingClientRect();
        const ratio = rect.width > 0 ? Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)) : 0;
        const total = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0;
        return { ratio, time: ratio * total };
      };

      const togglePlay = () => (video.paused ? video.play().catch(() => {}) : video.pause());
      video.addEventListener("click", togglePlay);
      els.play.onclick = togglePlay;

      els.progressWrap.addEventListener("pointermove", event => {
        const { ratio, time } = seekFromPointer(event.clientX);
        els.progressTip.style.left = `${ratio * 100}%`;
        els.progressTip.textContent = formatTime(time);
        if (dragging) {
          pendingSeek = time;
          renderProgress(time, video.duration);
        }
      });
      els.progressWrap.addEventListener("pointerdown", event => {
        if (event.button !== 0 || !Number.isFinite(video.duration) || video.duration <= 0) return;
        dragging = true;
        els.root.classList.add("pip-active");
        els.progressWrap.classList.add("dragging");
        const { time } = seekFromPointer(event.clientX);
        pendingSeek = time;
        renderProgress(time, video.duration);
      });
      doc.addEventListener("pointermove", event => {
        if (!dragging) return;
        const { ratio, time } = seekFromPointer(event.clientX);
        pendingSeek = time;
        els.progressTip.style.left = `${ratio * 100}%`;
        els.progressTip.textContent = formatTime(time);
        renderProgress(time, video.duration);
      });
      const finishSeek = () => {
        if (!dragging) return;
        dragging = false;
        els.root.classList.remove("pip-active");
        els.progressWrap.classList.remove("dragging");
        video.currentTime = pendingSeek;
        renderProgress(video.currentTime, video.duration);
      };
      doc.addEventListener("pointerup", finishSeek);
      doc.addEventListener("pointercancel", finishSeek);

      els.mute.onclick = () => {
        const currentlyMuted = video.muted || video.volume === 0;
        if (currentlyMuted) {
          if (video.volume === 0) video.volume = lastNonZeroVolume || 1;
          video.muted = false;
        } else {
          video.muted = true;
        }
        renderVolume();
      };
      els.volumeRange.oninput = event => {
        const vol = Number(event.currentTarget.value);
        if (vol > 0) {
          lastNonZeroVolume = vol;
          video.muted = false;
        } else {
          video.muted = true;
        }
        video.volume = vol;
        renderVolume();
      };

      els.speedBtn.onclick = event => {
        event.stopPropagation();
        els.speedWrap.classList.toggle("open");
      };
      els.speedItems.forEach(item => {
        item.onclick = () => {
          els.speedWrap.classList.remove("open");
          video.playbackRate = Number(item.dataset.speed);
          renderSpeed();
        };
      });
      doc.addEventListener("click", () => els.speedWrap.classList.remove("open"));
      els.focusTab.onclick = () => onFocusTab?.();

      const onTime = () => !dragging && renderProgress(video.currentTime, video.duration);
      const events = [
        ["play", renderPlay],
        ["pause", renderPlay],
        ["timeupdate", onTime],
        ["loadedmetadata", renderAll],
        ["durationchange", onTime],
        ["volumechange", renderVolume],
        ["ratechange", renderSpeed],
      ];
      events.forEach(([ev, fn]) => video.addEventListener(ev, fn));
      cleanupVideoListeners = () => {
        video.removeEventListener("click", togglePlay);
        events.forEach(([ev, fn]) => video.removeEventListener(ev, fn));
      };

      renderAll();
      win.addEventListener("pagehide", () => {
        if (pipWin === win) restoreVideo();
      }, { once: true });
    };

    const showGesturePrompt = video => {
      clearPrompt();
      const host = document.createElement("div");
      host.style.cssText = "position:fixed;top:16px;right:16px;z-index:2147483647;";
      const shadow = host.attachShadow({ mode: "open" });
      shadow.innerHTML = `
        <style>
          button {
            display: inline-flex; align-items: center; gap: 6px;
            padding: 11px 18px;
            border: 3px solid #000000; border-radius: 0;
            background: #FFD93D; color: #000000;
            font: 900 13px/1.35 "Bahnschrift", "Microsoft YaHei UI", sans-serif;
            letter-spacing: 0.3px;
            box-shadow: 4px 4px 0 #000000; cursor: pointer;
            transition: transform .06s ease, box-shadow .06s ease, background-color .1s ease;
          }
          button:hover { background: #23E6A8; color: #000000; }
          button:active { transform: translate(3px, 3px); box-shadow: 0 0 0 #000000; }
          button:focus-visible { outline: 3px solid #23E6A8; outline-offset: 2px; }
          @media (prefers-reduced-motion: reduce) {
            button { transition: none; }
            button:active { transform: none; }
          }
        </style>
        <button type="button">点击开启画中画</button>
      `;
      shadow.querySelector("button").onclick = () => {
        clearPrompt();
        open(video, { allowPrompt: false }).catch(() => {});
      };
      document.documentElement.append(host);
      promptHost = host;
      promptTimer = setTimeout(clearPrompt, 6000);
    };

    // Must be called synchronously inside a user-gesture turn (e.g. direct click or onMessage).
    const open = async (video, { allowPrompt = true } = {}) => {
      clearPrompt();
      if (!window.documentPictureInPicture?.requestWindow) {
        return { supported: false };
      }
      if (isOpen()) {
        close();
        return { supported: true, ok: true, pip: false };
      }
      const size = computeWindowSize(video);
      try {
        const win = await window.documentPictureInPicture.requestWindow(size);
        pipWin = win;
        activeVideo = video;
        onBeforeMount?.(video);
        mountIntoWindow(win, video);
        onEnter?.(video);
        return { supported: true, ok: true, pip: true };
      } catch (error) {
        if (allowPrompt && error?.name === "NotAllowedError") {
          showGesturePrompt(video);
          return { supported: true, ok: false, needsGesture: true, error: error.name };
        }
        return { supported: true, ok: false, error: error?.name || "Error" };
      }
    };

    return { isOpen, getVideo, open, close };
  };
})();
