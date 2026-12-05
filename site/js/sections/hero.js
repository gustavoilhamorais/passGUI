// hero: The Square (spec §7.1). The HTML/CSS already show the whole hero (no-JS, reduced); this
// module adds the per-OS call to action, Pip (appear, cursor tracking, wave, squash, key turn),
// the warm shader halo on his face, pointer parallax on the app window, and the iris centre for
// the "keyhole iris" exit. The exit itself is CSS, a pure function of --exit (see hero.css).
import { CONFIG } from '../config.js';

const ICONS = { download: 'i-download', mac: 'i-apple', where: 'i-monitor', share: 'i-share-2', unknown: 'i-download' };
const TURN_AT = 0.12;    // exit progress at which Pip turns his key (one-shot, re-armed at 0)
const SETTLED = 0.25;    // exit progress at which the window is face-on (iris centre stops moving)

export async function init(section, ctx) {
  const { scenes, motion, t, ui, os } = ctx;
  const $ = (s) => section.querySelector(s);
  const stacked = matchMedia('(max-width: 1023.98px)');
  const win = $('.hero__window');
  const pipBox = $('.hero__pip');
  const face = $('.hero__face');
  const bubble = $('.hero__bubble');
  const exitLayer = $('.scene__exit');
  const secondary = $('.hero__secondary');
  const arm = $('.hero__arm');

  // ---- call to action (spec §4.8) ------------------------------------------------------------
  const cta = os.resolveCTA();
  let primary = $('[data-cta-primary]');
  if (cta.action === 'share') {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = primary.className;
    b.setAttribute('data-cta-primary', '');
    b.append(...primary.childNodes);
    primary.replaceWith(b);
    primary = b;
    b.addEventListener('click', () => { ui.share(); });
  } else {
    if (cta.hrefKey) {
      primary.setAttribute('data-href', cta.hrefKey);
      primary.setAttribute('href', CONFIG[cta.hrefKey] || cta.href);
      primary.setAttribute('rel', 'noopener');
    } else {
      primary.setAttribute('href', cta.href || '#download');
    }
  }
  primary.querySelector('use')?.setAttribute('href', '#' + (ICONS[cta.kind] || ICONS.unknown));
  const label = primary.querySelector('[data-i18n]');
  label.setAttribute('data-i18n', cta.labelKey);
  const microSpan = $('.hero__micro [data-i18n]');
  microSpan.setAttribute('data-i18n', cta.microKey);
  if (cta.altKey) {
    const a = document.createElement('a');
    a.setAttribute('data-href', cta.altHrefKey);
    a.setAttribute('href', CONFIG[cta.altHrefKey] || cta.altHref);
    a.setAttribute('rel', 'noopener');
    a.setAttribute('data-i18n', cta.altKey);
    microSpan.after(' ', a);
  }
  let armOn = false;
  const renderText = () => {
    label.textContent = t(cta.labelKey);
    microSpan.textContent = t(cta.microKey);
    const alt = $('.hero__micro a[data-i18n]');
    if (alt) alt.textContent = t(alt.getAttribute('data-i18n'));
    // "Try it on this page ↓": the arrow is decoration, keep it out of the accessible name
    secondary?.setAttribute('aria-label', t('hero.cta_secondary').replace(/\s*[↓→]\s*$/, ''));
    if (armOn) renderArm();
  };
  function renderArm() {
    const note = t('cta.arm_note'), link = t('hero.arm_link');
    const i = note.indexOf(link);
    const a = document.createElement('a');
    a.setAttribute('data-href', 'SOURCE_BUILD_URL');
    a.setAttribute('href', CONFIG.SOURCE_BUILD_URL);
    a.setAttribute('rel', 'noopener');
    if (i < 0) { a.textContent = note; arm.replaceChildren(a); }
    else { a.textContent = link; arm.replaceChildren(note.slice(0, i), a, note.slice(i + link.length)); }
    arm.hidden = false;
  }
  renderText();
  if (cta.os === 'linux') os.arch().then((a) => { if (a === 'arm') { armOn = true; renderArm(); } });
  section.setAttribute('data-cta', cta.kind);

  // ---- Pip -----------------------------------------------------------------------------------
  let pointerMoved = false;
  const st0 = scenes.state(section);
  const startShown = motion.reduced || (st0 && (st0.exit > 0 || st0.phase === 'post'));
  let pip = null;
  try {
    pip = await ctx.chars.mount(pipBox, 'pip', { size: 150, pose: 'sit', expression: 'happy', track: true, hidden: !startShown });
  } catch (e) {
    console.info('[passgui] hero: Pip failed to mount', e);
  }
  const pipOk = !!(pip && pip.el);
  if (!pipOk) pipBox.classList.add('is-empty');
  const radius = () => (stacked.matches ? 0.24 : 0.32) * innerHeight;
  ctx.shader?.setFocus?.(face, radius);

  if (pipOk && !startShown) {
    ui.onVisible(pipBox, () => {
      setTimeout(async () => {
        await pip.play('appear');
        ctx.shader?.pulse?.();
        // a host's glance at the door: Pip looks at the CTA for a moment (until the pointer moves)
        if (motion.still || pointerMoved || lastExit > 0) return;
        const r = primary.getBoundingClientRect();
        pip.lookAt(r.left + r.width * 0.6, r.top + r.height / 2);
        setTimeout(() => { if (!pointerMoved) pip.lookAt(null); }, 1700);
      }, 140);
    }, { once: true, threshold: 0.4 });
  }

  // speech bubble
  let bubbleKey = null, bubbleTimer = 0;
  const showBubble = (key, ms) => {
    clearTimeout(bubbleTimer);
    bubbleKey = key;
    bubble.textContent = t(key);
    requestAnimationFrame(() => bubble.classList.add('is-in'));
    if (ms) bubbleTimer = setTimeout(hideBubble, ms);
  };
  const hideBubble = () => {
    clearTimeout(bubbleTimer);
    bubbleKey = null;
    bubble.classList.remove('is-in');
    bubbleTimer = setTimeout(() => { if (!bubbleKey) bubble.textContent = ''; }, motion.reduced ? 0 : 260);
  };

  // wave while a CTA is hovered or focused
  let waveOff = 0;
  const waveOn = () => {
    if (!pipOk || section.classList.contains('is-covered')) return;
    clearTimeout(waveOff);
    pip.el.classList.add('hero-wave');
    if (bubbleKey !== 'bubble.hero.pip_hi') showBubble('bubble.hero.pip_hi');
  };
  const waveStop = () => {
    if (!pipOk) return;
    clearTimeout(waveOff);
    waveOff = setTimeout(() => {
      pip.el.classList.remove('hero-wave');
      if (bubbleKey === 'bubble.hero.pip_hi') hideBubble();
    }, 260);
  };
  for (const el of [primary, secondary].filter(Boolean)) {
    el.addEventListener('pointerenter', (e) => { if (e.pointerType !== 'touch') waveOn(); });
    el.addEventListener('pointerleave', waveStop);
    el.addEventListener('focus', () => { if (el.matches(':focus-visible')) waveOn(); });
    el.addEventListener('blur', waveStop);
  }

  // a poke: squash + the shader's splash ring
  if (pipOk) {
    pipBox.addEventListener('click', () => {
      if (section.classList.contains('is-covered')) return;
      pip.play('squash');
      ctx.shader?.pulse?.();
      showBubble('bubble.hero.pip_poke', 1900);
    });
  }

  // ---- exit: key turn, iris centre -------------------------------------------------------------
  let turned = !!(st0 && st0.exit >= TURN_AT);
  let measuredAt = -1;      // exit value at the last iris measurement (-1: never)
  let lastExit = st0 ? st0.exit : 0;
  const measureIris = (exit) => {
    // reads first
    const f = face.getBoundingClientRect();
    const o = exitLayer.getBoundingClientRect();
    const W = exitLayer.clientWidth || innerWidth;
    const H = exitLayer.clientHeight || innerHeight;
    let x = f.left + f.width / 2 - o.left, y = f.top + f.height / 2 - o.top;
    if (!f.width && !f.height && !f.left && !f.top) { x = W * 0.7; y = H * 0.4; }
    const R = Math.hypot(Math.max(x, W - x), Math.max(y, H - y)) + 4;
    // then writes
    section.style.setProperty('--ix', x.toFixed(1) + 'px');
    section.style.setProperty('--iy', y.toFixed(1) + 'px');
    section.style.setProperty('--rmaxn', R.toFixed(1));
    if (measuredAt < 0) section.setAttribute('data-iris', '');
    measuredAt = exit;
  };
  scenes.observe(section, ({ exit }) => {
    lastExit = exit;
    if (exit <= 0) turned = false;
    else if (exit >= TURN_AT && !turned) {
      turned = true;
      if (pipOk) pip.play('turn');
      ctx.shader?.pulse?.();
      hideBubble();
      if (pipOk) pip.el.classList.remove('hero-wave');
    }
    // the window still moves until SETTLED; the iris is ~2px wide until then, so following it is invisible
    if (exit > 0 && (measuredAt < SETTLED || exit <= SETTLED + 0.01)) measureIris(exit);
    section.classList.toggle('is-exiting', exit > 0 && exit < 1);
    section.classList.toggle('is-covered', exit >= SETTLED);
  });
  scenes.on('layout', () => { measuredAt = -1; if (lastExit > 0) measureIris(lastExit); });

  // Keyboard focus coming back into the faded copy is handled by the site-wide focus guard in scenes.js.

  // ---- pointer parallax on the window (±3°, eased ~0.4 s) ------------------------------------
  let tx = 0, ty = 0, cx = 0, cy = 0, raf = 0, lastT = 0, visible = true;
  const tick = (now) => {
    const dt = lastT ? Math.min(64, now - lastT) : 16;
    lastT = now;
    const k = 1 - Math.exp(-dt / 110);
    cx += (tx - cx) * k;
    cy += (ty - cy) * k;
    const done = Math.abs(tx - cx) < 0.005 && Math.abs(ty - cy) < 0.005;
    if (done) { cx = tx; cy = ty; }
    win.style.setProperty('--pry', cx.toFixed(3));
    win.style.setProperty('--prx', cy.toFixed(3));
    if (done) { raf = 0; lastT = 0; } else raf = requestAnimationFrame(tick);
  };
  const kick = () => { if (!raf) raf = requestAnimationFrame(tick); };
  const settle = () => { tx = 0; ty = 0; kick(); };
  addEventListener('pointermove', (e) => {
    if (e.pointerType !== 'touch') pointerMoved = true;
    if (e.pointerType === 'touch' || motion.still || !visible || stacked.matches || lastExit >= SETTLED) return;
    tx = ((e.clientX / innerWidth) * 2 - 1) * 3;    // rotateY: right side follows the pointer
    ty = -((e.clientY / innerHeight) * 2 - 1) * 3;  // rotateX
    kick();
  }, { passive: true });
  document.documentElement.addEventListener('pointerleave', settle);
  ui.onVisible(section, (v) => { visible = v; if (!v) settle(); });
  motion.on('change', ({ still }) => {
    if (still) {
      tx = ty = cx = cy = 0;
      win.style.removeProperty('--pry');
      win.style.removeProperty('--prx');
      if (pipOk) pip.el.classList.remove('hero-wave');
      hideBubble();
    }
  });
  stacked.addEventListener?.('change', settle);

  // ---- language ----------------------------------------------------------------------------------
  document.addEventListener('langchange', () => {
    renderText();
    if (bubbleKey) bubble.textContent = t(bubbleKey);
  });
}
