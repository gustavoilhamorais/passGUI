// i18n (spec §4.5). index.html ships English; every translatable node carries
//   data-i18n="key"            → textContent
//   data-i18n-html="key"       → trusted inline markup (<strong> <em> <kbd> <code> <br> <a data-href>)
//   data-i18n-attr="a:key;b:k" → attributes (aria-label, alt, title, placeholder, content…)
//   data-i18n-vars='{"n":3}'   → optional interpolation values for that node
// Strings live in js/strings/<id>.js as `export default { en:{…}, pt:{…} }`; core merges them.
import { CONFIG, applyLinks } from './config.js';
import coreStrings from './strings/core.js';

const html = document.documentElement;
const LANGS = ['en', 'pt'];
const KEY = 'passgui.lang';
const DEV = /[?&]dev=1\b/.test(location.search);
const dict = { en: {}, pt: {} };
const loaded = new Map();      // id → Promise<boolean>
let loader = null;             // id → Promise<module>
let ids = [];
let lang = LANGS.includes(html.dataset.lang) ? html.dataset.lang : 'en';
let announced = lang;          // last language sent in a 'langchange' event
let langSeq = 0;               // only the latest setLang() call applies (quick successive clicks)
let booted = false;
const warned = new Set();

/** Merges a strings module ({en:{}, pt:{}}) into the dictionary. Later wins. */
export function add(strings) {
  if (!strings || typeof strings !== 'object') return;
  for (const l of LANGS) if (strings[l] && typeof strings[l] === 'object') Object.assign(dict[l], strings[l]);
}
add(coreStrings);

function warn(msg) {
  if (!DEV || warned.has(msg)) return;
  warned.add(msg);
  console.warn('[i18n] ' + msg);
}

/** Current language: 'en' | 'pt'. */
export function getLang() { return lang; }
/** BCP 47 tag for Intl and <html lang>. */
export function locale(l = lang) { return l === 'pt' ? 'pt-BR' : 'en-US'; }

/** True if `key` exists in the current language or in English. */
export function has(key) { return key in dict[lang] || key in dict.en; }

/**
 * t(key, vars): the string for `key` in the current language, falling back to English, then to
 * `vars.fallback` or the key itself. `{name}` is replaced from vars; {version} is always known.
 */
export function t(key, vars) {
  let s = dict[lang][key];
  if (s == null) {
    s = dict.en[key];
    if (s == null) { warn(`missing key "${key}"`); return vars && vars.fallback != null ? String(vars.fallback) : key; }
    if (lang !== 'en') warn(`"${key}" has no ${lang} string; using en`);
  }
  return interpolate(String(s), vars);
}

function interpolate(s, vars) {
  if (s.indexOf('{') < 0) return s;
  return s.replace(/\{(\w+)\}/g, (m, k) => {
    if (vars && vars[k] != null) return String(vars[k]);
    if (k === 'version') return CONFIG.VERSION;
    return m;
  });
}

/** Number / currency formatting for the current language. */
export function fmtNumber(n, opts) { return new Intl.NumberFormat(locale(), opts).format(n); }
/** 0 → "0.00" (en) / "R$ 0,00" (pt). */
export function fmtMoney(n) {
  return lang === 'pt'
    ? new Intl.NumberFormat('pt-BR', { style: 'currency', currency: 'BRL' }).format(n).replace(/ /g, ' ')
    : new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 }).format(n);
}

// ---- trusted inline markup -------------------------------------------------------------------
const ALLOWED = new Set(['STRONG', 'EM', 'KBD', 'CODE', 'BR', 'A']);
function sanitizeInto(el, markup) {
  const tpl = document.createElement('template');
  tpl.innerHTML = markup;
  const walk = (node) => {
    for (const child of [...node.childNodes]) {
      if (child.nodeType === 3) continue;
      if (child.nodeType !== 1 || !ALLOWED.has(child.tagName)) {
        if (child.nodeType === 1) { walk(child); child.replaceWith(...child.childNodes); } else child.remove();
        continue;
      }
      for (const a of [...child.attributes]) {
        if (!(child.tagName === 'A' && a.name === 'data-href')) child.removeAttribute(a.name);
      }
      walk(child);
    }
  };
  walk(tpl.content);
  el.replaceChildren(tpl.content);
  applyLinks(el);
}

function varsOf(el) {
  const raw = el.getAttribute('data-i18n-vars');
  if (!raw) return undefined;
  try { return JSON.parse(raw); } catch { return undefined; }
}

/** Applies the current language to every tagged node under `root` (default: the document). */
export function apply(root = document) {
  const scope = root.querySelectorAll ? root : document;
  // sections whose strings are still loading keep their HTML until load() applies them (boot, PT)
  const q = (sel) => {
    const list = [...scope.querySelectorAll(sel)].filter((el) => !el.closest('[data-i18n-pending]'));
    if (scope !== document && scope.matches && scope.matches(sel)) list.unshift(scope);
    return list;
  };
  for (const el of q('[data-i18n]')) {
    const k = el.getAttribute('data-i18n');
    if (!has(k)) { warn(`missing key "${k}"`); continue; }
    const s = t(k, varsOf(el));
    if (el.textContent !== s) el.textContent = s;
  }
  for (const el of q('[data-i18n-html]')) {
    const k = el.getAttribute('data-i18n-html');
    if (!has(k)) { warn(`missing key "${k}"`); continue; }
    sanitizeInto(el, t(k, varsOf(el)));
  }
  for (const el of q('[data-i18n-attr]')) {
    const vars = varsOf(el);
    for (const pair of el.getAttribute('data-i18n-attr').split(';')) {
      const i = pair.indexOf(':');
      if (i < 1) continue;
      const attr = pair.slice(0, i).trim(), k = pair.slice(i + 1).trim();
      if (!has(k)) { warn(`missing key "${k}"`); continue; }
      el.setAttribute(attr, t(k, vars));
    }
  }
  if (scope === document) {
    if (has('meta.title')) document.title = t('meta.title');
    const desc = document.querySelector('meta[name="description"]');
    if (desc && has('meta.description')) desc.setAttribute('content', t('meta.description'));
  }
}

// ---- strings modules ----------------------------------------------------------------------
/** main.js registers the section ids and a loader (id → import()). */
export function configure(sectionIds, load) { ids = [...sectionIds]; loader = load; }

/** Loads js/strings/<id>.js once. Resolves true if it loaded; never rejects. */
export function load(id) {
  if (loaded.has(id)) return loaded.get(id);
  // safety: a section never stays blank behind a stalled request (it shows its English HTML instead)
  const safety = setTimeout(() => document.getElementById(id)?.removeAttribute('data-i18n-pending'), 4000);
  const p = (async () => {
    if (!loader) return false;
    try {
      const mod = await loader(id);
      add(mod && (mod.default || mod.strings || mod));
      return true;
    } catch (e) {
      console.info(`[passgui] strings/${id}.js not available:`, e && e.message);
      return false;
    } finally {
      clearTimeout(safety);
      // a section that boot() left pending translates now (or keeps its English if the module failed)
      const el = document.getElementById(id);
      if (el) {
        const pending = el.hasAttribute('data-i18n-pending');
        el.removeAttribute('data-i18n-pending');
        if (booted && (pending || lang !== 'en')) apply(el);
      }
    }
  })();
  loaded.set(id, p);
  return p;
}
/** Loads every section's strings in parallel. */
export function loadAll() { return Promise.all(ids.map(load)); }

/**
 * Switches language: stores the explicit choice (persist), loads all strings, applies them
 * (inside a 200 ms View Transition when allowed), then fires document 'langchange' {detail:{lang}}.
 */
export async function setLang(next, { persist = true, transition = true } = {}) {
  if (!LANGS.includes(next)) return;
  const seq = ++langSeq;
  if (persist) { try { localStorage.setItem(KEY, next); } catch { /* private mode */ } }
  try {
    const u = new URL(location.href);
    if (u.searchParams.has('lang')) { u.searchParams.set('lang', next); history.replaceState(history.state, '', u); }
  } catch { /* file: */ }
  await loadAll();
  if (seq !== langSeq) return;
  const changed = next !== lang;
  const run = () => {
    if (seq !== langSeq) return;
    lang = next;
    html.lang = next === 'pt' ? 'pt-BR' : 'en';
    html.dataset.lang = next;
    apply(document);
    syncToggles();
  };
  const canVT = transition && changed && typeof document.startViewTransition === 'function' &&
    !html.classList.contains('reduced');
  if (canVT) {
    try {
      const vt = document.startViewTransition(run);
      vt.ready.catch(() => {});      // rejects when a quicker click skips this transition
      vt.finished.catch(() => {});
      await vt.updateCallbackDone;
    } catch { run(); }
  } else run();
  if (seq !== langSeq) return;
  html.classList.remove('i18n-pending');
  if (lang !== announced) {
    announced = lang;
    document.dispatchEvent(new CustomEvent('langchange', { detail: { lang } }));
  }
}

/** Reflects the current language on every [data-lang-set] toggle button. */
export function syncToggles(root = document) {
  for (const b of root.querySelectorAll('[data-lang-set]')) {
    b.setAttribute('aria-pressed', String(b.dataset.langSet === lang));
  }
}

/**
 * First paint. Portuguese visitors wait only for core (bundled) + the strings of the sections in `first`
 * (the ones on screen); every other section stays data-i18n-pending (its text hidden, base.css) and
 * translates when its strings load (main.js loads them all right after the first render, or sooner for a
 * section that nears the viewport first).
 */
export async function boot(first = []) {
  if (lang !== 'en') {
    for (const id of ids) {
      if (!first.includes(id) && !loaded.has(id)) document.getElementById(id)?.setAttribute('data-i18n-pending', '');
    }
    await Promise.all(first.filter((id) => ids.includes(id)).map(load));
  }
  apply(document);
  syncToggles();
  booted = true;
  html.classList.remove('i18n-pending');
}

export const i18n = {
  get lang() { return lang; },
  t, has, add, apply, load, loadAll, setLang, configure, locale, fmtNumber, fmtMoney, syncToggles, boot,
};
export default i18n;
