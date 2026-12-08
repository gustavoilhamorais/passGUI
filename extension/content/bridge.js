// passGUI: the extension's side of the page (isolated world, top frame only).
//
// - Relays passkey requests from content/webauthn-main.js to the background, one port per
//   request, and passGUI's answers back. Only this window's own messages count: an embedded
//   frame posting to the top window can't borrow the page's origin.
// - Fills a login when the background asks (after you picked it in the popup). Credentials
//   never reach the page's own scripts, only its input fields.
(() => {
  "use strict";

  const api = globalThis.browser ?? globalThis.chrome;
  const TAG = "passgui-webauthn";
  // Messages on a port keep the background (service worker / event page) alive while passGUI's
  // prompt waits for you.
  const KEEPALIVE_MS = 20000;
  const ports = new Map();

  function respond(id, body) {
    window.postMessage({ [TAG]: "response", id, ...body }, window.location.origin);
  }

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (event.source !== window || !msg || msg[TAG] !== "request") return;
    if (typeof msg.id !== "number") return;
    if (msg.op === "cancel") {
      ports.get(msg.target)?.postMessage({ cancel: true });
      return;
    }
    if (msg.op !== "create" && msg.op !== "get") return;
    respond(msg.id, { ack: true });
    relay(msg.id, msg.op, msg.options);
  });

  function relay(id, op, options) {
    let port;
    try {
      port = api.runtime.connect({ name: "webauthn" });
    } catch {
      // The extension was updated or reloaded since the page loaded.
      respond(id, { result: { error: "unavailable" } });
      return;
    }
    let done = false;
    const finish = (result) => {
      if (done) return;
      done = true;
      clearInterval(keepalive);
      ports.delete(id);
      respond(id, { result });
    };
    const keepalive = setInterval(() => port.postMessage({ ping: true }), KEEPALIVE_MS);
    ports.set(id, port);
    port.onMessage.addListener((result) => {
      finish(result);
      port.disconnect();
    });
    port.onDisconnect.addListener(() => finish({ error: "unavailable" }));
    port.postMessage({ op, options });
  }

  // --- Filling a login ----------------------------------------------------------------------

  const valueSetter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  const TEXTUAL = new Set(["", "text", "email", "tel", "number", "search", "url"]);
  const OTP_HINT = /(one.?time|otp|totp|2fa|mfa|two.?factor|verification.?code|auth.?code|security.?code)/i;
  const USER_HINT = /(user|login|email|e-mail|account|identifier)/i;

  function usable(el) {
    return (
      el instanceof HTMLInputElement &&
      !el.disabled &&
      !el.readOnly &&
      el.getClientRects().length > 0 &&
      getComputedStyle(el).visibility !== "hidden"
    );
  }

  function hints(el) {
    return [el.name, el.id, el.getAttribute("placeholder"), el.getAttribute("aria-label")]
      .filter(Boolean)
      .join(" ");
  }

  function setValue(el, value) {
    el.focus();
    // The prototype's setter, so frameworks that track the field's own value see the change.
    valueSetter.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  }

  function findFields() {
    const inputs = Array.from(document.querySelectorAll("input")).filter(usable);
    const passwords = inputs.filter((el) => el.type === "password");
    const password =
      passwords.find((el) => el.autocomplete === "current-password") ||
      passwords.find((el) => el.autocomplete !== "new-password") ||
      passwords[0];
    const otp = inputs.find(
      (el) =>
        el !== password &&
        TEXTUAL.has(el.type) &&
        (el.autocomplete === "one-time-code" || OTP_HINT.test(hints(el))),
    );
    const textual = inputs.filter((el) => TEXTUAL.has(el.type) && el !== otp);
    let username = textual.find((el) => /\b(username|email)\b/.test(el.autocomplete));
    if (!username && password) {
      // The nearest text field before the password, in the same form when there is one.
      const before = textual.filter(
        (el) =>
          el.form === password.form &&
          el.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING,
      );
      username = before[before.length - 1];
    }
    if (!username && !password) {
      username = textual.find((el) => el.type === "email" || USER_HINT.test(hints(el)));
    }
    return { username, password, otp };
  }

  api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
    if (sender.id !== api.runtime.id || msg?.kind !== "fill") return false;
    // The page may have moved on while passGUI was unlocking.
    if (window.location.origin !== msg.origin) {
      sendResponse({ filled: [], moved: true });
      return false;
    }
    const fields = findFields();
    const filled = [];
    if (fields.username && msg.username) {
      setValue(fields.username, msg.username);
      filled.push("username");
    }
    if (fields.password && msg.password) {
      setValue(fields.password, msg.password);
      filled.push("password");
    }
    if (fields.otp && msg.totp) {
      setValue(fields.otp, msg.totp);
      filled.push("totp");
    }
    sendResponse({ filled });
    return false;
  });
})();
