(() => {
  if (globalThis.__vcatchMediaMain) return;
  globalThis.__vcatchMediaMain = true;

  const hiddenGet = Object.getOwnPropertyDescriptor(Document.prototype, "hidden")?.get;
  const pipGet = Object.getOwnPropertyDescriptor(Document.prototype, "pictureInPictureElement")?.get;
  const keepVisible = () => document.documentElement?.dataset.vcatchKeepVisible === "1"
    || Boolean(window.documentPictureInPicture?.window && !window.documentPictureInPicture.window.closed);

  // Keep page players from stripping video SourceBuffers (e.g. Bilibili removeVideoBuffer) while watched in Document PiP or sidebar projection.
  const overrideDocGetter = (prop, activeValue) => {
    const desc = Object.getOwnPropertyDescriptor(Document.prototype, prop);
    if (!desc?.configurable || !desc.get) return;
    Object.defineProperty(Document.prototype, prop, {
      configurable: true,
      get() { return this === document && keepVisible() ? activeValue : desc.get.call(this); },
    });
  };
  overrideDocGetter("hidden", false);
  overrideDocGetter("visibilityState", "visible");
  overrideDocGetter("webkitHidden", false);
  overrideDocGetter("webkitVisibilityState", "visible");

  let forwarding = false;
  const blockHidden = event => {
    if (!forwarding && keepVisible()) event.stopImmediatePropagation();
  };
  document.addEventListener("visibilitychange", blockHidden, true);
  document.addEventListener("webkitvisibilitychange", blockHidden, true);

  let pip = false;
  let wasKeeping = false;
  setInterval(() => {
    const root = document.documentElement;
    if (!root) return;
    const current = Boolean(pipGet ? pipGet.call(document) : document.pictureInPictureElement);
    if (current !== pip) {
      pip = current;
      root.dataset.vcatchPip = pip ? "1" : "0";
    }
    const keeping = keepVisible();
    if (keeping !== wasKeeping) {
      wasKeeping = keeping;
      if (hiddenGet?.call(document)) {
        forwarding = true;
        try {
          document.dispatchEvent(new Event("visibilitychange"));
        } finally {
          forwarding = false;
        }
      }
    }
  }, 100);
})();
