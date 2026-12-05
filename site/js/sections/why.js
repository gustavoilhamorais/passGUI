// why: "The Inscription" (spec §7.2). Splits the five manifesto lines into word spans for the CSS
// karaoke fill (a pure function of --hold), lets Pip glance at the newest lit word, and drives the
// exit (spec §8 why → how): the l5 highlight peels off as a brass thread that stretches to 72% of
// the viewport, then the paper drains upward behind a sine edge, onto the ink shader (how's mood).
import { ease, seg, lerp } from '../ui.js';

const KEYS = ['why.l1', 'why.l2', 'why.l3', 'why.l4', 'why.l5'];
const BEAT = 0.8;          // a breath between lines, in word slots
const THREAD_Y = 0.72;     // how's rail height (spec §7.3)
const TAU = Math.PI * 2;

/** "Some [[very nice]] words." → [{ segs: [[text, hl], …], spaceHl, glue }] (spaceHl: the space after it is
 *  highlighted; glue: that space is a no-break space, so the next word stays on the same row). */
function parse(str) {
  const words = [];
  let cur = null, hl = false;
  for (let i = 0; i < str.length;) {
    if (str.startsWith('[[', i)) { hl = true; i += 2; continue; }
    if (str.startsWith(']]', i)) { hl = false; i += 2; continue; }
    const ch = str[i++];
    if (/\s/.test(ch)) {
      if (cur) { words.push({ segs: cur, spaceHl: hl, glue: ch === '\u00a0' }); cur = null; }
      continue;
    }
    if (!cur) cur = [];
    const last = cur[cur.length - 1];
    if (last && last[1] === hl) last[0] += ch; else cur.push([ch, hl]);
  }
  if (cur) words.push({ segs: cur, spaceHl: false, glue: false });
  return words;
}

/** Word spans for one line (same markup as the static English in index.html #why). */
function build(words) {
  const frag = document.createDocumentFragment();
  words.forEach((w, k) => {
    const last = k === words.length - 1;
    const segs = w.segs.map((s) => [...s]);
    const sp = w.glue ? '\u00a0' : ' ';
    const innerSpace = !last && w.spaceHl && segs[segs.length - 1][1];
    if (innerSpace) segs[segs.length - 1][0] += sp;
    const span = document.createElement('span');
    span.className = 'w';
    for (const [text, isHl] of segs) {
      if (isHl) {
        const h = document.createElement('span');
        h.className = 'hl';
        h.textContent = text;
        span.append(h);
      } else span.append(text);
    }
    frag.append(span);
    if (!last && !innerSpace) frag.append(sp);
  });
  return frag;
}

export function init(section, ctx) {
  const { scenes, motion, t, i18n } = ctx;
  const linesEl = section.querySelector('.why__lines');
  const lineEls = [...section.querySelectorAll('.why__line')];
  const cut = section.querySelector('.scene__cut');
  const body = section.querySelector('.scene__body');
  const overlay = section.querySelector('.scene__exit');
  const thread = section.querySelector('.why__thread');
  const seam = section.querySelector('.why__seam');
  const seamPaths = seam ? [...seam.querySelectorAll('path')] : [];
  const pipHost = section.querySelector('.why__pip');
  const coda = section.querySelector('.why__coda');
  if (!linesEl || lineEls.length !== 5 || !cut || !overlay) return;

  let words = [];          // [{ el, i }] in reading order
  let N = 28.2;
  let st = { enter: 0, hold: 0, exit: 0, phase: 'pre', V: innerHeight };

  // ---- split ---------------------------------------------------------------------------------
  function render() {
    let o = 0;
    words = [];
    KEYS.forEach((key, li) => {
      const line = lineEls[li];
      const text = line.querySelector('.why__text');
      const parsed = parse(t(key));
      text.replaceChildren(build(parsed));
      line.style.setProperty('--o', String(+o.toFixed(2)));
      line.style.setProperty('--len', String(parsed.length));
      text.querySelectorAll(':scope > .w').forEach((el, k) => words.push({ el, i: o + k }));
      o += parsed.length + (li < KEYS.length - 1 ? BEAT : 0);
    });
    N = +o.toFixed(2);
    splitCoda();
    linesEl.style.setProperty('--n', String(N));
    section.setAttribute('data-split', i18n.lang);
    measured = false;
    glanceAt = -2;
  }

  // The coda's first sentence gets its own line (i18n.apply has already set the plain text).
  function splitCoda() {
    if (!coda) return;
    const full = t('why.coda');
    const m = /^(.+?[.!?])\s+([\s\S]+)$/.exec(full);
    if (!m) { coda.textContent = full; return; }
    const a = document.createElement('span');
    a.className = 'why__coda-a';
    a.textContent = m[1];
    coda.replaceChildren(a, ' ' + m[2]);
  }

  // ---- Pip: reads, glances at the newest lit word, hops when the sentence lands --------------
  let pip = null, glanceAt = -2, glanceT = 0, glanceTimer = 0, hopArmed = false, grin = false;
  if (pipHost && ctx.chars?.mount) {
    ctx.chars.mount(pipHost, 'pip', { size: 84, pose: 'read', expression: 'happy', blink: true })
      .then((c) => { pip = c && c.el ? c : null; hopArmed = st.hold < 0.9; hop(); glance(true); })
      .catch(() => { pip = null; });
  }
  function litIndex() {
    const x = st.hold * 1.15 * N;
    if (x <= 0.05 || x >= N + 0.4) return -1;           // before the first word / all read: back to the book
    let idx = -1;
    for (let k = 0; k < words.length; k++) if (words[k].i < x - 0.05) idx = k;
    return idx;
  }
  function glance(force) {
    if (!pip) return;
    const idx = st.phase === 'exit' || st.phase === 'post' ? -1 : litIndex();
    if (idx === glanceAt && !force) return;
    const now = performance.now();
    const wait = 250 - (now - glanceT);
    if (wait > 0 && !force) {                            // ≤ 4 per second, trailing call keeps the last one
      if (!glanceTimer) glanceTimer = setTimeout(() => { glanceTimer = 0; glance(); }, wait);
      return;
    }
    glanceT = now;
    glanceAt = idx;
    if (idx < 0) { pip.lookAt(null); return; }
    const r = words[idx].el.getBoundingClientRect();
    pip.lookAt(r.left + r.width / 2, r.top + r.height / 2);
  }
  function hop() {
    if (!pip) return;
    const done = st.hold >= 0.9;                         // the sentence has landed: a grin (state) …
    if (done !== grin) { grin = done; pip.expression(done ? 'grin' : 'happy'); }
    if (st.hold <= 0) hopArmed = true;                   // … and one hop (one-shot, re-armed at progress 0)
    else if (hopArmed && done && !motion.reduced) { hopArmed = false; pip.play('hop'); }
  }

  // ---- exit geometry (measured lazily, once per arm / layout) ---------------------------------
  let measured = false, W = 0, VH = 0, off = 0, r0 = null;
  function measure() {
    const ov = overlay.getBoundingClientRect();
    W = ov.width || innerWidth;
    VH = ov.height || st.V;
    off = Math.max(0, (body?.offsetHeight || VH) - VH);
    const hls = lineEls[4].querySelectorAll('.hl');
    const hl = hls[hls.length - 1];
    section.querySelector('.hl.is-src')?.classList.remove('is-src');
    if (hl) {
      hl.classList.add('is-src');                        // its brass swipe hands over to the thread
      const rs = hl.getClientRects();
      const r = rs[rs.length - 1] || hl.getBoundingClientRect();
      const top = r.top - ov.top + r.height * 0.6, h = r.height * 0.4;
      r0 = { l: r.left - ov.left, r: r.right - ov.left, cy: top + h / 2, h };
    } else r0 = { l: W * 0.4, r: W * 0.6, cy: VH * 0.62, h: 6 };
    measured = true;
  }

  // ---- thread: from the l5 highlight to a full-width line at 72% ------------------------------
  function drawThread(tt) {
    if (!thread) return;
    if (tt <= 0) { thread.style.opacity = '0'; return; }
    const k = ease.inOut(seg(tt, 0, 0.3));
    const kh = ease.outCubic(seg(tt, 0, 0.16));
    const L = lerp(r0.l, 0, k), R = lerp(r0.r, W, k);
    const cy = lerp(r0.cy, THREAD_Y * VH, k), h = lerp(r0.h, 6, kh);
    thread.style.transform = `translate3d(0,${(cy - 3).toFixed(2)}px,0) scaleY(${(h / 6).toFixed(3)})`;
    const g = 14 * k;                                    // room for the glow once it is a thread
    thread.style.clipPath = `inset(${-g.toFixed(1)}px ${Math.max(-g, W - R - g).toFixed(1)}px ${-g.toFixed(1)}px ${Math.max(-g, L - g).toFixed(1)}px round ${(3 + g).toFixed(1)}px)`;
    thread.style.opacity = (lerp(0.55, 1, seg(tt, 0, 0.12)) * (1 - seg(tt, 0.9, 1))).toFixed(3);
  }

  // ---- tide: the paper drains upward behind a sine edge -----------------------------------------
  let phi = 0;
  function edge(e) {
    const A = 14, B = 5, M = A + B + 1;
    const base = -M + (VH + 2 * M) * (1 - e);
    const step = W > 900 ? 18 : 12;
    const pts = [];
    for (let x = 0; x <= W + step - 1; x += step) {
      const xx = Math.min(x, W);
      pts.push([xx, base + A * Math.sin((TAU * xx) / 360 + phi) + B * Math.sin((TAU * xx) / 150 - 1.6 * phi + 1)]);
    }
    return pts;
  }
  function drawTide(tt) {
    const u = seg(tt, 0.25, 1);
    if (u <= 0) {
      cut.style.clipPath = '';
      if (seam) seam.style.opacity = '0';
      return;
    }
    const pts = edge((1 - Math.cos(Math.PI * u)) / 2);
    let clip = `M0 -2H${W.toFixed(1)}`;
    for (let k = pts.length - 1; k >= 0; k--) clip += `L${pts[k][0].toFixed(1)} ${(pts[k][1] + off).toFixed(1)}`;
    cut.style.clipPath = `path('${clip}Z')`;
    if (seam) {
      let d = '';
      for (let k = 0; k < pts.length; k++) d += `${k ? 'L' : 'M'}${pts[k][0].toFixed(1)} ${pts[k][1].toFixed(1)}`;
      for (const p of seamPaths) p.setAttribute('d', d);
      seam.style.opacity = (seg(u, 0, 0.05) * (1 - seg(tt, 0.92, 1))).toFixed(3);
    }
  }

  function drawExit() {
    const tt = motion.reduced ? 0 : st.exit;
    if (tt <= 0) {
      section.classList.remove('is-peeled');
      drawThread(0);
      drawTide(0);
      measured = false;                                 // re-arm: re-measure on the next exit
      return;
    }
    if (!measured) measure();
    section.classList.add('is-peeled');
    drawThread(tt);
    drawTide(tt);
  }

  // phase of the wave: drifts 1.2 rad/s while the tide runs (frozen when paused or reduced)
  let raf = 0, lastTs = 0;
  const flowing = () => st.phase === 'exit' && st.exit > 0.25 && st.exit < 1 && !motion.still && !document.hidden;
  function loop(ts) {
    raf = 0;
    if (!flowing()) { lastTs = 0; return; }
    const dt = lastTs ? Math.min(0.05, (ts - lastTs) / 1000) : 0;
    lastTs = ts;
    phi = (phi + 1.2 * dt) % (TAU * 100);
    drawTide(st.exit);
    raf = requestAnimationFrame(loop);
  }
  function kick() { if (!raf && flowing()) raf = requestAnimationFrame(loop); }

  // ---- wiring --------------------------------------------------------------------------------
  function update(s) {
    st = s;
    drawExit();
    glance();
    hop();
    kick();
  }

  render();
  scenes.observe(section, update);
  scenes.on('layout', () => { measured = false; if (st.exit > 0) drawExit(); });
  document.addEventListener('langchange', () => { render(); drawExit(); glance(true); });
  motion.on('change', () => { drawExit(); kick(); });
  document.fonts?.ready?.then(() => { measured = false; if (st.exit > 0) drawExit(); });
}
