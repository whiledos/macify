import { Spring, Springs, animateSpring, clamp, lerp, smoothstep, rubber } from "./spring.js";
import { SF } from "./sf.js";

const T = window.__TAURI__;
const native = !!(T && T.core);
const invoke = native ? (cmd, args) => T.core.invoke(cmd, args).catch(() => {}) : async () => {};

const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];

const PAUSE_LINGER = 20000;

const BASE = {
  idle:     { view: null,       w: 122, h: 36,  r: 18 },
  clock:    { view: "idle",     w: 196, h: 36,  r: 18 },
  compact:  { view: "compact",  w: 200, h: 36,  r: 18 },
  expanded: { view: "expanded", w: 380, h: 178, r: 44 },
  volume:   { view: "volume",   w: 250, h: 36,  r: 18 },
  charge:   { view: "charge",   w: 262, h: 36,  r: 18 },
  lowbat:   { view: "lowbat",   w: 262, h: 36,  r: 18 },
  timer:    { view: "timer",    w: 204, h: 36,  r: 18 },
  call:     { view: "call",     w: 190, h: 36,  r: 18 },
  callx:    { view: "callx",    w: 348, h: 159, r: 40 },
  timerx:   { view: "timerx",   w: 348, h: 81,  r: 40.5 },
  shelf:    { view: "shelf",    w: 176, h: 36,  r: 18 },
  shelfx:   { view: "shelfx",   w: 380, h: 134, r: 40 },
  drop:     { view: "drop",     w: 300, h: 92,  r: 34 },
  device:   { view: "device",   w: 348, h: 81,  r: 40.5 },
  hud:      { view: "hud",      w: 232, h: 36,  r: 18 },
  rec:      { view: "rec",      w: 190, h: 40,  r: 20 },
};
const TALL = new Set(["expanded", "callx", "timerx", "shelfx", "drop", "device"]);
const COMPACT_OF = { call: "call", media: "compact", timer: "timer", shelf: "shelf", rec: "rec" };
const EXPANDED_OF = { call: "callx", media: "expanded", timer: "timerx", shelf: "shelfx" };
const OVER_FULLSCREEN = new Set(["volume", "hud", "device"]);
const RANK = ["call", "media", "timer", "shelf", "rec"];
const MODES = Object.fromEntries(Object.entries(BASE).map(([name, m]) => [name, { ...m }]));

let dpr = 1;
let parity = 0;
let metricsKey = "";
let TOP = 2;
let PROGRESS_H = 30;
let BAR_W = 3;
let WAVE_W = 33;
let WAVE_H = 16;
let WAVE_BIG = 4 / 3;
let HOVER_W = 10;
let HOVER_H = 4;
let BUB = 36;
let BUB_GAP = 7;

const COMPACT = {
  inline:  { h: 36, r: 18, art: 24, artR: 7, min: 56, max: 204 },
  stacked: { h: 42, r: 21, art: 28, artR: 8, min: 44, max: 152 },
  minimal: { h: 36, r: 18, art: 22, artR: 7, min: 10, max: 10 },
};
const COMPACT_GAP = 9;
const COMPACT_PAD_RIGHT = 13;
let compactStyle = "inline";

const snap = (v) => Math.round(v * dpr) / dpr;
const snapWidth = (v) => (Math.round((v * dpr - parity) / 2) * 2 + parity) / dpr;
const readMetricsKey = () => {
  const ratio = window.devicePixelRatio || 1;
  return ratio + ":" + (Math.round(window.innerWidth * ratio) % 2);
};

const FADE_OUT = { response: 0.2, damping: 1 };
const FADE_IN = { response: 0.4, damping: 0.8 };
const COLLAPSE_H = { response: 0.42, damping: 0.9 };
const RESIZE = { response: 0.38, damping: 0.68 };
const AMBIENT = { response: 0.5, damping: 1 };
const SPLIT = { response: 0.5, damping: 0.72 };

const island = $("#island");
const halo = $("#halo");
const ambient = $("#ambient");
const heroArt = $("#heroArt");
const heroWave = $("#heroWave");
const aura = $("#aura");
const bubble = $("#bubble");
const goo = $("#goo");
const gooPill = $("#gooPill");
const gooBubble = $("#gooBubble");
const micDot = $("#micDot");

function loadRank() {
  try {
    const saved = JSON.parse(localStorage.getItem("islet.rank"));
    if (Array.isArray(saved)) {
      const known = saved.filter((id) => RANK.includes(id));
      return [...known, ...RANK.filter((id) => !known.includes(id))];
    }
  } catch {}
  return [...RANK];
}

const state = {
  media: null,
  hover: false,
  expanded: false,
  pausedAt: 0,
  transient: null,
  timer: null,
  battery: null,
  fullscreen: false,
  showInFullscreen: false,
  hideIdle: false,
  glow: true,
  hasArt: false,
  panelVolumeUntil: 0,
  volumeQuietUntil: 0,
  call: null,
  showCalls: true,
  micMuted: null,
  systemMicMuted: null,
  micUsers: [],
  cameraUsers: [],
  rec: null,
  explicitBadge: true,
  shelf: [],
  dropping: false,
  draggingOut: false,
  rank: loadRank(),
  focus: null,
  expandedFor: null,
  primaryNow: null,
  secondaryNow: null,
};

const sp = {
  w: new Spring(MODES.idle.w),
  h: new Spring(MODES.idle.h),
  r: new Spring(18),
  y: new Spring(-64),
  oy: new Spring(0, RESIZE),
  s: new Spring(0.7, Springs.bouncy, 0.0004),
  ax: new Spring(0), ay: new Spring(18), asz: new Spring(22), ar: new Spring(7),
  ao: new Spring(0, Springs.content, 0.002), ak: new Spring(0.5, Springs.bouncy, 0.001),
  wx: new Spring(0), wy: new Spring(18), ws: new Spring(1, Springs.morph, 0.001),
  wo: new Spring(0, Springs.content, 0.002), wk: new Spring(0.5, Springs.bouncy, 0.001),
  prog: new Spring(1, Springs.smooth, 0.002),
  scrub: new Spring(0, Springs.snappy, 0.002),
  stretch: new Spring(0, Springs.bouncy, 0.0005),
  vol: new Spring(0.5, Springs.snappy, 0.001),
  xvol: new Spring(0, Springs.content, 0.002),
  pp: new Spring(0, { response: 0.32, damping: 0.68 }, 0.002),
  glow: new Spring(0, Springs.gentle, 0.002),
  aura: new Spring(0, Springs.gentle, 0.002),
  gx: new Spring(0),
  bub: new Spring(0, SPLIT, 0.002),
  bubk: new Spring(1, Springs.bouncy, 0.002),
};
const springs = Object.values(sp);

const views = {};
for (const el of $$(".view")) {
  const name = el.dataset.view;
  const mode = Object.values(MODES).find((m) => m.view === name);
  el.style.transformOrigin = TALL.has(name) ? "50% 0%" : "50% 50%";
  views[name] = { name, el, mode, w: mode.w, h: mode.h, p: new Spring(0, FADE_IN, 0.002), shown: false, art: null, wave: null };
}
const viewList = Object.values(views);

function measureSlot(view, selector, scale) {
  const slot = view.el.querySelector(selector);
  if (!slot) return null;
  const a = view.el.getBoundingClientRect();
  const b = slot.getBoundingClientRect();
  return {
    cx: (b.left - a.left + b.width / 2) / scale - view.w / 2,
    cy: (b.top - a.top + b.height / 2) / scale,
    size: b.width / scale,
    r: +slot.dataset.r || 0,
  };
}

function measure() {
  const layoutWidth = parseFloat(getComputedStyle(island).width) || 1;
  const scale = island.getBoundingClientRect().width / layoutWidth || 1;
  for (const v of viewList) {
    const saved = v.el.style.transform;
    v.el.style.transform = "none";
    v.art = measureSlot(v, ".slot-art", scale);
    v.wave = measureSlot(v, ".slot-wave", scale);

    const textEl = [...v.el.querySelectorAll(".line-text, .mini-text, .xp-meta, .cx-meta")].find((el) => el.offsetWidth > 0) || null;
    if (v.textEl && v.textEl !== textEl) {
      v.textEl.style.maskImage = "";
      v.textEl.style.webkitMaskImage = "";
    }
    v.textEl = textEl;
    v.maskKey = null;
    if (textEl) {
      const a = v.el.getBoundingClientRect();
      const b = textEl.getBoundingClientRect();
      v.text = { left: (b.left - a.left) / scale, right: (b.right - a.left) / scale };
    }
    v.el.style.transform = saved;
  }
}

function updateClips() {
  for (const m of marquees) m.el.classList.toggle("clip", m.natural - m.el.clientWidth > 1);
}

for (let i = 0; i < 14; i++) heroWave.appendChild(document.createElement("i"));
const bars = $$("i", heroWave);
const BAR_SHAPE = [0.62, 0.9, 1, 0.84, 0.95, 0.58];
const barSprings = bars.map((_, i) => new Spring(0, { response: 0.15 + (i % 3) * 0.022, damping: 0.6 }, 0.003));

const VOICE = { thick: 1.5, step: 2.5, width: 34, height: 14, thickDev: 2, heightDev: 20 };
const VOICE_SHAPE = [0.62, 0.92, 1, 1, 0.94, 0.82, 0.68, 0.53, 0.39, 0.27, 0.17, 0.09, 0.04, 0];
const VOICE_IDLE = [226, 224, 62];
const VOICE_IN = [84, 224, 74];
const VOICE_OUT = [250, 172, 42];
const voiceIn = new Array(14).fill(0);
const voiceOut = new Array(14).fill(0);
const voiceTint = bars.map(() => [0, 0]);
let voicePainted = false;

function layoutVoice() {
  heroWave.style.width = VOICE.width + "px";
  heroWave.style.height = VOICE.height + "px";
  const lead = (voiceIn[0] + voiceIn[1] + voiceIn[2]) / 3;
  const tail = (voiceOut[0] + voiceOut[1] + voiceOut[2]) / 3;
  bars.forEach((bar, i) => {
    let dev = Math.max(VOICE.thickDev, Math.round(lerp(VOICE.thick, VOICE.height, clamp(barSprings[i].x)) * dpr));
    if ((VOICE.heightDev - dev) % 2) dev += 1;
    dev = Math.min(dev, VOICE.heightDev);
    const across = i / 13;
    const tint = voiceTint[i];
    tint[0] = lerp(tint[0], voiceIn[i] * VOICE_SHAPE[i] * 3 + lead * 0.5 * (1 - across), 0.2);
    tint[1] = lerp(tint[1], voiceOut[13 - i] * VOICE_SHAPE[13 - i] * 3 + tail * 0.5 * across, 0.2);
    const total = 0.3 + tint[0] + tint[1];
    const mix = (c) => Math.round((VOICE_IDLE[c] * 0.3 + VOICE_IN[c] * tint[0] + VOICE_OUT[c] * tint[1]) / total);
    bar.style.display = "block";
    bar.style.left = i * VOICE.step + "px";
    bar.style.width = VOICE.thick + "px";
    bar.style.height = dev / dpr + "px";
    bar.style.top = (VOICE.heightDev - dev) / 2 / dpr + "px";
    bar.style.background = `rgb(${mix(0)} ${mix(1)} ${mix(2)})`;
  });
  voicePainted = true;
}

function layoutBars() {
  const voice = waveSource() === "call";
  if (voice) return layoutVoice();
  if (voicePainted) {
    for (const bar of bars) bar.style.background = "";
    voicePainted = false;
  }
  const count = voice ? 14 : 6;
  const scale = Math.max(0.02, sp.ws.x * sp.wk.x);
  const available = Math.max(27, Math.round(WAVE_W * scale * dpr));
  const thickness = Math.max(1, Math.round(available / 27));
  const step = Math.max(thickness + 1, Math.floor((available - thickness) / 13));
  const inset = Math.round((available - (13 * step + thickness)) / 2);
  const width = voice ? thickness / dpr : Math.max(1, Math.round(BAR_W * scale * dpr)) / dpr;
  const waveHeight = Math.round(WAVE_H * scale * dpr) / dpr;
  heroWave.style.width = WAVE_W * scale + "px";
  heroWave.style.height = waveHeight + "px";
  bars.forEach((bar, i) => {
    bar.style.display = i < count ? "block" : "none";
    const rawHeight = lerp(width, waveHeight, clamp(barSprings[i].x));
    const height = Math.max(width, Math.round(rawHeight * dpr) / dpr);
    const top = Math.round((waveHeight - height) * dpr / 2) / dpr;
    bar.style.left = (voice ? (inset + i * step) / dpr : i * 2 * width) + "px";
    bar.style.width = width + "px";
    bar.style.height = height + "px";
    bar.style.top = top + "px";
  });
}

function applyMetrics() {
  metricsKey = readMetricsKey();
  dpr = window.devicePixelRatio || 1;
  parity = Math.round(window.innerWidth * dpr) % 2;
  TOP = snap(2);
  PROGRESS_H = snap(30);
  for (const [name, base] of Object.entries(BASE)) {
    MODES[name].w = snapWidth(base.w);
    MODES[name].h = snap(base.h);
    MODES[name].r = base.r;
  }
  document.documentElement.style.setProperty("--hair", 1 / dpr + "px");

  const barDev = Math.max(2, Math.round(2.8 * dpr));
  const waveDev = Math.round(16 * dpr);
  BAR_W = barDev / dpr;
  WAVE_W = BAR_W * 11;
  WAVE_H = (waveDev + ((waveDev - barDev) % 2 ? 1 : 0)) / dpr;
  WAVE_BIG = Math.round(barDev * 1.4) / barDev;
  HOVER_W = (2 * Math.round(4 * dpr)) / dpr;
  HOVER_H = (2 * Math.round(1.5 * dpr)) / dpr;
  BUB = snap(36);
  BUB_GAP = snap(7);
  bubble.style.width = bubble.style.height = BUB + "px";
  heroWave.style.width = WAVE_W + "px";
  heroWave.style.height = WAVE_H + "px";
  for (const slot of $$(".slot-wave")) {
    const k = slot.closest("[data-view='expanded']") ? WAVE_BIG : 1;
    slot.style.width = WAVE_W * k + "px";
    slot.style.height = WAVE_H * k + "px";
  }
  VOICE.thickDev = Math.max(1, Math.round(1.42 * dpr));
  const voiceStep = Math.max(VOICE.thickDev + 1, Math.round(2.37 * dpr));
  VOICE.heightDev = Math.round(13.3 * dpr);
  if ((VOICE.heightDev - VOICE.thickDev) % 2) VOICE.heightDev += 1;
  VOICE.thick = VOICE.thickDev / dpr;
  VOICE.step = voiceStep / dpr;
  VOICE.width = (13 * voiceStep + VOICE.thickDev) / dpr;
  VOICE.height = VOICE.heightDev / dpr;
  const voiceSlot = $(".view[data-view='call'] .slot-wave");
  voiceSlot.style.width = VOICE.width + "px";
  voiceSlot.style.height = VOICE.height + "px";
  layoutBars();

  for (const v of viewList) {
    v.w = v.mode.w;
    v.h = v.mode.h;
    v.el.style.width = v.w + "px";
    v.el.style.height = v.h + "px";

    const slot = v.el.querySelector(".slot-art");
    if (!slot) continue;
    slot.dataset.base = slot.dataset.base || parseFloat(slot.style.width);
    const heightDev = Math.round(v.h * dpr);
    let sizeDev = Math.round(slot.dataset.base * dpr);
    if (v.name !== "expanded") {
      if ((heightDev - sizeDev) % 2) sizeDev += 1;
      v.padLeft = (heightDev - sizeDev) / 2 / dpr;
      v.el.style.paddingLeft = v.padLeft + "px";
    }
    v.artSize = sizeDev / dpr;
    slot.style.width = slot.style.height = v.artSize + "px";
  }
  fitCompact(true);
  measure();
}

function fitCompact(force) {
  const v = views.compact;
  const style = COMPACT[compactStyle];
  let natural = 0;
  for (const m of marquees) if (m.group === compactStyle) natural = Math.max(natural, m.natural || 0);
  const text = clamp(natural + 1, style.min, style.max);
  const width = v.padLeft + v.artSize + COMPACT_GAP + text + COMPACT_GAP + WAVE_W + COMPACT_PAD_RIGHT;
  if (!force && Math.abs(width - BASE.compact.w) < 0.5) return false;
  BASE.compact.w = width;
  MODES.compact.w = snapWidth(width);
  v.w = MODES.compact.w;
  v.el.style.width = v.w + "px";
  return true;
}

function refitText() {
  for (const m of marquees) {
    m.stop();
    m.natural = m.span.offsetWidth;
  }
  fitCompact();
  measure();
  updateClips();
  for (const m of marquees) if (m.view === MODES[cur].view) m.startSoon();
  update();
}

function applyCompactStyle(name, quiet) {
  const style = COMPACT[name] ? name : "inline";
  const v = views.compact;
  const slot = v.el.querySelector(".slot-art");
  compactStyle = style;
  v.el.dataset.style = style;
  BASE.compact.h = COMPACT[style].h;
  BASE.compact.r = COMPACT[style].r;
  slot.dataset.base = COMPACT[style].art;
  slot.dataset.r = COMPACT[style].artR;
  applyMetrics();
  if (quiet) return;
  if (cur === "compact") {
    v.p.snap(0.15);
    v.p.to(1, FADE_IN);
  }
  refitText();
}

let cur = "idle";
let viewTimer = 0;
let raf = 0;
let lastFrame = 0;

function kick() {
  if (!raf) {
    lastFrame = performance.now();
    raf = requestAnimationFrame(frame);
  }
}

function advance(dt, t) {
  let active = false;
  for (const s of springs) active = s.step(dt) || active;
  for (const v of viewList) active = v.p.step(dt) || active;
  render();
  active = tickWave(dt, t) || active;
  active = tickProgress(t) || active;
  return active;
}

function frame(t) {
  raf = 0;
  const dt = clamp((t - lastFrame) / 1000, 0.001, 0.064);
  lastFrame = t;
  const active = advance(dt, t);
  reportRect(!active);
  if (active) raf = requestAnimationFrame(frame);
}

function panelVolumeActive() {
  return state.expanded && performance.now() < state.panelVolumeUntil;
}

function expandedHeight() {
  const row = (state.media && state.media.duration > 0) || panelVolumeActive();
  return MODES.expanded.h - (row ? 0 : PROGRESS_H);
}

function setMode(name, grown) {
  const prev = cur;
  const M = MODES[name];
  const P = MODES[prev];
  const same = name === prev;
  const targetW = M.w + (grown ? HOVER_W : 0);
  const targetH = (name === "expanded" ? expandedHeight() : M.h) + (grown ? HOVER_H : 0);
  const targetR = M.r + (grown ? HOVER_H / 2 : 0);
  const growing = targetW * targetH >= sp.w.target * sp.h.target;
  if (sp.w.target !== targetW) sp.w.to(targetW, same ? RESIZE : growing ? Springs.morph : Springs.collapse);
  if (sp.h.target !== targetH) sp.h.to(targetH, same ? RESIZE : growing ? Springs.morphH : COLLAPSE_H);
  if (sp.r.target !== targetR) sp.r.to(targetR, same ? RESIZE : growing ? Springs.morphH : Springs.collapse);
  sp.oy.to(grown ? HOVER_H / 2 : 0, RESIZE);
  if (same) return;
  cur = name;

  for (const v of viewList) {
    if (v.name === M.view) continue;
    v.p.to(0, FADE_OUT);
    v.el.classList.remove("on");
  }
  clearTimeout(viewTimer);
  if (M.view) {
    const v = views[M.view];
    const show = () => {
      v.p.to(1, FADE_IN);
      v.el.classList.add("on");
      kick();
    };
    if (P.view && P.view !== M.view && views[P.view].p.x > 0.3) viewTimer = setTimeout(show, 60);
    else show();
  }
  for (const m of marquees) {
    if (m.view === M.view) m.startSoon();
    else m.stop();
  }
}

function waveSource() {
  const view = MODES[cur].view;
  if (view === "call" || view === "callx") return state.call ? "call" : null;
  return state.media ? "media" : null;
}

function placeHeroes() {
  const M = MODES[cur];
  const v = M.view ? views[M.view] : null;
  const media = state.media;

  const a = v && v.art && media ? v.art : null;
  if (a) {
    if (sp.ao.x < 0.03 && sp.ao.target === 0) {
      sp.ax.snap(a.cx);
      sp.ay.snap(a.cy);
      sp.asz.snap(a.size);
      sp.ar.snap(a.r);
      sp.ak.snap(0.5);
    }
    const P = a.size >= sp.asz.target ? Springs.morph : Springs.collapse;
    sp.ax.to(a.cx, P);
    sp.ay.to(a.cy, P);
    sp.asz.to(snap(a.size), P);
    sp.ar.to(a.r, P);
    sp.ao.to(1, Springs.content);
    sp.ak.to(cur === "expanded" && !media.playing ? 0.86 : 1, Springs.bouncy);
  } else {
    sp.ao.to(0, FADE_OUT);
    sp.ak.to(0.5, Springs.smooth);
  }

  const source = waveSource();
  heroWave.classList.toggle("call", source === "call");
  const w = v && v.wave && source ? v.wave : null;
  if (w) {
    const scale = Math.abs(w.size / WAVE_W - WAVE_BIG) < 0.08 ? WAVE_BIG : 1;
    if (sp.wo.x < 0.03 && sp.wo.target === 0) {
      sp.wx.snap(w.cx);
      sp.wy.snap(w.cy);
      sp.ws.snap(scale);
      sp.wk.snap(0.5);
    }
    const P = scale >= sp.ws.target ? Springs.morph : Springs.collapse;
    sp.wx.to(w.cx, P);
    sp.wy.to(w.cy, P);
    sp.ws.to(scale, P);
    sp.wo.to(1, Springs.content);
    sp.wk.to(1, Springs.bouncy);
  } else {
    sp.wo.to(0, FADE_OUT);
    sp.wk.to(0.5, Springs.smooth);
  }

  sp.glow.to(media && state.hasArt && cur === "expanded" ? 1 : 0, AMBIENT);
  const lit = media && state.hasArt && state.glow && cur === "compact";
  sp.aura.to(lit ? (media.playing ? 1 : 0.4) : 0, lit ? Springs.gentle : Springs.smooth);
  sp.prog.to(media && media.duration > 0 ? 1 : 0, Springs.smooth);
  sp.xvol.to(panelVolumeActive() ? 1 : 0, Springs.content);
}

const trackBg = $("#trackBg");
const trackFill = $("#trackFill");
const progressRow = $("#progressRow");
const controlsRow = $(".xp-controls");
const timeEls = $$(".time");
const volFill = $("#volFill");
const volFillPanel = $("#volFillPanel");
const volumeRow = $("#volumeRow");
const ppA = $("#ppA");
const ppB = $("#ppB");

const PLAY_SHAPE = [
  [[8, 5], [14, 8.5], [14, 15.5], [8, 19]],
  [[14, 8.5], [20, 12], [20, 12], [14, 15.5]],
];
const PAUSE_SHAPE = [
  [[7, 5.5], [10.6, 5.5], [10.6, 18.5], [7, 18.5]],
  [[13.4, 5.5], [17, 5.5], [17, 18.5], [13.4, 18.5]],
];

function morphPath(i, t) {
  const pts = PLAY_SHAPE[i].map((p, k) => {
    const q = PAUSE_SHAPE[i][k];
    return `${lerp(p[0], q[0], t).toFixed(2)} ${lerp(p[1], q[1], t).toFixed(2)}`;
  });
  return `M${pts.join(" L")} Z`;
}

let lastPP = -1;
let hiddenNow = false;
let bubbleFade = false;
let lastMode = "idle";

function render() {
  const w = Math.max(sp.w.x, 20);
  const h = Math.max(sp.h.x, 10);
  const e = clamp((h - 52) / 96);

  island.style.width = w.toFixed(4) + "px";
  island.style.height = h.toFixed(4) + "px";
  island.style.borderRadius = Math.max(4, sp.r.x).toFixed(2) + "px";
  const gx = sp.gx.x;
  island.style.transform = `translate3d(calc(-50% + ${gx.toFixed(3)}px), ${sp.y.x.toFixed(2)}px, 0) scale(${sp.s.x.toFixed(4)})`;
  island.style.setProperty("--e", e.toFixed(3));

  const glow = clamp(sp.glow.x);
  aura.style.opacity = (clamp(sp.aura.x) * (1 - e) * 0.8).toFixed(3);
  ambient.style.opacity = (e * glow).toFixed(3);
  const haloOpacity = e * glow * 0.4;
  halo.style.opacity = haloOpacity.toFixed(3);
  if (haloOpacity > 0.004) {
    halo.style.transform =
      `translate3d(calc(-50% + ${gx.toFixed(1)}px), ${(sp.y.x + h / 2 - 89 + 8).toFixed(1)}px, 0) scale(${((w + 90) / 380).toFixed(3)}, ${((h + 70) / 178).toFixed(3)})`;
  }

  for (const v of viewList) {
    const p = v.p.x;
    const o = clamp(p);
    if (o < 0.004 && v.p.target === 0) {
      if (v.shown) {
        v.el.style.visibility = "hidden";
        v.el.style.opacity = "0";
        v.shown = false;
      }
      continue;
    }
    v.shown = true;
    const from = TALL.has(v.name) ? 0.76 : 0.84;
    v.el.style.visibility = "visible";
    v.el.style.opacity = smoothstep(0.04, 0.9, o).toFixed(3);
    v.el.style.transform = `translate(-50%, ${sp.oy.x.toFixed(3)}px) scale(${lerp(from, 1, p).toFixed(4)})`;
    v.el.style.filter = o > 0.992 ? "none" : `blur(${((1 - o) * 9).toFixed(2)}px)`;
  }

  const ao = clamp(sp.ao.x);
  heroArt.style.opacity = ao.toFixed(3);
  const frameStill = sp.w.settled && sp.s.settled && sp.oy.settled;
  let artRight = -1e6;
  let waveLeft = 1e6;
  if (ao > 0.002) {
    const sc = Math.max(0.02, (sp.asz.x / 60) * sp.ak.x);
    let tx = w / 2 + sp.ax.x - 30 * sc;
    let ty = sp.ay.x - 30 * sc + sp.oy.x;
    if (frameStill && sp.ax.settled && sp.ay.settled && sp.asz.settled && sp.ak.settled) {
      tx = snap(tx);
      ty = snap(ty);
    }
    heroArt.style.transform = `translate3d(${tx.toFixed(3)}px, ${ty.toFixed(3)}px, 0) scale(${sc.toFixed(5)})`;
    heroArt.style.borderRadius = (sp.ar.x / sc).toFixed(2) + "px";
    if (ao > 0.05) artRight = tx + 60 * sc;
  }

  const wo = clamp(sp.wo.x);
  heroWave.style.opacity = wo.toFixed(3);
  if (wo > 0.002) {
    const sc = Math.max(0.02, sp.ws.x * sp.wk.x);
    const speaking = heroWave.classList.contains("call");
    let tx = w / 2 + sp.wx.x - (speaking ? VOICE.width / 2 : (WAVE_W / 2) * sc);
    let ty = sp.wy.x - (speaking ? VOICE.height / 2 : (WAVE_H / 2) * sc) + sp.oy.x;
    if (sp.wx.settled && sp.wy.settled && sp.ws.settled && sp.wk.settled) {
      tx = snap(tx);
      ty = snap(ty);
    }
    heroWave.style.transform = `translate3d(${tx.toFixed(3)}px, ${ty.toFixed(3)}px, 0)`;
    if (wo > 0.05) waveLeft = tx;
  }

  for (const v of viewList) {
    if (!v.textEl || !v.shown) continue;
    const viewLeft = (w - v.w) / 2;
    const cutLeft = Math.max(0, artRight + 6 - (viewLeft + v.text.left));
    const cutRight = Math.max(0, viewLeft + v.text.right - (waveLeft - 6));
    const key = cutLeft < 0.5 && cutRight < 0.5 ? "" : cutLeft.toFixed(1) + "|" + cutRight.toFixed(1);
    if (key === v.maskKey) continue;
    v.maskKey = key;
    const mask = key
      ? `linear-gradient(to right, transparent ${cutLeft.toFixed(1)}px, #000 ${(cutLeft + 14).toFixed(1)}px, #000 calc(100% - ${(cutRight + 14).toFixed(1)}px), transparent calc(100% - ${cutRight.toFixed(1)}px))`
      : "";
    v.textEl.style.maskImage = mask;
    v.textEl.style.webkitMaskImage = mask;
  }

  const b = sp.bub.x;
  if (b > 0.003 || sp.bub.target > 0) {
    const s = sp.s.x;
    const right = window.innerWidth / 2 + gx + (w * s) / 2;
    const top = sp.y.x + 18 - 18 * s;
    let bx = right + (bubbleFade ? BUB_GAP : lerp(-BUB, BUB_GAP, b));
    let by = top + (bubbleFade ? MODES.compact.h / 2 : (h * s) / 2) - BUB / 2;
    if (sp.bub.settled && frameStill && sp.gx.settled && sp.y.settled && sp.h.settled) {
      bx = snap(bx);
      by = snap(by);
    }
    const k = lerp(0.74, 1, clamp(b)) * sp.bubk.x;
    bubble.style.opacity = bubbleFade ? smoothstep(0.25, 1, clamp(b)).toFixed(3) : "1";
    bubble.style.transform = `translate3d(${bx.toFixed(3)}px, ${by.toFixed(3)}px, 0) scale(${k.toFixed(4)})`;
    bubble.style.setProperty("--c", smoothstep(0.6, 1, b).toFixed(3));
    const gooey = !sp.bub.settled && !bubbleFade;
    goo.style.visibility = gooey ? "visible" : "hidden";
    if (gooey) {
      const size = Math.max(0, BUB * k - 2);
      gooPill.style.width = Math.max(0, w * s - 3).toFixed(2) + "px";
      gooPill.style.height = Math.max(0, h * s - 3).toFixed(2) + "px";
      gooPill.style.borderRadius = Math.max(4, sp.r.x * s - 1.5).toFixed(2) + "px";
      gooPill.style.transform = `translate3d(${(right - w * s + 1.5).toFixed(2)}px, ${(top + 1.5).toFixed(2)}px, 0)`;
      gooBubble.style.width = gooBubble.style.height = size.toFixed(2) + "px";
      gooBubble.style.transform = `translate3d(${(bx + (BUB - size) / 2).toFixed(2)}px, ${(by + (BUB - size) / 2).toFixed(2)}px, 0)`;
    }
  } else if (bubble.style.opacity !== "0") {
    bubble.style.opacity = "0";
    goo.style.visibility = "hidden";
  }

  const prog = clamp(sp.prog.x);
  const xv = clamp(sp.xvol.x);
  progressRow.style.opacity = (prog * (1 - xv)).toFixed(3);
  progressRow.style.filter = xv > 0.01 ? `blur(${(xv * 6).toFixed(2)}px)` : "none";
  volumeRow.style.opacity = xv.toFixed(3);
  volumeRow.style.filter = xv > 0.99 ? "none" : `blur(${((1 - xv) * 6).toFixed(2)}px)`;
  volumeRow.style.transform = `scale(${lerp(0.96, 1, sp.xvol.x).toFixed(4)})`;
  const row = Math.max(sp.prog.x, sp.xvol.x);
  controlsRow.style.transform = `translateY(${(-(1 - row) * PROGRESS_H).toFixed(2)}px)`;

  const scrub = sp.scrub.x;
  trackBg.style.height = lerp(6, 10, scrub).toFixed(2) + "px";
  trackBg.style.transform = `scaleX(${(1 + sp.stretch.x).toFixed(4)})`;
  const tone = (0.5 + 0.45 * clamp(scrub)).toFixed(3);
  for (const el of timeEls) el.style.color = `rgba(255,255,255,${tone})`;

  volFill.style.transform = `translateX(${(-(1 - clamp(sp.vol.x)) * 100).toFixed(2)}%)`;
  volFillPanel.style.transform = volFill.style.transform;

  const pp = sp.pp.x;
  if (Math.abs(pp - lastPP) > 0.0005) {
    lastPP = pp;
    ppA.setAttribute("d", morphPath(0, pp));
    ppB.setAttribute("d", morphPath(1, pp));
  }
}

let lastRect = "";
let lastRectAt = 0;

function reportRect(force) {
  if (!native) return;
  const W = window.innerWidth;
  let r;
  if (state.fullscreen && !state.showInFullscreen) {
    r = [0, 0, 0, 0];
  } else if (hiddenNow) {
    r = [W / 2 - 61, 0, 122, 4];
  } else {
    const half = (sp.w.x * sp.s.x) / 2 + 5;
    const extra = sp.bub.target > 0 ? (BUB_GAP + BUB) * clamp(sp.bub.x) : 0;
    const top = Math.max(0, sp.y.x - 5);
    r = [W / 2 + sp.gx.x - half, top, half * 2 + extra, sp.y.x + sp.h.x + 5 - top];
  }
  const key = r.map((n) => Math.round(n)).join(",");
  const now = performance.now();
  if (key === lastRect || (!force && now - lastRectAt < 32)) return;
  lastRect = key;
  lastRectAt = now;
  const [x, y, w, h] = r.map((n) => Math.round(n));
  invoke("set_hit_rect", { x, y, w, h });
}

/* marquee text */

class Marquee {
  constructor(el) {
    this.el = el;
    this.span = el.querySelector(".mq");
    this.field = el.dataset.field;
    this.view = el.closest(".view").dataset.view;
    this.group = el.closest(".line-text") ? "inline" : el.closest(".mini-text") ? "stacked" : "";
    this.text = "";
    this.natural = 0;
    this.anims = [];
    this.timer = 0;
    this.swap = null;
    this.next = null;
  }

  fill(target, text) {
    if (this.field !== "combo") {
      target.textContent = text;
      return;
    }
    const [title, artist, flag] = text.split("\u0001");
    target.textContent = "";
    const head = document.createElement("span");
    head.className = "line-title";
    head.textContent = title;
    target.appendChild(head);
    if (flag) {
      const badge = document.createElement("span");
      badge.className = "e-badge";
      badge.textContent = "E";
      target.appendChild(badge);
    }
    if (artist) {
      const tail = document.createElement("span");
      tail.className = "line-artist";
      tail.textContent = artist;
      target.appendChild(tail);
    }
  }

  set(text) {
    this.stop();
    this.text = text;
    this.fill(this.span, text);
    this.natural = this.span.offsetWidth;
    if (this.view === "compact" && fitCompact()) {
      measure();
      update();
    }
    updateClips();
  }

  stop() {
    clearTimeout(this.timer);
    for (const a of this.anims) a.cancel();
    this.anims = [];
    if (this.el.classList.contains("scrolling")) {
      this.el.classList.remove("scrolling");
      this.fill(this.span, this.text);
    }
  }

  startSoon() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.start(), 900);
  }

  start() {
    if (this.anims.length || MODES[cur].view !== this.view) return;
    const single = this.span.offsetWidth;
    if (single - this.el.clientWidth <= 1) return;
    const gap = 46;
    const copy = document.createElement("span");
    this.fill(copy, this.text);
    copy.style.marginLeft = gap + "px";
    this.span.appendChild(copy);
    this.el.classList.add("scrolling");
    const distance = single + gap;
    const pause = 2200;
    const travel = (distance / 30) * 1000;
    const duration = pause + travel;
    const p = pause / duration;
    const opts = { duration, iterations: Infinity, easing: "linear" };
    this.anims = [
      this.span.animate(
        [
          { transform: "translateX(0)", offset: 0 },
          { transform: "translateX(0)", offset: p },
          { transform: `translateX(${-distance}px)`, offset: 1 },
        ],
        opts,
      ),
      this.el.animate(
        [
          { "--lf": "0px", offset: 0 },
          { "--lf": "0px", offset: p },
          { "--lf": "16px", offset: Math.min(0.98, p + 300 / duration) },
          { "--lf": "16px", offset: Math.max(0.985, 1 - 300 / duration) },
          { "--lf": "0px", offset: 1 },
        ],
        opts,
      ),
    ];
  }

  change(text) {
    if (text === this.text && this.next === null) return;
    const visible = MODES[cur].view === this.view && views[this.view].p.x > 0.5;
    if (!visible) {
      if (this.swap) this.swap.cancel();
      this.swap = null;
      this.next = null;
      this.set(text);
      if (MODES[cur].view === this.view) this.startSoon();
      return;
    }
    if (this.next !== null) {
      this.next = text;
      return;
    }
    this.next = text;
    const out = this.el.animate(
      { opacity: [1, 0], filter: ["blur(0px)", "blur(5px)"], transform: ["translateY(0)", "translateY(-5px)"] },
      { duration: 150, easing: "ease-in", fill: "forwards" },
    );
    this.swap = out;
    out.finished
      .then(() => {
        const value = this.next;
        this.next = null;
        this.set(value);
        out.cancel();
        this.swap = animateSpring(
          this.el,
          { opacity: [0, 1], filter: ["blur(5px)", "blur(0px)"], transform: ["translateY(6px)", "translateY(0)"] },
          Springs.snappy,
          { fill: "none" },
        );
        this.startSoon();
      })
      .catch(() => {});
  }
}

const marquees = $$(".marquee").map((el) => new Marquee(el));

function setField(field, text) {
  for (const m of marquees) if (m.field === field) m.change(text);
}

/* artwork + color */

const artImgs = [$("#artA"), $("#artB")];
const ambLayers = [$("#ambA"), $("#ambB")];
const auraLayers = [$("#auraA"), $("#auraB")];
let artFlip = 0;

function setArt(url, accent) {
  if (!url) {
    for (const el of artImgs) el.classList.remove("on");
    for (const el of ambLayers) el.classList.remove("on");
    for (const el of auraLayers) el.classList.remove("on");
    state.hasArt = false;
    document.body.style.setProperty("--accent", "#ffffff");
    placeHeroes();
    kick();
    return;
  }
  artFlip ^= 1;
  const img = artImgs[artFlip];
  const other = artImgs[artFlip ^ 1];
  const amb = ambLayers[artFlip];
  const ambOther = ambLayers[artFlip ^ 1];
  const apply = () => {
    img.classList.add("on");
    other.classList.remove("on");
    heroArt.appendChild(img);
    amb.style.backgroundImage = `url("${url}")`;
    amb.classList.add("on");
    ambOther.classList.remove("on");
    auraLayers[artFlip].style.backgroundImage = `url("${url}")`;
    auraLayers[artFlip].classList.add("on");
    auraLayers[artFlip ^ 1].classList.remove("on");
    state.hasArt = true;
    if (accent) document.body.style.setProperty("--accent", `rgb(${accent[0]} ${accent[1]} ${accent[2]})`);
    placeHeroes();
    kick();
  };
  img.onload = apply;
  img.onerror = () => setArt(null);
  img.src = url;
}

/* waveform */

let levelRaw = 0;
let levelPeak = 0.08;
let levelAt = -1e9;
let waveClock = 0;

function onLevel(v) {
  levelRaw = v;
  levelAt = performance.now();
  levelPeak = Math.max(v, levelPeak * 0.9992, 0.02);
  if (state.media && state.media.playing) kick();
}

function currentLevel(now) {
  if (native && now - levelAt < 500) return Math.pow(clamp(levelRaw / levelPeak), 0.75);
  return 0.72 + 0.26 * Math.sin(now / 640);
}

let callIncoming = 0;
let callOutgoing = 0;
let callAt = -1e9;
let callLoudAt = -1e9;

function onCallLevel(levels) {
  const now = performance.now();
  callIncoming = Math.max(0, levels.incoming || 0);
  callOutgoing = Math.max(0, levels.outgoing || 0);
  callAt = now;
  if (Math.max(callIncoming, callOutgoing) > 0.002) {
    callLoudAt = now;
  }
  if (state.call) kick();
}

function callLevelNow(now, outgoing) {
  if (!native) {
    if (previewVoice) return previewVoice[outgoing ? 1 : 0] * (0.6 + 0.4 * Math.random());
    const turn = Math.sin(now / 1500 + (outgoing ? 2.4 : 0));
    return turn > 0.15 ? clamp(turn * (0.55 + 0.45 * Math.sin(now / (outgoing ? 97 : 83)))) : 0;
  }
  const level = outgoing ? callOutgoing : callIncoming;
  return now - callAt < 500 && level > 0.002 ? Math.pow(clamp((level - 0.002) * 8), 0.65) : 0;
}

const VOICE_SPRING = { response: 0.16, damping: 0.72 };
let previewVoice = null;
let voiceClock = 0;
let voiceLive = false;

function stepVoice(now) {
  voiceIn.pop();
  voiceIn.unshift(callLevelNow(now, false) * (0.7 + 0.3 * Math.random()));
  voiceOut.pop();
  voiceOut.unshift(callLevelNow(now, true) * (0.7 + 0.3 * Math.random()));
  let live = false;
  for (let i = 0; i < 14; i++) {
    const theirs = voiceIn[i] * VOICE_SHAPE[i];
    const mine = voiceOut[13 - i] * VOICE_SHAPE[13 - i];
    barSprings[i].to(clamp(Math.max(theirs, mine) + Math.min(theirs, mine) * 0.5), VOICE_SPRING);
    if (theirs > 0.01 || mine > 0.01) live = true;
  }
  return live;
}

function tickWave(dt, now) {
  if (sp.wo.x < 0.01 && sp.wo.target === 0) return false;
  const source = waveSource();
  const voice = source === "call";
  let playing = !voice && !!(state.media && state.media.playing);
  if (voice) {
    voiceClock -= dt;
    if (voiceClock <= 0) {
      voiceClock = 0.05;
      voiceLive = stepVoice(now);
    }
    playing = voiceLive || !native || now - callLoudAt < 700;
  } else if (playing) {
    waveClock -= dt;
    if (waveClock <= 0) {
      waveClock = 0.075 + Math.random() * 0.06;
      const level = currentLevel(now);
      barSprings.forEach((b, i) => {
        const jitter = 0.22 + 0.78 * Math.random();
        b.to(clamp(level * (BAR_SHAPE[i] || 0) * jitter * 1.12 + 0.025), { response: 0.15 + (i % 3) * 0.022, damping: 0.6 });
      });
    }
  } else {
    for (const b of barSprings) b.to(0, Springs.smooth);
  }
  let active = playing;
  barSprings.forEach((b, i) => {
    active = b.step(dt) || active;
  });
  layoutBars();
  return active;
}

let meterOn = null;

function syncMeter() {
  const want = !!(state.media && state.media.playing) && !(state.fullscreen && !state.showInFullscreen);
  if (want === meterOn) return;
  meterOn = want;
  invoke("set_meter", { on: want });
}

/* progress + scrubbing */

const tEl = $("#tEl");
const tRem = $("#tRem");
const track = $("#track");
let scrubbing = false;
let scrubFraction = 0;
let trackHover = false;
let seekHoldUntil = 0;

function fmt(sec) {
  sec = Math.max(0, Math.round(sec));
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = String(sec % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

function mediaPos(now) {
  const m = state.media;
  if (!m) return 0;
  const pos = m.playing ? m.pos0 + (now - m.posT) / 1000 : m.pos0;
  return m.duration > 0 ? clamp(pos, 0, m.duration) : Math.max(0, pos);
}

function setText(el, text) {
  if (el.textContent !== text) el.textContent = text;
}

function tickProgress(now) {
  const m = state.media;
  if (cur !== "expanded" || !m || m.duration <= 0) return false;
  const pos = scrubbing ? scrubFraction * m.duration : mediaPos(now);
  const f = clamp(pos / m.duration);
  trackFill.style.transform = `translateX(${(-(1 - f) * 100).toFixed(3)}%)`;
  setText(tEl, fmt(pos));
  setText(tRem, "-" + fmt(m.duration - pos));
  return m.playing || scrubbing;
}

function scrubTo(ev) {
  const rect = track.getBoundingClientRect();
  const raw = (ev.clientX - rect.left) / rect.width;
  scrubFraction = clamp(raw);
  const over = raw < 0 ? raw * rect.width : raw > 1 ? (raw - 1) * rect.width : 0;
  trackBg.style.transformOrigin = over < 0 ? "100% 50%" : "0% 50%";
  sp.stretch.snap(Math.abs(rubber(over, 46)) / rect.width);
  sp.stretch.settled = false;
  kick();
}

track.addEventListener("pointerenter", () => {
  trackHover = true;
  sp.scrub.to(1, Springs.snappy);
  kick();
});
track.addEventListener("pointerleave", () => {
  trackHover = false;
  if (!scrubbing) sp.scrub.to(0, Springs.smooth);
  kick();
});
track.addEventListener("pointerdown", (ev) => {
  if (!state.media || state.media.duration <= 0) return;
  scrubbing = true;
  track.setPointerCapture(ev.pointerId);
  invoke("set_capture", { on: true });
  sp.scrub.to(1, Springs.snappy);
  scrubTo(ev);
});
track.addEventListener("pointermove", (ev) => {
  if (scrubbing) scrubTo(ev);
});
const endScrub = (ev) => {
  if (!scrubbing) return;
  scrubbing = false;
  invoke("set_capture", { on: false });
  const m = state.media;
  if (m && ev.type === "pointerup") {
    m.pos0 = scrubFraction * m.duration;
    m.posT = performance.now();
    seekHoldUntil = m.posT + 1400;
    invoke("media_seek", { position: m.pos0 });
    mock.seek(m.pos0);
  }
  sp.stretch.to(0, Springs.bouncy);
  if (!trackHover) sp.scrub.to(0, Springs.smooth);
  kick();
};
track.addEventListener("pointerup", endScrub);
track.addEventListener("pointercancel", endScrub);

/* controls */

function pressable(btn) {
  let pressAnim = null;
  const glyph = () => btn.firstElementChild || btn;
  const release = () => {
    if (!btn.classList.contains("pressed")) return;
    btn.classList.remove("pressed");
    if (pressAnim) pressAnim.cancel();
    pressAnim = animateSpring(glyph(), { transform: ["scale(0.84)", "scale(1)"] }, Springs.bouncy, { fill: "none" });
  };
  btn.addEventListener("pointerdown", () => {
    btn.classList.add("pressed");
    if (pressAnim) pressAnim.cancel();
    pressAnim = glyph().animate({ transform: ["scale(1)", "scale(0.84)"] }, { duration: 110, easing: "ease-out", fill: "forwards" });
  });
  btn.addEventListener("pointerup", release);
  btn.addEventListener("pointerleave", release);
  btn.addEventListener("pointercancel", release);
}

function skipAnimation(btn) {
  const a = btn.querySelector(".tri-a");
  const b = btn.querySelector(".tri-b");
  const c = btn.querySelector(".tri-c");
  for (const el of [a, b, c]) for (const anim of el.getAnimations()) anim.cancel();
  const spring = { response: 0.36, damping: 0.74 };
  animateSpring(a, { transform: ["translateX(0px)", "translateX(12px)"] }, spring, { fill: "none" });
  animateSpring(b, { transform: ["translateX(0px) scale(1)", "translateX(6px) scale(0)"], opacity: [1, 0] }, spring, { fill: "none" });
  animateSpring(c, { transform: ["scale(0)", "scale(1)"], opacity: [0, 1] }, spring, { fill: "none" });
}

let optimisticUntil = 0;

function applyPlaying(playing, now = performance.now()) {
  const m = state.media;
  if (!m || m.playing === playing) return;
  m.pos0 = mediaPos(now);
  m.posT = now;
  m.playing = playing;
  state.pausedAt = playing ? 0 : now;
  sp.pp.to(playing ? 1 : 0);
}

for (const btn of $$(".ctl")) pressable(btn);

$("#btnPlay").addEventListener("click", () => {
  const m = state.media;
  if (!m) return;
  applyPlaying(!m.playing);
  optimisticUntil = performance.now() + 1300;
  invoke("media_cmd", { cmd: "toggle" });
  mock.toggle();
  update();
});

$("#btnNext").addEventListener("click", () => {
  skipAnimation($("#btnNext"));
  sp.ak.impulse(-2.4);
  invoke("media_cmd", { cmd: "next" });
  mock.next(1);
  kick();
});

$("#btnPrev").addEventListener("click", () => {
  skipAnimation($("#btnPrev"));
  sp.ak.impulse(-2.4);
  invoke("media_cmd", { cmd: "prev" });
  mock.next(-1);
  kick();
});

/* island interaction */

let leaveTimer = 0;

function setHover(on) {
  if (on === state.hover) return;
  clearTimeout(leaveTimer);
  if (on) {
    state.hover = true;
    update();
    return;
  }
  const settle = () => {
    state.hover = false;
    state.expanded = false;
    state.focus = null;
    sp.s.to(1, Springs.bouncy);
    update();
  };
  if (scrubbing) return;
  leaveTimer = setTimeout(settle, state.expanded ? 520 : 180);
}

function nudge() {
  sp.w.impulse(240);
  sp.h.impulse(46);
  kick();
}

const onControl = (ev) =>
  !!ev.target.closest(".ctl, .track, .round, .chip, .tile, .sx-row, .xp-controls, .xp-progress, .xp-volume, .cx-actions");

function nearControl(ev) {
  for (const el of $$(".view.on .ctl, .view.on .round, .view.on .chip, .view.on .track, .view.on .tile")) {
    const r = el.getBoundingClientRect();
    if (!r.width) continue;
    if (ev.clientX >= r.left - 18 && ev.clientX <= r.right + 18 && ev.clientY >= r.top - 12 && ev.clientY <= r.bottom + 12) return true;
  }
  return false;
}

island.addEventListener("pointerdown", (ev) => {
  if (onControl(ev) || nearControl(ev)) return;
  sp.s.to(0.955, Springs.press);
  kick();
});

const releasePress = () => {
  if (sp.s.target !== 1) {
    sp.s.to(1, Springs.bouncy);
    kick();
  }
};
island.addEventListener("pointerup", releasePress);
island.addEventListener("pointercancel", releasePress);
island.addEventListener("pointerleave", releasePress);

island.addEventListener("click", (ev) => {
  if (onControl(ev) || nearControl(ev)) return;
  if (state.expanded) {
    state.expanded = false;
  } else if (state.primaryNow && EXPANDED_OF[state.primaryNow]) {
    state.expanded = true;
    state.expandedFor = state.primaryNow;
    state.transient = null;
  } else {
    nudge();
  }
  update();
});

island.addEventListener(
  "wheel",
  (ev) => {
    ev.preventDefault();
    if (cur === "expanded" && ev.target.closest(".track")) return seekBy(ev.deltaY < 0 ? 5 : -5);
    if (cur === "shelfx" && ev.target.closest(".sx-row")) {
      shelfRow.scrollLeft += ev.deltaY;
      return;
    }
    const step = ev.deltaY < 0 ? 0.02 : -0.02;
    const level = clamp(volume.level + step);
    invoke("set_volume", { level });
    if (!native) onVolume({ level, muted: false, show: true });
  },
  { passive: false },
);

island.addEventListener("contextmenu", (ev) => ev.preventDefault());
document.addEventListener("dragstart", (ev) => ev.preventDefault());

bubble.addEventListener("click", () => {
  const primary = state.primaryNow;
  const secondary = state.secondaryNow;
  if (!primary || !secondary) return;
  const rank = state.rank.filter((id) => id !== secondary);
  rank.splice(rank.indexOf(primary), 0, secondary);
  state.rank = rank;
  state.focus = null;
  state.expanded = false;
  try {
    localStorage.setItem("islet.rank", JSON.stringify(rank));
  } catch {}
  update();
});

if (!native) {
  for (const el of [island, bubble]) {
    el.addEventListener("pointerenter", () => setHover(true));
    el.addEventListener("pointerleave", () => setHover(false));
  }
}

/* mode resolution */

let wake = 0;

function activeList(now) {
  const m = state.media;
  return state.rank.filter((id) => {
    if (id === "call") return !!state.call && state.showCalls;
    if (id === "media") return !!m && (m.playing || now - state.pausedAt < PAUSE_LINGER);
    if (id === "timer") return !!state.timer;
    if (id === "rec") return !!state.rec;
    return state.shelf.length > 0;
  });
}

function resolve(now) {
  const list = activeList(now);
  let primary = state.focus && list.includes(state.focus) ? state.focus : list[0] || null;
  if (!primary && state.media && (state.hover || state.expanded)) primary = "media";
  const secondary = list.find((id) => id !== primary) || null;
  if (state.expanded && primary !== state.expandedFor) state.expanded = false;
  let mode;
  if (state.dropping) mode = "drop";
  else if (state.expanded && primary) mode = EXPANDED_OF[primary];
  else if (state.transient) mode = state.transient.mode;
  else if (primary) mode = COMPACT_OF[primary];
  else mode = state.hover ? "clock" : "idle";
  return { mode, primary, secondary };
}

function setBubbleKind(kind) {
  if (bubble.dataset.kind === kind) return;
  bubble.dataset.kind = kind;
  if (sp.bub.x > 0.5) {
    sp.bubk.snap(0.6);
    sp.bubk.to(1, Springs.bouncy);
  }
}

function update() {
  const now = performance.now();
  if (readMetricsKey() !== metricsKey) applyMetrics();
  if (state.transient && now >= state.transient.until) state.transient = null;
  const { mode, primary, secondary } = resolve(now);
  state.primaryNow = primary;
  state.secondaryNow = secondary;
  const overlay = !!state.transient && mode === state.transient.mode && OVER_FULLSCREEN.has(mode);
  hiddenNow = (state.fullscreen && !state.showInFullscreen && !overlay) || (state.hideIdle && mode === "idle");
  setMode(mode, state.hover && !TALL.has(mode) && !hiddenNow);
  placeHeroes();

  const split = !!secondary && !TALL.has(mode) && !hiddenNow;
  if (TALL.has(mode) || TALL.has(lastMode)) bubbleFade = true;
  else if (sp.bub.settled) bubbleFade = false;
  lastMode = mode;
  if (split) setBubbleKind(secondary);
  sp.bub.to(split ? 1 : 0, split ? SPLIT : Springs.collapse);
  sp.gx.to(split ? -snap((BUB + BUB_GAP) / 2) : 0, split ? Springs.morph : Springs.collapse);
  bubble.classList.toggle("on", split);
  bubble.classList.toggle("still", !(state.media && state.media.playing));
  const watching = state.cameraUsers.length > 0;
  micDot.dataset.kind = watching ? "camera" : "mic";
  micDot.classList.toggle("on", mode === "idle" && !hiddenNow && watching);

  sp.y.to(hiddenNow ? -(sp.h.target + 28) : TOP, hiddenNow ? Springs.collapse : Springs.bouncy);
  if (!hiddenNow && sp.s.target !== 0.955) sp.s.to(1, Springs.bouncy);

  syncMeter();
  if (mode === "clock") tickClock();
  kick();

  clearTimeout(wake);
  const due = [];
  if (state.transient) due.push(state.transient.until);
  if (state.panelVolumeUntil > now) due.push(state.panelVolumeUntil);
  if (state.media && !state.media.playing && state.pausedAt + PAUSE_LINGER > now) due.push(state.pausedAt + PAUSE_LINGER);
  if (due.length) wake = setTimeout(update, Math.max(16, Math.min(...due) - now + 16));
}

function flash(mode, ms) {
  state.transient = { mode, until: performance.now() + ms };
  update();
}

/* data handlers */

const srcName = $("#srcName");

function onMedia(p) {
  const now = performance.now();
  if (!p || !p.present) {
    if (state.media) {
      state.media = null;
      state.pausedAt = 0;
      setArt(null);
      update();
    }
    return;
  }
  const prev = state.media;
  const trackChanged = !prev || prev.title !== p.title || prev.artist !== p.artist;
  const m = prev || { playing: false, pos0: 0, posT: now, duration: 0 };
  m.title = p.title;
  m.artist = p.artist;
  m.app = p.app;
  m.duration = p.duration || 0;
  m.canShuffle = !!p.canShuffle;
  m.canRepeat = !!p.canRepeat;
  if (now > extrasHoldUntil) {
    m.shuffle = !!p.shuffle;
    m.repeat = p.repeat || 0;
  }
  state.media = m;
  paintExtras();

  if (trackChanged || now > seekHoldUntil) {
    const drift = Math.abs(mediaPos(now) - p.position);
    if (trackChanged || drift > 1.3 || !p.playing) {
      m.pos0 = p.position || 0;
      m.posT = now;
    }
  }

  if (!prev) {
    m.playing = p.playing;
    state.pausedAt = p.playing ? 0 : now - PAUSE_LINGER;
    sp.pp.to(p.playing ? 1 : 0);
  } else if (now > optimisticUntil || trackChanged) {
    applyPlaying(p.playing, now);
  }

  if (trackChanged) lookupExplicit(m);
  setField("title", p.title || "Unknown");
  setField("artist", p.artist || p.app || "");
  paintExplicit();
  setText(srcName, p.app || "Now Playing");

  if (!p.artId && state.hasArt) setArt(null);
  update();
}

function onArt(p) {
  if (!p || !p.url) return setArt(null);
  setArt(p.url, p.accent);
}

const volume = { level: 0.5, muted: false };
const volIcons = [$("#volIcon"), $("#volIconPanel")];
const volPcts = [$("#volPct"), $("#volPctPanel")];

function showVolume() {
  const now = performance.now();
  if (now < state.volumeQuietUntil) return update();
  if (state.expanded && cur === "expanded") {
    state.panelVolumeUntil = now + 1700;
    return update();
  }
  state.expanded = false;
  flash("volume", 1700);
}

function onVolume(p) {
  volume.level = p.level;
  volume.muted = p.muted;
  const shown = p.muted ? 0 : p.level;
  sp.vol.to(shown, Springs.snappy);
  for (const el of volPcts) setText(el, String(Math.round(shown * 100)));
  for (const icon of volIcons) {
    const waves = $$(".wv", icon);
    icon.classList.toggle("muted", p.muted);
    waves[0].classList.toggle("off", shown <= 0.001);
    waves[1].classList.toggle("off", shown < 0.34);
    waves[2].classList.toggle("off", shown < 0.67);
  }
  if (p.show) showVolume();
  else kick();
}

function onBattery(p) {
  const prev = state.battery;
  state.battery = p;
  if (!p.present) return;
  const pct = Math.round(p.percent);
  setText($("#chgPct"), pct + "%");
  setText($("#lowPct"), pct + "%");
  $("#chgFill").style.width = clamp(pct, 6, 100) + "%";
  $("#lowFill").style.width = clamp(pct, 6, 100) + "%";
  if (!prev) return;
  if (p.charging && !prev.charging) flash("charge", 3400);
  else if (!p.charging && pct <= 20 && prev.percent > 20) flash("lowbat", 4200);
  else if (!p.charging && pct <= 10 && prev.percent > 10) flash("lowbat", 4200);
}

const timerTime = $("#timerTime");
const timerLabel = $(".view[data-view='timer'] .hud-label");
const timerTimeX = $("#timerTimeX");
const btnTimerPause = $("#btnTimerPause");
let timerTick = 0;

function paintTimer() {
  const t = state.timer;
  if (!t) return 0;
  const left = Math.max(0, t.paused ? t.left : (t.end - performance.now()) / 1000);
  const text = fmt(Math.ceil(left));
  setText(timerTime, text);
  setText(timerTimeX, text);
  return left;
}

function onTimer(seconds) {
  clearInterval(timerTick);
  if (!seconds || seconds <= 0) {
    state.timer = null;
    update();
    return;
  }
  state.timer = { end: performance.now() + seconds * 1000, total: seconds, paused: false, left: seconds };
  setText(timerLabel, "Timer");
  views.timer.el.classList.remove("done");
  setSf(btnTimerPause.firstElementChild, "pause");
  const tick = () => {
    const t = state.timer;
    if (!t) return clearInterval(timerTick);
    if (paintTimer() > 0 || t.paused) return;
    clearInterval(timerTick);
    state.timer = null;
    setText(timerLabel, "Timer Done");
    views.timer.el.classList.add("done");
    flash("timer", 5200);
    let n = 0;
    const bounce = setInterval(() => {
      nudge();
      if (++n >= 3) clearInterval(bounce);
    }, 620);
  };
  tick();
  timerTick = setInterval(tick, 250);
  flash("timer", 2600);
}

btnTimerPause.addEventListener("click", () => {
  const t = state.timer;
  if (!t) return;
  const now = performance.now();
  if (t.paused) t.end = now + t.left * 1000;
  else t.left = Math.max(0, (t.end - now) / 1000);
  t.paused = !t.paused;
  setSf(btnTimerPause.firstElementChild, t.paused ? "play" : "pause");
  paintTimer();
});

$("#btnTimerCancel").addEventListener("click", () => onTimer(0));

const idleDay = $("#idleDay");
const idleTime = $("#idleTime");

function tickClock() {
  const d = new Date();
  setText(idleDay, d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" }));
  setText(idleTime, d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }));
}
setInterval(() => cur === "clock" && tickClock(), 5000);

/* glyphs */

const ICONS = {
  phone: "M6.62 10.79c1.44 2.83 3.76 5.14 6.59 6.59l2.2-2.2c.27-.27.67-.36 1.02-.24 1.12.37 2.33.57 3.57.57.55 0 1 .45 1 1V20c0 .55-.45 1-1 1-9.39 0-17-7.61-17-17 0-.55.45-1 1-1h3.5c.55 0 1 .45 1 1 0 1.25.2 2.45.57 3.57.11.35.03.74-.25 1.02l-2.2 2.2z",
  mic: "M12 14c1.66 0 2.99-1.34 2.99-3L15 5c0-1.66-1.34-3-3-3S9 3.34 9 5v6c0 1.66 1.34 3 3 3zm5.3-3c0 3-2.54 5.1-5.3 5.1S6.7 14 6.7 11H5c0 3.41 2.72 6.23 6 6.72V21h2v-3.28c3.28-.48 6-3.3 6-6.72h-1.7z",
  micoff: "M19 11h-1.7c0 .74-.16 1.43-.43 2.05l1.23 1.23c.56-.98.9-2.09.9-3.28zm-4.02.17c0-.06.02-.11.02-.17V5c0-1.66-1.34-3-3-3S9 3.34 9 5v.18l5.98 5.99zM4.27 3L3 4.27l6.01 6.01V11c0 1.66 1.33 3 2.99 3 .22 0 .44-.03.65-.08l1.66 1.66c-.71.33-1.5.52-2.31.52-2.76 0-5.3-2.1-5.3-5.1H5c0 3.41 2.72 6.23 6 6.72V21h2v-3.28c.91-.13 1.77-.45 2.54-.9L19.73 21 21 19.73 4.27 3z",
  speaker: "M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z",
  pause: "M6 5h4v14H6zm8 0h4v14h-4z",
  play: "M8 5v14l11-7z",
  close: "M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z",
  tray: "M19 3H4.99c-1.11 0-1.98.9-1.98 2L3 19c0 1.1.88 2 1.99 2H19c1.1 0 2-.9 2-2V5c0-1.1-.9-2-2-2zm0 12h-4c0 1.66-1.35 3-3 3s-3-1.34-3-3H4.99V5H19v10z",
  headphones: "M12 3a9 9 0 0 0-9 9v7c0 1.1.9 2 2 2h4v-8H5v-1c0-3.87 3.13-7 7-7s7 3.13 7 7v1h-4v8h4c1.1 0 2-.9 2-2v-7a9 9 0 0 0-9-9z",
  speakerbox: "M17 2H7c-1.1 0-2 .9-2 2v16c0 1.1.9 1.99 2 1.99L17 22c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm-5 2c1.1 0 2 .9 2 2s-.9 2-2 2a2 2 0 0 1 0-4zm0 16c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z",
  display: "M21 3H3c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h5v2h8v-2h5c1.1 0 1.99-.9 1.99-2L23 5c0-1.1-.9-2-2-2zm0 14H3V5h18v12z",
  controller: "M21.58 16.09l-1.09-7.66A3.996 3.996 0 0 0 16.53 5H7.47C5.48 5 3.79 6.46 3.51 8.43l-1.09 7.66C2.2 17.63 3.39 19 4.94 19c.68 0 1.32-.27 1.8-.75L9 16h6l2.25 2.25c.48.48 1.13.75 1.8.75 1.56 0 2.75-1.37 2.53-2.91zM11 11H9v2H8v-2H6v-1h2V8h1v2h2v1zm4-1c-.55 0-1-.45-1-1s.45-1 1-1 1 .45 1 1-.45 1-1 1zm2 3c-.55 0-1-.45-1-1s.45-1 1-1 1 .45 1 1-.45 1-1 1z",
  caps: "M12 8.41L16.59 13 18 11.59l-6-6-6 6L7.41 13 12 8.41zM6 18h12v-2H6v2z",
  shuffle: "M10.59 9.17L5.41 4 4 5.41l5.17 5.17 1.42-1.41zM14.5 4l2.04 2.04L4 18.59 5.41 20 17.96 7.46 20 9.5V4h-5.5zm.33 9.41l-1.41 1.41 3.13 3.13L14.5 20H20v-5.5l-2.04 2.04-3.13-3.13z",
  repeat: "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z",
  repeat1: "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4zm-4-2V9h-1l-2 1v1h1.5v4H13z",
  file: "M6 2c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6H6zm7 7V3.5L18.5 9H13z",
  folder: "M10 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z",
};

SF.play = { vb: "8 5 11 14", d: "M8 5v14l11-7z" };

const sfIcon = (name) => {
  const glyph = SF[name];
  return glyph ? `<svg viewBox="${glyph.vb}"><path d="${glyph.d}"/></svg>` : "";
};

function setSf(el, name) {
  if (el.dataset.sf === name && el.firstChild) return;
  el.dataset.sf = name;
  el.innerHTML = sfIcon(name);
}

const svgIcon = (name) => {
  if (name === "open") return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" style="fill:none"><path d="M13.5 4.5H19.5V10.5M19.5 4.5L11 13M10 5.5H7.5a3 3 0 0 0-3 3v8a3 3 0 0 0 3 3h8a3 3 0 0 0 3-3V14"/></svg>`;
  if (name === "wifi") return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" style="fill:none"><path d="M2.8 9.3a13.4 13.4 0 0 1 18.4 0M6.1 12.9a8.6 8.6 0 0 1 11.8 0M9.4 16.4a3.9 3.9 0 0 1 5.2 0"/><circle cx="12" cy="19.4" r="1.3" fill="currentColor" stroke="none"/></svg>`;
  if (name === "speaker") return `<svg viewBox="0 0 26 24"><path d="M2.6 9.1h3.3l4.6-4c.7-.6 1.7-.1 1.7.8v12.2c0 .9-1 1.4-1.7.8l-4.6-4H2.6c-.6 0-1.1-.5-1.1-1.1V10.2c0-.6.5-1.1 1.1-1.1z"/><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M15.6 9.2a4 4 0 0 1 0 5.6"/><path d="M18.4 6.6a7.6 7.6 0 0 1 0 10.8"/><path d="M21.2 4a11.4 11.4 0 0 1 0 16"/></g></svg>`;
  if (name === "mic") return `<svg viewBox="0 0 24 24"><rect x="9" y="2.5" width="6" height="12" rx="3"/><path d="M6.5 10.5v1a5.5 5.5 0 0 0 11 0v-1M12 17v4M9 21h6" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>`;
  return `<svg viewBox="0 0 24 24"><path d="${ICONS[name] || ""}"/></svg>`;
};

function setIcon(el, name) {
  if (el.dataset.icon === name && el.firstChild) return;
  el.dataset.icon = name;
  el.innerHTML = svgIcon(name);
}

for (const el of $$("[data-icon]")) el.innerHTML = svgIcon(el.dataset.icon);
for (const el of $$("[data-sf]")) el.innerHTML = sfIcon(el.dataset.sf);

/* shuffle, repeat, scroll to seek */

const btnShuffle = $("#btnShuffle");
const btnRepeat = $("#btnRepeat");
let extrasHoldUntil = 0;
let seekTimer = 0;

function paintExtras() {
  const m = state.media;
  btnShuffle.classList.toggle("can", !!(m && m.canShuffle));
  btnShuffle.classList.toggle("active", !!(m && m.shuffle));
  btnRepeat.classList.toggle("can", !!(m && m.canRepeat));
  btnRepeat.classList.toggle("active", !!(m && m.repeat));
  setIcon(btnRepeat, m && m.repeat === 1 ? "repeat1" : "repeat");
}

btnShuffle.addEventListener("click", () => {
  const m = state.media;
  if (!m) return;
  m.shuffle = !m.shuffle;
  extrasHoldUntil = performance.now() + 1600;
  paintExtras();
  invoke("media_cmd", { cmd: "shuffle" });
});

btnRepeat.addEventListener("click", () => {
  const m = state.media;
  if (!m) return;
  m.repeat = m.repeat === 0 ? 2 : m.repeat === 2 ? 1 : 0;
  extrasHoldUntil = performance.now() + 1600;
  paintExtras();
  invoke("media_cmd", { cmd: "repeat" });
});

function seekBy(delta) {
  const m = state.media;
  if (!m || m.duration <= 0) return;
  const now = performance.now();
  m.pos0 = clamp(mediaPos(now) + delta, 0, m.duration);
  m.posT = now;
  seekHoldUntil = now + 1400;
  clearTimeout(seekTimer);
  seekTimer = setTimeout(() => {
    const position = mediaPos(performance.now());
    invoke("media_seek", { position });
    mock.seek(position);
  }, 160);
  kick();
}

/* calls */

const CALL_COLORS = {
  discord: "#5865f2",
  telegram: "#2aabee",
  whatsapp: "#25d366",
  teams: "#5b5fc7",
  zoom: "#0b5cff",
  skype: "#00aff0",
  slack: "#4a154b",
  signal: "#3a76f0",
  viber: "#7360f2",
  steam: "#1a9fff",
  browser: "#8e8e93",
};
const callTime = $("#callTime");
const callTimeX = $("#callTimeX");
const callName = $("#callName");
const callSub = $("#callSub");
const callAvatar = $("#callAvatar");
const btnMic = $("#btnMic");
const btnSound = $("#btnSound");

function tickCall() {
  if (state.rec) {
    const sec = Math.max(0, Math.round((Date.now() - state.rec.since) / 1000));
    setText($("#recTime"), sec < 3600 ? String(Math.floor(sec / 60)).padStart(2, "0") + ":" + String(sec % 60).padStart(2, "0") : fmt(sec));
  }
  const call = state.call;
  if (!call) return;
  const text = fmt(Math.max(0, (Date.now() - call.since) / 1000));
  setText(callTime, text);
  setText(callTimeX, text);
}
setInterval(tickCall, 500);

const btnCallOpen = $("#btnCallOpen");
let callHoldUntil = 0;

function paintCallButtons(p) {
  btnMic.classList.toggle("on", !!p.micMuted);
  btnSound.classList.toggle("on", !!p.soundMuted);
  const usable = p.canMute !== false;
  btnMic.classList.toggle("off", !usable);
  btnSound.classList.toggle("off", !usable);
}

function onCall(p) {
  if (!p.active || state.call?.id !== p.id || state.call?.since !== p.since) {
    callIncoming = callOutgoing = 0;
    callAt = callLoudAt = -1e9;
  }
  const before = state.systemMicMuted;
  state.systemMicMuted = !!p.systemMicMuted;
  state.micMuted = !!p.micMuted;
  state.micUsers = p.micUsers || [];
  if (performance.now() >= callHoldUntil) paintCallButtons(p);
  if (p.active) {
    const since = p.since > 0 && p.since <= Date.now() ? p.since : Date.now();
    state.call = { app: p.app, id: p.id, since, icon: p.icon };
    setText(callName, p.app);
    setText(callSub, ["teams", "zoom", "webex"].includes(p.id) ? "Meeting" : p.id === "browser" ? "Call in browser" : p.id === "discord" ? "Voice chat" : "Voice call");
    callAvatar.classList.toggle("has-icon", !!p.icon);
    if (p.icon) {
      if (callAvatar.dataset.src !== p.icon) {
        const img = document.createElement("img");
        img.src = p.icon;
        img.alt = p.app;
        callAvatar.replaceChildren(img);
        callAvatar.dataset.src = p.icon;
      }
      callAvatar.style.background = "transparent";
    } else {
      delete callAvatar.dataset.src;
      delete callAvatar.dataset.sf;
      callAvatar.replaceChildren();
      setSf(callAvatar, "phone");
      callAvatar.style.background = CALL_COLORS[p.id] || "#37c058";
    }
    tickCall();
  } else {
    state.call = null;
  }
  setRecording(state.micUsers, p.micSince || 0);
  const flipped = before !== null && before !== state.systemMicMuted;
  if (flipped) showHud(state.systemMicMuted ? "micoff" : "mic", "Microphone", state.systemMicMuted ? "Muted" : "On", state.systemMicMuted ? "red" : "green");
  else update();
}

for (const [button, command] of [[btnMic, "toggle_mic"], [btnSound, "toggle_sound"]]) {
  button.addEventListener("click", () => {
    button.classList.toggle("on");
    callHoldUntil = performance.now() + 1400;
    invoke(command);
  });
}

btnCallOpen.addEventListener("click", () => {
  invoke("call_focus");
  state.expanded = false;
  update();
});

/* explicit badge */

function paintExplicit() {
  const m = state.media;
  const on = !!(m && m.explicit && state.explicitBadge);
  views.expanded.el.classList.toggle("explicit", on);
  views.compact.el.classList.toggle("explicit", on);
  if (m) setField("combo", (m.title || "Unknown") + "\u0001" + (m.artist || m.app || "") + "\u0001" + (on ? "E" : ""));
  updateClips();
}

function lookupExplicit(m) {
  m.explicit = false;
  if (!native || !state.explicitBadge || !m.title) return;
  const { title, artist } = m;
  T.core
    .invoke("explicit_lookup", { title, artist: artist || "" })
    .then((found) => {
      if (state.media !== m || m.title !== title || m.artist !== artist) return;
      m.explicit = found === true;
      paintExplicit();
    })
    .catch(() => {});
}

/* screen recording and camera */

function onPrivacy(p) {
  state.cameraUsers = p.camera || [];
  update();
}

/* recording: another app is using the microphone */

const recWave = $("#recWave");
for (let i = 0; i < 13; i++) recWave.appendChild(document.createElement("i"));
const recBars = $$("i", recWave);
const recHistory = new Array(13).fill(0);
let micRaw = 0;
let micAt = -1e9;
let recTick = 0;

function onMicLevel(v) {
  micRaw = v;
  micAt = performance.now();
}

function stepRec() {
  const now = performance.now();
  let level = 0;
  if (!native) level = Math.max(0, Math.sin(now / 900)) * (0.4 + 0.6 * Math.random());
  else if (now - micAt < 600 && micRaw > 0.003) level = Math.pow(clamp((micRaw - 0.003) * 7), 0.6) * (0.75 + 0.25 * Math.random());
  recHistory.shift();
  recHistory.push(level);
  recBars.forEach((bar, i) => {
    const v = recHistory[i];
    bar.classList.toggle("dim", v < 0.05);
    bar.style.height = lerp(1.75, 15.5, clamp(v)).toFixed(2) + "px";
  });
}

function setRecording(users, since) {
  const active = users.length > 0 && !state.call;
  if (active && !state.rec) {
    state.rec = { since: since > 0 && since <= Date.now() ? since : Date.now() };
    recHistory.fill(0);
    clearInterval(recTick);
    recTick = setInterval(stepRec, 110);
  } else if (!active && state.rec) {
    state.rec = null;
    clearInterval(recTick);
  }
  if (active) views.rec.el.title = users.join(", ");
  tickCall();
}

/* headphone battery */

const idleBat = $("#idleBat");
const xpOut = $("#xpOut");

function onOutput(p) {
  const before = state.output;
  state.output = p;
  const known = !!p && typeof p.battery === "number";
  idleBat.hidden = !known;
  xpOut.hidden = !known;
  BASE.clock.w = known ? 232 : 196;
  MODES.clock.w = snapWidth(BASE.clock.w);
  views.idle.w = MODES.clock.w;
  views.idle.el.style.width = views.idle.w + "px";
  if (known) {
    const tone = p.battery <= 20 ? "low" : p.battery <= 45 ? "mid" : "";
    for (const el of [idleBat, xpOut]) el.dataset.tone = tone;
    setText($("#idleBatPct"), String(p.battery));
    setText($("#xpOutPct"), p.battery + "%");
    $("#idleBatArc").style.strokeDashoffset = (59.69 * (1 - clamp(p.battery / 100))).toFixed(2);
    const was = before && before.name === p.name && typeof before.battery === "number" ? before.battery : null;
    if (was !== null && ((was > 20 && p.battery <= 20) || (was > 10 && p.battery <= 10))) onDevice(p, "Low Battery");
  }
  update();
}

/* devices and small indicators */

const DEVICE_ICON = { headphones: "headphones", speaker: "speakerbox", display: "display", controller: "controller" };
const devRing = $("#devRing");
const devRingArc = $("#devRingArc");

function onDevice(p, note = "Connected") {
  if (!p) return;
  setIcon($("#devGlyph"), DEVICE_ICON[p.kind] || "speakerbox");
  setText($("#devSub"), note);
  setText($("#devName"), p.name || "Audio device");
  const known = typeof p.battery === "number";
  devRing.style.display = known ? "" : "none";
  if (known) {
    setText($("#devPct"), String(p.battery));
    devRing.classList.toggle("low", p.battery <= 20);
    devRing.classList.toggle("mid", p.battery > 20 && p.battery <= 45);
    devRingArc.style.transition = "none";
    devRingArc.style.strokeDashoffset = "103.67";
    setTimeout(() => {
      devRingArc.style.transition = "";
      devRingArc.style.strokeDashoffset = (103.67 * (1 - clamp(p.battery / 100))).toFixed(2);
    }, 260);
  }
  state.expanded = false;
  flash("device", 3800);
}

function showHud(icon, label, value, tone) {
  setIcon($("#hudGlyph"), icon);
  setText($("#hudLabel"), label);
  setText($("#hudValue"), value);
  views.hud.el.dataset.tone = tone;
  flash("hud", 1700);
}

function onCaps(on) {
  showHud("caps", "Caps Lock", on ? "On" : "Off", on ? "green" : "dim");
}

/* file shelf */

const shelfRow = $("#shelfRow");
const shelfCount = $("#shelfCount");
const bubbleCount = $("#bubbleCount");
let shelfPeek = 0;

function shelfDragPreview(item, image) {
  const scale = window.devicePixelRatio || 1;
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(104 * scale);
  canvas.height = Math.round(114 * scale);
  const ctx = canvas.getContext("2d");
  ctx.scale(scale, scale);
  ctx.shadowColor = "#00000055";
  ctx.shadowBlur = 9;
  ctx.shadowOffsetY = 3;
  ctx.fillStyle = "#fafafa";
  ctx.beginPath();
  ctx.roundRect(16, 8, 72, 80, 9);
  ctx.fill();
  ctx.shadowColor = "transparent";
  if (image) {
    const ratio = Math.min(64 / image.naturalWidth, 72 / image.naturalHeight);
    const w = image.naturalWidth * ratio;
    const h = image.naturalHeight * ratio;
    ctx.drawImage(image, 52 - w / 2, 48 - h / 2, w, h);
  } else {
    ctx.fillStyle = "#dcdce1";
    ctx.beginPath();
    ctx.moveTo(68, 8);
    ctx.lineTo(88, 28);
    ctx.lineTo(72, 28);
    ctx.quadraticCurveTo(68, 28, 68, 24);
    ctx.fill();
    ctx.fillStyle = "#777781";
    ctx.font = "600 13px system-ui";
    ctx.textAlign = "center";
    ctx.fillText(item.isDir ? "FOLDER" : (item.ext || "FILE").toUpperCase(), 52, 62, 60);
  }
  ctx.font = "500 10px system-ui";
  ctx.textAlign = "center";
  let name = item.name;
  while (name.length > 1 && ctx.measureText(name).width > 94) name = name.slice(0, -2) + "…";
  ctx.lineWidth = 3;
  ctx.lineJoin = "round";
  ctx.strokeStyle = "#00000088";
  ctx.strokeText(name, 52, 105);
  ctx.fillStyle = "white";
  ctx.fillText(name, 52, 105);
  return canvas.toDataURL("image/png").split(",")[1];
}

function renderShelf() {
  shelfRow.textContent = "";
  for (const item of state.shelf) {
    const tile = document.createElement("div");
    tile.className = "tile";
    tile.title = item.name;
    item.dragPreview = shelfDragPreview(item);
    const thumb = document.createElement("div");
    thumb.className = "tile-thumb" + (item.thumbIsIcon ? " file-icon" : "");
    if (item.thumb) {
      const img = document.createElement("img");
      img.onload = () => { item.dragPreview = shelfDragPreview(item, img); };
      img.src = item.thumb;
      img.alt = "";
      thumb.appendChild(img);
    } else {
      const glyph = document.createElement("span");
      glyph.className = "glyph";
      glyph.innerHTML = svgIcon(item.isDir ? "folder" : "file");
      thumb.appendChild(glyph);
    }
    tile.appendChild(thumb);
    if (item.ext && !item.thumb) {
      const ext = document.createElement("span");
      ext.className = "tile-ext";
      ext.textContent = item.ext.slice(0, 4);
      tile.appendChild(ext);
    }
    const name = document.createElement("div");
    name.className = "tile-name";
    name.textContent = item.name;
    tile.appendChild(name);
    const remove = document.createElement("button");
    remove.className = "tile-x";
    remove.innerHTML = svgIcon("close");
    remove.addEventListener("click", () => removeShelf([item.path]));
    tile.appendChild(remove);
    tile.addEventListener("pointerdown", (ev) => startTileDrag(ev, item));
    shelfRow.appendChild(tile);
  }
  const count = state.shelf.length;
  setText(shelfCount, count === 1 ? "1 file" : count + " files");
  setText(bubbleCount, String(count));
}

function removeShelf(paths) {
  state.shelf = state.shelf.filter((item) => !paths.includes(item.path));
  renderShelf();
  update();
}

function describeLocally(path) {
  const name = path.split(/[\\/]/).pop();
  const dot = name.lastIndexOf(".");
  return { path, name, ext: dot > 0 ? name.slice(dot + 1).toLowerCase() : "", isDir: dot <= 0, thumb: null };
}

async function addShelf(paths) {
  const fresh = paths.filter((path) => !state.shelf.some((item) => item.path === path));
  const items = native ? (await invoke("shelf_info", { paths: fresh })) || [] : fresh.map(describeLocally);
  for (const item of items) if (!state.shelf.some((held) => held.path === item.path)) state.shelf.push(item);
  renderShelf();
  if (state.shelf.length) {
    state.focus = "shelf";
    state.expanded = true;
    state.expandedFor = "shelf";
    state.transient = null;
    clearTimeout(shelfPeek);
    shelfPeek = setTimeout(() => {
      if (state.hover || cur !== "shelfx") return;
      state.expanded = false;
      state.focus = null;
      update();
    }, 3600);
  }
  update();
}

function startTileDrag(ev, item) {
  if (ev.button !== 0 || ev.target.closest(".tile-x")) return;
  const x0 = ev.clientX;
  const y0 = ev.clientY;
  const stop = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", stop);
    window.removeEventListener("pointercancel", stop);
  };
  const move = (e) => {
    if (Math.hypot(e.clientX - x0, e.clientY - y0) < 6) return;
    stop();
    state.draggingOut = true;
    invoke("shelf_drag", { paths: [item.path], preview: item.dragPreview });
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", stop);
  window.addEventListener("pointercancel", stop);
}

function onShelfDragged(p) {
  state.draggingOut = false;
  if (p && p.dropped) removeShelf(p.paths || []);
}

function onDragEnter(p) {
  if (state.draggingOut || !p || !(p.paths || []).length) return;
  state.dropping = true;
  update();
}

function onDragLeave() {
  if (!state.dropping) return;
  state.dropping = false;
  update();
}

function onDragDrop(p) {
  state.dropping = false;
  if (state.draggingOut || !p) return update();
  addShelf(p.paths || []);
}

document.addEventListener("dragover", (ev) => {
  if (!native || !ev.dataTransfer || ![...ev.dataTransfer.types].includes("Files")) return;
  ev.preventDefault();
  ev.dataTransfer.dropEffect = "copy";
  if (!state.dropping) {
    state.dropping = true;
    update();
  }
});

document.addEventListener("dragleave", (ev) => {
  if (!ev.relatedTarget && state.dropping) {
    state.dropping = false;
    update();
  }
});

document.addEventListener("drop", async (ev) => {
  if (!native) return;
  ev.preventDefault();
  const files = [...(ev.dataTransfer?.files || [])];
  state.dropping = false;
  update();
  for (const file of files) {
    try {
      let path = null;
      for (let offset = 0; offset < Math.max(1, file.size); offset += 1024 * 1024) {
        const bytes = [...new Uint8Array(await file.slice(offset, offset + 1024 * 1024).arrayBuffer())];
        path = await T.core.invoke("shelf_import", { name: file.name, path, bytes });
      }
      await addShelf([path]);
    } catch (error) {
      console.error("Shelf import failed", file.name, error);
      showHud("file", "Couldn't add file", file.name, "red");
    }
  }
});

$("#btnShelfClear").addEventListener("click", () => removeShelf(state.shelf.map((item) => item.path)));

/* browser preview backend */

const mock = { toggle() {}, next() {}, seek() {} };

function startPreview() {
  document.body.classList.add("preview");
  $("#devhint").hidden = false;

  const paint = (colors) => {
    const c = document.createElement("canvas");
    c.width = c.height = 240;
    const g = c.getContext("2d");
    const grad = g.createLinearGradient(0, 0, 240, 240);
    grad.addColorStop(0, colors[0]);
    grad.addColorStop(1, colors[1]);
    g.fillStyle = grad;
    g.fillRect(0, 0, 240, 240);
    g.globalAlpha = 0.85;
    g.fillStyle = colors[2];
    g.beginPath();
    g.arc(170, 84, 62, 0, Math.PI * 2);
    g.fill();
    g.globalAlpha = 0.5;
    g.fillStyle = "#fff";
    g.beginPath();
    g.arc(74, 172, 40, 0, Math.PI * 2);
    g.fill();
    return c.toDataURL("image/png");
  };

  const tracks = [
    { title: "Neon Tide", artist: "Aurora Lane", duration: 214, colors: ["#ff5f8f", "#7a3cff", "#ffd166"], accent: [255, 120, 165] },
    { title: "Slow Burn Summer (Extended Sunset Mix)", artist: "The Paper Lantern Collective & Friends", duration: 387, colors: ["#ff9a3c", "#ff3d54", "#ffe29a"], accent: [255, 170, 92] },
    { title: "Deep Field", artist: "Halden", duration: 0, colors: ["#16d9c4", "#1b6bff", "#b6fff3"], accent: [70, 222, 214] },
  ];
  let index = 0;
  let present = false;
  let playing = true;
  let position = 42;
  let stamp = performance.now();

  const livePos = () => (playing ? position + (performance.now() - stamp) / 1000 : position);
  const push = (withArt) => {
    const t = tracks[index];
    if (!present) return onMedia({ present: false });
    if (withArt) onArt({ url: paint(t.colors), accent: t.accent });
    onMedia({ present: true, title: t.title, artist: t.artist, app: "Spotify", playing, position: livePos(), duration: t.duration, artId: index + 1 });
  };

  mock.toggle = () => {
    position = livePos();
    stamp = performance.now();
    playing = !playing;
  };
  mock.next = (dir) => {
    index = (index + dir + tracks.length) % tracks.length;
    position = 0;
    stamp = performance.now();
    playing = true;
    setTimeout(() => push(true), 160);
  };
  mock.seek = (p) => {
    position = p;
    stamp = performance.now();
  };

  let battery = { present: true, percent: 78, charging: false };
  onBattery(battery);
  onVolume({ level: 0.46, muted: false, show: false });

  window.addEventListener("keydown", (ev) => {
    const k = ev.key.toLowerCase();
    if (k === "m") {
      present = !present;
      position = 42;
      stamp = performance.now();
      push(true);
    } else if (k === " ") {
      ev.preventDefault();
      if (state.media) $("#btnPlay").click();
    } else if (k === "n") {
      if (present) mock.next(1);
    } else if (k === "v") {
      const level = Math.random();
      onVolume({ level, muted: level < 0.12, show: true });
    } else if (k === "c") {
      battery = { ...battery, charging: !battery.charging };
      onBattery(battery);
    } else if (k === "l") {
      onBattery({ present: true, percent: 21, charging: false });
      battery = { present: true, percent: 19, charging: false };
      onBattery(battery);
    } else if (k === "t") {
      onTimer(12);
    } else if (k === "1" || k === "2" || k === "3") {
      applyCompactStyle(["inline", "stacked", "minimal"][+k - 1]);
    } else if (k === "g") {
      state.glow = !state.glow;
      update();
    } else if (k === "i") {
      state.hideIdle = !state.hideIdle;
      update();
    } else if (k === "f") {
      state.fullscreen = !state.fullscreen;
      update();
    } else if (k === "k") {
      onCall({ active: !state.call, app: "Discord", id: "discord", since: Date.now() - 25000, micMuted: !!state.micMuted, micUsers: [] });
    } else if (k === "d") {
      onDevice({ kind: "headphones", name: "HAYLOU S35 ANC", battery: 80 });
    } else if (k === "p") {
      capsOn = !capsOn;
      onCaps(capsOn);
    } else if (k === "u") {
      onCall({ active: !!state.call, ...(state.call || {}), micMuted: !state.micMuted, micUsers: state.micUsers });
    } else if (k === "s") {
      const samples = ["C:\\Users\\me\\Desktop\\Design brief.pdf", "C:\\Users\\me\\Pictures\\cover.png", "C:\\Users\\me\\Music\\demo.wav", "C:\\Users\\me\\Projects"];
      addShelf([samples[state.shelf.length % samples.length]]);
    } else if (k === "x") {
      state.dropping = !state.dropping;
      update();
    } else if (k === "e") {
      if (state.media) {
        state.media.explicit = !state.media.explicit;
        paintExplicit();
      }
    } else if (k === "r") {
      onCall({ active: false, micMuted: false, systemMicMuted: !!state.systemMicMuted, micUsers: state.rec ? [] : ["OBS Studio"], micSince: Date.now() - 6000 });
    } else if (k === "h") {
      headphones = headphones > 20 ? 20 : headphones > 10 ? 9 : 80;
      onOutput({ kind: "headphones", name: "HAYLOU S35 ANC", battery: headphones });
    }
  });
  let capsOn = false;
  let headphones = 0;

  window.islet = {
    state, sp, views, MODES, update, onMedia, onArt, onVolume, onBattery, onTimer, setHover, mock,
    onCall, onCallLevel, onDevice, onCaps, showHud, addShelf, removeShelf, onPrivacy, onOutput, onMicLevel,
    mode: () => cur,
    say: (theirs, mine) => (previewVoice = theirs === undefined ? null : [theirs, mine]),
    stepRec,
    style: applyCompactStyle,
    key: (k) => window.dispatchEvent(new KeyboardEvent("keydown", { key: k })),
    run: (seconds) => {
      const trace = [];
      for (let t = 0; t < seconds; t += 1 / 120) {
        advance(1 / 120, performance.now());
        trace.push([+sp.w.x.toFixed(1), +sp.h.x.toFixed(1)]);
      }
      return trace;
    },
  };
}

/* boot */

async function boot() {
  applyCompactStyle(compactStyle, true);
  sp.w.snap(MODES.idle.w);
  sp.h.snap(MODES.idle.h);
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(refitText);
  window.addEventListener("resize", update);
  setInterval(() => readMetricsKey() !== metricsKey && update(), 1500);
  tickClock();
  render();

  if (native) {
    const { listen } = T.event;
    await Promise.all([
      listen("media", (e) => onMedia(e.payload)),
      listen("art", (e) => onArt(e.payload)),
      listen("volume", (e) => onVolume(e.payload)),
      listen("volkey", showVolume),
      listen("level", (e) => onLevel(e.payload)),
      listen("battery", (e) => onBattery(e.payload)),
      listen("hover", (e) => setHover(!!e.payload)),
      listen("timer", (e) => onTimer(e.payload)),
      listen("call", (e) => onCall(e.payload)),
      listen("calllevel", (e) => onCallLevel(e.payload)),
      listen("device", (e) => onDevice(e.payload)),
      listen("caps", (e) => onCaps(!!e.payload)),
      listen("privacy", (e) => onPrivacy(e.payload)),
      listen("output", (e) => onOutput(e.payload)),
      listen("miclevel", (e) => onMicLevel(e.payload)),
      listen("shelf-dragged", (e) => onShelfDragged(e.payload)),
      listen("tauri://drag-enter", (e) => onDragEnter(e.payload)),
      listen("tauri://drag-leave", () => onDragLeave()),
      listen("tauri://drag-drop", (e) => onDragDrop(e.payload)),
      listen("fullscreen", (e) => {
        state.fullscreen = !!e.payload;
        update();
      }),
      listen("settings", (e) => {
        state.hideIdle = !!e.payload.hideIdle;
        state.showInFullscreen = !!e.payload.showInFullscreen;
        state.glow = e.payload.glow !== false;
        state.showCalls = e.payload.showCalls !== false;
        state.explicitBadge = e.payload.explicitBadge !== false;
        paintExplicit();
        if (e.payload.compactStyle && e.payload.compactStyle !== compactStyle) applyCompactStyle(e.payload.compactStyle);
        else update();
      }),
    ]);
    await invoke("ready");
  } else {
    startPreview();
  }

  update();
}

boot();
