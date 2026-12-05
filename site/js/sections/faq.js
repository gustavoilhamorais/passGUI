// faq: "Ask the Librarian" (spec §7.9). The <details> list in the HTML is the source of truth (it is
// what no-JS visitors and search engines read); the chat clones its question and answer nodes, so the
// two never drift apart and links keep their CONFIG hrefs. The vault-door exit is pure CSS on --exit
// (css/sections/faq.css); this module adds Pip's part in it, .is-sealed, and the chat behaviour.

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const MAX_ROWS = 40;

export async function init(section, ctx) {
  const { t, motion, scenes, chars } = ctx;
  const $ = (s) => section.querySelector(s);
  const thread = $('.faq__thread');
  const toggle = $('.faq__toggle');
  const chips = [...section.querySelectorAll('.faq__chip')];
  if (!thread || !toggle) return;

  // ---- characters (chars may be the stub: controllers then have el === null) ----------------
  const [ava, door] = await Promise.all([
    chars.mount($('[data-faq-ava]'), 'pip', { size: 44, crop: 'face', blink: true }).catch(() => null),
    chars.mount($('[data-faq-pip]'), 'pip', { size: 100, pose: 'walk' }).catch(() => null),
  ]);
  let uid = 0;
  const mini = () => {
    if (typeof chars.renderSVG !== 'function') return null;
    const s = document.createElement('span');
    s.className = 'faq__mini';
    s.setAttribute('aria-hidden', 'true');
    s.innerHTML = chars.renderSVG('pip', { crop: 'face', size: 28, id: `faq-mini-${++uid}` });
    return s;
  };

  // ---- thread ---------------------------------------------------------------------------------
  // Rows carry data-k ('hello' | 'q' | 'a' | 'typing') and data-n, so a language switch can refill them.
  function fill(row) {
    const b = row.querySelector('.faq__bubble');
    const { k, n } = row.dataset;
    if (k === 'typing') {
      const dots = document.createElement('span');
      dots.className = 'faq__dots';
      dots.setAttribute('aria-hidden', 'true');
      dots.append(document.createElement('i'), document.createElement('i'), document.createElement('i'));
      const sr = document.createElement('span');
      sr.className = 'sr-only';
      sr.textContent = t('faq.typing');
      b.replaceChildren(dots, sr);
      return;
    }
    const who = document.createElement('span');
    who.className = 'sr-only';
    who.textContent = `${t(k === 'q' ? 'faq.you' : 'faq.pip')} `;
    const src = k === 'hello' ? null : document.getElementById(`faq-${k}${n}`);
    const body = src ? [...src.childNodes].map((c) => c.cloneNode(true)) : [t('faq.hello')];
    b.replaceChildren(who, ...body);
  }
  function row(k, n) {
    const r = document.createElement('div');
    r.className = `faq__msg faq__msg--${k === 'q' ? 'you' : 'pip'}`;
    r.dataset.k = k;
    if (n) r.dataset.n = n;
    if (k !== 'q') { const m = mini(); if (m) r.append(m); }
    const b = document.createElement('p');
    b.className = 'faq__bubble';
    r.append(b);
    fill(r);
    return r;
  }
  function scrollThread(anchor, instant) {
    // Show a new answer from its question down; anything shorter just sticks to the bottom.
    const bottom = thread.scrollHeight - thread.clientHeight;
    const top = anchor ? Math.min(bottom, anchor.offsetTop - 12) : bottom;
    thread.scrollTo({ top: Math.max(0, top), behavior: motion.still || instant ? 'auto' : 'smooth' });
  }
  // from: the chip that was pressed. The question then rises out of the tray into the thread.
  function push(r, anchor, from) {
    const fly = from && !motion.still && typeof r.animate === 'function';
    if (!motion.still && !fly) r.classList.add('is-new');
    thread.append(r);
    while (thread.children.length > MAX_ROWS) thread.firstElementChild.remove();
    scrollThread(anchor, fly);
    if (fly) {
      const a = from.getBoundingClientRect(), b = r.getBoundingClientRect();
      r.animate([
        { transform: `translate(${a.right - b.right}px, ${a.top - b.top}px)`, opacity: 0.35 },
        { transform: 'none', opacity: 1 },
      ], { duration: 420, easing: 'cubic-bezier(0.2, 0.7, 0.2, 1)' });
    }
    return r;
  }
  const typing = (on) => {
    section.classList.toggle('is-typing', on);
    ava?.expression?.(on ? 'o' : 'happy');
  };
  async function type(ms) {
    if (motion.still) return;
    const r = push(row('typing'));
    typing(true);
    await wait(ms);
    r.remove();
    typing(false);
  }

  // The log is quiet for a moment whenever faq.js fills it by itself (the greeting, a language
  // switch), so live regions speak only about what the visitor asked (§9.4).
  let quiet = 0;
  const hush = () => {
    thread.setAttribute('aria-live', 'off');
    clearTimeout(quiet);
    quiet = setTimeout(() => thread.setAttribute('aria-live', 'polite'), 300);
  };
  const speak = () => { clearTimeout(quiet); thread.setAttribute('aria-live', 'polite'); };
  // Pip's greeting is in the thread from the start, so the window is never empty when it comes into
  // view (the section starts well before it is on screen). Only answers get the typing dots.
  hush();
  thread.append(row('hello'));

  let queue = Promise.resolve();
  const answerLength = (n) => document.getElementById(`faq-a${n}`)?.textContent.length || 120;
  function setAsked(chip) {
    const s = chip.querySelector('.faq__asked');
    if (s) s.textContent = ` ${t('faq.asked')}`;
  }
  async function ask(n, chip) {
    speak();
    chip.classList.add('is-on');
    const q = push(row('q', n), null, chip);
    if (!motion.still) await wait(200);
    await type(Math.min(1150, 420 + answerLength(n) * 1.3));
    push(row('a', n), q);
    chip.classList.remove('is-on');
    chip.classList.add('is-asked');
    setAsked(chip);
  }
  for (const chip of chips) {
    chip.addEventListener('click', () => {
      const n = chip.dataset.q;
      queue = queue.then(() => ask(n, chip)).catch((e) => console.info('[passgui] faq:', e));
    });
  }

  // ---- mobile rail: size the chip block so it wraps into exactly three balanced rows ----------
  // (the same greedy line breaking flex-wrap does; widths assume every chip already has its tick)
  const box = $('.faq__chips');
  const railMQ = matchMedia('(max-width: 767.98px)');
  function fitRail() {
    if (!box) return;
    if (!railMQ.matches) { box.style.width = ''; return; }
    const ws = chips.map((c) => c.offsetWidth + (c.classList.contains('is-asked') ? 0 : 19));
    if (!ws.length || !ws[0]) return;
    const rows = (w) => {
      let n = 1, x = 0;
      for (const v of ws) { if (x && x + 8 + v > w) { n++; x = v; } else x = x ? x + 8 + v : v; }
      return n;
    };
    let lo = Math.max(...ws), hi = ws.reduce((a, v) => a + v + 8, 0);
    while (hi - lo > 1) { const mid = (lo + hi) / 2; if (rows(mid) <= 3) hi = mid; else lo = mid; }
    const cs = getComputedStyle(box);
    box.style.width = `${Math.ceil(hi + parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight)) + 2}px`;
  }
  railMQ.addEventListener?.('change', fitRail);
  document.fonts?.ready.then(fitRail);
  fitRail();

  // ---- list view ------------------------------------------------------------------------------
  // The swap changes the body height (the chat is one viewport tall, the list is not). In a pinned
  // scene that moves the sticky body, and scroll anchoring may pick another node, so the page jumped
  // (on phones the title ended up under the header). The toggle stays where it was: the scroll is
  // corrected in a ResizeObserver callback, which runs after scenes.js's own (created earlier) has
  // written the new --body-h and before the frame is painted, and checked again two frames later.
  const body = section.querySelector('.scene__body');
  const keep = (el, y0) => {
    const top = () => el.getBoundingClientRect().top;
    const d = top() - y0;
    if (Math.abs(d) < 1) return;
    const y = scrollY;
    // Two candidates: scroll by the offset (the body scrolls with the page), or, since a pinned body
    // doesn't follow the scroll, the y at which the body is back at its section's top (before the
    // pin) with the toggle at y0. Keep whichever lands closer; if neither helps, stay put.
    const cands = [y + d];
    if (body) cands.push(section.getBoundingClientRect().top + y + (top() - body.getBoundingClientRect().top) - y0);
    let best = y, err = Math.abs(d);
    for (const c of cands) {
      scrollTo({ top: Math.max(0, c), behavior: 'instant' });
      const e = Math.abs(top() - y0);
      if (e < err - 0.5) { best = scrollY; err = e; }
    }
    if (scrollY !== best) scrollTo({ top: best, behavior: 'instant' });
  };
  let swapRO = null, swaps = 0;
  toggle.addEventListener('click', () => {
    const on = !section.classList.contains('is-list');
    const n = ++swaps;
    const y0 = toggle.getBoundingClientRect().top;
    section.classList.add('is-swapping');
    section.classList.toggle('is-list', on);
    toggle.setAttribute('aria-expanded', String(on));
    if (!on) fitRail();
    swapRO?.disconnect();
    swapRO = body && 'ResizeObserver' in window ? new ResizeObserver(() => keep(toggle, y0)) : null;
    swapRO?.observe(body);
    requestAnimationFrame(() => requestAnimationFrame(() => {
      if (n !== swaps) return;
      keep(toggle, y0);
      swapRO?.disconnect();
      swapRO = null;
      section.classList.remove('is-swapping');
    }));
  });

  // ---- language: refill the thread quietly (the core already re-applied the list and chips) ----
  document.addEventListener('langchange', () => {
    hush();
    for (const r of thread.children) fill(r);
    for (const c of chips) if (c.classList.contains('is-asked')) setAsked(c);
    fitRail();
  });

  // ---- exit: Pip pushes the door shut, turns the wheel, hops, and rides the door out waving ----
  let pose = '';
  let armed = null;
  let sealed = false;
  scenes.observe(section, ({ exit: x }) => {
    const s = x >= 0.5;
    if (s !== sealed) { sealed = s; section.classList.toggle('is-sealed', s); }
    if (!door?.el) return;
    const p = x < 0.3 ? 'walk' : x < 0.56 ? 'carry' : 'wave';
    if (p !== pose) {
      pose = p;
      door.pose(p);
      door.expression(p === 'wave' ? 'grin' : 'happy');
    }
    if (armed === null) armed = x < 0.56;   // a reload past the turn doesn't replay the hop
    if (x <= 0.001) armed = true;           // one-shots re-arm at progress 0
    else if (armed && x >= 0.56) { armed = false; door.play('hop'); }
  });
}
