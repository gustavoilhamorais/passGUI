// catch: The Public Notice (spec §7.6). A throwable deck of seven placards that ends on the honest
// "real catch" card, then an "All checked" card. Drag (pointer/touch), the arrow keys on the deck,
// or the Back / Next buttons. Exit "card becomes page": the top card flips to its paper back
// (t 0 → .35), then that paper grows from the card's rect to the whole viewport (t .35 → the cover
// end), so the section ends on paper + grain for `yours`. The cover end is 1 minus the scene's exit
// tail (data-exit-tail: the body unpins and scrolls away for that last part of the exit), so the page
// is whole before the body moves. The exit is a pure function of the scene's --exit.

const TOTAL = 7;
const COMMIT_DX = 110;      // px: release past this and the card is thrown
const FLICK_V = 0.6;        // px/ms: ...or flick faster than this
const FLICK_DX = 30;        // ...once it has moved at least this far
const FLICK_WINDOW = 100;   // ms of pointer history the release velocity is measured over
const THROW_MS = 320;
const FLIP_END = 0.35;      // exit progress where the flipped card hands over to the growing page

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const inOut = (x) => (x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2);

export async function init(section, ctx) {
  const { t, motion, scenes, ui, chars } = ctx;
  const q = (s) => section.querySelector(s);
  const qa = (s) => [...section.querySelectorAll(s)];

  const deckEl = q('.catch__deck');
  const cards = qa('.deck > .card-placard');
  const doneEl = q('.card-placard--done');
  const stack = [...cards, doneEl];                       // index TOTAL is the "All checked" card
  const faces = stack.map((el) => el.querySelector('.card-placard__face'));
  const pos = stack.map(() => ({ x: 0, y: 0, r: 0 }));     // drag/throw offset of each face
  const counter = q('.catch__counter');
  const ticks = qa('.catch__ticks > span');
  const pile = q('.catch__pile');
  const minis = qa('.catch__mini');
  const stamp = q('.catch__stamp');
  const btnBack = q('[data-catch="back"]');
  const btnNext = q('[data-catch="next"]');
  const btnRestart = q('[data-catch="restart"]');
  const live = q('.catch__live');
  const sumLine = q('.catch__sum-line');
  const exitEl = q('.scene__exit');
  const flip = q('.catch__flip');
  const flipFront = q('.catch__flip-front');
  const page = q('.catch__page');

  // The counter is rendered here (Fraunces numerals in spans), so i18n.apply must leave it alone.
  counter.removeAttribute('data-i18n');
  counter.removeAttribute('data-i18n-vars');
  // Same for the mobile summary line: each item is a no-wrap span, so lines only break between items.
  sumLine.removeAttribute('data-i18n');

  // The deck is only a widget once this runs; without JS it stays a plain list of cards.
  deckEl.setAttribute('role', 'group');
  deckEl.setAttribute('aria-roledescription', t('catch.deck_roledesc'));
  deckEl.setAttribute('aria-label', t('catch.deck_label'));
  deckEl.tabIndex = 0;

  let n = 0;                  // cards checked so far; stack[n] is the top card
  const dirs = [];            // the side each thrown card left by (-1 | 1)
  let drag = null;
  let visible = false;
  let armed = false, geo = null, lastExit = 0;   // exit overlay state
  const timers = new Set();
  const later = (fn, ms) => { const id = setTimeout(() => { timers.delete(id); fn(); }, ms); timers.add(id); return id; };
  const reduced = () => motion.reduced;

  // ---- characters (optional: the stub has el === null) -------------------------------------------
  let pidge = null, pip = null;
  try {
    [pidge, pip] = await Promise.all([
      chars.mount(q('[data-char="pidge"]'), 'pidge', { size: 120, prop: 'tea letter' }),
      chars.mount(q('[data-char="pip"]'), 'pip', { size: 110, expression: 'worried', prop: 'hook' }),
    ]);
  } catch (e) { console.info('[passgui] catch: characters unavailable', e && e.message); }

  // ---- rendering ----------------------------------------------------------------------------------
  function setFace(i, x, y, r) {
    const p = pos[i], s = faces[i].style;
    p.x = x; p.y = y; p.r = r;
    s.setProperty('--x', `${x.toFixed(1)}px`);
    s.setProperty('--y', `${y.toFixed(1)}px`);
    s.setProperty('--r', `${r.toFixed(2)}deg`);
  }

  function layout() {
    stack.forEach((el, i) => {
      const d = i - n;
      const gone = d < 0;
      el.classList.toggle('is-gone', gone);
      el.classList.toggle('is-top', d === 0);
      el.classList.toggle('is-deep', d > 2);
      el.style.setProperty('--d', String(gone ? 0 : Math.min(d, 3)));
      el.style.zIndex = String(gone ? 30 : 20 - Math.min(d, 9));
      const hide = d !== 0;
      el.inert = hide;
      if (hide) el.setAttribute('aria-hidden', 'true'); else el.removeAttribute('aria-hidden');
    });
    ticks.forEach((s, i) => s.classList.toggle('is-on', i < n));
    btnBack.setAttribute('aria-disabled', String(n === 0));
    btnNext.setAttribute('aria-disabled', String(n >= TOTAL));
    syncChars();
    rearm();                                                // a deck change inside the exit: flip the new top card
  }

  function renderCounter(bump = false) {
    const frag = document.createDocumentFragment();
    for (const part of t('catch.counter').split(/(\{n\}|\{total\})/)) {
      if (part === '{n}' || part === '{total}') {
        const s = document.createElement('span');
        s.className = 'catch__num';
        s.textContent = String(part === '{n}' ? n : TOTAL);
        if (part === '{n}' && bump && !reduced()) s.classList.add('is-bump');
        frag.append(s);
      } else if (part) frag.append(part);
    }
    counter.replaceChildren(frag);
  }

  function renderPile(landing = -1) {
    const base = Math.max(0, n - 4);                       // at most 4 face-down cards show
    minis.forEach((m, k) => {
      const on = k < n && k >= base;
      m.classList.toggle('is-on', on);
      m.style.setProperty('--k', String(on ? k - base : 0));
      if (k === landing && on && !reduced()) { m.classList.remove('is-landing'); void m.offsetWidth; m.classList.add('is-landing'); }
      else if (!on) m.classList.remove('is-landing');
    });
    const had = pile.classList.contains('has-cards');
    pile.classList.toggle('has-cards', n > 0);
    if (!had && n > 0 && !reduced()) { stamp.classList.remove('is-stamping'); void stamp.offsetWidth; stamp.classList.add('is-stamping'); }
  }

  // "Sem cadastro · Sem mensalidade · …": each item is a no-wrap span ending in its separator, so lines break
  // only between items. The text stays identical to the string (the static markup in catch.html does the same
  // for no-JS).
  function renderSumLine() {
    const items = t('catch.sum_mobile').split(' · ');
    sumLine.replaceChildren(...items.flatMap((txt, k) => {
      const s = document.createElement('span');
      s.textContent = k < items.length - 1 ? `${txt} ·` : txt;   // no-wrap span (catch.css)
      return k < items.length - 1 ? [s, ' '] : [s];
    }));
  }

  let liveTimer = 0;
  function announce() {
    const msg = n >= TOTAL ? t('catch.done') : t('catch.live', { title: t(`catch.c${n + 1}.title`), n, total: TOTAL });
    live.textContent = '';
    clearTimeout(liveTimer);
    liveTimer = later(() => { live.textContent = msg; }, 60);
  }

  // ---- characters' reactions ------------------------------------------------------------------------
  let lastTop = -1, pipTimer = 0, sipTimer = 0;
  function syncChars() {
    if (n !== lastTop) {
      clearTimeout(pipTimer);
      if (pip && pip.el) {
        pip.expression('worried');
        // Card 7 on top: Pip is worried, then nods (happy + hop) once you've had a moment to read.
        if (n === TOTAL - 1) pipTimer = later(() => { pip.expression('happy'); pip.play('hop'); }, 1200);
      }
      lastTop = n;
    }
    syncSip();
  }
  function syncSip() {
    const want = n === 2 && visible && !motion.still && pidge && pidge.el;
    if (want && !sipTimer) {
      later(() => { if (sipTimer) pidge.sip(); }, 700);
      sipTimer = setInterval(() => pidge.sip(), 4000);
    } else if (!want && sipTimer) { clearInterval(sipTimer); sipTimer = 0; }
  }

  // ---- deck actions -------------------------------------------------------------------------------
  function offStage(i, dir) {
    const r = stack[i].getBoundingClientRect();
    return dir > 0 ? innerWidth - r.left + 120 : r.right + 120;
  }

  function throwTop(dir = 1) {
    if (n >= TOTAL) return;
    const i = n, face = faces[i];
    dirs[i] = dir;
    endDrag();
    if (reduced()) {
      // A 150 ms fade where it stands, then back to the centre while invisible.
      face.classList.remove('is-drag', 'is-throw', 'is-return');
      n++;
      layout(); renderCounter(true); renderPile(i); announce();
      focusDone();
      later(() => { if (i >= n) setFace(i, 0, 0, 0); }, 180);
      return;
    }
    const dist = offStage(i, dir);
    face.classList.remove('is-drag', 'is-return');
    face.classList.add('is-throw');
    setFace(i, dir * dist, pos[i].y + 40, dir * 34);
    n++;                                                    // re-index now: the stack rises during the throw
    layout(); renderCounter(true); announce();
    focusDone();
    later(() => renderPile(i), THROW_MS - 70);
    later(() => face.classList.remove('is-throw'), THROW_MS + 30);
  }

  // The last card went with "Next card": that button is now disabled, so hand focus to "Start over".
  function focusDone() {
    if (n >= TOTAL && document.activeElement === btnNext) btnRestart.focus({ preventScroll: true });
  }

  function bringBack() {
    if (n <= 0) return;
    endDrag();
    const i = n - 1, face = faces[i];
    n = i;
    if (reduced()) {
      face.classList.remove('is-drag', 'is-throw', 'is-return');
      setFace(i, 0, 0, 0);
      layout(); renderCounter(true); renderPile(); announce();
      return;
    }
    const dir = dirs[i] || 1;
    face.classList.remove('is-throw', 'is-return');
    face.classList.add('is-drag');                          // place it off-stage without a transition
    if (Math.abs(pos[i].x) < 40) setFace(i, dir * offStage(i, dir), 40, dir * 34);
    layout();
    void face.offsetWidth;
    face.classList.remove('is-drag');
    face.classList.add('is-return');
    setFace(i, 0, 0, 0);
    renderCounter(true); renderPile(); announce();
    later(() => face.classList.remove('is-return'), 520);
  }

  function restart() {
    endDrag();
    const prev = n;
    n = 0;
    if (reduced() || prev === 0) {
      faces.forEach((f, i) => { f.classList.remove('is-drag', 'is-throw', 'is-return'); setFace(i, 0, 0, 0); });
      layout();
    } else {
      // The thrown cards fly back in, the top three landing one after another.
      for (let i = 0; i < prev; i++) {
        const f = faces[i];
        f.classList.remove('is-throw', 'is-return');
        f.classList.add('is-drag');
        const dir = dirs[i] || 1;
        if (Math.abs(pos[i].x) < 40) setFace(i, dir * offStage(i, dir), 40, dir * 34);
      }
      layout();
      void deckEl.offsetWidth;
      for (let i = 0; i < prev; i++) {
        const f = faces[i];
        f.classList.remove('is-drag');
        f.classList.add('is-return');
        f.style.transitionDelay = i < 3 ? `${(2 - i) * 90}ms` : '0ms';
        setFace(i, 0, 0, 0);
      }
      later(() => faces.forEach((f) => { f.classList.remove('is-return'); f.style.transitionDelay = ''; }), 800);
    }
    renderCounter(true); renderPile(); announce();
    deckEl.focus({ preventScroll: true });                  // the restart button just became inert
  }

  // ---- pointer drag (mouse, pen, touch) ----------------------------------------------------------
  function endDrag(spring = false) {
    if (!drag) return;
    const d = drag;
    drag = null;
    try { d.face.releasePointerCapture(d.id); } catch { /* already released */ }
    if (spring) {
      d.face.classList.remove('is-drag');
      setFace(d.i, 0, 0, 0);                               // springs back with --ease-back (instant when reduced)
    }
  }

  deckEl.addEventListener('pointerdown', (e) => {
    if (drag || e.button !== 0 || !e.isPrimary || n >= TOTAL || section.hasAttribute('data-flip')) return;
    const face = faces[n];
    if (!face.contains(e.target) || e.target.closest('button, a')) return;
    drag = { id: e.pointerId, i: n, face, x0: e.clientX, y0: e.clientY, s: [{ x: e.clientX, t: e.timeStamp }] };
    try { face.setPointerCapture(e.pointerId); } catch { /* not capturable */ }
    face.classList.remove('is-throw', 'is-return');
    face.classList.add('is-drag');
    stack[n].classList.remove('is-nudge');
  });
  deckEl.addEventListener('pointermove', (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const dx = e.clientX - drag.x0, dy = (e.clientY - drag.y0) * 0.2;
    setFace(drag.i, dx, dy, clamp(dx * 0.08, -18, 18));
    drag.s.push({ x: e.clientX, t: e.timeStamp });
    while (drag.s.length > 2 && e.timeStamp - drag.s[0].t > FLICK_WINDOW) drag.s.shift();
  });
  const release = (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const dx = pos[drag.i].x;
    // The release is the last sample, so a drag that stopped before letting go measures ~0 px/ms.
    const s = drag.s;
    if (e.type === 'pointerup') s.push({ x: e.clientX, t: e.timeStamp });
    while (s.length > 2 && e.timeStamp - s[0].t > FLICK_WINDOW) s.shift();
    const a = s[0], b = s[s.length - 1];
    const v = b.t > a.t ? (b.x - a.x) / (b.t - a.t) : 0;
    const flick = Math.abs(v) > FLICK_V && Math.abs(dx) > FLICK_DX && Math.sign(v) === Math.sign(dx);
    if (e.type === 'pointerup' && (Math.abs(dx) > COMMIT_DX || flick)) throwTop(dx < 0 ? -1 : 1);
    else endDrag(true);
  };
  deckEl.addEventListener('pointerup', release);
  deckEl.addEventListener('pointercancel', release);
  deckEl.addEventListener('lostpointercapture', (e) => { if (drag && e.pointerId === drag.id) endDrag(true); });

  // ---- keyboard + buttons ---------------------------------------------------------------------------
  deckEl.addEventListener('keydown', (e) => {
    if (e.target !== deckEl || e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === 'ArrowRight') { e.preventDefault(); throwTop(1); }
    else if (e.key === 'ArrowLeft') { e.preventDefault(); bringBack(); }
  });
  btnNext.addEventListener('click', () => { if (btnNext.getAttribute('aria-disabled') !== 'true') throwTop(1); });
  btnBack.addEventListener('click', () => { if (btnBack.getAttribute('aria-disabled') !== 'true') bringBack(); });
  btnRestart.addEventListener('click', restart);

  // ---- first paint of the live deck -------------------------------------------------------------------
  layout();
  renderCounter();
  renderSumLine();
  renderPile();
  section.classList.add('is-live');

  // Deal the cards in when the deck first comes into view (motion allowed, not already on screen).
  const dr = deckEl.getBoundingClientRect();
  if (!motion.still && (dr.top > innerHeight || dr.bottom < 0)) {
    deckEl.classList.add('is-predeal');
    stack.forEach((el, i) => el.style.setProperty('--deal', String(Math.max(0, 2 - i))));
    ui.onVisible(deckEl, () => {
      deckEl.classList.add('is-dealing');
      void deckEl.offsetWidth;
      deckEl.classList.remove('is-predeal');
      later(() => {
        deckEl.classList.remove('is-dealing');
        // One gentle peek to the side says "this moves", unless the visitor already started.
        if (n === 0 && !drag && !motion.still) {
          stack[0].classList.add('is-nudge');
          later(() => stack[0].classList.remove('is-nudge'), 1300);
        }
      }, 1100);
    }, { threshold: 0.35, once: true });
  }

  ui.onVisible(section, (v) => { visible = v; syncSip(); });
  motion.on('change', () => { syncSip(); if (motion.still) deckEl.classList.remove('is-predeal'); });
  document.addEventListener('langchange', () => {
    renderCounter();
    renderSumLine();
    clearTimeout(liveTimer);
    live.textContent = '';                                  // drop the old-language message; no re-announce
    rearm();
  });

  // ---- exit: card becomes page --------------------------------------------------------------------
  // The resting box of a stacked card, ignoring any rise, deal or nudge still in flight.
  function restRect(el) {
    const s = el.style, keep = s.cssText;
    s.cssText = `${keep};transition:none;transform:none;translate:none;rotate:none;animation:none`;
    const r = el.getBoundingClientRect();
    s.cssText = keep;
    return r;
  }

  // Exit progress at which the page must cover the viewport: where the engine unpins the body.
  function coverEnd() {
    const it = scenes.list().find((x) => x.el === section);
    const tail = it && it.exitPx > 0 ? (it.tailPx || 0) / it.exitPx : 0;
    return clamp(1 - tail, FLIP_END + 0.3, 1);
  }

  function arm() {
    endDrag(true);
    const topEl = stack[Math.min(n, TOTAL)];
    const r = restRect(topEl);
    const o = exitEl.getBoundingClientRect();
    const rad = parseFloat(getComputedStyle(section).getPropertyValue('--card-r')) || 28;
    geo = { l: r.left - o.left, t: r.top - o.top, w: r.width, h: r.height, W: o.width, H: o.height, rad, end: coverEnd() };
    const clone = topEl.cloneNode(true);
    clone.className = topEl.className.replace(/\bis-(top|nudge|deep|gone)\b/g, '').trim();
    clone.removeAttribute('style');
    clone.querySelectorAll('[id]').forEach((el) => el.removeAttribute('id'));
    const cf = clone.querySelector('.card-placard__face');
    cf.removeAttribute('style');
    cf.classList.remove('is-drag', 'is-throw', 'is-return');
    clone.inert = true;
    flipFront.replaceChildren(clone);
    const s = flip.style;
    s.left = `${geo.l}px`; s.top = `${geo.t}px`; s.width = `${geo.w}px`; s.height = `${geo.h}px`;
    page.style.backgroundPosition = `${geo.l}px ${geo.t}px`;   // the grain continues from the card's back
    section.setAttribute('data-flip', '');
    armed = true;
  }

  function disarm() {
    armed = false;
    flip.classList.remove('is-on');
    flipFront.replaceChildren();
    page.style.visibility = 'hidden';
    page.style.clipPath = '';
    section.removeAttribute('data-flip');
  }

  function rearm() {
    if (armed) { disarm(); arm(); paint(lastExit); }
  }

  function paint(x) {
    lastExit = x;
    if (x < FLIP_END) {
      const f = x / FLIP_END;
      const lift = 1 + 0.04 * Math.sin(Math.PI * f);
      flip.style.transform = `perspective(1200px) scale(${lift.toFixed(4)}) rotateY(${(inOut(f) * 180).toFixed(2)}deg)`;
      flip.style.setProperty('--shade', (Math.sin(Math.PI * f) * 0.9).toFixed(3));
      flip.classList.add('is-on');
      page.style.visibility = 'hidden';
    } else {
      flip.classList.remove('is-on');
      const g = geo;
      const k = 1 - inOut(clamp((x - FLIP_END) / (g.end - FLIP_END)));
      const px = (v) => `${(v * k).toFixed(1)}px`;
      page.style.clipPath = `inset(${px(g.t)} ${px(g.W - g.l - g.w)} ${px(g.H - g.t - g.h)} ${px(g.l)} round ${px(g.rad)})`;
      page.style.visibility = 'visible';
    }
  }

  scenes.observe(section, ({ exit }) => {
    if (exit > 0 && !motion.reduced) { if (!armed) arm(); paint(exit); }
    else if (armed) disarm();
  });
  scenes.on('layout', rearm);
}
