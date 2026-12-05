/* shader.js: "Brass light on ink", the fixed WebGL2 background behind the page (spec §5).
   init(ctx) → { setFocus(x, y, rPx) | setFocus(el, rPx) | setFocus(null), clearFocus(el?), pulse(), ready, mode, stats(), debug(o) }
   Moods: warm · ink · gallery · brass · night. Paper sections are CSS; the GPU sleeps under them.
   [data-shader-cover] on an opaque, full-width element inside a shader section: once such covers hide
   all of that section's on-screen slice during its exit/post, the GPU sleeps there too.
   QA params: ?gl=0 (CSS underlay), ?shaderdebug=1 (luminance heatmap), ?shaderscale=0.5 (fixed scale),
   ?shaderstill=1 (low-power still mode). */

const MOODS = ['warm', 'ink', 'gallery', 'brass', 'night'];
const MI = { warm: 0, ink: 1, gallery: 2, brass: 3, night: 4 };
const SHAPES = { noise: 0, flood: 1, slot: 2 };
// §5.3, OKLCH per mood: base0, base1, accent, extra
const PAL = [
  [[.148, .012, 264], [.207, .013, 264], [.40, .095, 75], [.81, .135, 78]],
  [[.148, .012, 264], [.190, .013, 264], [.34, .075, 75], [.81, .135, 78]],
  [[.125, .011, 264], [.165, .012, 264], [.30, .05, 75], [.75, .06, 80]],
  [[.80, .13, 78], [.70, .13, 68], [.90, .09, 86], [.62, .12, 66]],
  [[.12, .011, 264], [.16, .012, 264], [.30, .07, 70], [.95, .02, 85]],
];
// warp, veins, specular, flow speed
const PAR = [[1.8, .85, .18, .040], [1.4, .60, .12, .030], [1.0, .15, .06, .010], [.8, 0, .25, 0], [1.0, .10, .04, .005]];
const SEAM = [.81, .135, 78];

/** OKLCH → gamma-encoded sRGB 0..1 (Björn Ottosson's OKLab matrices), clamped to gamut. */
export function oklchToSrgb(L, C, h) {
  const a = C * Math.cos(h * Math.PI / 180), b = C * Math.sin(h * Math.PI / 180);
  const l = (L + .3963377774 * a + .2158037573 * b) ** 3;
  const m = (L - .1055613458 * a - .0638541728 * b) ** 3;
  const s = (L - .0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + .2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - .3413193965 * s,
    -.0041960863 * l - .7034186147 * m + 1.707614701 * s,
  ].map(c => { c = Math.min(1, Math.max(0, c)); return c <= .0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - .055; });
}

const VS = `#version 300 es
void main(){vec2 p=vec2(gl_VertexID<<1&2,gl_VertexID&2);gl_Position=vec4(p*2.-1.,0.,1.);}`;

const FS = `#version 300 es
precision highp float;
uniform vec2 uRes,uPointer;uniform float uTime,uMix,uPulse;uniform int uMoodA,uMoodB,uShape,uDebug;
uniform vec4 uOrigin;uniform vec3 uFocus,uSeam;uniform vec3 uPal[20];uniform vec4 uPar[5];
out vec4 o;
vec2 uv,P;float asp;
float h12(vec2 p){vec3 q=fract(p.xyx*.1031);q+=dot(q,q.yzx+33.33);return fract((q.x+q.y)*q.z);}
float vn(vec2 p){vec2 i=floor(p),f=fract(p),u=f*f*f*(f*(f*6.-15.)+10.);
return mix(mix(h12(i),h12(i+vec2(1,0)),u.x),mix(h12(i+vec2(0,1)),h12(i+1.),u.x),u.y);}
const mat2 R=mat2(1.6,1.2,-1.2,1.6);
float fbm(vec2 p){float v=0.,a=.5;for(int i=0;i<4;i++){v+=a*vn(p);p=R*p;a*=.5;}return v;}
float ss(float a,float b,float x){return smoothstep(a,b,x);}
float glint(float f,float sh){
vec3 n=normalize(vec3(-vec2(dFdx(f),dFdy(f))*uRes.y*.07,1.));
vec3 L=normalize(vec3((uPointer-uv)*vec2(asp,1.),.55));
return pow(max(dot(reflect(-L,n),vec3(0,0,1)),0.),sh);}
float dots(vec2 g,float dens,float rad,float seed,out float rnd){
vec2 id=floor(g),fp=fract(g)-.5;float aa=fwidth(g.x)*.8;
rnd=h12(id+seed+9.1);vec2 off=(vec2(h12(id+seed+1.7),h12(id+seed+4.3))-.5)*.6;
return step(h12(id+seed),dens)*(1.-ss(rad,rad+aa,length(fp-off)));}
float beam(vec2 a){float x=abs(uv.x-a.x)/(a.y-uv.y+.05);return exp(-x*x/.011);}
vec3 C(int m,int k){return uPal[m*4+k];}
vec3 lin(vec3 c){return mix(c/12.92,pow((c+.055)/1.055,vec3(2.4)),step(.04045,c));}
vec3 enc(vec3 l){return mix(l*12.92,1.055*pow(l,vec3(1./2.4))-.055,step(.0031308,l));}
vec3 mood(int m,out float halo){
halo=0.;vec4 k=uPar[m];vec3 b0=C(m,0),b1=C(m,1),ac=C(m,2),ex=C(m,3),c;
float vg=ss(.3,1.15,length((uv-vec2(.56,.52))*vec2(asp*.75,1.)));
if(m==3){
vec2 q=vec2(vn(P*.9),vn(P*.9+vec2(5.2,1.3)));
float f=fbm(P+k.x*q),b=fbm(vec2(P.x*.15,P.y*6.));
float fine=.6*vn(vec2(P.x*1.3,P.y*88.))+.4*vn(vec2(P.x*2.9+9.,P.y*171.));
c=mix(b1,b0,ss(.15,.85,uv.y*.6+b*.5))*(.97+.06*fine);
vec2 cc=(uv-vec2(.5,.55))*vec2(asp,1.);float r=length(cc),th=atan(cc.y,cc.x);
float pe=.5+.5*cos(th*6.),w1=r*26.+(.45+.2*pe)*sin(th*12.),w2=r*26.-(.45+.2*pe)*sin(th*12.);
float fw=fwidth(r*26.)*1.2+.002;
float line=max(1.-ss(0.,.045+fw,abs(fract(w1)-.5)),1.-ss(0.,.045+fw,abs(fract(w2)-.5)));
line*=(1.-ss(.16,.6,r))*ss(.03,.09,r);
c=mix(c,ex,line*.13);
vec2 dp=(uv-uPointer)*vec2(asp,1.);
float sh=exp(-dp.x*dp.x/.035-dp.y*dp.y/.45)*(.7+.6*fine);
return c*(1.-.08*vg)+ac*(sh*.75+glint(f,12.)*.3)*k.z;}
vec2 fl=m==1?vec2(uTime*k.w,0.):vec2(0.,-uTime*k.w);
vec2 q=vec2(fbm(P+fl),fbm(P+vec2(5.2,1.3)+fl));
float f=fbm(P+k.x*q),s=glint(f,20.),rnd;
if(m<=1){
float fw=fwidth(f),bd=min(abs(f-.42),abs(f-.6));
float rib=exp(-bd*bd/(.0011+fw*fw*2.5)),glow=exp(-bd*10.),core=exp(-bd*bd/(.00012+fw*fw*1.5));
float msk=k.y*ss(.38,.78,q.y);
vec3 cl=mix(lin(mix(b0,b1,ss(.2,.8,f))),lin(ac),msk*(.4*glow+.6*rib));
cl+=lin(ex)*(msk*core*.03+s*k.z*.3);
c=enc(cl*(1.-.45*vg));
if(m==0&&uFocus.z>0.){
float d=length((uv-uFocus.xy)*vec2(asp,1.)),r=uFocus.z;
halo=exp(-d*d/(r*r));c+=ex*halo*.35;
float rd=abs(d-r*(.6+1.2*uPulse));
c+=ex*((1.-ss(0.,.006,rd))*.5+exp(-rd*rd/.0009)*.12)*ss(0.,.06,uPulse)*(1.-uPulse);}
}else if(m==2){
c=mix(b0,b1,f*.6);
float w=max(beam(vec2(.3,1.06)),beam(vec2(.7,1.06)))*(.7+.3*uv.y)*(.65+.7*f);
c=enc(mix(lin(c),lin(ac),min(w,1.)*.55)+lin(ex)*w*w*.02);
c*=1.-.25*vg;
float du=dots(P*38.-vec2(0.,uTime*.02*38.),.03,.09,0.,rnd);
c+=ex*du*(.08+.92*w)*(.45+.55*sin(uTime*1.3+rnd*40.))*(.4+.6*fract(rnd*7.13));
}else{
c=mix(b0,b1,f*.5);
c=mix(c,ac,(1.-ss(0.,.35,uv.y))*(.42+.26*f));
c*=1.-.2*vg;
float st=dots(P*60.,.03,.07,11.,rnd);
c+=ex*st*(.5+.5*sin(uTime*2.+rnd*6.283))*(.18+.82*pow(fract(rnd*7.13),3.));}
return c;}
float okL(vec3 l){vec3 m=vec3(dot(l,vec3(.4122214708,.5363325363,.0514459929)),dot(l,vec3(.2119034982,.6806995451,.1073969566)),dot(l,vec3(.0883024619,.2817188376,.6299787005)));
return dot(pow(max(m,0.),vec3(1./3.)),vec3(.2104542553,.793617785,-.0040720468));}
vec2 lim(int m,float halo){return m==3?vec2(.66,.92):vec2(0.,mix(.48,.62,halo));}
vec3 cap(vec3 c,vec2 r){
vec3 l=lin(max(c,0.));float L=okL(l),t=L,kh=r.y-.05,kl=r.x+.04;
if(t>kh)t=kh+.05*(1.-exp(-(t-kh)/.05));
if(r.x>0.&&t<kl)t=kl-.04*(1.-exp(-(kl-t)/.04));
return enc(l*pow(t/max(L,1e-4),3.));}
float seg(vec2 p,vec2 a,vec2 b){vec2 pa=p-a,ba=b-a;return length(pa-ba*clamp(dot(pa,ba)/dot(ba,ba),0.,1.));}
void main(){
uv=gl_FragCoord.xy/uRes;asp=uRes.x/uRes.y;P=(uv-.5)*vec2(asp,1.)*1.4*max(1.,.8/asp);
float hA,hB=0.,w=0.,sm=0.;
vec3 col=mood(uMoodA,hA);vec2 r=lim(uMoodA,hA);col=cap(col,r);
if(uMix>0.&&uMix<1.){
vec3 B=mood(uMoodB,hB);vec2 rB=lim(uMoodB,hB);B=cap(B,rB);
float n=.55*vn(P*3.+7.)+.3*vn(P*6.5+3.)+.15*vn(P*15.+1.),d;
if(uShape==1)d=clamp(min(distance(uv,vec2(uOrigin.x,1.06)),distance(uv,vec2(uOrigin.y,1.06)))/1.25+(n-.5)*.18,0.,1.);
else if(uShape==2)d=clamp(seg(uv*vec2(asp,1.),vec2(uOrigin.x*asp,uOrigin.z),vec2(uOrigin.y*asp,uOrigin.z))/1.2+(n-.5)*.15,0.,1.);
else d=clamp((n-.2)/.6,0.,1.);
float e=.06,t=uMix*(1.+2.*e)-e,x=(d-t)/e;w=ss(d-e,d+e,t);
float core=exp(-x*x*14.)*(.75+.5*vn(P*16.+vec2(0.,uTime*2.))),glow=exp(-x*x*1.6),ch=exp(-max(x,0.)*1.4)*ss(-.3,.25,x);
sm=max(core,glow*.5);r=w>.5?rB:r;
col=mix(col,B,w)*(1.-.4*ch)+mix(uSeam,vec3(1.,.95,.82),.35)*core*.85+uSeam*glow*.1;}
if(uDebug==1){
float L=okL(lin(max(col,0.)));
vec3 h=L<.48?mix(vec3(.02,.03,.2),vec3(.1,.75,.35),L/.48):L<.66?mix(vec3(.95,.85,.1),vec3(1.,.55,0.),(L-.48)/.18):mix(vec3(.55),vec3(1.),(L-.66)/.26);
h*=.82+.18*step(.5,fract(L*25.));
if(L>r.y+.004)h=sm>.04?vec3(0.,.9,1.):vec3(1.,0.,0.);
if(L<r.x-.004)h=vec3(1.,0.,1.);
col=h;}
col+=(fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))))-.5)*1.5/255.;
o=vec4(col,1.);}`;

const qs = () => { try { return new URLSearchParams(location.search); } catch { return new Map(); } };
const num = (v, d) => (v == null || v === '' || isNaN(+v)) ? d : +v;
const parseOrigin = v => {
  const a = Array.isArray(v) ? v.map(Number) : String(v || '').split(',').map(Number).filter(x => !isNaN(x));
  return [num(a[0], .3), num(a[1], .7), num(a[2], 0), num(a[3], 0)];
};

export async function init(ctx = {}) {
  const root = document.documentElement, cls = root.classList, q = qs();
  const scenes = ctx.scenes || null;
  const motion = ctx.motion || {
    get reduced() { return cls.contains('reduced'); }, get paused() { return cls.contains('paused'); }, on() {},
  };
  let lowPower = q.get('shaderstill') === '1' || (navigator.hardwareConcurrency || 8) <= 4 || !!navigator.connection?.saveData;
  const fixedScale = num(q.get('shaderscale'), 0);
  let heat = q.get('shaderdebug') === '1';
  const forceCss = q.get('gl') === '0' || root.hasAttribute('data-force-no-gl');

  // DOM: <div id="bg" aria-hidden="true"> [.bg-underlay > a, b] <canvas id="bg-canvas"> </div>
  let bg = document.getElementById('bg');
  if (!bg) { bg = document.createElement('div'); bg.id = 'bg'; bg.setAttribute('aria-hidden', 'true'); document.body.prepend(bg); }
  let ul = bg.querySelector('.bg-underlay');
  if (!ul) { ul = document.createElement('div'); ul.className = 'bg-underlay'; ul.innerHTML = '<div class="bg-underlay__a"></div><div class="bg-underlay__b"></div>'; bg.prepend(ul); }
  const ulA = ul.firstElementChild, ulB = ul.lastElementChild;
  let canvas = document.getElementById('bg-canvas');

  let mode = 'off', gl = null, prog = null, linked = false, U = {}, raf = 0, frames = 0, shown = false, lost = false, glFailed = false, restoring = false;
  let scale = fixedScale || .5, adaptive = !fixedScale, changes = 0, aSum = 0, aN = 0, goodSince = 0, prevDraw = 0;
  // Setting canvas.width/height clears the (alpha:false) buffer to opaque black: a new size is only ever
  // applied inside frame(), right before a draw into it, never from adapt() or the resize event.
  let pendingScale = 0, pendingResize = false;
  let cssW = 1, cssH = 1, dpr = 1, lastDraw = -1e9, lastNow = 0, simTime = 17 + Math.random() * 40, needDraw = true;
  const pointer = [.62, .58], target = [.62, .58];
  let pointerAt = -1e9, coarse = matchMedia('(pointer: coarse)').matches;
  let pulseT0 = -1, focus = null, drawn = null, ul0 = {};
  const targets = new Map(), rects = new Map();
  let rectsAt = 0, dbg = { time: null, pulse: null, pointer: null };
  let list = [], listAt = -1e9, covers = [];
  let resolveReady;
  const ready = new Promise(r => { resolveReady = r; });

  /* ---------- timeline (§5.4) ---------- */
  const moodOf = s => s && (s.el?.dataset?.mood || s.mood);
  const isShader = m => m in MI;
  function refreshList() {
    listAt = performance.now();
    let raw = null;
    try { raw = scenes?.list?.(); } catch { raw = null; }
    if (!raw || !raw.length) {
      raw = [...document.querySelectorAll('section.scene[data-mood]')].map(el => {
        const r = el.getBoundingClientRect(); return { el, top: r.top + scrollY, bottom: r.bottom + scrollY };
      });
    }
    list = raw;   // scenes.list() items are live objects: keep the references
    covers = [...document.querySelectorAll('[data-shader-cover]')];
  }
  /** A shader section in exit/post whose on-screen slice lies entirely under its own opaque, full-width
      [data-shader-cover] elements (download's deep-ink floor): nothing of the canvas shows there. */
  function underCovers(t) {
    if (mode !== 'gl' || !covers.length || !t.el || t.top == null) return false;
    let a = Math.max(0, t.top - scrollY);
    const b = Math.min(innerHeight, t.bottom - scrollY), cw = root.clientWidth, rs = [];
    for (const c of covers) {
      if (!t.el.contains(c) || getComputedStyle(c).visibility !== 'visible') continue;
      const r = c.getBoundingClientRect();
      if (r.left <= 1 && r.right >= cw - 1) rs.push(r);
    }
    rs.sort((p, q) => p.top - q.top);
    for (const r of rs) if (r.top <= a + 1) a = Math.max(a, r.bottom);
    return rs.length > 0 && a >= b - 1;
  }
  function phaseOf(s) {
    // Exit progress from the live scroll position and the engine's doc-space range: no frame of lag
    // against the DOM overlays that scenes.js drives in the same frame.
    const a = s?.exitStart, b = s?.exitEnd;
    if (typeof a === 'number' && typeof b === 'number' && b > a && s.phase !== undefined && !motion.reduced) {
      const y = scrollY;
      return y < a ? { phase: s.phase === 'post' || s.phase === 'exit' ? 'hold' : s.phase, exit: 0 }
        : y < b ? { phase: 'exit', exit: (y - a) / (b - a) } : { phase: 'post', exit: 1 };
    }
    if (s && typeof s.phase === 'string') return { phase: s.phase, exit: num(s.exit, 0) };
    const el = s?.el;
    if (!el || !el.dataset) return { phase: 'pre', exit: 0 };
    return { phase: el.dataset.phase || 'pre', exit: num(el.style?.getPropertyValue('--exit'), 0) };
  }
  function currentIndex() {
    let cur = null;
    try { cur = scenes?.current?.(); } catch { cur = null; }
    if (cur) {
      const i = list.findIndex(s => s.el === cur.el);
      if (i >= 0) return i;
      if (cur.index >= 0 && cur.index < list.length) return cur.index;
    }
    const y = scrollY + innerHeight / 2;
    for (let i = 0; i < list.length; i++) if (list[i].top <= y && list[i].bottom > y) return i;
    return list.length ? (y < list[0].top ? 0 : list.length - 1) : -1;
  }
  function timeline() {
    if (performance.now() - listAt > 1000) refreshList();
    const st = { a: 0, b: 0, mix: 0, shape: 0, origin: [.3, .7, 0, 0], vis: true };
    const n = list.length, i = currentIndex();
    if (i < 0) return st;
    const s = list[i], m = moodOf(s), nm = moodOf(list[i + 1]), { phase, exit } = phaseOf(s);
    const y0 = scrollY, y1 = y0 + innerHeight;
    const inView = t => t.top == null || (t.top < y1 && t.bottom > y0);
    // A shader section is hidden once its own exit has fully covered it with paper, or with its covers.
    const covered = (t, k) => {
      const p = phaseOf(t).phase;
      return (p === 'post' && moodOf(list[k + 1]) === 'paper') || ((p === 'exit' || p === 'post') && underCovers(t));
    };
    if (isShader(m)) {
      st.a = st.b = MI[m];
      st.vis = inView(s) && !covered(s, i);
      if (isShader(nm) && (phase === 'exit' || phase === 'post')) {
        const mix = phase === 'post' ? 1 : Math.min(1, Math.max(0, exit));
        if (mix >= 1) st.a = st.b = MI[nm];
        else if (mix > 0) {
          st.b = MI[nm]; st.mix = mix;
          st.shape = SHAPES[s.el?.dataset?.shaderShape || s.shape] || 0;
          st.origin = parseOrigin(s.el?.dataset?.shaderOrigin || s.origin);
        }
      }
    } else {
      let k = i + 1;
      while (k < n && !isShader(moodOf(list[k]))) k++;
      if (k >= n) { k = i - 1; while (k >= 0 && !isShader(moodOf(list[k]))) k--; }
      st.a = st.b = k >= 0 ? MI[moodOf(list[k])] : 0;
      st.vis = (phase === 'exit' && exit > 0) || phase === 'post';
    }
    for (let k = 0; k < n && !st.vis; k++) {
      const t = list[k];
      if (t.top != null && isShader(moodOf(t)) && inView(t)) st.vis = !covered(t, k);
    }
    return st;
  }

  /* ---------- CSS underlay (no-GL fallback; also the backdrop the canvas fades in over) ---------- */
  function underlay(st) {
    const a = MOODS[st.a], b = MOODS[st.b], mix = st.a === st.b ? 0 : Math.round(st.mix * 1000) / 1000;
    const shape = mix > 0 ? ['', 'flood', 'slot'][st.shape] : '';
    if (ul0.a !== a) { ulA.className = 'bg-underlay__a mood-' + a; ul0.a = a; }
    if (ul0.b !== b) { ulB.className = 'bg-underlay__b mood-' + b; ul0.b = b; }
    if (ul0.shape !== shape) { if (shape) ul.dataset.shape = shape; else delete ul.dataset.shape; ul0.shape = shape; }
    // flood/slot: a soft shaped wipe (a plain crossfade between ink and brass turns muddy midway)
    if (ul0.mix !== mix) { ulB.style.setProperty('--mix', mix); ulB.style.opacity = shape ? 1 : mix; ul0.mix = mix; }
  }

  /* ---------- focus halo targets ---------- */
  function readRects() {
    rectsAt = performance.now();
    for (const el of targets.keys()) rects.set(el, el.isConnected ? el.getBoundingClientRect() : null);
  }
  function focusUniform() {
    if (targets.size) {
      let best = null, bestA = 0;
      for (const [el, r] of targets) {
        const b = rects.get(el); if (!b) continue;
        const cx = b.left + b.width / 2, cy = b.top + b.height / 2;
        const a = (cx > -cssW * .25 && cx < cssW * 1.25 && cy > -cssH * .4 && cy < cssH * 1.4) ? 1 / (1 + Math.abs(cy - cssH / 2)) : 0;
        if (a > bestA) { bestA = a; best = [cx, cy, typeof r === 'function' ? r() : r]; }
      }
      if (best) return [best[0] / cssW, 1 - best[1] / cssH, Math.max(0, num(best[2], cssH * .32)) / cssH];
    }
    if (focus) return [focus.x / cssW, 1 - focus.y / cssH, Math.max(0, focus.r) / cssH];
    return [0, 0, 0];
  }

  /* ---------- GL ---------- */
  function sizeCanvas(force) {
    const r = canvas.getBoundingClientRect(), d = Math.min(devicePixelRatio || 1, 1.5);
    const w = r.width || innerWidth, h = r.height || innerHeight;
    if (!force && w === cssW && d === dpr && Math.abs(h - cssH) / cssH <= .15) return false;
    cssW = w; cssH = h; dpr = d;
    canvas.width = Math.max(1, Math.round(w * d * scale));
    canvas.height = Math.max(1, Math.round(h * d * scale));
    needDraw = true;
    return true;
  }
  /** false = no usable context. true = linked, or still compiling in the background (frame() waits for
      `linked` and the CSS underlay shows meanwhile; a failed background link falls back to it for good). */
  function build() {
    gl = canvas.getContext('webgl2', { antialias: false, alpha: false, depth: false, stencil: false, powerPreference: 'low-power', preserveDrawingBuffer: false });
    if (!gl) return false;
    if (gl.isContextLost()) return false;
    const ext = gl.getExtension('KHR_parallel_shader_compile');
    const sh = (type, src) => { const s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s); return s; };
    const vs = sh(gl.VERTEX_SHADER, VS), fs = sh(gl.FRAGMENT_SHADER, FS), p = gl.createProgram();
    gl.attachShader(p, vs); gl.attachShader(p, fs); gl.linkProgram(p);
    prog = p; linked = false;
    // Reading LINK_STATUS is a synchronous round trip that waits for the whole compile. With
    // KHR_parallel_shader_compile, poll its non-blocking COMPLETION_STATUS once per frame and ask only then.
    const finish = () => {
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
        if (!gl.isContextLost()) console.warn('[shader]', gl.getShaderInfoLog(fs) || gl.getProgramInfoLog(p));
        return false;
      }
      gl.useProgram(p);
      for (const k of ['uRes', 'uTime', 'uPointer', 'uMoodA', 'uMoodB', 'uMix', 'uShape', 'uOrigin', 'uFocus', 'uPulse', 'uPal', 'uPar', 'uSeam', 'uDebug'])
        U[k] = gl.getUniformLocation(p, k);
      gl.uniform3fv(U.uPal, PAL.flat().flatMap(c => oklchToSrgb(...c)));
      gl.uniform4fv(U.uPar, PAR.flat());
      gl.uniform3fv(U.uSeam, oklchToSrgb(...SEAM));
      gl.bindVertexArray(gl.createVertexArray());
      drawn = null; needDraw = linked = true;
      return true;
    };
    if (!ext) return finish();
    gl.flush();   // hand the link to the GPU process now, not at the end of the task
    const poll = () => {
      if (p !== prog || gl.isContextLost()) return;   // superseded by a restore, or lost (its handler takes over)
      if (!gl.getProgramParameter(p, ext.COMPLETION_STATUS_KHR)) { requestAnimationFrame(poll); return; }
      if (finish()) wake(); else fail();
    };
    requestAnimationFrame(poll);
    return true;
  }
  function fail() { glFailed = true; gl = null; linked = false; canvas?.remove(); canvas = null; setMode('css'); resolveReady('css'); wake(); }
  function draw(now, st) {
    const f = focusUniform();
    let pu = 0;
    if (dbg.pulse != null) pu = dbg.pulse;
    else if (pulseT0 >= 0) {
      const t = (now - pulseT0) / 1200;
      if (t >= 1) pulseT0 = -1; else pu = 1 - (1 - t) ** 3;
    }
    const p = dbg.pointer || pointer;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2f(U.uRes, canvas.width, canvas.height);
    gl.uniform1f(U.uTime, (dbg.time ?? simTime) % 3600);
    gl.uniform2f(U.uPointer, p[0], p[1]);
    gl.uniform1i(U.uMoodA, st.a); gl.uniform1i(U.uMoodB, st.b);
    gl.uniform1f(U.uMix, st.mix); gl.uniform1i(U.uShape, st.shape);
    gl.uniform4fv(U.uOrigin, st.origin);
    gl.uniform3f(U.uFocus, f[0], f[1], f[2]);
    gl.uniform1f(U.uPulse, pu);
    gl.uniform1i(U.uDebug, heat ? 1 : 0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    frames++; lastDraw = now; needDraw = false;
    if (restoring) { restoring = false; lost = false; requestAnimationFrame(() => setMode('gl')); }
    drawn = { a: st.a, b: st.b, mix: st.mix, shape: st.shape, o: st.origin.join(), f: f.join() };
    if (!shown) {
      shown = true;
      requestAnimationFrame(() => requestAnimationFrame(() => bg.classList.add('is-on')));
      setTimeout(() => { if (mode === 'gl') bg.classList.add('is-live'); }, 520);
      resolveReady('gl');
    }
  }
  const differs = st => !drawn || drawn.a !== st.a || drawn.b !== st.b || drawn.shape !== st.shape
    || Math.abs(drawn.mix - st.mix) > .0005 || drawn.o !== st.origin.join();

  function adapt(now) {
    if (!adaptive) return;
    const dt = prevDraw ? now - prevDraw : 0; prevDraw = now;
    if (dt <= 0) return;
    aSum += Math.min(dt, 200);              // one long task can't swing the average
    if (++aN < 60 && aSum < 2000) return;   // 60 drawn frames, or 2 s of them on a slow GPU
    const avg = aSum / aN; aSum = aN = 0;
    let next = scale;
    // Under 15fps even at the smallest scale: this GPU can't afford the loop. Go still, keep scrolling smooth.
    if (avg > 66 && scale <= .35) { lowPower = true; adaptive = false; return; }
    if (avg > 40) { next = Math.max(.35, scale - .1); goodSince = 0; }
    else if (avg < 34) { if (!goodSince) goodSince = now; else if (now - goodSince >= 3000) { next = Math.min(.75, scale + .05); goodSince = 0; } }
    else goodSince = 0;
    if (next !== scale) { pendingScale = Math.round(next * 100) / 100; if (++changes >= 4) adaptive = false; }
  }

  function frame(now) {
    raf = 0;
    const st = timeline();
    underlay(st);
    if (mode !== 'gl' || document.hidden || !linked) return;
    const dt = Math.min(100, Math.max(0, now - (lastNow || now))); lastNow = now;
    const live = !motion.paused && !lowPower && dbg.time == null;
    const pulsing = pulseT0 >= 0;
    if (pendingScale || pendingResize) {
      // Resize and fill the new buffer in the same callback (past the 30fps gate), so no cleared frame is presented.
      const force = !!pendingScale;
      if (force) scale = pendingScale;
      pendingScale = 0; pendingResize = false;
      if (sizeCanvas(force)) { draw(now, st); prevDraw = 0; }
    }
    if (!st.vis) {
      // Nothing of the canvas shows: draw once if the coming mood changed, then sleep (no rAF).
      if (differs(st) || needDraw) draw(now, st);
      lastNow = prevDraw = 0;
      return;
    }
    if (!live) prevDraw = 0;   // the next live frame starts a fresh interval (no stale gap in the average)
    if (live) {
      simTime += dt / 1000;
      if (coarse || now - pointerAt > 8000) {
        target[0] = .5 + .3 * Math.sin(simTime * .11); target[1] = .55 + .2 * Math.sin(simTime * .17 + 1.1);
      }
      const k = 1 - Math.pow(.94, dt / 33.3);
      pointer[0] += (target[0] - pointer[0]) * k; pointer[1] += (target[1] - pointer[1]) * k;
    }
    if (targets.size && now - rectsAt > 250) readRects();
    const fNow = focusUniform().join();
    const dirty = live || pulsing || needDraw || differs(st) || (drawn && drawn.f !== fNow);
    if (dirty) {
      if (now - lastDraw >= 31) { draw(now, st); if (live) adapt(now); }
      raf = requestAnimationFrame(frame);
      return;
    }
    if (live || pulsing) raf = requestAnimationFrame(frame);
  }
  function wake() { if (!raf && mode !== 'off') raf = requestAnimationFrame(frame); }
  function stop() { if (raf) cancelAnimationFrame(raf); raf = 0; lastNow = 0; prevDraw = 0; aSum = aN = 0; }

  /* ---------- modes ---------- */
  function setMode(m) {
    mode = m;
    cls.toggle('gl', !!gl && !lost && !glFailed && !forceCss);
    cls.toggle('no-gl', forceCss || glFailed || lost);
    if (m !== 'gl') bg.classList.remove('is-live');
    else if (shown) bg.classList.add('is-live');
  }
  function start() {
    if (motion.reduced) { stop(); setMode('off'); resolveReady('off'); return; }
    if (forceCss || glFailed || lost) { setMode('css'); resolveReady('css'); wake(); return; }
    if (!gl) {
      if (!canvas) { canvas = document.createElement('canvas'); canvas.id = 'bg-canvas'; bg.append(canvas); }
      sizeCanvas(true);
      if (!build()) return fail();
      canvas.addEventListener('webglcontextlost', e => {
        e.preventDefault(); lost = true; stop(); setMode('css'); wake();
      });
      canvas.addEventListener('webglcontextrestored', () => {
        // Keep the underlay up until the rebuilt context has drawn its first frame.
        if (glFailed) return;
        if (build()) { restoring = true; mode = 'gl'; needDraw = true; wake(); } else { glFailed = true; setMode('css'); }
      });
    }
    setMode('gl'); needDraw = pendingResize = true; wake();
  }

  /* ---------- events ---------- */
  addEventListener('scroll', () => { if (targets.size && mode === 'gl') readRects(); wake(); }, { passive: true });
  addEventListener('resize', () => {
    coarse = matchMedia('(pointer: coarse)').matches;
    refreshList();
    pendingResize = true;   // applied by the next frame, together with its draw
    wake();
  }, { passive: true });
  addEventListener('pointermove', e => {
    if (e.pointerType === 'touch') return;
    target[0] = e.clientX / cssW; target[1] = 1 - e.clientY / cssH; pointerAt = performance.now();
  }, { passive: true });
  document.addEventListener('visibilitychange', () => { if (document.hidden) stop(); else { needDraw = true; wake(); } });
  scenes?.on?.('current', () => { refreshList(); wake(); });
  motion.on?.('change', () => { if (motion.reduced) { stop(); setMode('off'); } else start(); needDraw = true; wake(); });
  if (!ctx.motion) new MutationObserver(() => { if (motion.reduced !== (mode === 'off')) start(); wake(); }).observe(root, { attributes: true, attributeFilter: ['class'] });
  document.fonts?.ready?.then(() => { refreshList(); wake(); });
  addEventListener('load', () => { refreshList(); wake(); }, { once: true });

  refreshList();
  underlay(timeline());
  start();

  const api = {
    get mode() { return mode; },
    ready,
    /** setFocus(xClient, yClient, rPx): a fixed halo. setFocus(el, rPx | () => rPx): follow an element
        (several may register; the one nearest the viewport centre wins). setFocus(null): clear. */
    setFocus(x, y, r) {
      if (x == null) { focus = null; targets.clear(); rects.clear(); }
      else if (typeof x === 'object' && x.getBoundingClientRect) { targets.set(x, y); readRects(); }
      else focus = { x: +x, y: +y, r: +r };
      wake();
    },
    /** clearFocus(el): stop following one element (other sections' targets stay); no argument = clear all. */
    clearFocus(el) {
      if (el == null) return api.setFocus(null);
      targets.delete(el); rects.delete(el); wake();
    },
    /** The splash's brass ring, sent outward from the focus point (1.2 s ease-out). */
    pulse() { if (mode === 'gl' && !motion.paused) { pulseT0 = performance.now(); wake(); } },
    stats: () => ({ mode, lowPower, running: !!raf, frames, scale, w: canvas?.width || 0, h: canvas?.height || 0, mood: drawn && [MOODS[drawn.a], MOODS[drawn.b], drawn.mix] }),
    /** QA hooks: { time, pulse, pointer:[x,y], heat } — null releases a value. */
    debug(o = {}) {
      for (const k of ['time', 'pulse', 'pointer']) if (k in o) dbg[k] = o[k];
      if ('heat' in o) heat = !!o.heat;
      needDraw = true; wake();
      return api.stats();
    },
  };
  if (heat) legend();
  return api;
}

function legend() {
  const d = document.createElement('div');
  d.setAttribute('aria-hidden', 'true');
  d.style.cssText = 'position:fixed;left:8px;bottom:8px;z-index:9999;font:12px/1.5 system-ui,sans-serif;color:#fff;background:#000c;padding:8px 10px;border-radius:8px;pointer-events:none';
  d.innerHTML = 'Luminance (OKLab L) · bands every 0.04<br><b style="color:#2b6">■</b> ≤ 0.48 ink cap <b style="color:#fd2">■</b> 0.48–0.62 halo <b style="color:#ccc">■</b> 0.66–0.92 brass<br><b style="color:#f00">■</b> over cap <b style="color:#0ef">■</b> seam glow (transient) <b style="color:#f0f">■</b> brass too dark';
  document.body.append(d);
}
