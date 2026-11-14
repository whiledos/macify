import * as kit from "../kit/kit.js";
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
let panels = [];
let current = "general";
let query = "";
const bindings = new Map(); // path -> [control]

const get = (path) => path.split(".").reduce((node, key) => (node == null ? node : node[key]), settings);
const save = (path, value) => invoke("settings_set", { path, value }).catch((e) => console.error(path, e));

// ---- controls from the declarative description ---------------------------------------------------
function control(row) {
  const onChange = (value) => save(row.path, value);
  const fmt = kit.formats[row.format || "plain"];
  switch (row.control) {
    case "toggle": return kit.toggle({ onChange });
    case "segmented": return kit.segmented({ options: row.options.map(([v, l]) => [v, t(l)]), onChange });
    case "popup": return kit.popup({ options: row.options.map(([v, l]) => [v, t(l)]), onChange });
    case "color": return kit.color({ onChange });
    case "stepper": return kit.stepper({ min: row.min, max: row.max, step: row.step, format: fmt, onChange });
    case "slider": {
      const value = h("span", { className: "value" });
      const slider = kit.slider({ min: row.min, max: row.max, step: row.step, onChange: (v) => { value.textContent = fmt(v); onChange(v); } });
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

function rowElement(row, panel) {
  const ctl = control(row);
  if (row.path) {
    if (!bindings.has(row.path)) bindings.set(row.path, []);
    bindings.get(row.path).push(ctl);
    if (settings) ctl.set(get(row.path));
  }
  const isReset = row.control === "reset";
  const text = isReset ? null : h("div", { className: "text" },
    h("div", { className: "label" }, t(row.label), panel ? h("span", { className: "hit", textContent: t(panel.title) }) : null),
    row.help ? h("div", { className: "help", textContent: t(row.help) }) : null);
  const slider = row.control === "slider";
  return h("div", { className: "row" }, text, isReset ? ctl.el : slider ? ctl.el : h("div", { className: "ctl" }, ctl.el));
}

function groupElement(group, rows) {
  return [group.title ? h("div", { className: "group-title", textContent: t(group.title) }) : null, h("div", { className: "group" }, rows)];
}

// ---- panels ----------------------------------------------------------------------------------------
async function aboutPanel() {
  let info = { version: "" };
  try { info = await invoke("app_info"); } catch (_) {}
  let pc = null;
  try { pc = await invoke("system_info"); } catch (_) {}
  const rows = pc ? [["Device", pc.device], ["System", pc.os], ["Processor", pc.cpu], ["Graphics", pc.gpu], ["Memory", pc.memory], ["Uptime", pc.uptime]].filter(([, v]) => v) : [];
  return h("div", { className: "about" },
    h("div", { className: "mark" }), h("h2", { textContent: "Macify" }),
    h("p", { textContent: `${t("Version")} ${info.version}` }),
    pc ? h("div", { className: "this-pc" }, h("div", { className: "group-title", textContent: t("About This PC") }),
      h("dl", {}, rows.flatMap(([k, v]) => [h("dt", { textContent: t(k) }), h("dd", { textContent: v })]))) : null,
    h("p", { textContent: t("Dock and window effects based on Tahoe Dock by vexar.") }),
    h("p", { textContent: t("Dynamic Island based on Islet by vexar.") }),
    h("p", { textContent: t("Liquid Glass: own shader. Minimize animation behaviour after Abdullah Masood’s Minimize Animation.") }));
}

async function render() {
  bindings.clear();
  const root = $("panel");
  root.replaceChildren();
  document.querySelectorAll("#nav button").forEach((b) => { if (b.dataset.id === current && !query) b.setAttribute("aria-current", "page"); else b.removeAttribute("aria-current"); });
  if (query) {
    $("title").textContent = t("Search");
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const hits = [];
    for (const panel of panels) for (const group of panel.groups || []) for (const row of group.rows) {
      const hay = `${row.label} ${t(row.label)} ${row.keywords || ""} ${panel.title} ${t(panel.title)}`.toLowerCase();
      if (row.control !== "reset" && words.every((w) => hay.includes(w))) hits.push([panel, row]);
    }
    root.append(hits.length ? h("div", { className: "group" }, hits.map(([panel, row]) => rowElement(row, panel))) : h("div", { className: "empty", textContent: `No results for “${query}”` }));
  } else {
    const panel = panels.find((p) => p.id === current) || panels[0];
    $("title").textContent = t(panel.title);
    if (panel.about) root.append(await aboutPanel());
    else for (const group of panel.groups) root.append(...groupElement(group, group.rows.map((row) => rowElement(row))).filter(Boolean));
  }
  // the new panel slides in (not on every live update of a value)
  if (swapping) { root.classList.remove("swap"); void root.offsetWidth; root.classList.add("swap"); swapping = false; }
  kit.glass.sync();
}

let swapping = true;

function renderNav() {
  const nav = $("nav");
  nav.replaceChildren(...panels.map((panel) => {
    const button = h("button", { onclick: () => { $("search").value = ""; query = ""; current = panel.id; swapping = true; render(); } },
      h("span", { className: "icon", textContent: panel.icon }), t(panel.title));
    button.dataset.id = panel.id;
    button.querySelector(".icon").style.background = panel.color;
    return button;
  }));
}

// ---- theme + live sync ------------------------------------------------------------------------------
const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const mode = settings.appearance.mode;
  document.documentElement.dataset.theme = mode === "dark" || (mode === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!settings.dock.reducedMotion);
}

function sync(next) {
  settings = next;
  applyTheme();
  if (shownLanguage !== next.general.language) { applyLanguage(); renderNav(); render(); return; }
  for (const [path, list] of bindings) for (const ctl of list) ctl.set(get(path));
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
  panels = (await (await fetch("panels.json")).json()).panels;
  settings = await invoke("settings_get");
  applyTheme();
  applyLanguage();
  $("lights").append(kit.trafficLights({ close: () => kit.closeWindow(win), minimize: () => win.minimize(), zoom: () => win.toggleMaximize() }));
  $("search").addEventListener("input", (e) => { query = e.target.value.trim(); render(); });
  const from = location.hash.slice(1);
  if (panels.some((p) => p.id === from)) current = from;
  renderNav();
  await render();
  kit.glass.attach(invoke);
  listen("settings:all", (event) => sync(event.payload));
  listen("settings:goto", (event) => { if (panels.some((p) => p.id === event.payload)) { query = ""; $("search").value = ""; current = event.payload; render(); } });
  dark.addEventListener("change", () => invoke("settings_get").then(sync));
}
start().catch((error) => { document.body.textContent = `Settings failed to start: ${error}`; });
