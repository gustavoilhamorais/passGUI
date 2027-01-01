// passGUI: the extension's background. It is the only part that talks to passGUI, through the
// native messaging host `io.github.passgui` (passgui-native-host), which relays to the running
// passGUI app and starts it if needed.
//
// - Passkey requests arrive from content/bridge.js on a "webauthn" port. The page's origin is
//   taken from the browser's sender information, never from the page, and clientDataJSON is
//   built here from it. passGUI checks both again before it asks you.
// - Logins are listed and filled only for the popup (an extension page, never a web page), and
//   only for the active tab's site; passGUI refuses any entry that isn't for that site.

const api = globalThis.browser ?? globalThis.chrome;
const HOST = "io.github.passgui";
// The native host stays connected this long after the last answer.
const IDLE_MS = 60000;

let port = null;
let nextId = 1;
let idleTimer = null;
const pending = new Map();

function connect() {
  if (port) return port;
  const p = api.runtime.connectNative(HOST);
  p.onMessage.addListener((msg) => {
    const resolve = pending.get(msg?.id);
    if (!resolve) return;
    pending.delete(msg.id);
    resolve(msg);
    scheduleIdle();
  });
  p.onDisconnect.addListener((disconnected) => {
    const why = api.runtime.lastError?.message || disconnected?.error?.message || "";
    if (port === p) port = null;
    // Chromium: "Specified native messaging host not found." / "Access to the specified native
    // messaging host is forbidden."; Firefox: "No such native application io.github.passgui".
    const missing = /not found|forbidden|no such native application/i.test(why);
    for (const [id, resolve] of pending) {
      resolve({
        id,
        ok: false,
        error: missing ? "host_missing" : "unavailable",
        message: why || "passGUI closed the connection.",
      });
    }
    pending.clear();
  });
  port = p;
  try {
    const manifest = api.runtime.getManifest?.() || {};
    const browserKind = manifest.browser_specific_settings?.gecko ? "firefox" : "chromium";
    const id = nextId++;
    p.postMessage({
      id,
      type: "hello",
      version: manifest.version || null,
      browser: browserKind,
    });
  } catch {
    // Older or restricted environments: ignore handshake errors.
  }
  return p;
}

function scheduleIdle() {
  clearTimeout(idleTimer);
  idleTimer = setTimeout(() => {
    if (pending.size === 0 && port) {
      port.disconnect();
      port = null;
    }
  }, IDLE_MS);
}

/** Sends one request to passGUI. Returns its id and a promise of the answer. */
function call(type, fields = {}) {
  const id = nextId++;
  clearTimeout(idleTimer);
  const done = new Promise((resolve) => {
    pending.set(id, resolve);
    try {
      connect().postMessage({ id, type, ...fields });
    } catch (e) {
      pending.delete(id);
      resolve({ id, ok: false, error: "unavailable", message: String(e) });
    }
  });
  return { id, done };
}

function b64urlText(text) {
  const bytes = new TextEncoder().encode(text);
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function senderOrigin(sender) {
  if (sender.origin && sender.origin !== "null") return sender.origin;
  try {
    return new URL(sender.url).origin;
  } catch {
    return "null";
  }
}

async function passkeysEnabled() {
  const { passkeys } = await api.storage.local.get("passkeys");
  return passkeys !== false;
}

// --- Passkeys -------------------------------------------------------------------------------

api.runtime.onConnect.addListener((p) => {
  const sender = p.sender;
  if (p.name !== "webauthn" || sender?.id !== api.runtime.id || !sender.tab || sender.frameId !== 0) {
    p.disconnect();
    return;
  }
  const origin = senderOrigin(sender);
  let active = null;
  let started = false;
  let closed = false;

  p.onMessage.addListener(async (msg) => {
    if (msg?.ping) return;
    if (msg?.cancel) {
      if (active !== null) call("cancel", { target: active });
      return;
    }
    if (started || (msg?.op !== "create" && msg?.op !== "get")) return;
    started = true;
    if (!(await passkeysEnabled())) {
      p.postMessage({ error: "disabled" });
      return;
    }
    const options = msg.options || {};
    // https://www.w3.org/TR/webauthn-3/#clientdatajson-serialization: type, challenge, origin,
    // crossOrigin, in that order. Only top frames are served, so crossOrigin is false.
    const clientDataJSON = b64urlText(
      JSON.stringify({
        type: msg.op === "create" ? "webauthn.create" : "webauthn.get",
        challenge: String(options.challenge || ""),
        origin,
        crossOrigin: false,
      }),
    );
    const request = call(msg.op === "create" ? "webauthn_create" : "webauthn_get", {
      origin,
      clientDataJSON,
      options,
    });
    active = request.id;
    const answer = await request.done;
    active = null;
    if (closed) return;
    const { id: _id, ...result } = answer;
    p.postMessage(result.ok ? { ...result, clientDataJSON } : result);
  });

  p.onDisconnect.addListener(() => {
    closed = true;
    // The tab closed or navigated away: passGUI drops the prompt.
    if (active !== null) call("cancel", { target: active });
  });
});

// --- The popup ------------------------------------------------------------------------------

function fromPopup(sender) {
  return (
    sender.id === api.runtime.id &&
    !sender.tab &&
    typeof sender.url === "string" &&
    sender.url.startsWith(api.runtime.getURL("popup/"))
  );
}

async function tabUrl(tabId) {
  const tab = await api.tabs.get(tabId);
  if (!tab?.url) throw new Error("passGUI can't see this tab's address.");
  return tab.url;
}

// The pages content/bridge.js runs on, as the manifests' content_scripts match them.
function fillable(url) {
  const u = new URL(url);
  if (u.protocol === "https:") return true;
  return u.protocol === "http:" && (u.hostname === "localhost" || u.hostname.endsWith(".localhost"));
}

// Sends `message` to the tab's bridge.js. A tab opened before the extension was installed,
// updated or reloaded has none yet: it is added then, which the popup's activeTab grant allows.
async function toBridge(tabId, message) {
  try {
    return await api.tabs.sendMessage(tabId, message, { frameId: 0 });
  } catch {
    await api.scripting.executeScript({
      target: { tabId, frameIds: [0] },
      files: ["content/bridge.js"],
    });
    return api.tabs.sendMessage(tabId, message, { frameId: 0 });
  }
}

async function popupRequest(msg) {
  switch (msg.op) {
    case "status":
      return call("status").done;
    case "show":
      return call("show").done;
    case "logins":
      return call("list_logins", { url: await tabUrl(msg.tabId) }).done;
    case "fill": {
      const url = await tabUrl(msg.tabId);
      if (!fillable(url)) {
        return { ok: false, error: "not_supported", message: "passGUI fills logins on https pages." };
      }
      const answer = await call("fill", { url, path: msg.path }).done;
      if (!answer.ok) return answer;
      const result = await toBridge(msg.tabId, {
        kind: "fill",
        origin: new URL(url).origin,
        username: answer.username,
        password: answer.password,
        totp: answer.totp,
      });
      return { ok: true, filled: result?.filled || [], moved: !!result?.moved };
    }
    case "copy": {
      // Only the field asked for goes back to the popup, which copies it.
      const answer = await call("fill", { url: await tabUrl(msg.tabId), path: msg.path }).done;
      if (!answer.ok) return answer;
      const value = { username: answer.username, password: answer.password, totp: answer.totp }[msg.field];
      return { ok: true, value: value ?? null, totpRemaining: answer.totpRemaining };
    }
    case "get-settings":
      return { ok: true, passkeys: await passkeysEnabled() };
    case "set-settings":
      await api.storage.local.set({ passkeys: !!msg.passkeys });
      return { ok: true };
    default:
      return { ok: false, error: "bad_request", message: "Unknown request." };
  }
}

api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!fromPopup(sender)) return false;
  popupRequest(msg).then(sendResponse, (e) =>
    sendResponse({ ok: false, error: "failed", message: e?.message || String(e) }),
  );
  return true;
});
