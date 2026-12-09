// passGUI's popup: the logins passGUI holds for the active tab's site, to fill or copy.
// Everything goes through background.js; this page never talks to passGUI directly.

const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);

let tab = null;

function send(msg) {
  return api.runtime.sendMessage({ ...msg, tabId: tab?.id });
}

function show(text, kind = "") {
  const el = $("message");
  el.replaceChildren();
  if (Array.isArray(text)) el.append(...text);
  else el.textContent = text;
  el.className = `message ${kind}`;
  el.hidden = false;
}

function code(text) {
  const c = document.createElement("code");
  c.textContent = text;
  return c;
}

// What each error from passGUI or the native host means to you.
function explain(answer) {
  switch (answer?.error) {
    case "host_missing":
      return [
        "passGUI's browser integration isn't installed. In passGUI, open Settings → Browser integration and choose Install, or run ",
        code("passgui --install-browser-hosts"),
        ", then restart the browser.",
      ];
    case "unavailable":
      return answer?.message || "passGUI isn't running and couldn't be started.";
    case "no_vault":
      return "Finish setting up passGUI first.";
    case "not_found":
      return "That entry isn't for this site.";
    case "not_allowed":
      return "Cancelled in passGUI.";
    default:
      return answer?.message || "Something went wrong.";
  }
}

function siteOf(url) {
  try {
    const u = new URL(url);
    if (u.protocol === "https:" || u.hostname === "localhost" || u.hostname.endsWith(".localhost")) {
      return u.hostname;
    }
  } catch {}
  return null;
}

async function copy(text, what) {
  await navigator.clipboard.writeText(text);
  show(`Copied the ${what}.`, "ok");
}

function row(login, locked) {
  const li = $("login-row").content.firstElementChild.cloneNode(true);
  li.querySelector(".name").textContent = login.name;
  li.querySelector(".detail").textContent = [login.username, login.folder].filter(Boolean).join(" · ");
  const busy = (flag) => li.querySelectorAll("button").forEach((b) => (b.disabled = flag));
  // passGUI says whether the entry has a one-time code once it has read it (null until then).
  li.querySelector(".copy-totp").hidden = login.otp === false;

  li.querySelector(".fill").addEventListener("click", async () => {
    busy(true);
    if (locked) show("Unlock passGUI to fill this login.");
    const answer = await send({ op: "fill", path: login.path });
    busy(false);
    if (!answer?.ok) return show(explain(answer), "error");
    if (answer.moved) return show("The page changed before passGUI answered. Try again.", "error");
    if (answer.filled.length === 0) return show("No login fields found on this page.", "error");
    window.close();
  });

  for (const [selector, field, what] of [
    [".copy-user", "username", "username"],
    [".copy-password", "password", "password"],
    [".copy-totp", "totp", "one-time code"],
  ]) {
    li.querySelector(selector).addEventListener("click", async () => {
      busy(true);
      if (locked) show("Unlock passGUI, then copy again.");
      const answer = await send({ op: "copy", path: login.path, field });
      busy(false);
      if (!answer?.ok) return show(explain(answer), "error");
      if (!answer.value) return show(`This entry has no ${what}.`, "error");
      await copy(answer.value, what);
    });
  }
  return li;
}

async function load() {
  [tab] = await api.tabs.query({ active: true, currentWindow: true });
  const site = tab?.url ? siteOf(tab.url) : null;
  $("site").textContent = site || "";

  const settings = await send({ op: "get-settings" });
  $("passkeys").checked = settings?.passkeys !== false;

  const status = await send({ op: "status" });
  if (!status?.ok) return show(explain(status), "error");
  if (!status.vault) return show(explain({ error: "no_vault" }));
  if (!site) return show("passGUI fills logins on https pages.");

  const answer = await send({ op: "logins" });
  if (!answer?.ok) return show(explain(answer), "error");
  if (answer.logins.length === 0) return show(`No logins for ${site} in passGUI.`);
  if (answer.locked) show("passGUI is locked. Filling asks you to unlock it first.");
  const list = $("logins");
  list.replaceChildren(...answer.logins.map((l) => row(l, answer.locked)));
  list.hidden = false;
}

$("passkeys").addEventListener("change", (e) => {
  send({ op: "set-settings", passkeys: e.target.checked });
});

$("open").addEventListener("click", async () => {
  const answer = await send({ op: "show" });
  if (!answer?.ok) return show(explain(answer), "error");
  window.close();
});

load().catch((e) => show(e?.message || String(e), "error"));
