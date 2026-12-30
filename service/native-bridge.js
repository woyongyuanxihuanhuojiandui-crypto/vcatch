export const NATIVE_HOST_NAME = "com.vcatch.ytdlp";

export const createNativeBridge = ({
  hostName = NATIVE_HOST_NAME,
  connectNative = name => globalThis.chrome.runtime.connectNative(name),
  getLastError = () => globalThis.chrome?.runtime?.lastError?.message,
  onEvent = () => {},
  requestTimeoutMs = 30000,
} = {}) => {
  let port = null;
  let seq = 0;
  let bridgeState = "connecting";
  let lastError = null;
  let meta = { version: null, engine: null, max_concurrent: 10 };
  const pending = new Map();

  const emit = event => {
    try {
      onEvent(event);
    } catch {}
  };

  const emitBridgeState = () => emit({
    type: "event",
    event: "bridge_state",
    bridgeState,
    error: lastError,
    ...meta,
  });

  const rejectAll = message => {
    for (const entry of pending.values()) {
      clearTimeout(entry.timer);
      entry.reject(new Error(message));
    }
    pending.clear();
  };

  const handleMessage = msg => {
    if (!msg || typeof msg !== "object") return;
    if (msg.reqId && pending.has(msg.reqId)) {
      const entry = pending.get(msg.reqId);
      pending.delete(msg.reqId);
      clearTimeout(entry.timer);
      if (bridgeState !== "ready") {
        bridgeState = "ready";
        lastError = null;
        emitBridgeState();
      }
      if (msg.engine || msg.version || msg.max_concurrent != null) {
        meta = {
          version: msg.version ?? meta.version,
          engine: msg.engine ?? meta.engine,
          max_concurrent: msg.max_concurrent ?? meta.max_concurrent,
        };
      }
      entry.resolve(msg);
      return;
    }
    if (msg.type === "event" || msg.event) {
      if (msg.event === "settings_update" && msg.settings?.max_concurrent != null) {
        meta = { ...meta, max_concurrent: msg.settings.max_concurrent };
      }
      emit(msg);
    }
  };

  const handleDisconnect = () => {
    const errText = getLastError() || "未检测到 vcatch 桥接组件，请先运行安装程序。";
    port = null;
    bridgeState = "missing";
    lastError = errText;
    emitBridgeState();
    rejectAll(errText);
  };

  const ensureConnected = () => {
    if (port) return port;
    bridgeState = "connecting";
    lastError = null;
    try {
      port = connectNative(hostName);
    } catch (error) {
      port = null;
      bridgeState = "missing";
      lastError = error?.message || "无法连接原生桥接组件";
      emitBridgeState();
      throw new Error(lastError);
    }
    port.onMessage.addListener(handleMessage);
    port.onDisconnect.addListener(handleDisconnect);
    return port;
  };

  const request = (action, payload = {}) => new Promise((resolve, reject) => {
    let activePort;
    try {
      activePort = ensureConnected();
    } catch (error) {
      reject(error);
      return;
    }
    const reqId = `req-${++seq}-${Date.now()}`;
    const timer = setTimeout(() => {
      pending.delete(reqId);
      reject(new Error(`桥接请求超时: ${action}`));
    }, requestTimeoutMs);
    pending.set(reqId, { resolve, reject, timer });
    try {
      activePort.postMessage({ ...payload, action, reqId });
    } catch (error) {
      clearTimeout(timer);
      pending.delete(reqId);
      reject(error);
    }
  });

  const disconnect = () => {
    if (!port) return;
    const old = port;
    port = null;
    try {
      old.disconnect();
    } catch {}
    rejectAll("桥接连接已重置");
  };

  const reconnect = async () => {
    disconnect();
    bridgeState = "connecting";
    lastError = null;
    emitBridgeState();
    try {
      const res = await request("ping");
      bridgeState = res?.ok === false ? "missing" : "ready";
      if (res?.ok !== false) {
        meta = {
          version: res.version ?? meta.version,
          engine: res.engine ?? meta.engine,
          max_concurrent: res.max_concurrent ?? meta.max_concurrent,
        };
      } else {
        lastError = res.message || "桥接自检失败";
      }
      emitBridgeState();
      return res;
    } catch (error) {
      bridgeState = "missing";
      lastError = error?.message || "未检测到 vcatch 桥接组件";
      emitBridgeState();
      return { ok: false, state: "missing", message: lastError };
    }
  };

  return {
    request,
    reconnect,
    disconnect,
    isConnected: () => Boolean(port),
    getStatus: () => ({ bridgeState, lastError, ...meta }),
  };
};
