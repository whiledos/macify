// Settings: System Settings' layout in the Tahoe window. The panels and their rows are described in panels.json
// (a test in macify-core checks every row against the settings schema); this file draws them.
import * as kit from "../kit/kit.js";
import { liquidAll } from "../kit/liquid.js";
import { setLanguage, t } from "../kit/i18n.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const win = window.__TAURI__.window.getCurrentWindow();

const $ = (id) => document.getElementById(id);
const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

let settings = null;
let sections = [];
let panels = [];
let current = "general";
let query = "";
const bindings = new Map(); // path -> [control]
const trail = { back: [], forward: [] };

const get = (path) => path.split(".").reduce((node, key) => (node == null ? node : node[key]), settings);
const save = (path, value) => invoke("settings_set", { path, value }).catch((e) => console.error(path, e));

// ---- the panel icons: white symbols on System Settings' coloured squircles ------------------------------
const ICONS = {
  general: ["#8e8e93", '<circle cx="12" cy="12" r="3.2"/><path d="M12 3.2v2.6M12 18.2v2.6M3.2 12h2.6M18.2 12h2.6M5.8 5.8l1.8 1.8M16.4 16.4l1.8 1.8M5.8 18.2l1.8-1.8M16.4 7.6l1.8-1.8"/><circle cx="12" cy="12" r="6.6"/>'],
  appearance: ["#3a3a3c", '<circle cx="12" cy="12" r="7.6"/><path d="M12 4.4a7.6 7.6 0 0 1 0 15.2z" fill="currentColor"/>'],
  notifications: ["#ff3b30", '<path d="M6.5 16.5V11a5.5 5.5 0 1 1 11 0v5.5l1.6 1.8H4.9z"/><path d="M10 20.2a2.1 2.1 0 0 0 4 0"/>'],
  accessibility: ["#0a84ff", '<circle cx="12" cy="5.3" r="1.6" fill="currentColor"/><path d="M5.5 8.6l6.5 1.6 6.5-1.6M12 10.2v4.3M12 14.5l-3.2 5.8M12 14.5l3.2 5.8"/>'],
  dock: ["#2c2c2e", '<rect x="3" y="14.5" width="18" height="5" rx="2.2"/><rect x="5.5" y="9.5" width="3.6" height="3.6" rx="1"/><rect x="10.2" y="9.5" width="3.6" height="3.6" rx="1"/><rect x="14.9" y="9.5" width="3.6" height="3.6" rx="1"/>'],
  menubar: ["#5ac8fa", '<rect x="3" y="4.5" width="18" height="15" rx="2.5"/><path d="M3 8.5h18M6 6.5h.01M18 6.5h-3"/>'],
  island: ["#30d158", '<rect x="5" y="8.5" width="14" height="7" rx="3.5" fill="currentColor"/><path d="M16 12h.01" stroke="#30d158"/>'],
  windows: ["#bf5af2", '<rect x="3" y="5" width="11" height="9" rx="1.8"/><rect x="10" y="10" width="11" height="9" rx="1.8"/>'],
  missioncontrol: ["#ff375f", '<rect x="3" y="4" width="8" height="6.5" rx="1.4"/><rect x="13" y="4" width="8" height="6.5" rx="1.4"/><rect x="3" y="13.5" width="8" height="6.5" rx="1.4"/><rect x="13" y="13.5" width="8" height="6.5" rx="1.4"/>'],
  switcher: ["#ff9f0a", '<path d="M9 9h6v6H9zM9 9V7.2A2.2 2.2 0 1 0 6.8 9.4H9M15 9V7.2a2.2 2.2 0 1 1 2.2 2.2H15M9 15v1.8a2.2 2.2 0 1 1-2.2-2.2H9M15 15v1.8a2.2 2.2 0 1 0 2.2-2.2H15"/>'],
  finder: ["#1e88ff", '<rect x="4" y="4" width="16" height="16" rx="3.5"/><path d="M12.2 4c-1.4 3.6-1.6 9.2-.2 16M8.6 9.3v1.9M15.4 9.3v1.9M8 15.3c2.6 1.6 5.4 1.6 8 0"/>'],
  spotlight: ["#8e8e93", '<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l5 5"/>'],
};
const MACIFY = '<rect x="3" y="4" width="18" height="13" rx="2.6"/><path d="M3 7.5h18"/><rect x="6" y="18.3" width="12" height="2.6" rx="1.3" fill="currentColor" stroke="none"/>';

function picon(id, big = false) {
  const [color, body] = ICONS[id] || ["#8e8e93", '<circle cx="12" cy="12" r="7"/>'];
  const el = h("span", { className: `picon${big ? " big" : ""}` });
  el.style.setProperty("--c", color);
  el.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
  return el;
}
function badge(className = "badge") {
  const el = h("span", { className });
  el.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${MACIFY}</svg>`;
  return el;
}

// ---- the Dock's icon style: iOS 18's Customize sheet, four cards with sample icons ----------------------
// The colour of Tinted icons: hue and saturation at full value, as the Dock bakes it (macify-dock tile::hue).
function tintColor() {
  const hue = get("dock.iconTintHue") ?? 210, sat = get("dock.iconTintSaturation") ?? 0.55;
  const h6 = ((hue % 360) + 360) % 360 / 60, x = 1 - Math.abs((h6 % 2) - 1);
  const rgb = [[1, x, 0], [x, 1, 0], [0, 1, x], [0, x, 1], [x, 0, 1], [1, 0, x]][Math.floor(h6) % 6];
  return `rgb(${rgb.map((c) => Math.round((1 - sat + sat * c) * 255)).join(",")})`;
}

const SAMPLES = [
  ["#34c759", '<path d="M12 5c4.4 0 8 2.8 8 6.3s-3.6 6.3-8 6.3c-.9 0-1.8-.1-2.6-.4L5.6 19l1-3.2C5 14.6 4 13 4 11.3 4 7.8 7.6 5 12 5z" fill="currentColor"/>'],
  ["#0a84ff", '<circle cx="12" cy="12" r="7.5"/><path d="M15.2 8.8l-2 4.4-4.4 2 2-4.4z" fill="currentColor" stroke="none"/>'],
  ["#ff375f", '<path d="M10 17.5V7.2l8-1.7v9.8" /><circle cx="8" cy="17.5" r="2" fill="currentColor"/><circle cx="16" cy="15.3" r="2" fill="currentColor"/>'],
];

function sampleIcon(tone, [color, glyph]) {
  const tile = h("span", { className: `sample tone-${tone}` });
  tile.style.setProperty("--c", color);
  tile.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${glyph}</svg>`;
  return tile;
}

function iconStyle(row, onChange) {
  const cards = row.options.map(([value, label]) => {
    const card = h("button", { className: "style-card", onclick: () => { set(value); onChange(value); } },
      h("span", { className: "style-shot" }, SAMPLES.map((sample) => sampleIcon(value, sample))),
      h("span", { className: "style-name", textContent: t(label) }));
    card.dataset.value = value;
    return card;
  });
  const el = h("div", { className: "style-cards", role: "radiogroup" }, cards);
  // every card shows its tone with the Clear and Tinted switches as they are now
  const set = (value) => {
    el.style.setProperty("--tint", tintColor());
    el.classList.toggle("glass", !!get("dock.iconGlass"));
    el.classList.toggle("tinted", !!get("dock.iconTinted"));
    for (const card of cards) card.setAttribute("aria-checked", String(card.dataset.value === value));
  };
  return { el, set, wide: true };
}

// ---- controls from the declarative description ---------------------------------------------------
function control(row) {
  const onChange = (value) => save(row.path, value);
  const fmt = kit.formats[row.format || "plain"];
  switch (row.control) {
    case "iconstyle": return iconStyle(row, onChange);
    case "toggle": return kit.toggle({ onChange });
    case "segmented": return kit.segmented({ options: row.options.map(([v, l]) => [v, t(l)]), onChange });
    case "popup": return kit.popup({ options: row.options.map(([v, l]) => [v, t(l)]), onChange });
    case "color": return kit.color({ onChange });
    case "stepper": return kit.stepper({ min: row.min, max: row.max, step: row.step, format: fmt, onChange });
    case "slider": {
      const value = h("span", { className: "value" });
      const slider = kit.slider({ min: row.min, max: row.max, step: row.step, onChange: (v) => { value.textContent = fmt(v); onChange(v); } });
      // a colour track (the tint's hue, its saturation) instead of the accent fill
      if (row.track) slider.el.classList.add(`track-${row.track}`);
      const ctl = { el: h("div", { className: "ctl" }, slider.el, row.ends ? null : value), set: (v) => { slider.set(v); value.textContent = fmt(v); } };
      if (row.ends) {
        // "Clear ... Tinted": the end labels replace the numeric value
        ctl.el = h("div", {}, slider.el, h("div", { className: "ends" }, row.ends.map((end) => h("span", { textContent: t(end) }))));
        ctl.set = (v) => slider.set(v);
      }
      return ctl;
    }
    case "reset": return kit.button({ text: t(row.label), kind: "danger", onClick: async () => {
      const answer = await kit.alert({ title: t(row.label).replace("…", ""), message: t(row.confirm), buttons: [[t("Cancel"), ""], [t("Reset"), "default"]] });
      if (answer === t("Reset")) invoke("settings_reset", { section: row.section });
    } });
  }
  return { el: h("span"), set() {} };
}

function rowElement(row) {
  const ctl = control(row);
  if (row.path) {
    if (!bindings.has(row.path)) bindings.set(row.path, []);
    bindings.get(row.path).push(ctl);
    if (settings) ctl.set(get(row.path));
  }
  const isReset = row.control === "reset";
  const text = isReset ? null : h("div", { className: "text" },
    h("div", { className: "label", textContent: t(row.label) }),
    row.help ? h("div", { className: "help", textContent: t(row.help) }) : null);
  const slider = row.control === "slider";
  const el = ctl.wide
    ? h("div", { className: "row wide" }, text, ctl.el)
    : h("div", { className: `row${isReset ? " reset" : ""}` }, text, isReset || slider ? ctl.el : h("div", { className: "ctl" }, ctl.el));
  // a row that only matters for one value of another setting (the tint, for Tinted icons)
  if (row.when) { conditional.push([el, row.when]); el.hidden = get(row.when[0]) !== row.when[1]; }
  return el;
}

const conditional = []; // [row element, [path, value]]
function applyConditions() {
  for (const [el, [path, value]] of conditional) el.hidden = get(path) !== value;
  document.documentElement.style.setProperty("--tint-full", tintColor());
}

function groupElements(group) {
  return [group.title ? h("div", { className: "group-title", textContent: t(group.title) }) : null, h("div", { className: "group" }, group.rows.map(rowElement))].filter(Boolean);
}

// ---- panels ----------------------------------------------------------------------------------------
async function aboutPanel() {
  let info = { version: "" };
  try { info = await invoke("app_info"); } catch (_) {}
  let pc = null;
  try { pc = await invoke("system_info"); } catch (_) {}
  const rows = pc ? [["Device", pc.device], ["System", pc.os], ["Processor", pc.cpu], ["Graphics", pc.gpu], ["Memory", pc.memory], ["Uptime", pc.uptime]].filter(([, v]) => v) : [];
  return h("div", { className: "about" },
    badge("badge"), h("h2", { textContent: "Macify" }),
    h("div", { className: "ver", textContent: `${t("Version")} ${info.version} · macOS 27 Golden Gate` }),
    rows.length ? h("div", { className: "group-title", textContent: t("About This PC") }) : null,
    rows.length ? h("div", { className: "group" }, h("dl", {}, rows.flatMap(([k, v]) => [h("dt", { textContent: t(k) }), h("dd", { textContent: v })]))) : null,
    h("div", { className: "credits" },
      h("p", { textContent: t("Built on vexar’s Tahoe Dock and Islet, since reworked completely.") }),
      h("p", { textContent: t("Liquid Glass and the Dock’s magnification follow macOS 27.2.1. Design by Apple.") })));
}

function heroOf(panel) {
  return h("div", { className: "hero" }, picon(panel.id, true), h("h2", { textContent: t(panel.title) }), panel.blurb ? h("p", { textContent: t(panel.blurb) }) : null);
}

function searchResults() {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const found = [];
  for (const panel of panels) {
    const rows = [];
    for (const group of panel.groups || []) for (const row of group.rows) {
      const hay = `${row.label} ${t(row.label)} ${row.help || ""} ${t(row.help || "")} ${row.keywords || ""} ${panel.title} ${t(panel.title)}`.toLowerCase();
      if (row.control !== "reset" && words.every((w) => hay.includes(w))) rows.push(row);
    }
    if (rows.length) found.push([panel, rows]);
  }
  if (!found.length) return [h("div", { className: "empty", textContent: `${t("No results for")} “${query}”` })];
  return found.flatMap(([panel, rows]) => [
    h("div", { className: "result-head" }, picon(panel.id), h("button", { textContent: t(panel.title), onclick: () => open(panel.id) })),
    h("div", { className: "group" }, rows.map(rowElement)),
  ]);
}

let swapping = true;
async function render() {
  bindings.clear();
  conditional.length = 0;
  const root = $("panel");
  root.replaceChildren();
  root.classList.toggle("search-panel", !!query);
  for (const el of document.querySelectorAll("#nav [data-id]")) {
    if (el.dataset.id === current && !query) el.setAttribute("aria-current", "page"); else el.removeAttribute("aria-current");
  }
  if (query) {
    $("title").textContent = t("Search");
    root.append(...searchResults());
  } else {
    const panel = panels.find((p) => p.id === current) || panels[0];
    $("title").textContent = t(panel.title);
    if (panel.about) root.append(await aboutPanel());
    else root.append(heroOf(panel), ...panel.groups.flatMap(groupElements));
  }
  applyConditions();
  $("back").disabled = !trail.back.length;
  $("fwd").disabled = !trail.forward.length;
  // the new panel slides in (not on every live update of a value)
  if (swapping) { root.classList.remove("swap"); void root.offsetWidth; root.classList.add("swap"); root.scrollTop = 0; swapping = false; }
  kit.glass.sync();
}

function open(id, { record = true } = {}) {
  if (!panels.some((p) => p.id === id)) return;
  if (record && id !== current) { trail.back.push(current); trail.forward.length = 0; }
  query = "";
  $("search").value = "";
  current = id;
  swapping = true;
  render();
}

function renderNav() {
  const nav = $("nav");
  const item = (panel) => {
    const button = h("button", { className: "side-item", onclick: () => open(panel.id) }, picon(panel.id), h("span", { className: "label", textContent: t(panel.title) }));
    button.dataset.id = panel.id;
    return button;
  };
  const about = panels.find((p) => p.about);
  const me = h("button", { className: "me", onclick: () => open(about.id) }, badge("badge"), h("span", { className: "who" }, h("b", { textContent: "Macify" }), h("span", { className: "sub", textContent: "macOS 27 Golden Gate" })));
  me.dataset.id = about.id;
  nav.replaceChildren(me, ...sections.flatMap((section) => {
    const inside = panels.filter((p) => p.section === section.id);
    return inside.length ? [h("div", { className: "side-title", textContent: t(section.title) }), ...inside.map(item)] : [];
  }));
  invoke("app_info").then((info) => { if (info?.version) me.querySelector(".sub").textContent = `${t("Version")} ${info.version} · Golden Gate`; }).catch(() => {});
}

// ---- theme + live sync ------------------------------------------------------------------------------
const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const mode = settings.appearance.mode;
  document.documentElement.dataset.theme = mode === "dark" || (mode === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!settings.dock.reducedMotion);
  document.documentElement.toggleAttribute("data-reduce-transparency", !!settings.accessibility?.reduceTransparency);
}

function sync(next) {
  settings = next;
  applyTheme();
  if (shownLanguage !== next.general.language) { applyLanguage(); renderNav(); render(); return; }
  for (const [path, list] of bindings) for (const ctl of list) ctl.set(get(path));
  applyConditions();
  kit.glass.sync();
}

let shownLanguage = null;
function applyLanguage() {
  shownLanguage = settings.general.language;
  setLanguage(shownLanguage);
  $("search").placeholder = t("Search");
}

// ---- start ------------------------------------------------------------------------------------------
async function start() {
  const description = await (await fetch("panels.json")).json();
  sections = description.sections || [];
  panels = description.panels;
  settings = await invoke("settings_get");
  applyTheme();
  applyLanguage();
  $("lights").append(kit.trafficLights({ close: () => kit.closeWindow(win), minimize: () => win.minimize(), zoom: () => win.toggleMaximize() }));
  const arrow = (d) => `<svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${d}"/></svg>`;
  $("back").innerHTML = arrow("M15 5l-7 7 7 7");
  $("fwd").innerHTML = arrow("M9 5l7 7-7 7");
  $("back").onclick = () => { const id = trail.back.pop(); if (id) { trail.forward.push(current); open(id, { record: false }); } };
  $("fwd").onclick = () => { const id = trail.forward.pop(); if (id) { trail.back.push(current); open(id, { record: false }); } };
  $("search").addEventListener("input", (e) => { query = e.target.value.trim(); swapping = !query; render(); });
  $("search").addEventListener("keydown", (e) => { if (e.key === "Escape") { e.target.value = ""; query = ""; render(); } });
  addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") { e.preventDefault(); $("search").focus(); $("search").select(); }
    if (e.altKey && e.key === "ArrowLeft") $("back").click();
    if (e.altKey && e.key === "ArrowRight") $("fwd").click();
  });
  const from = location.hash.slice(1);
  if (panels.some((p) => p.id === from)) current = from;
  renderNav();
  await render();
  liquidAll(document);
  kit.glass.attach(invoke);
  listen("settings:all", (event) => sync(event.payload));
  listen("settings:goto", (event) => open(event.payload));
  dark.addEventListener("change", () => invoke("settings_get").then(sync));
}
start().catch((error) => { document.body.textContent = `Settings failed to start: ${error}`; });
