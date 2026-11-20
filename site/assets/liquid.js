// Liquid Glass for the controls inside a window (toolbar capsules, the path field, segmented views): the page
// content under them is bent the way Macify's own glass bends the desktop. The displacement is the shader's
// (crates/macify-glass/src/glass.hlsl, recipe.rs MACOS_27): an inner pull of -60 over 16.67 pt and an outer push
// of +44.8 over 28 pt, each with glassForeground_v1's quarter-circle profile, along the edge normal, both limited
// to half the control's size. It is drawn into a displacement map and applied as an SVG filter in
// `backdrop-filter` (WebView2 is Chromium, which runs SVG filters there), with a little blur and the face's
// saturation of 1.2. The surfaces of the window itself (the sidebar) are the compositor's real glass instead
// (kit.glass, [data-glass]).

const NS = "http://www.w3.org/2000/svg";
let defs = null;
const filters = new Map(); // size key -> filter id
let seq = 0;

const refraction = (amount, height, depth) => {
  const q = Math.min(1, Math.max(0, depth / Math.max(height, 1e-4)));
  return amount * (1 - Math.min(1, Math.sqrt(q * (2 - q))));
};

function container() {
  if (defs?.isConnected) return defs;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("width", "0");
  svg.setAttribute("height", "0");
  svg.setAttribute("aria-hidden", "true");
  svg.style.cssText = "position:absolute;width:0;height:0;overflow:hidden;pointer-events:none";
  defs = document.createElementNS(NS, "defs");
  svg.append(defs);
  document.body.append(svg);
  return defs;
}

// The displacement map of a w x h capsule/rounded rectangle with corner radius r: red and green carry the
// sample offset along x and y (0.5 = none), scaled so that `scale` reaches the largest offset.
// `zoom` adds a magnifying lens (0 = none): every point samples that share closer to the middle, as the knob of a
// switch or slider does in iOS 26 while it is held.
function displacement(w, h, r, strength, zoom = 0) {
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d");
  const image = ctx.createImageData(w, h);
  const hx = w / 2, hy = h / 2;
  const radius = Math.min(r, hx, hy);
  const small = Math.max(1, Math.min(hx, hy, 200)); // a small control bends only what is under it
  const shift = (inset) => strength * (refraction(-60, Math.min(16.66665, small), inset) + refraction(44.8, Math.min(28, small), inset));
  let most = 0;
  const field = new Float32Array(w * h * 2);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const px = x + 0.5 - hx, py = y + 0.5 - hy;
      const qx = Math.abs(px) - (hx - radius), qy = Math.abs(py) - (hy - radius);
      let d, nx, ny;
      if (qx > 0 && qy > 0) {
        const l = Math.hypot(qx, qy) || 1;
        d = l - radius;
        nx = (qx / l) * Math.sign(px);
        ny = (qy / l) * Math.sign(py);
      } else {
        d = Math.max(qx, qy) - radius;
        if (qx > qy) { nx = Math.sign(px); ny = 0; } else { nx = 0; ny = Math.sign(py); }
      }
      if (d > 0) continue;
      const s = shift(-d);
      const i = (y * w + x) * 2;
      field[i] = nx * s - px * zoom;
      field[i + 1] = ny * s - py * zoom;
      most = Math.max(most, Math.abs(field[i]), Math.abs(field[i + 1]));
    }
  }
  const scale = Math.max(1, most * 2);
  for (let i = 0, p = 0; i < field.length; i += 2, p += 4) {
    image.data[p] = Math.round((0.5 + field[i] / scale) * 255);
    image.data[p + 1] = Math.round((0.5 + field[i + 1] / scale) * 255);
    image.data[p + 2] = 128;
    image.data[p + 3] = 255;
  }
  ctx.putImageData(image, 0, 0);
  return { url: canvas.toDataURL(), scale };
}

function filterFor(w, h, r, strength, blur, zoom) {
  const key = `${w}x${h}r${r}s${strength}b${blur}z${zoom}`;
  if (filters.has(key)) return filters.get(key);
  const id = `lg-${++seq}`;
  const { url, scale } = displacement(w, h, r, strength, zoom);
  const filter = document.createElementNS(NS, "filter");
  filter.id = id;
  for (const [k, v] of Object.entries({ x: 0, y: 0, width: w, height: h, filterUnits: "userSpaceOnUse", primitiveUnits: "userSpaceOnUse", "color-interpolation-filters": "sRGB" })) filter.setAttribute(k, v);
  filter.innerHTML =
    `<feImage href="${url}" x="0" y="0" width="${w}" height="${h}" preserveAspectRatio="none" result="map"/>` +
    `<feDisplacementMap in="SourceGraphic" in2="map" scale="${scale.toFixed(2)}" xChannelSelector="R" yChannelSelector="G" result="bent"/>` +
    `<feGaussianBlur in="bent" stdDeviation="${blur}" result="soft"/>` +
    `<feColorMatrix in="soft" type="saturate" values="1.2"/>`;
  container().append(filter);
  filters.set(key, id);
  return id;
}

// Chromium runs SVG filters in backdrop-filter; anything else gets a plain frost.
const svgBackdrop = typeof CSS !== "undefined" && CSS.supports("backdrop-filter", "url(#x)") && /Chrom/.test(navigator.userAgent);

const watched = new WeakMap();
const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver((entries) => entries.forEach((e) => update(e.target))) : null;

function update(el) {
  const options = watched.get(el);
  if (!options) return;
  const w = Math.round(el.offsetWidth), h = Math.round(el.offsetHeight);
  if (w < 2 || h < 2) return;
  if (!svgBackdrop) { el.style.backdropFilter = el.style.webkitBackdropFilter = `blur(${options.blur * 3 + 4}px) saturate(1.2)`; return; }
  const r = Math.round(parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0);
  const id = filterFor(w, h, r, options.strength, options.blur, options.zoom);
  el.style.backdropFilter = el.style.webkitBackdropFilter = `url(#${id})`;
}

/** Make `el` a piece of in-window Liquid Glass. `strength` scales the bend (1 = the shader's), `blur` is in px,
 *  `zoom` magnifies (a lens knob). `rim: false` leaves out the capsule's own tint and rim (a knob draws its own). */
export function liquid(el, { strength = 0.55, blur = 0.6, zoom = 0, rim = true } = {}) {
  if (!el) return el;
  if (rim) el.classList.add("lg");
  watched.set(el, { strength, blur, zoom });
  observer?.observe(el);
  update(el);
  return el;
}

/** Every element with [data-lg] (optionally data-lg-strength / data-lg-blur) under `root`. */
export function liquidAll(root = document) {
  for (const el of root.querySelectorAll("[data-lg]")) {
    if (watched.has(el)) continue;
    liquid(el, { strength: el.dataset.lgStrength ? Number(el.dataset.lgStrength) : undefined, blur: el.dataset.lgBlur ? Number(el.dataset.lgBlur) : undefined });
  }
}
