// Spotlight and the Apps view. Search and launching are `spotlight_*` commands (app/src-tauri/src/spotlight.rs).
import * as kit from "../kit/kit.js";
import { attach, glyph, setInvoke } from "../finder/icons.js";
import { evaluate, show } from "./calc.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
setInvoke(invoke);

const $ = (id) => document.getElementById(id);
const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};

const SCOPES = [["all", "All"], ["apps", "Apps"], ["files", "Files"], ["actions", "Actions"], ["clipboard", "Clipboard"]];
const KIND_LABEL = { app: "Applications", file: "Files", folder: "Folders", action: "Actions", clip: "Clipboard", calc: "Calculator" };
const MARK = { action: "⚙", clip: "⎘", calc: "=" };

let settings = null;
let mode = "search";
let scope = "all";
let hits = [];
let at = 0;
let apps = [];
let token = 0;

// the window fades out first, then goes
let hiding = false;
// The faded state stays until the next show (`setMode` clears it): taken off right after hiding, the hidden page
// drew its old content again, and that stale picture flashed up the next time Spotlight opened. The glass under the
// window fades with the content (it stayed bright while the content faded, then flashed on reopening).
const fadeOut = () => {
  document.getElementById("root").classList.add("leaving");
  kit.glass.follow(160);
};
const hide = () => {
  if (hiding) return;
  hiding = true;
  fadeOut();
  setTimeout(() => { invoke("spotlight_hide"); hiding = false; }, 125);
};

async function run(hit) {
  if (!hit) return;
  if ((hit.kind === "action") && (hit.target === "restart" || hit.target === "shutdown")) {
    const answer = await kit.alert({ title: hit.title.replace("…", ""), message: "Unsaved work in open apps will be lost.", buttons: [["Cancel", ""], [hit.title.replace("…", ""), "default"]] });
    if (answer === "Cancel") return;
  }
  invoke("spotlight_run", { kind: hit.kind === "calc" ? "copy" : hit.kind, target: hit.target }).catch((e) => console.error(e));
}

// ---- search mode ------------------------------------------------------------------------------------

function row(hit, index) {
  const lead = hit.icon
    ? (() => { const img = h("img", { alt: "", draggable: false }); attach(img, { path: hit.icon, isDir: hit.kind === "folder", ext: hit.kind === "file" ? (hit.icon.split(".").pop() || "").toLowerCase() : "", modified: 0 }, 64, false); return img; })()
    : h("span", { className: "mark", textContent: MARK[hit.kind] || "" });
  const el = h("div", { style: `--i:${index}`, className: `hit ${hit.kind} ${index === at ? "on" : ""}`, role: "option", onclick: () => run(hit), onmousemove: () => { if (at !== index) { at = index; mark(); } } },
    lead, h("div", { className: "t" }, h("div", { className: "title", textContent: hit.title }), h("div", { className: "sub", textContent: hit.subtitle })),
    h("span", { className: "go", textContent: "↵" }));
  el.dataset.index = String(index);
  return el;
}

function mark() {
  for (const el of $("results").querySelectorAll(".hit")) el.classList.toggle("on", Number(el.dataset.index) === at);
  $("results").querySelector(".hit.on")?.scrollIntoView({ block: "nearest" });
}

function renderResults() {
  const box = $("results");
  box.replaceChildren();
  const q = $("q").value.trim();
  $("panel").hidden = !(q || scope === "clipboard");
  if (!hits.length) {
    if (q || scope === "clipboard") {
      const off = scope === "clipboard" && !settings.spotlight.clipboardHistory;
      box.append(h("div", { className: "empty", textContent: off ? "Clipboard history is off. Turn it on in Settings › Spotlight." : scope === "clipboard" ? "Nothing copied yet" : `No results for “${q}”` }));
    }
  } else {
    let last = null;
    hits.forEach((hit, index) => {
      const group = scope === "all" ? KIND_LABEL[hit.kind] : null;
      if (group && group !== last) { box.append(h("div", { className: "head", textContent: index === 0 ? "Top Hit" : group })); last = group; }
      box.append(row(hit, index));
    });
  }
  kit.glass.follow(350);
}

async function search() {
  const mine = ++token;
  const q = $("q").value;
  let found = [];
  if (q.trim() || scope === "clipboard") {
    try { found = await invoke("spotlight_query", { query: q, scope }); } catch (e) { console.error(e); }
  }
  if (mine !== token) return;
  const value = scope === "all" || scope === "actions" ? evaluate(q) : null;
  if (value !== null) {
    const text = show(value);
    found = [{ kind: "calc", title: text, subtitle: `${q.trim()} — press Enter to copy`, target: text, icon: null }, ...found];
  }
  hits = found;
  at = 0;
  renderResults();
}

function renderChips() {
  $("chips").replaceChildren(...SCOPES.map(([id, label]) => h("button", { className: "chip", role: "tab", textContent: label, ariaSelected: String(scope === id), onclick: () => { scope = id; renderChips(); search(); $("q").focus(); } })));
}

// ---- Apps view ---------------------------------------------------------------------------------------

async function renderApps() {
  if (!apps.length) apps = await invoke("spotlight_apps").catch(() => []);
  const q = $("q").value.trim().toLowerCase();
  const shown = q ? apps.filter((a) => a.name.toLowerCase().includes(q)) : apps;
  const grid = h("div", { className: "apps-grid" }, shown.map((a, i) => {
    const img = h("img", { alt: "", draggable: false });
    attach(img, { path: a.target, isDir: false, ext: "", modified: 0 }, 128, false);
    return h("div", { style: `--i:${i}`, className: `apptile ${i === at ? "on" : ""}`, onclick: () => run({ kind: "app", target: a.target }) }, img, h("span", { textContent: a.name }));
  }));
  $("panel").hidden = false;
  $("results").replaceChildren(shown.length ? grid : h("div", { className: "empty", textContent: `No apps match “${q}”` }));
  kit.glass.sync();
  return shown;
}

// ---- modes, keys ---------------------------------------------------------------------------------------

async function setMode(next) {
  mode = next;
  document.getElementById("root").classList.toggle("apps", mode === "apps");
  $("q").value = "";
  $("q").placeholder = mode === "apps" ? "Search Apps" : "Spotlight Search";
  $("chips").hidden = mode === "apps";
  scope = "all";
  at = 0;
  hits = [];
  if (mode === "apps") await renderApps(); else { renderChips(); renderResults(); }
  // every time it is shown the card grows in again
  const root = document.getElementById("root");
  root.classList.remove("enter", "leaving");
  void root.offsetWidth;
  root.classList.add("enter");
  kit.glass.follow(500);
  $("q").focus();
}

async function onKey(e) {
  if (e.target.closest?.(".sheet, .alert")) return;
  if (e.key === "Escape") { e.preventDefault(); if ($("q").value) { $("q").value = ""; mode === "apps" ? renderApps() : search(); } else hide(); return; }
  if (mode === "apps") {
    if (e.key === "Enter") {
      e.preventDefault();
      const q = $("q").value.trim().toLowerCase();
      const first = (q ? apps.filter((a) => a.name.toLowerCase().includes(q)) : apps)[at] ?? null;
      if (first) run({ kind: "app", target: first.target });
    }
    return;
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    if (hits.length) { at = (at + (e.key === "ArrowDown" ? 1 : hits.length - 1)) % hits.length; mark(); }
  } else if (e.key === "Enter") {
    e.preventDefault();
    run(hits[at]);
  } else if (e.key === "Tab") {
    e.preventDefault();
    const i = SCOPES.findIndex(([id]) => id === scope);
    scope = SCOPES[(i + (e.shiftKey ? SCOPES.length - 1 : 1)) % SCOPES.length][0];
    renderChips();
    search();
  } else if (e.ctrlKey && /^[1-5]$/.test(e.key)) {
    e.preventDefault();
    scope = SCOPES[Number(e.key) - 1][0];
    renderChips();
    search();
  }
}

const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const m = settings.appearance.mode;
  document.documentElement.dataset.theme = m === "dark" || (m === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!settings.dock.reducedMotion);
}

async function start() {
  settings = await invoke("settings_get");
  applyTheme();
  $("mag").append(glyph("search", 22));
  $("q").addEventListener("input", () => (mode === "apps" ? renderApps() : search()));
  addEventListener("keydown", onKey);
  // a click on the transparent part of the window dismisses it
  document.body.addEventListener("pointerdown", (e) => { if (!e.target.closest(".bar, .panel, .sheet, .alert, .scrim")) hide(); });
  await setMode(location.hash.slice(1) === "apps" ? "apps" : "search");
  kit.glass.attach(invoke);
  listen("spotlight:show", (event) => setMode(event.payload === "apps" ? "apps" : "search"));
  // the window lost focus: fade out (the app hides the window a moment later)
  listen("spotlight:leave", fadeOut);
  listen("settings:all", (event) => { settings = event.payload; applyTheme(); });
  addEventListener("focus", () => $("q").focus());
}

start().catch((error) => { document.body.textContent = `Spotlight failed to start: ${error}`; });
