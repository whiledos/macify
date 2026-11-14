// Macify UI kit: controls as small factories. Each returns { el, set(value) } and calls
// onChange(value) when the user changes it. No framework, no build step.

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
};

export function toggle({ onChange }) {
  const el = h("button", { className: "toggle", role: "switch" });
  const set = (on) => el.setAttribute("aria-checked", String(!!on));
  el.addEventListener("click", () => { const on = el.getAttribute("aria-checked") !== "true"; set(on); onChange(on); });
  set(false);
  return { el, set };
}

// The thumb is [data-glass] and transparent: the compositor draws glass under it (kit glass bridge).
export function slider({ min, max, step = 0.01, onChange }) {
  const fill = h("div", { className: "fill" });
  const thumb = h("div", { className: "thumb" });
  const el = h("div", { className: "slider", tabIndex: 0, role: "slider" }, h("div", { className: "track" }), fill, thumb);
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

export function popup({ options, onChange }) {
  const el = h("select", { className: "popup" }, options.map(([value, label]) => h("option", { value, textContent: label })));
  el.addEventListener("change", () => onChange(el.value));
  return { el, set: (value) => { el.value = value; } };
}

export function stepper({ min, max, step = 1, format = formats.plain, onChange }) {
  const n = h("div", { className: "n" });
  let value = min;
  const apply = (v, notify) => {
    value = Math.min(max, Math.max(min, v));
    n.textContent = format(value);
    if (notify) onChange(value);
  };
  const el = h("div", { className: "stepper" },
    h("button", { textContent: "−", onclick: () => apply(value - step, true) }), n,
    h("button", { textContent: "+", onclick: () => apply(value + step, true) }));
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
    return { x: r.left, y: r.top, width: r.width, height: r.height, radius, variant: el.dataset.variant || "regular", frost: num("frost"), adapt: num("adapt"), opacity: Number(style.opacity) };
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
