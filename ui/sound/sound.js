// The Sound panel (app/src-tauri/src/sound.rs): the output's level, which output and which microphone Windows uses,
// the microphone's level, and a level for every app that plays sound (a share of the output's level, Windows' own
// per-app level). It looks again twice a second while it is open, so changes made elsewhere show up.
import * as kit from "../kit/kit.js";
import { setLanguage, t } from "../kit/i18n.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);
const h = (tag, props = {}, ...kids) => {
  const el = Object.assign(document.createElement(tag), props);
  for (const kid of kids.flat()) if (kid != null) el.append(kid);
  return el;
};
const icon = (body) => `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
const GLYPHS = {
  speaker: '<path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z" fill="currentColor"/><path d="M15.5 9.2a4 4 0 0 1 0 5.6M18 6.8a7.4 7.4 0 0 1 0 10.4"/>',
  muted: '<path d="M4 9.5h3.5L12 6v12l-4.5-3.5H4z" fill="currentColor"/><path d="M16 9.5l5 5M21 9.5l-5 5"/>',
  headphones: '<path d="M4.5 15.5v-3a7.5 7.5 0 0 1 15 0v3"/><rect x="3.5" y="14" width="4.2" height="6" rx="1.6" fill="currentColor"/><rect x="16.3" y="14" width="4.2" height="6" rx="1.6" fill="currentColor"/>',
  display: '<rect x="3.5" y="4.5" width="17" height="11.5" rx="2"/><path d="M9 20h6M12 16v4"/>',
  controller: '<path d="M7.5 8h9a4 4 0 0 1 3.9 4.8l-.9 4.2a2 2 0 0 1-3.4.9L14.5 16h-5l-1.6 1.9a2 2 0 0 1-3.4-.9l-.9-4.2A4 4 0 0 1 7.5 8z"/><path d="M8 11v3M6.5 12.5h3"/>',
  microphone: '<rect x="9" y="3.5" width="6" height="11" rx="3" fill="currentColor"/><path d="M5.8 11.5a6.2 6.2 0 0 0 12.4 0M12 17.7V21"/>',
  micMuted: '<rect x="9" y="3.5" width="6" height="11" rx="3"/><path d="M5.8 11.5a6.2 6.2 0 0 0 12.4 0M12 17.7V21M4 4l16 16"/>',
  check: '<path d="M5 12.5l4.5 4.5L19 7.5" stroke-width="2.4"/>',
  chevron: '<path d="M9 5.5l6.5 6.5L9 18.5" stroke-width="2.4"/>',
  gear: '<circle cx="12" cy="12" r="3"/><path d="M12 3.5v2.3M12 18.2v2.3M3.5 12h2.3M18.2 12h2.3M6 6l1.6 1.6M16.4 16.4L18 18M6 18l1.6-1.6M16.4 7.6L18 6"/>',
  system: '<rect x="4" y="4" width="16" height="16" rx="4"/><path d="M8.5 13.5l2.5 2.5 4.5-6"/>',
};

let settings = null;
let state = null;
const pct = (v) => `${Math.round((v ?? 0) * 100)}%`;
// a slider being dragged is not moved by the twice-a-second look
const busy = (slider) => slider.el.classList.contains("held");

// ---- theme ----------------------------------------------------------------------------------------------------------
const dark = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const m = settings.appearance.mode;
  document.documentElement.dataset.theme = m === "dark" || (m === "auto" && dark.matches) ? "dark" : "light";
  document.documentElement.style.setProperty("--accent", settings.appearance.accentColor);
  document.documentElement.toggleAttribute("data-reduce-motion", !!settings.dock.reducedMotion);
}

// ---- the output's and the microphone's level -----------------------------------------------------------------------
const volume = kit.slider({ min: 0, max: 1, step: 0.01, onChange: (v) => { $("volume-value").textContent = pct(v); invoke("sound_set_volume", { level: v, input: false }); } });
const mic = kit.slider({ min: 0, max: 1, step: 0.01, onChange: (v) => { $("mic-value").textContent = pct(v); invoke("sound_set_volume", { level: v, input: true }); } });

function levels() {
  if (!busy(volume)) volume.set(state.muted ? 0 : state.volume ?? 0);
  $("volume-value").textContent = state.muted ? t("Muted") : pct(state.volume);
  $("mute").innerHTML = icon(state.muted ? GLYPHS.muted : GLYPHS.speaker);
  $("mute").setAttribute("aria-pressed", String(state.muted));
  const hasMic = state.micVolume != null;
  $("mic").closest(".level").style.display = hasMic ? "" : "none";
  if (hasMic) {
    if (!busy(mic)) mic.set(state.micMuted ? 0 : state.micVolume);
    $("mic-value").textContent = state.micMuted ? t("Muted") : pct(state.micVolume);
    $("mic-mute").innerHTML = icon(state.micMuted ? GLYPHS.micMuted : GLYPHS.microphone);
    $("mic-mute").setAttribute("aria-pressed", String(state.micMuted));
  }
}

// ---- devices: the one in use is a row of its own, a click on it opens the list --------------------------------------
function current(button, list, input) {
  const device = list.find((d) => d.default);
  const dot = h("span", { className: "dot" });
  dot.innerHTML = icon(GLYPHS[device?.kind] || GLYPHS[input ? "microphone" : "speaker"]);
  const chev = h("span", { className: "chev" });
  chev.innerHTML = icon(GLYPHS.chevron);
  button.replaceChildren(dot, h("span", { className: "label", textContent: device ? device.name : t(input ? "No microphone" : "No output device") }),
    h("span", { className: "kind", textContent: t(input ? "Input" : "Output") }), chev);
  button.title = device?.name || "";
}

function devices(box, list, input) {
  const key = JSON.stringify(list.map((d) => [d.id, d.name, d.default]));
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  current($(input ? "input-current" : "output-current"), list, input);
  if (!list.length) { box.replaceChildren(); return; }
  box.replaceChildren(...list.map((device) => {
    const dot = h("span", { className: "dot" });
    dot.innerHTML = icon(GLYPHS[device.kind] || GLYPHS.speaker);
    const check = h("span", { className: "check" });
    check.innerHTML = icon(GLYPHS.check);
    const row = h("button", { className: "device", role: "menuitemradio", title: device.name }, dot, h("span", { className: "label", textContent: device.name }), check);
    row.setAttribute("aria-checked", String(device.default));
    row.onclick = async () => {
      if (device.default) return;
      // the choice shows at once; the next look confirms it
      for (const other of box.children) other.setAttribute?.("aria-checked", String(other === row));
      try { await invoke("sound_set_default", { id: device.id }); } catch (error) { console.error(error); }
      box.closest(".pick").classList.remove("open");
      refresh();
    };
    return row;
  }));
}

// ---- apps -----------------------------------------------------------------------------------------------------------
const rows = new Map(); // key -> { el, slider, ... }

function appRow(app) {
  const pic = h("button", { className: "icon", title: t("Mute") });
  if (app.key) {
    invoke("finder_icon", { path: app.key, size: 64, kind: "icon" }).then((url) => { if (url) pic.replaceChildren(h("img", { src: url, alt: "" })); }).catch(() => {});
  } else pic.innerHTML = icon(GLYPHS.system);
  const name = h("div", { className: "name" });
  const bar = h("i");
  const value = h("span", { className: "pct" });
  const slider = kit.slider({ min: 0, max: 1, step: 0.01, onChange: (v) => { value.textContent = pct(v); invoke("sound_set_app_volume", { key: app.key, level: v }); } });
  const el = h("div", { className: "app" }, pic, h("div", { className: "who" }, name, h("div", { className: "meter" }, bar)), slider.el, value);
  const row = { el, slider, name, bar, value, pic, muted: false };
  pic.onclick = () => { row.muted = !row.muted; pic.classList.toggle("muted", row.muted); invoke("sound_set_app_mute", { key: app.key, muted: row.muted }); };
  return row;
}

// only what plays (or was set apart: muted or turned down) unless "All" is on
let showAll = false;
function apps(every) {
  const box = $("apps");
  const notable = (app) => app.active || app.muted || app.volume < 0.995;
  const list = showAll ? every : every.filter(notable);
  const hidden = every.length - list.length;
  $("all").textContent = showAll ? t("Fewer") : hidden ? `${t("All")} (${every.length})` : "";
  $("all").hidden = !showAll && !hidden;
  const keys = list.map((app) => app.key);
  for (const [key, row] of rows) if (!keys.includes(key)) { row.el.remove(); rows.delete(key); }
  list.forEach((app, index) => {
    let row = rows.get(app.key);
    if (!row) { row = appRow(app); rows.set(app.key, row); }
    if (box.children[index] !== row.el) box.insertBefore(row.el, box.children[index] || null);
    row.name.textContent = app.key ? app.name : t("System Sounds");
    row.el.title = app.name;
    row.el.classList.toggle("quiet", !app.active);
    row.muted = app.muted;
    row.pic.classList.toggle("muted", app.muted);
    if (!busy(row.slider)) row.slider.set(app.volume);
    row.value.textContent = pct(app.volume);
    // what it plays now, as loud as it comes out (its share of the output's level)
    row.bar.style.width = `${Math.round(Math.min(1, app.peak) * 100)}%`;
  });
  let none = box.querySelector(".empty");
  if (!list.length && !none) box.append(h("div", { className: "empty", textContent: t("No app is playing sound.") }));
  if (list.length && none) none.remove();
}

// ---- looking ---------------------------------------------------------------------------------------------------------
let fitted = 0;
function fit() {
  const height = Math.ceil($("root").getBoundingClientRect().height) + 4;
  if (Math.abs(height - fitted) > 1) { fitted = height; invoke("sound_fit", { height }); }
  kit.glass.sync();
}

async function refresh() {
  try { state = await invoke("sound_state"); } catch (_) { return; }
  if (!state) return;
  levels();
  devices($("outputs"), state.outputs || [], false);
  devices($("inputs"), state.inputs || [], true);
  apps(state.apps || []);
  fit();
}

// ---- entrance and exit ------------------------------------------------------------------------------------------------
function enter() {
  const root = $("root");
  root.classList.remove("leaving", "entering");
  [...root.querySelectorAll(".piece")].forEach((el, i) => el.style.setProperty("--i", String(i)));
  void root.offsetWidth;
  root.classList.add("entering");
  setTimeout(() => root.classList.remove("entering"), 600);
  kit.glass.follow(600);
}

function leave() {
  $("root").classList.remove("entering");
  $("root").classList.add("leaving");
  kit.glass.follow(200);
}

// ---- start -------------------------------------------------------------------------------------------------------------
async function start() {
  settings = await invoke("settings_get");
  applyTheme();
  setLanguage(settings.general.language);
  for (const [id, text] of [["t-sound", "Sound"], ["t-apps", "Apps"]]) $(id).textContent = t(text);
  $("settings").innerHTML = icon(GLYPHS.gear);
  $("settings").title = t("Sound Settings…");
  $("t-apps").title = t("Share of the output level");
  // one list open at a time
  for (const pick of ["output-pick", "input-pick"]) {
    $(pick).querySelector(".current").onclick = () => {
      const open = !$(pick).classList.contains("open");
      for (const other of document.querySelectorAll(".pick")) other.classList.remove("open");
      $(pick).classList.toggle("open", open);
      fit();
      kit.glass.follow(260);
    };
  }
  $("all").onclick = () => { showAll = !showAll; apps(state?.apps || []); fit(); };
  $("volume").append(volume.el);
  $("mic").append(mic.el);
  $("mute").onclick = () => { state.muted = !state.muted; levels(); invoke("sound_set_mute", { muted: state.muted, input: false }); };
  $("mic-mute").onclick = () => { state.micMuted = !state.micMuted; levels(); invoke("sound_set_mute", { muted: state.micMuted, input: true }); };
  $("settings").onclick = () => invoke("sound_settings");
  addEventListener("keydown", (e) => { if (e.key === "Escape") invoke("sound_hide"); });
  // a click beside the pieces closes it
  document.body.addEventListener("pointerdown", (e) => { if (!e.target.closest(".piece")) invoke("sound_hide"); });
  await refresh();
  kit.glass.attach(invoke);
  enter();
  // it only looks while it is open
  let timer = setInterval(refresh, 500);
  listen("sound:show", async () => {
    clearInterval(timer);
    // it opens closed up again
    for (const pick of document.querySelectorAll(".pick")) pick.classList.remove("open");
    showAll = false;
    await refresh();
    enter();
    timer = setInterval(refresh, 500);
  });
  listen("sound:leave", () => { clearInterval(timer); leave(); });
  listen("settings:all", (event) => { settings = event.payload; applyTheme(); });
}

start().catch((error) => { document.body.textContent = `Sound failed to start: ${error}`; });
