// features · generator toy: passwords and passphrases made in the browser with crypto.getRandomValues,
// with an honest strength meter. Unbiased draws (rejection sampling, never a bare modulo).
//   password: 94 printable ASCII characters (26 + 26 + 10 + 32), drawn uniformly → bits = length × log2(94)
//   phrase:   BIP-39 word list (2048 words, MIT), drawn uniformly, joined with "-" → bits = words × 11
// The meter shows exactly those numbers: they describe this generator, not a guess about the string.
// Levels mirror the app (src/generator.rs): Weak if bits < 40 or length < 8; Fair < 65; Strong < 95; else Excellent.

const ALPHABET = Array.from({ length: 94 }, (_, i) => String.fromCharCode(33 + i)).join('');   // '!' … '~'
const LEVELS = ['', 'weak', 'fair', 'strong', 'excellent'];
const MODES = {
  pw: { min: 8, max: 64, def: 20, label: 'features.gen.len_label', value: 'features.gen.len_value', out: 'features.gen.output_pw' },
  phrase: { min: 3, max: 10, def: 6, label: 'features.gen.words_label', value: 'features.gen.words_value', out: 'features.gen.output_phrase' },
};

// ---- randomness -------------------------------------------------------------------------------------
const pool = new Uint32Array(64);
let poolAt = pool.length;
function u32() {
  if (poolAt >= pool.length) { crypto.getRandomValues(pool); poolAt = 0; }
  return pool[poolAt++];
}
/** Uniform integer in [0, n): rejects draws from the incomplete top bucket, so there is no modulo bias. */
export function randInt(n) {
  const limit = 4294967296 - (4294967296 % n);
  let x;
  do { x = u32(); } while (x >= limit);
  return x % n;
}
export function makePassword(len) {
  let s = '';
  for (let i = 0; i < len; i++) s += ALPHABET[randInt(ALPHABET.length)];
  return s;
}
export function makePhrase(words, list) {
  const out = [];
  for (let i = 0; i < words; i++) out.push(list[randInt(list.length)]);
  return out.join('-');
}
export function strength(mode, n, value) {
  const bits = mode === 'pw' ? n * Math.log2(ALPHABET.length) : n * 11;
  const chars = mode === 'pw' ? n : value.length;
  const level = bits < 40 || chars < 8 ? 1 : bits < 65 ? 2 : bits < 95 ? 3 : 4;
  return { bits, level };
}

// ---- word lists (lazy, one per language) -------------------------------------------------------------
const lists = {};
const ready = new Set();
function loadWords(lang) {
  if (!lists[lang]) {
    lists[lang] = import(`../../data/words-${lang === 'pt' ? 'pt' : 'en'}.js`)
      .then((m) => { const l = m.default; if (!Array.isArray(l) || l.length !== 2048) throw new Error('bad word list'); return l; })
      .catch((e) => { delete lists[lang]; throw e; });
  }
  return lists[lang];
}

export function initGen(S) {
  const { q, qa, t, motion, i18n, chars } = S;
  const cell = q('.fx-gen');
  if (!cell) return;
  const radios = qa('input[name="features-gen-mode"]', cell);
  const range = q('#features-gen-len');
  const rangeLabel = q('[data-gen-len-label]');
  const rangeValue = q('[data-gen-len-value]');
  const outLabel = q('[data-gen-out-label]');
  const out = q('[data-gen-out]');
  const meter = q('.fx-meter', cell);
  const meterText = q('[data-gen-meter]');
  const meterSr = q('[data-gen-meter-sr]');
  const rollBtn = q('[data-gen-roll]');
  const dado = chars.dado;

  const st = { mode: 'pw', n: { pw: MODES.pw.def, phrase: MODES.phrase.def }, value: '', level: 0, loading: false, error: false };
  let scramble = 0, lastBrag = 0, seq = 0;

  function syncRange() {
    const m = MODES[st.mode], n = st.n[st.mode];
    range.min = m.min; range.max = m.max; range.value = n;
    range.style.setProperty('--p', `${((n - m.min) / (m.max - m.min)) * 100}%`);
    const txt = t(m.value, { n });
    rangeLabel.setAttribute('data-i18n', m.label); rangeLabel.textContent = t(m.label);
    rangeValue.textContent = txt;
    range.setAttribute('aria-valuetext', txt);
    outLabel.setAttribute('data-i18n', m.out); outLabel.textContent = t(m.out);
  }

  function renderMeter() {
    const { bits, level } = strength(st.mode, st.n[st.mode], st.value);
    const b = Math.floor(bits);
    const lv = t('features.gen.' + LEVELS[level]);
    meter.dataset.level = String(level);
    meterText.textContent = t('features.gen.meter', { level: lv, bits: b });
    meterSr.textContent = t('features.gen.meter_label', { level: lv, bits: b });
    dado.excellent(level === 4);
    st.level = level;
    return { level, lv, b };
  }

  function show(value, animate) {
    cancelAnimationFrame(scramble);
    st.value = value;
    cell.dataset.size = value.length > 40 ? 's' : value.length > 24 ? 'm' : '';
    if (!animate || motion.still) { out.textContent = value; return; }
    // a quick slot-machine settle, left to right (decorative; the real value is already chosen)
    const t0 = performance.now(), dur = 420;
    const pick = st.mode === 'pw' ? ALPHABET : 'abcdefghijklmnopqrstuvwxyz';
    const step = (now) => {
      const p = Math.min(1, (now - t0) / dur);
      const fixed = Math.floor(p * value.length);
      let s = value.slice(0, fixed);
      for (let i = fixed; i < value.length; i++) s += value[i] === '-' && st.mode === 'phrase' ? '-' : pick[u32() % pick.length];
      out.textContent = s;
      if (p < 1) scramble = requestAnimationFrame(step);
    };
    scramble = requestAnimationFrame(step);
  }

  async function generate({ animate = false, announce = false } = {}) {
    const my = ++seq;
    const n = st.n[st.mode];
    let value;
    if (st.mode === 'pw') value = makePassword(n);
    else {
      let list;
      try {
        const lang = i18n.lang;
        const p = loadWords(lang);
        if (!ready.has(lang)) {
          st.loading = true; cell.classList.add('is-loading');
          out.textContent = t('features.gen.loading');
        }
        list = await p;
        ready.add(lang);
      } catch (e) {
        if (my !== seq) return;
        st.loading = false; cell.classList.remove('is-loading');
        st.error = true;
        out.textContent = t('features.gen.load_error');
        return;
      }
      if (my !== seq) return;
      st.loading = false; st.error = false; cell.classList.remove('is-loading');
      value = makePhrase(n, list);
    }
    show(value, animate);
    const r = renderMeter();
    if (announce) S.announce(t('features.gen.meter_label', { level: r.lv, bits: r.b }));
    if (animate && r.level === 4 && performance.now() - lastBrag > 6000) {
      lastBrag = performance.now();
      setTimeout(() => S.say('dado', 'bubble.features.dado_excellent', 1800), motion.still ? 0 : 520);
    }
  }

  function roll() {
    dado.roll();
    generate({ animate: true, announce: true });
  }

  for (const r of radios) {
    r.addEventListener('change', () => {
      if (!r.checked) return;
      st.mode = r.value === 'phrase' ? 'phrase' : 'pw';
      syncRange();
      generate({ animate: true });
    });
  }
  range.addEventListener('input', () => {
    const m = MODES[st.mode];
    st.n[st.mode] = Math.min(m.max, Math.max(m.min, Math.round(+range.value) || m.def));
    syncRange();
    generate();
  });
  rollBtn?.addEventListener('click', roll);
  dado.el?.addEventListener('click', roll);

  S.onLang(() => {
    syncRange();
    if (st.mode === 'phrase') generate();      // a phrase in the new language
    else renderMeter();
  });

  const checked = radios.find((r) => r.checked);
  if (checked) st.mode = checked.value === 'phrase' ? 'phrase' : 'pw';
  syncRange();
  generate();
}
