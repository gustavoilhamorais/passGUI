// passGUI: answers the page's passkey requests (navigator.credentials.create / get) with
// passkeys from your pass store.
//
// This script runs in the page's own world, at document_start, in the top frame only. It can't
// reach the extension: it hands each request to content/bridge.js with window.postMessage, and
// the extension takes the page's origin from the browser, never from here. Anything passGUI
// can't or won't answer (no passkey for the site, "use another device", a conditional request,
// a security-key-only request) goes to the browser's own WebAuthn, unchanged.
(() => {
  "use strict";

  const container = globalThis.CredentialsContainer?.prototype;
  if (!container || !globalThis.PublicKeyCredential || window.top !== window) return;

  const TAG = "passgui-webauthn";
  const originalCreate = container.create;
  const originalGet = container.get;
  // How long to wait for the bridge to acknowledge a request before using the browser's own
  // WebAuthn (the extension was reloaded or isn't allowed on this page).
  const ACK_TIMEOUT_MS = 1500;
  // Answers that mean "let the browser do it".
  const FALLBACK = new Set([
    "fallback",
    "no_credentials",
    "unavailable",
    "host_missing",
    "no_vault",
    "not_supported",
    "bad_request",
    "disabled",
  ]);
  const ERRORS = {
    not_allowed: "NotAllowedError",
    busy: "NotAllowedError",
    invalid_state: "InvalidStateError",
    security: "SecurityError",
    not_found: "NotAllowedError",
    failed: "UnknownError",
  };

  let nextId = 1;
  const pending = new Map();

  window.addEventListener("message", (event) => {
    const msg = event.data;
    if (event.source !== window || !msg || msg[TAG] !== "response") return;
    const entry = pending.get(msg.id);
    if (!entry) return;
    if (msg.ack) {
      entry.acked = true;
      return;
    }
    pending.delete(msg.id);
    entry.resolve(msg.result);
  });

  // --- Binary helpers -----------------------------------------------------------------------

  function bytesOf(source) {
    if (source instanceof ArrayBuffer) return new Uint8Array(source);
    if (ArrayBuffer.isView(source)) {
      return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    }
    throw new TypeError("Expected a BufferSource");
  }

  function b64url(source) {
    const bytes = bytesOf(source);
    let s = "";
    for (let i = 0; i < bytes.length; i += 0x8000) {
      s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
    }
    return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function unb64url(text) {
    let s = String(text).replace(/-/g, "+").replace(/_/g, "/");
    while (s.length % 4) s += "=";
    const bin = atob(s);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out.buffer;
  }

  function descriptors(list) {
    return Array.from(list || [], (d) => ({
      type: d.type,
      id: b64url(d.id),
      transports: d.transports ? Array.from(d.transports) : undefined,
    }));
  }

  // --- Talking to the bridge ----------------------------------------------------------------

  function post(body) {
    window.postMessage({ [TAG]: "request", ...body }, window.location.origin);
  }

  // Resolves with passGUI's answer, or { error: "unavailable" } if the bridge never answers.
  function ask(op, options, signal) {
    return new Promise((resolve, reject) => {
      const id = nextId++;
      const entry = { acked: false, resolve };
      pending.set(id, entry);
      const onAbort = () => {
        if (!pending.delete(id)) return;
        post({ id: nextId++, op: "cancel", target: id });
        reject(signal.reason ?? new DOMException("The operation was aborted.", "AbortError"));
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      entry.resolve = (result) => {
        signal?.removeEventListener("abort", onAbort);
        resolve(result);
      };
      post({ id, op, options });
      setTimeout(() => {
        if (!entry.acked && pending.delete(id)) entry.resolve({ error: "unavailable" });
      }, ACK_TIMEOUT_MS);
    });
  }

  function domError(result) {
    const name = ERRORS[result.error] || "NotAllowedError";
    return new DOMException(result.message || "The request was not allowed.", name);
  }

  // Assigns read-only own properties, shadowing the prototype's native getters (which would
  // throw on an object the browser didn't make).
  function define(target, values) {
    for (const [key, value] of Object.entries(values)) {
      Object.defineProperty(target, key, { value, enumerable: true, configurable: true });
    }
    return target;
  }

  function extensionResults(requested, created) {
    const out = {};
    if (created && requested?.credProps) out.credProps = { rk: true };
    return out;
  }

  // --- navigator.credentials.create ---------------------------------------------------------

  function creationJSON(pk) {
    return {
      rp: { id: pk.rp?.id, name: pk.rp?.name },
      user: { id: b64url(pk.user.id), name: pk.user.name, displayName: pk.user.displayName },
      challenge: b64url(pk.challenge),
      pubKeyCredParams: Array.from(pk.pubKeyCredParams || [], (p) => ({ type: p.type, alg: p.alg })),
      excludeCredentials: descriptors(pk.excludeCredentials),
      timeout: pk.timeout,
    };
  }

  function attestationCredential(r, requestedExtensions) {
    const response = define(Object.create(AuthenticatorAttestationResponse.prototype), {
      clientDataJSON: unb64url(r.clientDataJSON),
      attestationObject: unb64url(r.attestationObject),
      getTransports: () => Array.from(r.transports || []),
      getAuthenticatorData: () => unb64url(r.authenticatorData),
      getPublicKey: () => unb64url(r.publicKey),
      getPublicKeyAlgorithm: () => r.publicKeyAlgorithm,
    });
    const extensions = extensionResults(requestedExtensions, true);
    return define(Object.create(PublicKeyCredential.prototype), {
      id: r.credentialId,
      rawId: unb64url(r.credentialId),
      type: "public-key",
      authenticatorAttachment: "platform",
      response,
      getClientExtensionResults: () => structuredClone(extensions),
      toJSON: () => ({
        id: r.credentialId,
        rawId: r.credentialId,
        type: "public-key",
        authenticatorAttachment: "platform",
        clientExtensionResults: structuredClone(extensions),
        response: {
          clientDataJSON: r.clientDataJSON,
          attestationObject: r.attestationObject,
          authenticatorData: r.authenticatorData,
          publicKey: r.publicKey,
          publicKeyAlgorithm: r.publicKeyAlgorithm,
          transports: Array.from(r.transports || []),
        },
      }),
    });
  }

  function create(options) {
    const pk = options?.publicKey;
    if (
      !pk ||
      options.mediation === "conditional" ||
      pk.authenticatorSelection?.authenticatorAttachment === "cross-platform"
    ) {
      return originalCreate.call(this, options);
    }
    if (options.signal?.aborted) return Promise.reject(options.signal.reason);
    let json;
    try {
      json = creationJSON(pk);
    } catch {
      return originalCreate.call(this, options);
    }
    return ask("create", json, options.signal).then((result) => {
      if (result.ok) return attestationCredential(result, pk.extensions);
      if (FALLBACK.has(result.error)) return originalCreate.call(this, options);
      throw domError(result);
    });
  }

  // --- navigator.credentials.get ------------------------------------------------------------

  function requestJSON(pk) {
    return {
      rpId: pk.rpId,
      challenge: b64url(pk.challenge),
      allowCredentials: descriptors(pk.allowCredentials),
      timeout: pk.timeout,
    };
  }

  function assertionCredential(r, requestedExtensions) {
    const response = define(Object.create(AuthenticatorAssertionResponse.prototype), {
      clientDataJSON: unb64url(r.clientDataJSON),
      authenticatorData: unb64url(r.authenticatorData),
      signature: unb64url(r.signature),
      userHandle: r.userHandle ? unb64url(r.userHandle) : null,
    });
    const extensions = extensionResults(requestedExtensions, false);
    return define(Object.create(PublicKeyCredential.prototype), {
      id: r.credentialId,
      rawId: unb64url(r.credentialId),
      type: "public-key",
      authenticatorAttachment: "platform",
      response,
      getClientExtensionResults: () => structuredClone(extensions),
      toJSON: () => ({
        id: r.credentialId,
        rawId: r.credentialId,
        type: "public-key",
        authenticatorAttachment: "platform",
        clientExtensionResults: structuredClone(extensions),
        response: {
          clientDataJSON: r.clientDataJSON,
          authenticatorData: r.authenticatorData,
          signature: r.signature,
          userHandle: r.userHandle || null,
        },
      }),
    });
  }

  function get(options) {
    const pk = options?.publicKey;
    // Conditional (autofill) requests and password/federated ones stay with the browser.
    if (!pk || options.mediation === "conditional") return originalGet.call(this, options);
    if (options.signal?.aborted) return Promise.reject(options.signal.reason);
    let json;
    try {
      json = requestJSON(pk);
    } catch {
      return originalGet.call(this, options);
    }
    return ask("get", json, options.signal).then((result) => {
      if (result.ok) return assertionCredential(result, pk.extensions);
      if (FALLBACK.has(result.error)) return originalGet.call(this, options);
      throw domError(result);
    });
  }

  // Keep the methods' names and lengths, which some sites check.
  Object.defineProperty(create, "name", { value: "create" });
  Object.defineProperty(get, "name", { value: "get" });
  Object.defineProperty(container, "create", { value: create, writable: true, configurable: true });
  Object.defineProperty(container, "get", { value: get, writable: true, configurable: true });
})();
