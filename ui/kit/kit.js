// Macify UI kit: controls as small factories. Each returns { el, set(value) } and calls
// onChange(value) when the user changes it. No framework, no build step.
import { liquid } from "./liquid.js";

const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

if (typeof window !== "undefined") {
  window.addEventListener("blur", () => document.body?.classList.add("inactive"));
  window.addEventListener("focus", () => document.body?.classList.remove("inactive"));
}

export const formats = {
  plain: (v) => String(Math.round(v * 100) / 100),
  percent: (v) => `${Math.round(v * 100)}%`,
  times: (v) => `${v.toFixed(2)}×`,
  px: (v) => `${Math.round(v)} px`,
  ms: (v) => `${Math.round(v)} ms`,
  deg: (v) => `${Math.round(v)}°`,
};

// A knob that turns into a Liquid Glass lens while it is held (iOS 26): `el` gets the class "held" from the press
// until the release, and the knob bends and magnifies the track under it.
function holdable(el, knob) {
  liquid(knob, { strength: 0.9, blur: 0, zoom: 0.16, rim: false });
  const hold = (on) => el.classList.toggle("held", on);
  el.addEventListener("pointerdown", () => hold(true));
  for (const name of ["pointerup", "pointercancel", "lostpointercapture"]) el.addEventListener(name, () => hold(false));
  el.addEventListener("pointerleave", () => { if (!el.hasPointerCapture?.(0)) hold(false); });
}

export function toggle({ onChange }) {
  const knob = h("span", { className: "knob" });
  const el = h("button", { className: "toggle", role: "switch" }, knob);
  const set = (on) => el.setAttribute("aria-checked", String(!!on));
  el.addEventListener("click", () => { const on = el.getAttribute("aria-checked") !== "true"; set(on); onChange(on); });
  holdable(el, knob);
  set(false);
  return { el, set };
}

// The thumb is a white capsule that becomes a glass lens while it is dragged (`holdable`).
export function slider({ min, max, step = 0.01, onChange }) {
  const fill = h("div", { className: "fill" });
  const thumb = h("div", { className: "thumb" });
  const el = h("div", { className: "slider", tabIndex: 0, role: "slider" }, h("div", { className: "track" }), fill, thumb);
  holdable(el, thumb);
  let value = min;
  const snap = (v) => Math.min(max, Math.max(min, Math.round((v - min) / step) * step + min));
  const set = (v) => {
    value = snap(v);
    const p = (value - min) / (max - min);
    const room = el.clientWidth - 38; // the thumb stays inside the track
    thumb.style.left = `${19 + p * room}px`;
    fill.style.width = `${19 + p * room}px`;
    el.setAttribute("aria-valuenow", value);
    glass.sync();
  };
  const fromPointer = (event) => {
    const r = el.getBoundingClientRect();
    return min + ((event.clientX - r.left - 19) / Math.max(1, r.width - 38)) * (max - min);
  };
  el.addEventListener("pointerdown", (event) => {
    el.setPointerCapture(event.pointerId);
    set(fromPointer(event));
    onChange(value);
  });
  el.addEventListener("pointermove", (event) => {
    if (!el.hasPointerCapture(event.pointerId)) return;
    const before = value;
    set(fromPointer(event));
    if (value !== before) onChange(value);
  });
  el.addEventListener("keydown", (event) => {
    const dir = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[event.key];
    if (!dir) return;
    set(value + dir * step * (event.shiftKey ? 10 : 1));
    onChange(value);
  });
  new ResizeObserver(() => set(value)).observe(el);
  return { el, set };
}

export function segmented({ options, onChange }) {
  const buttons = options.map(([value, label]) => h("button", { textContent: label, onclick: () => { set(value); onChange(value); } }));
  const el = h("div", { className: "seg", role: "group" }, buttons);
  const set = (value) => options.forEach(([v], i) => buttons[i].setAttribute("aria-pressed", String(v === value)));
  return { el, set };
}

// The list of a pop-up button or combo box: the same frosted menu as everywhere, not the system's drop-down.
let listing = null;
const leave = (el) => { el.classList.add("out"); setTimeout(() => el.remove(), 130); };
export function closeList() {
  if (!listing) return;
  const { box, stop } = listing;
  listing = null;
  stop();
  leave(box);
}
export function openList(anchor, options, value, onPick) {
  closeList();
  const box = h("div", { className: "menu", role: "listbox" });
  box.style.minWidth = `${Math.max(120, anchor.getBoundingClientRect().width + 24)}px`;
  for (const [v, label] of options) {
    const row = h("button", { className: "mi", role: "option" },
      h("span", { className: "tick", textContent: String(v) === String(value) ? "✓" : "" }),
      h("span", { className: "text", textContent: label }));
    row.addEventListener("click", () => { closeList(); onPick(v); });
    box.append(row);
  }
  document.body.append(box);
  const r = anchor.getBoundingClientRect(), b = box.getBoundingClientRect();
  box.style.left = `${Math.max(4, Math.min(r.left - 12, innerWidth - b.width - 6))}px`;
  const below = r.bottom + 4;
  box.style.top = `${below + b.height > innerHeight - 6 ? Math.max(4, r.top - b.height - 4) : below}px`;
  const away = (e) => { if (!box.contains(e.target) && !anchor.contains(e.target)) closeList(); };
  const key = (e) => { if (e.key === "Escape") { e.stopPropagation(); closeList(); } };
  addEventListener("pointerdown", away, true);
  addEventListener("keydown", key, true);
  addEventListener("blur", closeList);
  listing = { box, stop: () => { removeEventListener("pointerdown", away, true); removeEventListener("keydown", key, true); removeEventListener("blur", closeList); } };
}

export function popup({ options, onChange }) {
  const label = h("span", { className: "pl" });
  const el = h("button", { className: "popup", type: "button" }, label);
  el.setAttribute("aria-haspopup", "listbox");
  let value = options[0]?.[0];
  const set = (v) => { value = v; label.textContent = options.find(([x]) => String(x) === String(v))?.[1] ?? ""; };
  el.addEventListener("click", () => openList(el, options, value, (v) => { set(v); onChange(v); }));
  set(value);
  return { el, set };
}

// A text field with a list of suggestions behind a chevron; typing a value of one's own is allowed.
export function combo({ options, placeholder = "", onChange }) {
  const input = h("input", { type: "text", placeholder, spellcheck: false });
  const chev = h("button", { className: "chev", type: "button", tabIndex: -1 });
  chev.innerHTML = '<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 4l4 4 4-4"/></svg>';
  const el = h("div", { className: "combo" }, input, chev);
  chev.addEventListener("click", () => openList(el, options, input.value, (v) => { input.value = v; onChange(v); input.focus(); }));
  input.addEventListener("change", () => onChange(input.value));
  return { el, set: (v) => { input.value = v ?? ""; } };
}

// Tooltips: a [title] is turned into a frosted label shown after the pointer rests on the control for a moment.
function tooltips() {
  let tip = null, timer = 0, host = null;
  const hide = () => {
    clearTimeout(timer);
    if (tip) { const old = tip; old.classList.remove("on"); setTimeout(() => old.remove(), 150); tip = null; }
    host = null;
  };
  const show = (el, text) => {
    tip = h("div", { className: "tip", textContent: text });
    document.body.append(tip);
    const r = el.getBoundingClientRect(), b = tip.getBoundingClientRect();
    tip.style.left = `${Math.max(4, Math.min(r.left + r.width / 2 - b.width / 2, innerWidth - b.width - 4))}px`;
    tip.style.top = `${r.bottom + 8 + b.height > innerHeight ? Math.max(4, r.top - b.height - 8) : r.bottom + 8}px`;
    requestAnimationFrame(() => tip?.classList.add("on"));
  };
  document.addEventListener("pointerover", (e) => {
    const el = e.target.closest?.("[title], [data-tip]");
    if (el === host) return;
    hide();
    if (!el) return;
    const text = el.getAttribute("title") || el.dataset.tip;
    if (!text) return;
    el.dataset.tip = text;
    el.removeAttribute("title"); // the system's own tooltip would show as well
    host = el;
    timer = setTimeout(() => show(el, text), 550);
  });
  document.addEventListener("pointerdown", hide, true);
  window.addEventListener("blur", hide);
}
if (typeof document !== "undefined") tooltips();

export function stepper({ min, max, step = 1, format = formats.plain, onChange }) {
  const n = h("div", { className: "n" });
  let value = min;
  const apply = (v, notify) => {
    value = Math.min(max, Math.max(min, v));
    n.textContent = format(value);
    if (notify) onChange(value);
  };
  const arrow = (d) => `<svg viewBox="0 0 8 8" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${d}"/></svg>`;
  const up = h("button", { title: "Increase", onclick: () => apply(value + step, true) });
  const down = h("button", { title: "Decrease", onclick: () => apply(value - step, true) });
  up.innerHTML = arrow("M1.5 5.5L4 3l2.5 2.5");
  down.innerHTML = arrow("M1.5 2.5L4 5l2.5-2.5");
  const el = h("div", { className: "stepper" }, n, h("div", { className: "stk" }, up, down));
  return { el, set: (v) => apply(v, false) };
}

export function color({ onChange }) {
  const el = h("input", { type: "color", className: "color" });
  el.addEventListener("input", () => onChange(el.value));
  return { el, set: (v) => { el.value = v; } };
}

export function button({ text, kind = "", onClick }) {
  return { el: h("button", { className: `push ${kind}`, textContent: text, onclick: onClick }), set() {} };
}

// A modal alert (sheet). Resolves with the label of the pressed button.
export function alert({ title, message, buttons = [["OK", "default"]] }) {
  return new Promise((resolve) => {
    const done = (label) => { scrim.classList.add("out"); setTimeout(() => scrim.remove(), 170); resolve(label); };
    // two buttons sit side by side (Cancel left, the default one right); more are stacked, default on top
    const row = buttons.length <= 2;
    const ordered = row ? buttons : [...buttons].reverse();
    const scrim = h("div", { className: "scrim" },
      h("div", { className: "alert", role: "alertdialog" },
        h("div", { className: "text" }, h("h3", { textContent: title }), message ? h("p", { textContent: message }) : null),
        h("div", { className: row ? "buttons row" : "buttons" }, ordered.map(([label, kind]) => h("button", { className: `push ${kind || ""}`, textContent: label, onclick: () => done(label) })))));
    document.body.append(scrim);
  });
}

// the window shrinks and fades before it is really closed
export function closeWindow(win) {
  document.body.classList.add("closing");
  setTimeout(() => win.close(), 150);
}

export function trafficLights({ close, minimize, zoom }) {
  return h("div", { className: "lights" },
    h("button", { className: "close", title: "Close", onclick: close }),
    h("button", { className: "min", title: "Minimize", onclick: minimize }),
    h("button", { className: "zoom", title: "Zoom", onclick: zoom }));
}

// ---- glass bridge: every [data-glass] element becomes real glass under the transparent window ----
export const glass = (() => {
  let queued = false, last = "", invoke = null;
  const collect = () => [...document.querySelectorAll("[data-glass]")].map((el) => {
    const r = el.getBoundingClientRect();
    const style = getComputedStyle(el);
    const radius = Math.min(parseFloat(style.borderTopLeftRadius) || 0, r.width / 2, r.height / 2);
    const num = (name) => (el.dataset[name] ? Number(el.dataset[name]) : undefined);
    // the opacity the element is really seen with: a fading parent fades its glass too (only the element's own
    // opacity left empty glass tiles standing while the content faded out)
    let opacity = Number(style.opacity);
    for (let up = el.parentElement; up && up !== document.body; up = up.parentElement) opacity *= Number(getComputedStyle(up).opacity);
    return { x: r.left, y: r.top, width: r.width, height: r.height, radius, variant: el.dataset.variant || "regular", frost: num("frost"), adapt: num("adapt"), opacity };
  });
  // The opaque window colour is one layer (#glass-cutout) with a hole for every glass region, so the
  // real glass under the transparent WebView shows through exactly there and nowhere else.
  const rounded = (x, y, w, h, r) => {
    r = Math.min(r, w / 2, h / 2);
    return `M${x + r} ${y}H${x + w - r}A${r} ${r} 0 0 1 ${x + w} ${y + r}V${y + h - r}A${r} ${r} 0 0 1 ${x + w - r} ${y + h}H${x + r}A${r} ${r} 0 0 1 ${x} ${y + h - r}V${y + r}A${r} ${r} 0 0 1 ${x + r} ${y}Z`;
  };
  const cutout = (regions) => {
    const layer = document.getElementById("glass-cutout");
    if (!layer) return;
    const holes = regions.filter((g) => g.width >= 1 && g.height >= 1 && g.opacity > 0).map((g) => rounded(g.x, g.y, g.width, g.height, g.radius)).join("");
    layer.style.clipPath = `path(evenodd, "M0 0H${innerWidth}V${innerHeight}H0Z${holes}")`;
  };
  const send = () => {
    queued = false;
    const regions = collect();
    cutout(regions);
    const key = JSON.stringify(regions);
    if (key === last || !invoke) return;
    last = key;
    invoke("glass_set_regions", { regions }).catch((e) => console.error("glass_set_regions", e));
  };
  return {
    attach(invokeFn) {
      invoke = invokeFn;
      // (the cutout is updated even where there is no compositor, as in the browser mock)
      window.addEventListener("resize", () => this.sync());
      setInterval(() => this.sync(), 1000);
      window.addEventListener("beforeunload", () => invoke("glass_set_regions", { regions: [] }));
      this.sync();
    },
    sync() { if (!queued) { queued = true; requestAnimationFrame(send); } },
    // while something animates under the glass, keep the glass on it frame by frame
    follow(ms = 450) {
      const end = performance.now() + ms;
      const step = () => { this.sync(); if (performance.now() < end) requestAnimationFrame(step); };
      step();
    },
  };
})();
